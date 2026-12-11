"""Exercise installed ZIP selection and byte/lifetime guarantees on Linux FUSE."""

from concurrent.futures import ThreadPoolExecutor
from contextlib import ExitStack
import errno
import json
import os
from pathlib import Path
import re
import signal
import subprocess
from tempfile import TemporaryDirectory
from zipfile import ZIP_DEFLATED, ZIP_STORED, ZipFile

from basic_provider_gate import check_mount
from cue_bin_gate import collection
from frozen_host_gate import require
from stage_dev import PROVIDERS, stage
from zip_preparation_reads import check_preparation


def must_fail_read(stream):
    try:
        os.pread(stream.fileno(), 7, 1)
    except OSError as error:
        require(error.errno == errno.EIO, str(error))
    else:
        raise AssertionError(f"expected EIO from {stream.name}")


def run(work):
    prefix = work / "prefix"
    stage(prefix, timeout=600)
    host = prefix / "bin/retromount"
    check_preparation(host, work)
    env = {"HOME": str(work), "XDG_DATA_HOME": str(work / "user"), "PATH": os.defpath,
           "RUST_LOG": "retromount::engine::mount=debug"}
    loose = work / "loose"
    loose.mkdir()
    game = loose / "stored.nes"
    archive = work / "games.ZIP"
    expected = {f"{kind}.nes": bytes((i * 7 + j) % 251 for i in range(140321))
                for j, kind in enumerate(("stored", "replay"))}
    expected["notes.txt"] = b"member text\n" * 11
    for name, data in expected.items():
        (loose / name).write_bytes(data)
    with ZipFile(archive, "w") as writer:
        for name, data in expected.items():
            writer.writestr("roms/" + name, data, ZIP_STORED if name.startswith("stored") else ZIP_DEFLATED)

    def inspect(source, *args):
        return subprocess.run([host, "inspect", source, "--presentation", "flat", "--json", *args],
                              cwd=work, env=env, text=True, capture_output=True, timeout=30)

    def reject(reason, *args):
        result = inspect(archive, *args)
        require(result.returncode and not result.stdout and reason in result.stderr
                and "retromount.zip@1" in result.stderr, result.stderr)
        print("ZIP resolution", reason, flush=True)

    definition = prefix / "share/retromount/catalog/containers/zip.json"
    held = work / "zip-definition"
    definition.rename(held)
    reject("Definition(Missing)")
    held.rename(definition)
    bundle = prefix / PROVIDERS / "zip"
    removed = work / "removed"
    bundle.rename(removed)
    reject("MissingImplementation")
    for source in (loose, game):
        result = inspect(source)
        require(result.returncode == 0, result.stderr)
    removed.rename(bundle)
    reject("NoEligibleImplementation", "--disable-provider", "retromount.zip")
    reject("UnsatisfiedPin", "--pin-container", "missing.zip/namespace")
    descriptor = bundle / "provider.json"
    original = descriptor.read_bytes()
    incompatible = json.loads(original)
    incompatible["provider"]["operations"][0]["signature"]["input"]["contract"]["major"] = 2
    descriptor.write_text(json.dumps(incompatible))
    reject("NoEligibleImplementation")
    incompatible = json.loads(original)
    incompatible["provider"]["operations"][0]["signature"]["semantic_major"] = 2
    descriptor.write_text(json.dumps(incompatible))
    reject("NoEligibleImplementation")
    descriptor.write_bytes(original)
    binding = inspect(archive, "--pin-container", "retromount.zip/namespace")
    require(binding.returncode == 0, binding.stderr)
    trace = json.loads(binding.stdout)
    modes = {o["object"]["name"]: o["object"]["content"]["mode"] for o in trace["objects"]}
    require(modes == {"roms/replay.nes": "Replay", "roms/stored.nes": "RandomAccess",
                      "roms/notes.txt": "Replay"}, str(modes))
    encoders = {path: (b["operation"]["id"], b["generation"]) for path, b in trace["native_bindings"].items()}
    for path in expected:
        operation, generation = encoders[path]
        require(operation == "retromount.basic/source-" + ("text" if path.endswith(".txt") else "rom")
                and generation > 0, str(encoders))
    print("flat encoders", encoders, flush=True)
    check_mount(host, work, env, loose, ["--presentation", "flat"], expected)
    print("restored", trace["source_binding"], "access", modes, flush=True)

    def concurrent(root):
        def read(n):
            name = "replay.nes"
            with (root / name).open("rb", buffering=0) as stream:
                offset = (n * 17011) % len(expected[name])
                require(os.pread(stream.fileno(), 911, offset) == expected[name][offset:offset+911], name)
        with ThreadPoolExecutor(max_workers=4) as pool:
            list(pool.map(read, range(24)))

    def mounted(media, presentation, outputs, visit=None):
        observed = []
        def capture(root, children):
            observed.extend(children)
            if visit:
                visit(root, children)
        log = check_mount(host, work, env, media, ["--presentation", presentation], outputs,
                          retained=("retromount-zip-provider",), inspect_children=capture)
        binding = re.search(r"mount source retromount\.zip/namespace generation=(\d+) pid=(\d+)", log)
        require(binding and int(binding[1]) > 0 and [int(binding[2])] == observed, log)
        cleanup = "unmounted native resources leases=0 exports=0 slots=0 bytes=0 generations=0"
        require(cleanup in log, log)
        print(binding[0], cleanup, flush=True)

    def killed(root, children):
        concurrent(root)
        pid, = children
        with (root / "replay.nes").open("rb", buffering=0) as replay, (root / "stored.nes").open("rb") as stored:
            os.kill(pid, signal.SIGKILL)
            must_fail_read(replay)
            require(stored.read() == expected["stored.nes"], "stored slice failed")
        print("retired ZIP pid", pid, "replay EIO, stored slice matched", flush=True)

    def truncated(root, children):
        with ExitStack() as handles:
            streams = [handles.enter_context((root / name).open("rb", buffering=0)) for name in expected]
            archive.write_bytes(b"changed")
            for stream in streams:
                must_fail_read(stream)
        print("changed archive invalidated replay and stored content", flush=True)

    for visit in (killed, truncated):
        mounted(archive, "flat", expected, visit)

    (_, optical), disc = collection(work)
    mounted(optical, "duckstation", disc)


if __name__ == "__main__":
    with TemporaryDirectory(prefix="retromount-g2-", dir="/tmp") as directory:
        run(Path(directory))
