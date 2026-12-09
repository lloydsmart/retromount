"""Run G1 removal, strict selection, restoration and two staged FUSE mounts."""

import errno
import json
import os
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory
from zipfile import ZipFile

from basic_provider_gate import check_mount
from frozen_host_gate import require
from stage_dev import PROVIDERS, stage

PROVIDER = "retromount.filesystem"
OPERATION = PROVIDER + "/namespace"


def run(work):
    prefix = work / "prefix"
    stage(prefix, timeout=600)
    host = prefix / "bin/retromount"
    env = {"HOME": str(work), "XDG_DATA_HOME": str(work / "user"), "PATH": os.defpath}
    collection = work / "collection"
    nested = collection / "snes"
    nested.mkdir(parents=True)
    game = bytes(i % 251 for i in range(8197))
    original = nested / "Game.sfc"
    original.write_bytes(game)
    other = b"independent bytes\n" * 250
    (nested / "Other.sfc").write_bytes(other)
    ordinary = {"snes/Game/Game.sfc": game, "snes/Other/Other.sfc": other}

    optics = work / "optical"
    optics.mkdir()
    cue = optics / "Disc.cue"
    cue.write_text('FILE "track.bin" BINARY\n  TRACK 01 MODE1/2048\n    INDEX 01 00:00:00\n')
    track = bytes(i % 239 for i in range(4096))
    (optics / "track.bin").write_bytes(track)
    sbi = b"SBI\0\0\x02\0\x01abcdefghij"
    (optics / "DISC.SbI").write_bytes(sbi)
    archive = work / "alone.ZIP"
    with ZipFile(archive, "w") as container:
        container.writestr("plain.txt", other)

    def inspect(source, presentation, *options):
        return subprocess.run([host, "inspect", source, "--presentation", presentation, "--json", *options],
                              cwd=work, env=env, text=True, capture_output=True, timeout=20)

    def rejected(source, reason, *options):
        result = inspect(source, "flat", *options)
        require(result.returncode and not result.stdout and "filesystem_namespace" in result.stderr
                and reason in result.stderr, result.stderr)
        print(source.name, reason, flush=True)

    bundle = prefix / PROVIDERS / "filesystem"
    bundle.rename(work / "removed")
    for source in (collection, cue):
        rejected(source, "MissingImplementation")
    zipped = inspect(archive, "flat")
    require(zipped.returncode == 0 and json.loads(zipped.stdout)["source_binding"]["operation"]["id"] == "retromount.zip/namespace", zipped.stderr)
    (work / "removed").rename(bundle)
    for source in (collection, cue):
        rejected(source, "NoEligibleImplementation", "--disable-provider", PROVIDER)
        rejected(source, "UnsatisfiedPin", "--pin-source", "fixture.missing/namespace")

    def bindings(source, layout, names, encoder):
        trace = inspect(source, layout, "--pin-source", OPERATION)
        require(trace.returncode == 0, trace.stderr)
        data = json.loads(trace.stdout)
        binding = data["source_binding"]
        require(binding["operation"]["id"] == OPERATION and binding["protocol"] == 2
                and binding["generation"] > 0, str(binding))
        require([o["object"]["name"] for o in data["objects"]] == names, trace.stdout)
        require(all(b["protocol"] == 2 and b["generation"] > 0 for b in data["native_bindings"].values()),
                str(data["native_bindings"]))
        encoders = {p: b["operation"]["id"] for p, b in data["native_bindings"].items()}
        require(encoders and set(encoders.values()) == {encoder}, str(encoders))
        print("bound", OPERATION, source.name, names, encoders, flush=True)
        return set(encoders)

    def mount(source, layout, expected, traverse=None):
        check_mount(host, work, env, source, ["--presentation", layout, "--pin-source", OPERATION],
                    expected, traverse)
        mountpoint = work / "mnt"
        require(not mountpoint.is_mount() and not any(mountpoint.iterdir()),
                f"{source}: mountpoint still published after unmount")
        print(source.name, "unmounted, host and providers exited", flush=True)

    require(bindings(collection, "grouped", ["snes/Game.sfc", "snes/Other.sfc"], "retromount.basic/source-rom")
            == set(ordinary), "unexpected grouped paths")

    def change(root):
        original.write_bytes(b"truncated")
        path = root / "snes/Game/Game.sfc"
        try:
            path.read_bytes()
        except OSError as error:
            require(error.errno == errno.EIO, str(error))
        else:
            raise AssertionError("changed source remained readable")
        require((root / "snes/Other/Other.sfc").read_bytes() == other, "independent source failed")
        print("truncated source EIO; independent 4500 bytes matched", flush=True)

    mount(collection, "grouped", ordinary, change)
    paths = bindings(cue, "duckstation", ["Disc.cue"], "retromount.cue-bin/set")
    stem = "Disc (Disc 1)"
    base = "PS1/Disc/" + stem
    optical = {
        base + ".cue": (f'FILE "{stem} (Track 01).bin" BINARY\n'
                        '  TRACK 01 MODE1/2048\n    INDEX 01 00:00:00\n').encode(),
        base + " (Track 01).bin": track,
        base + ".sbi": sbi,
    }
    require(paths == {base + ".cue"}, str(paths))
    mount(cue, "duckstation", optical)
    (optics / "Disc.sbi").write_bytes(sbi)
    ambiguous = inspect(cue, "duckstation")
    require(ambiguous.returncode and not ambiguous.stdout and "multiple matching SBI" in ambiguous.stderr,
            ambiguous.stderr)
    print("selected CUE rejected ambiguous loose SBI companions", flush=True)


if __name__ == "__main__":
    with TemporaryDirectory(prefix="retromount-g1-", dir="/tmp") as directory:
        run(Path(directory))
