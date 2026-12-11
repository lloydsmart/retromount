"""Build and inspect the amd64 Debian package and relocatable Linux archive."""

import argparse
import hashlib
import json
import os
import shutil
import subprocess
import tarfile
from pathlib import Path
from tempfile import TemporaryDirectory

from distribution_sbom import release_bom
from distribution_source import build_from_archive, make_source
from distribution_notices import install_notices
from stage_dev import (CATALOG, PRODUCTION_BUNDLES, PROVIDERS, ROOT, STANDARD_ASSETS,
                       build_binary, install_file, stage_standard)
from verify_distribution import GLIBC, MANIFEST, TARGET, digest, elf_info, require, verify_source

DOC = Path("share/doc/retromount")


def command(*args):
    return subprocess.check_output(args, cwd=ROOT, text=True).strip()


def stage_release(prefix, provenance):
    events = {}
    def build(name, timeout):
        events[name] = []
        return build_binary(name, timeout, release=True, artifacts=events[name])

    target = stage_standard(prefix, build=build)
    compiled = {a["package_id"] for stream in events.values() for a in stream
                if a["reason"] == "compiler-artifact"}
    require(target == TARGET, f"Unsupported host: {target}")
    triple = f"{target['arch']}-unknown-{target['os']}-{target['abi']}"
    metadata = json.loads(command("cargo", "metadata", "--locked", "--format-version", "1",
                                  "--filter-platform", triple))
    packages = {p["id"]: p for p in metadata["packages"]}
    built = [packages[key] for key in compiled]
    workspace = {Path(packages[key]["manifest_path"]).parent: packages[key]
                 for key in metadata["workspace_members"]}
    host = workspace[ROOT]
    host_path = Path("bin/retromount")
    components = [{"name": host["name"], "path": str(host_path), "version": host["version"]}]
    expected = {host_path, *(CATALOG / name for name in STANDARD_ASSETS)}
    require(len(PRODUCTION_BUNDLES) == 10 and len(STANDARD_ASSETS) == 33, "Production inventory changed")
    for name in STANDARD_ASSETS:
        require(digest(prefix / CATALOG / name) == digest(ROOT / "catalog" / name), name)
    for bundle, crate in sorted(PRODUCTION_BUNDLES.items()):
        root = ROOT / "crates" / crate
        package = workspace[root]
        descriptor = json.loads((root / "provider.json").read_text())
        directory = PROVIDERS / bundle
        info = directory / "provider.json"
        require(descriptor == json.loads((prefix / info).read_text()) and descriptor["target"] == target
                and descriptor["test_only"] is False, f"Unexpected release descriptor: {bundle}")
        provider = descriptor["provider"]
        path = directory / descriptor["executable"]
        require(package["version"] == provider["implementation_version"] and package["id"] in compiled
                and path.name == package["name"], f"Cargo/descriptor mismatch: {bundle}")
        components.append({"name": package["name"], "path": str(path), "version": package["version"],
                           "id": provider["id"], "operations": sorted(op["id"] for op in provider["operations"])})
        expected.update([path, info])
    for component in components:
        component["elf"] = elf_info(prefix / component["path"])

    for source, dest in [("README.md", "README.md"), ("retromount.yaml.example", "examples/retromount.yaml.example")]:
        install_file(ROOT / source, prefix / DOC / dest)
    dependencies = install_notices(prefix / DOC, built, metadata["workspace_members"])
    expected.update(DOC / name for name in ("README.md", "examples/retromount.yaml.example", "LICENSE",
                                            "copyright", "zip-9.9.0.LICENSE", "COPYRIGHT-library.html"))
    require({p.relative_to(prefix) for p in prefix.rglob("*") if p.is_file()} == expected,
            "Unexpected staging payload")
    executables = {p["path"] for p in components}
    files = {str(p): {"mode": "0755" if str(p) in executables else "0644", "sha256": digest(prefix / p)}
             for p in sorted(expected)}
    manifest = {"version": host["version"], "target": target, "target_triple": triple, "glibc_baseline": GLIBC,
                "source": provenance, "rustc": command(os.environ["RUSTC"], "--version"),
                "rustc_verbose": command(os.environ["RUSTC"], "-vV"), "cargo": command("cargo", "--version"), "components": components,
                "dependencies": dependencies, "files": files}
    (prefix / MANIFEST).write_text(json.dumps(manifest, indent=2, sort_keys=True) + "\n")
    return manifest, release_bom(prefix, manifest, metadata, events)


def inspect_tar(stream, top, records, *, deb=False):
    """Compare every tar member with the intended data, including directories and owners."""
    expected = {Path(top) / p: item for p, item in records.items()}
    dirs = {p for path in expected for p in path.parents}
    if not deb:
        dirs.discard(Path("."))
    seen = set()
    with tarfile.open(fileobj=stream, mode="r|*") as archive:
        for member in archive:
            path = Path(member.name)
            require(path not in seen and member.uid == member.gid == 0, f"Duplicate or owner: {path}")
            seen.add(path)
            if path in dirs:
                require(member.isdir() and member.mode == 0o755, f"Directory type/mode: {path}")
            else:
                require(path in expected and member.isfile(), f"Undeclared member: {path}")
                item = expected[path]
                require(member.mode == int(item["mode"], 8), f"Mode mismatch: {path}")
                with archive.extractfile(member) as f:
                    require(hashlib.file_digest(f, "sha256").hexdigest() == item["sha256"], f"Content mismatch: {path}")
    require(seen == set(expected) | dirs, f"Missing members: {(set(expected) | dirs) - seen}")


def package_binaries(output, archive_source):
    if output.exists():
        raise FileExistsError(f"Choose a fresh output directory: {output}")
    output.parent.mkdir(parents=True, exist_ok=True)
    with TemporaryDirectory(dir=output.parent) as scratch:
        work = Path(scratch)
        root = work / "package"
        root.mkdir()
        prefix = root / "usr"
        source = json.loads((ROOT.parent / "SOURCE.json").read_bytes())
        source.update(archive=archive_source.name, archive_sha256=digest(archive_source))
        require(source["lockfile_sha256"] == digest(ROOT / "Cargo.lock"), "Source lockfile mismatch")
        manifest, bom = stage_release(prefix, source)
        verify_source(manifest, archive_source, os.environ.get("GITHUB_SHA"))
        records = dict(manifest["files"])
        records[str(MANIFEST)] = {"mode": "0644", "sha256": digest(prefix / MANIFEST)}
        version = manifest["version"]
        deb_version = version.replace("-", "~", 1) if "-" in version.split("+")[0] else version
        gnu = manifest["target_triple"].replace("-unknown-", "-")
        arch = command("dpkg-architecture", "-t", gnu, "-qDEB_HOST_ARCH")
        depends = f"libc6 (>= {GLIBC}), libgcc-s1, fuse3 | fuse"
        installed_kib = sum((p.stat().st_size + 1023) // 1024 if p.is_file() else 1
                            for p in root.rglob("*"))
        control = root / "DEBIAN"
        control.mkdir()
        (control / "control").write_text(
            f"Package: retromount\nVersion: {deb_version}\nArchitecture: {arch}\nSection: utils\n"
            f"Priority: optional\nMaintainer: Lloyd Smart <lloydsmart@users.noreply.github.com>\n"
            f"Installed-Size: {installed_kib}\nDepends: {depends}\nDescription: Modular FUSE-based filesystem for retro game archives\n")
        with (control / "md5sums").open("w") as sums:
            for path in sorted(records):
                with (prefix / path).open("rb") as f:
                    sums.write(f"{hashlib.file_digest(f, 'md5').hexdigest()}  usr/{path}\n")
        # Publish the pair together only after they compare byte-for-byte with the staged inventory.
        products = work / "dist"
        products.mkdir()
        deb = products / f"retromount_{deb_version}_{arch}.deb"
        epoch = str(int(os.environ.get("SOURCE_DATE_EPOCH", "0")))
        subprocess.run(["dpkg-deb", "--root-owner-group", "--threads-max=1", "-Zxz", "--build", root, deb], check=True,
                       env={**os.environ, "SOURCE_DATE_EPOCH": epoch})
        name = f"retromount-{version}-{manifest['target_triple']}"
        archive = products / f"{name}.tar.xz"
        prefix.rename(work / name)
        subprocess.run(["tar", "--sort=name", "--owner=0", "--group=0", "--numeric-owner", "--format=gnu",
                        "--mtime=@" + epoch, "-cJf", archive, "-C", work, name], check=True)

        with archive.open("rb") as f:
            inspect_tar(f, name, records)
        with subprocess.Popen(["dpkg-deb", "--fsys-tarfile", deb], stdout=subprocess.PIPE) as process:
            inspect_tar(process.stdout, "usr", records, deb=True)
            require(process.wait() == 0, "Could not read Debian payload")
        controls = {p.name: {"mode": "0644", "sha256": digest(p)} for p in
                    (control / "control", control / "md5sums")}
        with subprocess.Popen(["dpkg-deb", "--ctrl-tarfile", deb], stdout=subprocess.PIPE) as process:
            inspect_tar(process.stdout, ".", controls, deb=True)
            require(process.wait() == 0, "Could not read Debian control files")
        for field, value in {"Package": "retromount", "Version": deb_version, "Architecture": arch,
                             "Depends": depends, "Installed-Size": str(installed_kib)}.items():
            require(command("dpkg-deb", "-f", deb, field) == value, field)
        companion = products / archive_source.name
        shutil.copyfile(archive_source, companion)
        require(digest(companion) == source["archive_sha256"], "Source archive changed during build")
        sbom = products / f"retromount-{version}-sbom.cdx.json"
        sbom.write_text(json.dumps(bom, indent=2, sort_keys=True) + "\n")
        (products / "SHA256SUMS").write_text("".join(f"{digest(p)}  {p.name}\n" for p in sorted((archive, deb, companion, sbom))))
        products.rename(output)
        print((output / "SHA256SUMS").read_text(), end="")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path, help="fresh directory for distributions and checksums")
    os.umask(0o022)
    parser.add_argument("--source-only", action="store_true", help="produce only the corresponding source")
    parser.add_argument("--archive-builder", help="local container image for source tar and gzip")
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--include-untracked", metavar="PATH", nargs="+", default=[],
                      help="additional project source files for an uncommitted local snapshot")
    mode.add_argument("--rebuild", type=Path, help="rebuild offline from an existing trusted source archive")
    mode.add_argument("--build-extracted", type=Path, help=argparse.SUPPRESS)
    args = parser.parse_args()
    output = args.output.resolve()
    if output.exists():
        parser.error(f"choose a fresh output directory: {output}")
    if args.source_only and (args.build_extracted or args.rebuild):
        parser.error("--source-only requires a project snapshot")
    if args.build_extracted:
        package_binaries(output, args.build_extracted.resolve())
    elif args.rebuild:
        build_from_archive(args.rebuild.resolve(), output)
    else:
        with TemporaryDirectory(prefix="retromount-source-") as directory:
            archive = make_source(Path(directory).resolve(), args.include_untracked, args.archive_builder)
            if args.source_only:
                output.mkdir(parents=True)
                shutil.copyfile(archive, output / archive.name)
            else:
                build_from_archive(archive, output)
