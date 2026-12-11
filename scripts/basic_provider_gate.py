"""Exercise F1 cutover and mounted bytes with a fresh, ordinary Linux installation."""

from contextlib import contextmanager
import json
import os
from pathlib import Path
import shutil
import subprocess
from tempfile import TemporaryDirectory
import time

from frozen_host_gate import contents, host_process, require
from stage_dev import PROVIDERS, stage


def run(work):
    prefix = work / "prefix"
    stage(prefix, timeout=600)
    host = prefix / "bin/retromount"
    provider_id = "retromount.basic"
    bundle = prefix / PROVIDERS / "basic-files"
    env = {"HOME": str(work), "XDG_DATA_HOME": str(work / "user"), "PATH": os.defpath}
    media = work / "discs"
    media.mkdir()
    expected = {}
    for number in (10, 2):
        stem = f"Album (Disc {number})"
        data = bytes((i + number) % 251 for i in range(6144))
        (media / (stem + ".iso")).write_bytes(data)
        expected[stem + ".cue"] = data
    expected["Album.m3u"] = b"Album (Disc 2).cue\nAlbum (Disc 10).cue\n"
    for name in ("Game.nes", "Readme.txt", "data.odd"):
        (work / name).write_bytes(name.encode())
    cases = [
        ("source-bytes", "data.odd", "flat"),
        ("source-rom", "Game.nes", "flat"),
        ("source-text", "Readme.txt", "flat"),
        ("source-disc", "discs/Album (Disc 2).iso", "flat"),
        ("m3u", "discs", "duckstation"),
    ]

    def inspect(source, layout, *options):
        return subprocess.run(
            [host, "inspect", source, "--presentation", layout, "--platform", "ps1", "--media", "cd",
             "--json", *options], cwd=work, env=env, capture_output=True, text=True, timeout=30,
        )

    for state in ("removed", "disabled", "restored"):
        if state == "removed":
            bundle.rename(work / "uninstalled")
        elif state == "disabled":
            (work / "uninstalled").rename(bundle)
        for op, source, layout in cases:
            options = ["--disable-provider", provider_id] if state == "disabled" else []
            result = inspect(source, layout, *options)
            if state != "restored":
                reason = "MissingImplementation" if state == "removed" else "NoEligibleImplementation"
                require(result.returncode > 0 and not result.stdout and reason in result.stderr
                        and f"retromount.{op}@1" in result.stderr, result.stderr)
                print(state, op, reason, flush=True)
            else:
                require(result.returncode == 0, result.stderr)
                bindings = json.loads(result.stdout)["native_bindings"]
                if op == "m3u":
                    stem = "PS1/Album/Album (Disc {})"
                    wanted = {stem.format(n) + f"/Album (Disc {n}).cue": "retromount.cue-bin/set" for n in (2, 10)}
                    wanted["PS1/Album/Album.m3u"] = "retromount.basic/m3u"
                else:
                    wanted = {path: f"{provider_id}/{op}" for path in bindings}
                require(bool(bindings) and set(bindings) == set(wanted), str(bindings))
                for path, binding in bindings.items():
                    require(binding["operation"]["id"] == wanted[path] and binding["protocol"] == 2
                            and binding["generation"] > 0, str(binding))
                print(state, {p: b["operation"]["id"] for p, b in bindings.items()}, flush=True)

        if state == "removed":
            # Keep a functioning, explicitly installed bytes-only IPC v1 encoder.
            # Each other representation still has to resolve independently.
            plugin = ["--plugin-dir", prefix / PROVIDERS / "inline-fixture"]
            for op, source, layout in cases:
                result = inspect(source, layout, *plugin)
                if op == "source-bytes":
                    require(result.returncode == 0, result.stderr)
                    child, = json.loads(result.stdout)["output_vfs"]["children"]
                    require(bytes(child["File"]["backing"]["Inline"]) == b"B5 fixture", str(child))
                else:
                    require(result.returncode > 0 and "MissingImplementation" in result.stderr
                            and f"retromount.{op}@1" in result.stderr, result.stderr)
            print("bytes-only IPC v1 produced its marker; four other contracts unresolved", flush=True)

    trace = inspect(media, "flat")
    require(trace.returncode == 0, trace.stderr)
    bindings = json.loads(trace.stdout)["native_bindings"]
    require({p: b["operation"]["id"] for p, b in bindings.items()} ==
            {p: provider_id + ("/m3u" if p.endswith(".m3u") else "/source-disc") for p in expected},
            str(bindings))
    check_mount(host, work, env, media, ["--presentation", "flat", "--platform", "ps1", "--media", "cd"], expected)


def log_text(stream):
    return os.pread(stream.fileno(), os.fstat(stream.fileno()).st_size, 0).decode()


@contextmanager
def mounted(host, source, layout, work, env, *options):
    mountpoint = work / "mnt"
    mountpoint.mkdir(exist_ok=True)
    helper = shutil.which("fusermount3") or shutil.which("fusermount")
    require(helper, "missing FUSE unmount helper")
    start = time.monotonic()
    with host_process([host, "mount", source, mountpoint, "--presentation", layout, *options], work, env) as (proc, _, err):
        try:
            while not mountpoint.is_mount():
                require(proc.poll() is None and time.monotonic() - start < 30, log_text(err))
                time.sleep(.01)
            yield mountpoint, err, time.monotonic() - start
        finally:
            if mountpoint.is_mount():
                subprocess.run([helper, "-u", mountpoint], check=True, timeout=10)
        require(proc.wait(timeout=10) == 0 and "unmounted native resources leases=0 exports=0 slots=0 bytes=0 generations=0" in log_text(err), log_text(err))


def check_mount(host, work, env, media, options, expected, traverse=None, *, retained=(), inspect_children=None, before_reads=None, empty_directories=()):
    mountpoint = work / "mnt"
    mountpoint.mkdir(exist_ok=True)
    unmount = shutil.which("fusermount3") or shutil.which("fusermount")
    require(unmount, "missing FUSE unmount helper")
    command = [host, "mount", media, mountpoint, *options]
    mounted = False
    try:
        with host_process(command, work, env) as (proc, _, err):
            deadline = time.monotonic() + 15
            while not mountpoint.is_mount():
                if proc.poll() is not None:
                    raise RuntimeError(contents(err))
                require(time.monotonic() < deadline, "mount readiness timed out")
                time.sleep(0.02)
            mounted = True
            children = [int(pid) for f in Path(f"/proc/{proc.pid}/task").glob("*/children")
                        for pid in f.read_text().split()]
            names = sorted(Path(f"/proc/{pid}/exe").resolve().name for pid in children)
            require(names == sorted(retained), f"unexpected serving providers {names}")
            wanted = {Path(name) for name in expected}
            wanted.update(parent for name in expected for parent in Path(name).parents if parent != Path("."))
            for directory in empty_directories:
                require((mountpoint / directory).is_dir(), f"missing mounted directory: {directory}")
                wanted.add(Path(directory))
            actual = {p.relative_to(mountpoint) for p in mountpoint.rglob("*")}
            require(actual == wanted, f"unexpected mounted names: {actual}")
            if before_reads:
                before_reads(mountpoint, os.pread(err.fileno(), os.fstat(err.fileno()).st_size, 0).decode())
            for name, data in expected.items():
                path = mountpoint / name
                with path.open("rb") as a, path.open("rb") as b:
                    for stream in (a, b):
                        require(os.fstat(stream.fileno()).st_size == len(data), name)
                    offsets = (2043, max(0, len(data) - 3), 7, 2047, 2347, 2351, 2043, len(data), len(data) + 5)
                    for index, offset in enumerate(offsets):
                        fd = (a, b)[index % 2].fileno()
                        require(os.pread(fd, 17, offset) == data[offset:offset+17], f"{name} at {offset}")
                    require(a.read() == data and b.read() == data, name)
                print("mounted", name, len(data), "bytes matched", flush=True)
            if inspect_children:
                inspect_children(mountpoint, children)
            if traverse:
                traverse(mountpoint)
            subprocess.run([unmount, "-u", mountpoint], check=True, timeout=10)
            mounted = False
            require(proc.wait(timeout=10) == 0, contents(err))
            return contents(err)
    finally:
        if mounted or mountpoint.is_mount():
            subprocess.run([unmount, "-uz", mountpoint], check=True, timeout=10)


if __name__ == "__main__":
    with TemporaryDirectory(prefix="retromount-f1-", dir="/tmp") as directory:
        run(Path(directory))
