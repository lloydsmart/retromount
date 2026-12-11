"""Allowlist deterministic release bytes and record verified inputs for attestation."""
import argparse
import hashlib
import io
import os
import json
import re
import subprocess
import tarfile
from pathlib import Path

from compare_distributions import inventory
from verify_distribution import MANIFEST, digest, require, verify_source, workspace_digest

BUILDER = Path(__file__).resolve().parent / "release-builder"
EVIDENCE = "build-evidence.json"
DEFINITIONS = ("Dockerfile", "archives.tsv", "packages.tsv", "rust-version")
TOOL_INPUTS = ("bin/rustc", "bin/cargo", "lib/rustlib/src/rust/library/Cargo.lock",
               "share/doc/rust/COPYRIGHT-library.html", "lib/rustlib/x86_64-unknown-linux-gnu/bin/rust-lld")
BUNDLES = {"SHA256SUMS.sigstore.json", "provenance.sigstore.json", "sbom-attestation.sigstore.json"}


def artifacts(version):
    require(re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+(?:-[0-9A-Za-z.-]+)?(?:\+[0-9A-Za-z.-]+)?", version),
            "Unsafe release version")
    deb = version.replace("-", "~", 1) if "-" in version.split("+")[0] else version
    return (f"retromount_{deb}_amd64.deb", f"retromount-{version}-x86_64-unknown-linux-gnu.tar.xz",
            f"retromount-{version}-source.tar.gz", f"retromount-{version}-sbom.cdx.json")


def exact(directory, names):
    require({p.name for p in directory.iterdir()} == set(names)
            and all(p.is_file() and not p.is_symlink() for p in directory.iterdir()), "Unexpected asset inventory")


def checksums(directory, version):
    names = artifacts(version)
    hashes = {name: digest(directory / name) for name in names}
    expected = "".join(f"{hashes[n]}  {n}\n" for n in sorted(names)).encode()
    require((directory / "SHA256SUMS").read_bytes() == expected, "Invalid or incomplete SHA256SUMS")
    return {**hashes, "SHA256SUMS": digest(directory / "SHA256SUMS")}


def release_identity(directory, version, commit):
    deb, archive, source, sbom = artifacts(version)
    output = subprocess.check_output(["dpkg-deb", "-f", directory / deb, "Version"], text=True).strip()
    require(deb == f"retromount_{output}_amd64.deb", "Incorrect Debian version")
    with tarfile.open(directory / archive, "r|xz") as tar:
        path = archive.removesuffix(".tar.xz") + "/" + str(MANIFEST)
        manifest, = [json.load(tar.extractfile(member)) for member in tar if member.name == path and member.isfile()]
    require(manifest["version"] == version, "Incorrect archive version")
    verify_source(manifest, directory / source, commit)
    root = json.loads((directory / sbom).read_bytes())["metadata"]["component"]
    props = {item["name"]: item["value"] for item in root["properties"]}
    require(root["version"] == version and all(props["retromount:" + k] == v for k, v in manifest["source"].items()),
            "SBOM and binary source differ")
    return manifest


def check_build_graph(sbom, manifest, record_path, compared):
    """Reconcile the finished SBOM's ELF subjects and Cargo edges to this build."""
    bom = json.loads(sbom.read_bytes())
    items = [bom["metadata"]["component"], *bom["components"]]
    refs = {item["bom-ref"]: item for item in items}
    edges = {d["ref"]: set(d["dependsOn"]) for d in bom["dependencies"]}
    require(len(refs) == len(items) and len(edges) == len(bom["dependencies"])
            and refs.keys() == edges.keys() and all(targets <= refs.keys() for targets in edges.values()),
            "SBOM graph has duplicated or unresolved references")
    units = json.loads(record_path.read_bytes())["executables"]
    require(set(units) == {e["name"] for e in manifest["components"]}
            and edges["distribution"] == {"elf/" + name for name in units}, "SBOM executable inventory differs")
    for executable in manifest["components"]:
        name = executable["name"]
        sha, _ = compared["payload/" + executable["path"]]
        require(refs["elf/" + name]["hashes"] == [{"alg": "SHA-256", "content": sha}], "SBOM ELF hash differs")
        cargo = units[name]["normal_and_build"]
        require(cargo.keys() == {ref for ref in refs if ref.startswith(name + "/cargo/")}, "SBOM Cargo units differ")
        for ref, children in cargo.items():
            require(edges[ref] & cargo.keys() == set(children), "SBOM Cargo dependency edges differ")


def record(work, version, sysroot, image, packages):
    dist = work / "first/dist"
    exact(dist, (*artifacts(version), "SHA256SUMS"))
    hashes = checksums(dist, version)
    manifest = release_identity(dist, version, None)
    pairs = json.loads((work / "comparison.json").read_bytes())
    require(pairs == {name: [sha, sha] for name, sha in inventory(dist).items()}, "Independent builds differ")
    for run in ("first", "second-independent"):
        check_build_graph(dist / artifacts(version)[3], manifest, work / run / "build-record.json", pairs)
    require(re.fullmatch(r"sha256:[0-9a-f]{64}", image) and digest(packages) == digest(BUILDER / "packages.tsv"),
            "Builder identity or installed inventory differs")
    toolchain = {name: digest(sysroot / name) for name in TOOL_INPUTS}
    env = {"image_id": image, "snapshot": (BUILDER / "snapshot").read_text().strip(),
           "definitions_sha256": {name: digest(BUILDER / name) for name in DEFINITIONS},
           "actual_dpkg_inventory_sha256": digest(packages)}
    evidence = {"format": 1, "source": manifest["source"], "rustc_verbose": manifest["rustc_verbose"],
                "cargo": manifest["cargo"], "toolchain_sha256": toolchain, "builder": env,
                "comparison": pairs, "artifacts_sha256": hashes}
    (work / EVIDENCE).write_text(json.dumps(evidence, indent=2, sort_keys=True) + "\n")


def committed_inputs(commit):
    """Hash the authorised Git blobs with R01's path/mode/content algorithm."""
    require(re.fullmatch(r"[0-9a-f]{40}", commit), "Invalid Git commit")
    tree = subprocess.check_output(["git", "ls-tree", "-rz", commit]).rstrip(b"\0").split(b"\0")
    entries = []
    for line in tree:
        header, path = line.split(b"\t", 1)
        mode, kind, oid = header.split()
        require(kind == b"blob" and mode in (b"100644", b"100755"), "Unsupported release tree entry")
        entries.append((os.fsdecode(path), mode.decode(), oid))
    blobs = subprocess.check_output(["git", "cat-file", "--batch"], input=b"".join(e[2] + b"\n" for e in entries))
    stream = io.BytesIO(blobs)
    records = {}
    for path, mode, oid in entries:
        actual, kind, size = stream.readline().split()
        require(actual == oid and kind == b"blob", "Wrong Git object")
        records[path] = (mode, hashlib.sha256(stream.read(int(size))).hexdigest())
        require(stream.read(1) == b"\n", "Truncated Git blob")
    return records


def validate(directory, version, commit, authenticated):
    names = {*artifacts(version), "SHA256SUMS", EVIDENCE}
    exact(directory, names | BUNDLES if authenticated else names)
    hashes = checksums(directory, version)
    evidence = json.loads((directory / EVIDENCE).read_bytes())
    require(hashes == evidence["artifacts_sha256"], "Release differs from compared build outputs")
    manifest = release_identity(directory, version, commit)
    records = committed_inputs(commit)
    require(manifest["source"]["workspace_sha256"] == workspace_digest(records)
            and manifest["source"]["lockfile_sha256"] == records["Cargo.lock"][1], "Archive differs from Git tree")
    require(set(evidence) == {"format", "artifacts_sha256", "comparison", "builder", "toolchain_sha256", "source",
                              "rustc_verbose", "cargo"} and evidence["format"] == 1, "Unexpected evidence fields")
    require(evidence["source"] == manifest["source"] and evidence["rustc_verbose"] == manifest["rustc_verbose"]
            and evidence["cargo"] == manifest["cargo"], "Evidence source or compiler differs")
    require(set(evidence["toolchain_sha256"]) == set(TOOL_INPUTS)
            and all(re.fullmatch(r"[0-9a-f]{64}", sha) for sha in evidence["toolchain_sha256"].values()),
            "Invalid toolchain inputs")
    builder = evidence["builder"]
    require(set(builder) == {"image_id", "snapshot", "definitions_sha256", "actual_dpkg_inventory_sha256"}
            and re.fullmatch(r"sha256:[0-9a-f]{64}", builder["image_id"])
            and builder["definitions_sha256"] == {n: records["scripts/release-builder/" + n][1] for n in DEFINITIONS}
            and builder["actual_dpkg_inventory_sha256"] == builder["definitions_sha256"]["packages.tsv"]
            and hashlib.sha256((builder["snapshot"] + "\n").encode()).hexdigest()
            == records["scripts/release-builder/snapshot"][1], "Builder differs from authorised source")
    require(evidence["comparison"] == {name: [sha, sha] for name, sha in inventory(directory).items()
                                       if name not in BUNDLES | {EVIDENCE}}, "Comparison differs")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    sub = parser.add_subparsers(required=True)
    rec = sub.add_parser("record")
    for arg, kind in (("work", Path), ("version", str), ("sysroot", Path), ("image", str), ("packages", Path)):
        rec.add_argument(arg, type=kind)
    rec.set_defaults(func=record)
    val = sub.add_parser("validate")
    val.add_argument("directory", type=Path)
    val.add_argument("version")
    val.add_argument("commit")
    val.add_argument("--authenticated", action="store_true")
    val.set_defaults(func=validate)
    opts = vars(parser.parse_args())
    opts.pop("func")(**opts)
