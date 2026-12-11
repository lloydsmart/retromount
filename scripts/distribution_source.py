"""Make a versioned source companion and compile its freshly extracted workspace."""

import hashlib
import json
import os
import shutil
import stat
import subprocess
import sys
import tarfile
import tomllib
from pathlib import Path
from tempfile import TemporaryDirectory

from stage_dev import ROOT
from verify_distribution import digest, require, workspace_digest


def git(*args):
    return subprocess.check_output(["git", *args], cwd=ROOT)


def copy_workspace(destination, additions):
    """Copy working bytes. Only explicitly named untracked files are eligible."""
    tracked = set(os.fsdecode(git("ls-files", "--cached", "-z")).split("\0")) - {""}
    untracked = set(os.fsdecode(git("ls-files", "--others", "--exclude-standard", "-z")).split("\0")) - {""}
    require(set(additions) <= untracked, "Extra source paths must be non-ignored untracked files")
    head = git("rev-parse", "--verify", "HEAD").decode().strip()
    committed = {}
    for line in git("ls-tree", "-rz", head).split(b"\0"):
        if line:
            header, path = line.split(b"\t", 1)
            mode, kind, oid = header.decode().split()
            require(kind == "blob", f"Unsupported Git entry: {path!r}")
            committed[os.fsdecode(path)] = (mode, oid)
    algorithm = git("rev-parse", "--show-object-format").decode().strip()
    snapshot = {}
    records = {}
    for name in sorted(tracked | set(additions)):
        path = ROOT / name
        if not path.exists() and not path.is_symlink():
            continue
        require(path.resolve() == path and path.is_file(), f"Expected a regular source file: {name}")
        data = path.read_bytes()
        executable = bool(path.stat().st_mode & stat.S_IXUSR)
        mode = "100755" if executable else "100644"
        blob = hashlib.new(algorithm, f"blob {len(data)}\0".encode() + data).hexdigest()
        snapshot[name] = (mode, blob)
        records[name] = (mode, hashlib.sha256(data).hexdigest())
        dest = destination / name
        dest.parent.mkdir(parents=True, exist_ok=True)
        dest.write_bytes(data)
        dest.chmod(0o755 if executable else 0o644)

    clean = snapshot == committed and not git("status", "--porcelain")
    if os.environ.get("GITHUB_ACTIONS") == "true":
        require(clean and head == os.environ.get("GITHUB_SHA"),
                "Hosted packaging requires the clean checked-out event commit")
    return {"kind": "git-commit" if clean else "working-tree",
            "base_commit": head, "workspace_sha256": workspace_digest(records),
            "lockfile_sha256": digest(destination / "Cargo.lock")}


def compiler_sysroot():
    compiler = os.environ.get("RUSTC", "rustc")
    return Path(subprocess.check_output([compiler, "--print", "sysroot"], cwd=ROOT, text=True).strip())


def make_source(work, additions, archive_builder=None):
    version = tomllib.loads((ROOT / "Cargo.toml").read_text())["package"]["version"]
    top = work / f"retromount-{version}-source"
    workspace = top / "workspace"
    provenance = copy_workspace(workspace, additions)
    # Cargo resolves path dependencies and reads the lockfile from the snapshot.
    config = subprocess.check_output([compiler_sysroot() / "bin/cargo", "vendor", "--locked", "--versioned-dirs",
                                      "--manifest-path", "workspace/Cargo.toml", "vendor"],
                                     cwd=top, text=True)
    # Cargo resolves this relative directory against the parent of .cargo.
    (top / ".cargo").mkdir()
    (top / ".cargo/config.toml").write_text(config)
    vendor = top / "vendor"
    lock = tomllib.loads((workspace / "Cargo.lock").read_text())
    expected = {p["name"] + "-" + p["version"]: p["checksum"] for p in lock["package"] if "source" in p}
    actual = {p.name: json.loads((p / ".cargo-checksum.json").read_bytes())["package"] for p in vendor.iterdir()}
    require(actual == expected, "Vendored source inventory differs from Cargo.lock")
    (top / "SOURCE.json").write_text(json.dumps(provenance, indent=2) + "\n")
    archive = work / (top.name + ".tar.gz")
    tar = ["tar", "--sort=name", "--format=gnu", "--owner=0", "--group=0", "--numeric-owner",
           "--mtime=@0", "-czf", "-", top.name]
    if archive_builder:
        tar = ["docker", "run", "--rm", "--network", "none", "--user", f"{os.getuid()}:{os.getgid()}",
               "--mount", f"type=bind,src={work},dst=/source,readonly", "--workdir", "/source",
               archive_builder, *tar]
    with archive.open("wb") as stream:
        subprocess.run(tar, cwd=work, stdout=stream, check=True, env={**os.environ, "LC_ALL": "C"})
    return archive


def build_from_archive(archive, output):
    # Compilation consumes the actual release asset, with a new Cargo home and target directory.
    sysroot = compiler_sysroot()
    require((sysroot / "lib/rustlib/src/rust/library/Cargo.lock").is_file() and
            (sysroot / "share/doc/rust/COPYRIGHT-library.html").is_file(),
            "Distribution SBOM requires rust-src and rust-docs for the selected compiler")
    with TemporaryDirectory(prefix="retromount-source-build-") as directory:
        work = Path(directory).resolve()
        require(not work.is_relative_to(ROOT), "Select a TMPDIR outside the checkout")
        # Keep one private copy through extraction, compilation and artifact publication.
        companion = work / archive.name
        shutil.copyfile(archive, companion)
        unpacked = work / "unpacked"
        unpacked.mkdir()
        with tarfile.open(companion, "r:gz") as tar:
            tar.extractall(unpacked, filter="data")
        top, = unpacked.iterdir()
        require(archive.name == top.name + ".tar.gz", "Source archive name differs from its root")
        workspace = top / "workspace"
        env = {"RUSTC": str(sysroot / "bin/rustc"), "PATH": f"{sysroot}/bin:{os.defpath}",
               "HOME": str(work), "LC_ALL": "C", "CARGO_HOME": str(work / "cargo-home"),
               "CARGO_TARGET_DIR": str(work / "target"), "CARGO_NET_OFFLINE": "true"}
        env.update(SOURCE_DATE_EPOCH="0", TZ="UTC", XZ_OPT="-T1",
                   CFLAGS=f"-ffile-prefix-map={work}=/build/retromount",
                   RUSTC_WRAPPER=str(workspace / "scripts/release_rustc.sh"))
        if "RETROMOUNT_BUILD_RECORD" in os.environ:
            env["RETROMOUNT_BUILD_RECORD"] = os.environ["RETROMOUNT_BUILD_RECORD"]
        if os.environ.get("GITHUB_ACTIONS") == "true":
            env["GITHUB_SHA"] = os.environ["GITHUB_SHA"]
        print(f"Building {archive.name} offline from {workspace}, target {env['CARGO_TARGET_DIR']}", flush=True)
        subprocess.run([sys.executable, "-B", workspace / "scripts/package_linux.py", output,
                        "--build-extracted", companion], cwd=workspace, env=env, check=True)
