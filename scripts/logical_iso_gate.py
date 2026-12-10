"""Exercise F2 with both production bundles in an isolated Linux installation."""

from pathlib import Path
from tempfile import TemporaryDirectory
import json
import os
import struct
import subprocess

from basic_provider_gate import check_mount
from frozen_host_gate import require
from stage_dev import PROVIDERS, stage

PROVIDER = "retromount.logical-iso"
OPERATION = PROVIDER + "/iso"


def optical_collection(media):
    media.mkdir()
    # Same uncompressed DVD CHD v5 header, hunk map and bytes as chd_opl_integration.
    dvd = bytes((i * 17 + 3) % 251 for i in range(8192))
    header = struct.pack(">8sII16xQQQII", b"MComprHD", 124, 5, len(dvd), 124, 132, 4096, 2048)
    metadata = struct.pack(">II4sIQ", 1, 2, b"DVD ", 0, 0)
    (media / "Test Game.chd").write_bytes((header.ljust(124, b"\0") + metadata).ljust(4096, b"\0") + dvd)
    (media / "Game.cue").write_text('FILE "Game.bin" BINARY\n  TRACK 01 MODE1/2352\n    INDEX 01 00:00:00\n')
    cd = b"\x31" * 2048 + b"\x42" * 2048
    with (media / "Game.bin").open("wb") as stream:
        for start in (0, 2048):
            stream.write(b"\0" + b"\xff" * 10 + b"\0" * 4 + b"\x01")
            stream.write(cd[start:start + 2048] + bytes(288))
    return {"DVD/Test Game.iso": dvd, "CD/Game.iso": cd}


def run(work):
    prefix = work / "prefix"
    stage(prefix, timeout=600)
    host = prefix / "bin/retromount"
    env = {"HOME": str(work), "XDG_DATA_HOME": str(work / "user"), "PATH": os.defpath}
    media = work / "discs"
    expected = optical_collection(media)
    (work / "probe.dat").write_bytes(b"basic")
    bundle = prefix / PROVIDERS / "logical-iso"

    def inspect(source, layout, *options):
        return subprocess.run([host, "inspect", source, "--presentation", layout, "--json", *options],
                              cwd=work, env=env, text=True, capture_output=True, timeout=30)

    for state in ("removed", "disabled", "restored"):
        if state == "removed":
            bundle.rename(work / "uninstalled")
        elif state == "disabled":
            (work / "uninstalled").rename(bundle)
        options = ["--disable-provider", PROVIDER] if state == "disabled" else []
        basic = inspect("probe.dat", "flat", *options)
        require(basic.returncode == 0, basic.stderr)
        binding = json.loads(basic.stdout)["native_bindings"]["probe.dat"]
        require(binding["operation"]["id"] == "retromount.basic/source-bytes", str(binding))
        trace = inspect(media, "opl", *options)
        if state != "restored":
            reason = "MissingImplementation" if state == "removed" else "NoEligibleImplementation"
            require(trace.returncode > 0 and not trace.stdout and reason in trace.stderr
                    and PROVIDER + "@1" in trace.stderr, trace.stderr)
            print(state, PROVIDER + "@1", reason, flush=True)
        else:
            require(trace.returncode == 0, trace.stderr)
            bindings = json.loads(trace.stdout)["native_bindings"]
            require(set(bindings) == set(expected), str(bindings))
            for path, binding in bindings.items():
                require(binding["operation"]["id"] == OPERATION and binding["protocol"] == 2
                        and binding["generation"] > 0, str(binding))
                print("restored", path, OPERATION, flush=True)
    check_mount(host, work, env, media, ["--presentation", "opl"], expected,
                retained=("retromount-cue-decoder-provider", "retromount-chd-decoder-provider"))


if __name__ == "__main__":
    with TemporaryDirectory(prefix="retromount-f2-", dir="/tmp") as directory:
        run(Path(directory))
