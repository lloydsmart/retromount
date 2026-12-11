"""Check one installed prefix. This runner needs only Python, binutils and the product."""

import argparse
import hashlib
import json
import os
import re
import stat
import subprocess
import tarfile
from pathlib import Path
from tempfile import TemporaryDirectory

MANIFEST = Path("share/retromount/distribution.json")
TARGET = {"os": "linux", "arch": "x86_64", "abi": "gnu"}
GLIBC = "2.39"


def require(condition, message):
    if not condition:
        raise ValueError(message)


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def workspace_digest(records):
    """SHA-256 over sorted path, Git mode and raw SHA-256 triples."""
    result = hashlib.sha256()
    for name, (mode, sha) in sorted(records.items()):
        result.update(os.fsencode(name) + b"\0" + mode.encode() + b"\0" + bytes.fromhex(sha))
    return result.hexdigest()


def verify_source(manifest, archive, expected_commit=None):
    source = manifest["source"]
    top = f"retromount-{manifest['version']}-source"
    require(archive.name == source["archive"] == top + ".tar.gz"
            and digest(archive) == source["archive_sha256"], "Source archive identity mismatch")
    workspace = {}
    with tarfile.open(archive, "r|gz") as tar:
        for member in tar:
            if not member.isfile():
                continue
            name = Path(member.name).relative_to(top).as_posix()
            if name == "SOURCE.json":
                identity = json.load(tar.extractfile(member))
            elif name.startswith("workspace/"):
                with tar.extractfile(member) as f:
                    sha = hashlib.file_digest(f, "sha256").hexdigest()
                workspace[name.removeprefix("workspace/")] = ("100755" if member.mode & 0o100 else "100644", sha)
    require(identity == {k: v for k, v in source.items() if k not in ("archive", "archive_sha256")}
            and identity["lockfile_sha256"] == workspace["Cargo.lock"][1]
            and identity["workspace_sha256"] == workspace_digest(workspace), "Source snapshot mismatch")
    require(identity["kind"] in ("git-commit", "working-tree")
            and re.fullmatch(r"[0-9a-f]{40}|[0-9a-f]{64}", identity["base_commit"]), "Invalid Git provenance")
    if expected_commit:
        require(identity["kind"] == "git-commit" and identity["base_commit"] == expected_commit,
                "Source differs from the hosted build revision")
    print(f"Corresponding source {archive.name}: {identity['kind']}, {len(workspace)} project files, "
          f"workspace SHA-256 {identity['workspace_sha256']}")


def elf_info(path):
    elf = subprocess.check_output(["readelf", "-W", "-h", "-l", "-d", "-V", path],
                                  env={**os.environ, "LC_ALL": "C"}, text=True)
    needed = sorted(re.findall(r"Shared library: \[(.*?)\]", elf))
    require(re.search(r"Class:\s+ELF64", elf) and re.search(r"Data:.*little endian", elf)
            and re.search(r"Machine:\s+Advanced Micro Devices X86-64", elf)
            and "[Requesting program interpreter: /lib64/ld-linux-x86-64.so.2]" in elf,
            f"Unexpected ELF target: {path}")
    require("libc.so.6" in needed and set(needed) <= {"libgcc_s.so.1", "libc.so.6", "libm.so.6"}
            and "(RPATH)" not in elf and "(RUNPATH)" not in elf, f"Unexpected linkage: {path} {needed}")
    symbols = sorted(set(re.findall(r"Name: (\S+)\s+Flags:", elf)))
    require(symbols and all(re.fullmatch(r"(GLIBC|GCC)_[\d.]+", name) for name in symbols),
            f"Unexpected symbol versions: {path} {symbols}")
    versions = [tuple(map(int, name[6:].split("."))) for name in symbols if name.startswith("GLIBC_")]
    require(max(versions) <= tuple(map(int, GLIBC.split("."))), f"glibc exceeds baseline: {path}")
    return {"needed": needed, "symbol_versions": symbols}


def check_presentations(run, work):
    (work / "LICENSE").write_bytes(b"Retromount example\n")
    report = run("inspect", "LICENSE", "--presentation", "flat")
    require(report.rstrip().endswith("Output VFS:\n/\n  LICENSE.bin"), report)
    print("inspect LICENSE --presentation flat -> LICENSE.bin")

    (work / "Game.iso").write_bytes(bytes(range(256)) * 8)
    (work / "Game.sfc").write_bytes(b"game")
    track = "Game (Disc 1) (Track 01).bin"
    cue = f'FILE "{track}" BINARY\n  TRACK 01 MODE1/2048\n    INDEX 01 00:00:00\n'.encode()

    def walk(node, parent=""):
        for entry in node["children"]:
            (kind, child), = entry.items()
            name = parent + child["name"]
            if kind == "Directory":
                yield name + "/", None
                yield from walk(child, name + "/")
            else:
                require(kind == "File", entry)
                yield name, child["size"]
                if name.endswith(".cue"):
                    require(bytes(child["backing"]["Inline"]) == cue, "Incorrect generated CUE bytes")

    for alias, source, expected in (
        ("flat", "Game.sfc", {"Game.sfc": 4}),
        ("grouped", "Game.sfc", {"snes/": None, "snes/Game/": None, "snes/Game/Game.sfc": 4}),
        ("opl", "Game.iso", {"CD/": None, "DVD/": None, "DVD/Game.iso": 2048}),
        ("duckstation", "Game.iso", {"PS1/": None, "PS1/Game/": None, "PS1/Game/" + track: 2048,
                                     "PS1/Game/Game (Disc 1).cue": len(cue)}),
    ):
        trace = json.loads(run("inspect", source, "--json", "--presentation", alias))
        entries = list(walk(trace["output_vfs"]))
        require(len(entries) == len(expected) and dict(entries) == expected, f"{alias}: {entries}")
        print(alias, json.dumps(expected))


def verify(prefix, source_archive=None, expected_commit=None):
    manifest = json.loads((prefix / MANIFEST).read_text())
    if source_archive is not None:
        verify_source(manifest, source_archive, expected_commit)
    require(manifest["target"] == TARGET and manifest["target_triple"] == "x86_64-unknown-linux-gnu"
            and manifest["glibc_baseline"] == GLIBC, "Target mismatch")
    host, = [p for p in manifest["components"] if "id" not in p]
    require(host["path"] == "bin/retromount" and host["name"] == "retromount"
            and host["version"] == manifest["version"], "Host metadata mismatch")
    packages = {(p["name"], p["version"]) for p in manifest["dependencies"]}
    for component in manifest["components"]:
        require((component["name"], component["version"]) in packages, component)
    for name, record in manifest["files"].items():
        path = prefix / name
        require(path.is_file() and stat.S_IMODE(path.lstat().st_mode) == int(record["mode"], 8)
                and digest(path) == record["sha256"], f"Installed file mismatch: {name}")
    for component in manifest["components"]:
        require(elf_info(prefix / component["path"]) == component["elf"], component)

    with TemporaryDirectory() as tmp:
        work = Path(tmp)
        home = work / "home"
        home.mkdir()
        env = {"PATH": "/usr/bin:/bin", "HOME": str(home), "XDG_DATA_HOME": str(home / "data"),
               "XDG_CONFIG_HOME": str(home / "config"), "XDG_CACHE_HOME": str(home / "cache")}

        def run(*args):
            return subprocess.check_output([prefix / "bin/retromount", *args], cwd=work,
                                           env=env, text=True, timeout=30)

        require(run("--version").strip() == f"retromount {manifest['version']}", "Host version mismatch")
        result = json.loads(run("providers", "verify"))
        inventory = result["inventory"]
        require(inventory["target"] == TARGET, inventory["target"])
        catalog = inventory["catalogue"]
        require(not catalog["diagnostics"], catalog["diagnostics"])
        origins = []
        for domain in ("aliases", "containers", "inputs", "platforms", "representations", "presentations", "profiles"):
            for definition in catalog[domain]:
                require(definition["status"] == "available", definition)
                variant, = definition["variants"]
                origin, = variant["origins"]
                origins.append(Path(origin).relative_to(prefix).as_posix())
        expected = {p for p in manifest["files"] if p.startswith("share/retromount/catalog/")}
        require(len(origins) == len(expected) == 33 and set(origins) == expected, "Catalogue origin mismatch")
        bundles = {p["id"]: p for p in manifest["components"] if "id" in p}
        verified = {p["id"]: p["bindings"] for p in result["verified"]}
        require(len(inventory["entries"]) == len(result["verified"]) == len(bundles) == 10
                and set(verified) == set(bundles), "Incorrect provider inventory")
        for entry in inventory["entries"]:
            descriptor = entry["descriptor"]
            identity = descriptor["provider"]["id"]
            component = bundles[identity]
            directory = (prefix / component["path"]).parent
            require(Path(entry["origin"]) == directory and entry["status"] == "eligible"
                    and not entry["operation_errors"] and descriptor["test_only"] is False
                    and descriptor["target"] == TARGET
                    and descriptor["provider"]["implementation_version"] == component["version"]
                    and directory / descriptor["executable"] == prefix / component["path"], entry)
            bindings = verified[identity]
            require(all(b["protocol"] == 2 and b["implementation_version"] == component["version"]
                        and b["provider_id"] == identity for b in bindings), identity)
            require(sorted(b["operation"]["id"] for b in bindings) == component["operations"], identity)
        require(sum(map(len, verified.values())) == 24, "Expected 24 verified operations")
        print(f"{prefix}: {len(manifest['files']) + 1} files, 11 ELF executables, 10 providers, 24 operations")
        check_presentations(run, work)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("prefix", type=Path)
    parser.add_argument("--source-archive", required=True, type=Path)
    parser.add_argument("--expected-commit")
    args = parser.parse_args()
    verify(args.prefix.resolve(), args.source_archive, args.expected_commit)
