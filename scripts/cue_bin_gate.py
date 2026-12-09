"""Compare two installed DuckStation sets with an independent mixed-mode byte oracle."""

import json
import os
from pathlib import Path
import re
import signal
import struct
import subprocess
from tempfile import TemporaryDirectory
from zipfile import ZipFile, ZIP_DEFLATED, ZIP_STORED

from basic_provider_gate import check_mount
from frozen_host_gate import require
from stage_dev import PROVIDERS, stage

PROVIDER = "retromount.cue-bin"
OPERATION = PROVIDER + "/set"
GAME = "PS1/Album"


def collection(work):
    media = work / "media"
    media.mkdir()
    archive = work / "media.zip"
    stem = "Album (Disc 1)"
    first = f"{GAME}/{stem}/{stem}"
    # Two tracks share one source. A third starts in another file.
    raw = b"\0" + b"\xff" * 10 + b"\0" * 4 + b"\x01" + bytes(range(256)) * 8 + bytes(288)
    audio = bytes((i * 7 + i // 2352) % 251 for i in range(3 * 2352))
    xa = bytearray(raw)
    xa[15] = 2
    xa[16:24] = bytes(8)
    cue = ('FILE "shared.bin" BINARY\n  TRACK 01 MODE1/2352\n    INDEX 01 00:00:00\n'
           '  TRACK 02 AUDIO\n    PREGAP 00:02:00\n    INDEX 00 00:00:01\n'
           '    INDEX 01 00:00:02\n    INDEX 02 00:00:03\n'
           'FILE "extra.bin" BINARY\n  TRACK 03 MODE2/2352\n    INDEX 01 00:00:00\n')
    sbi = b"SBI\0\x00\x02\x00\x01" + bytes(range(10))
    cooked = bytes((i * 13) % 251 for i in range(4096))
    entries = {stem + ".cue": cue.encode(), "shared.bin": raw + audio, "extra.bin": bytes(xa),
               stem + ".sbi": sbi, "Album (Disc 2).iso": cooked}
    with ZipFile(archive, "w") as container:
        for name, data in entries.items():
            (media / name).write_bytes(data)
            container.writestr(name, data, ZIP_DEFLATED if name.endswith(".sbi") else ZIP_STORED)
    expected = {
        first + ".cue": (f'FILE "{stem} (Track 01).bin" BINARY\n  TRACK 01 MODE1/2352\n'
                         f'    INDEX 01 00:00:00\nFILE "{stem} (Track 02).bin" BINARY\n'
                         '  TRACK 02 AUDIO\n    PREGAP 00:02:00\n    INDEX 00 00:00:00\n'
                         f'    INDEX 01 00:00:01\n    INDEX 02 00:00:02\nFILE "{stem} (Track 03).bin" BINARY\n'
                         '  TRACK 03 MODE2/2352\n    INDEX 01 00:00:00\n').encode(),
        first + " (Track 01).bin": raw, first + " (Track 02).bin": audio,
        first + " (Track 03).bin": bytes(xa), first + ".sbi": sbi,
    }
    second = f"{GAME}/Album (Disc 2)/Album (Disc 2)"
    expected[second + ".cue"] = (b'FILE "Album (Disc 2) (Track 01).bin" BINARY\n'
                                 b'  TRACK 01 MODE1/2048\n    INDEX 01 00:00:00\n')
    expected[second + " (Track 01).bin"] = cooked
    expected[GAME + "/Album.m3u"] = b"Album (Disc 1)/Album (Disc 1).cue\nAlbum (Disc 2)/Album (Disc 2).cue\n"
    return (media, archive), expected


def verify_mount(host, work, env, source, expected):
    def traverse(root):
        playlist = root / GAME / "Album.m3u"
        for n, relative in enumerate(playlist.read_text().splitlines(), 1):
            cue = playlist.parent / relative
            require(cue.read_bytes() == expected[str(cue.relative_to(root))], relative)
            siblings = re.findall(r'^FILE "([^"]+)" BINARY$', cue.read_text(), re.M)
            require(len(siblings) == (3 if n == 1 else 1), relative)
            for sibling in siblings:
                track = cue.parent / sibling
                require(track.read_bytes() == expected[str(track.relative_to(root))], sibling)

    def expired(_signal, _frame):
        raise TimeoutError(f"mounted reads timed out for {source}")

    previous = signal.signal(signal.SIGALRM, expired)
    try:
        signal.alarm(60)
        check_mount(host, work, env, source, ["--presentation", "duckstation"], expected, traverse,
                    retained=("retromount-zip-provider",) if source.suffix == ".zip" else ())
    finally:
        signal.alarm(0)
        signal.signal(signal.SIGALRM, previous)


def run(work):
    prefix = work / "prefix"
    stage(prefix, timeout=600)
    host = prefix / "bin/retromount"
    bundle = prefix / PROVIDERS / "cue-bin"
    env = {"HOME": str(work), "XDG_DATA_HOME": str(work / "user"), "PATH": os.defpath}
    sources, expected = collection(work)
    (work / "basic.dat").write_bytes(b"basic")

    # An uncompressed four-frame CD CHD with a raw subchannel. Its native
    # passthrough must remain selectable throughout CUE provider cutover.
    hunk = 2448 * 4
    metadata = b"TRACK:1 TYPE:AUDIO SUBTYPE:RW_RAW FRAMES:4 PREGAP:0 PGTYPE:AUDIO PGSUB:NONE POSTGAP:0\0"
    header = struct.pack(">8sII16xQQQII", b"MComprHD", 124, 5, hunk, 124, 128, hunk, 2448)
    table = struct.pack(">I4sIQ", 1, b"CHT2", len(metadata), 0) + metadata
    chd = work / "Original.chd"
    chd.write_bytes((header.ljust(124, b"\0") + table).ljust(hunk, b"\0") + bytes(hunk))

    def inspect(source, layout, options):
        return subprocess.run([host, "inspect", source, "--presentation", layout, "--json", *options],
                              cwd=work, env=env, capture_output=True, text=True, timeout=30)

    for state in ("removed", "disabled", "restored"):
        if state == "removed":
            bundle.rename(work / "uninstalled")
        elif state == "disabled":
            (work / "uninstalled").rename(bundle)
        options = ["--disable-provider", PROVIDER] if state == "disabled" else []
        for source, layout, operation in [(work / "basic.dat", "flat", "retromount.basic/source-bytes"),
                                          (sources[0] / "Album (Disc 2).iso", "opl", "retromount.logical-iso/iso")]:
            trace = inspect(source, layout, options)
            require(trace.returncode == 0, trace.stderr)
            binding, = json.loads(trace.stdout)["native_bindings"].values()
            require(binding["operation"]["id"] == operation, str(binding))
        native = inspect(chd, "duckstation", options)
        require(native.returncode == 0, native.stderr)
        chd_trace = json.loads(native.stdout)
        root, = chd_trace["output_vfs"]["children"]
        game, = root["Directory"]["children"]
        member, = game["Directory"]["children"]
        binding, = chd_trace["native_bindings"].values()
        require(binding["operation"]["id"] == "retromount.native-chd/set"
                and member["File"]["name"] == "Original (Disc 1).chd"
                and member["File"]["size"] == chd.stat().st_size, "native CHD selection changed")
        for source in sources:
            trace = inspect(source, "duckstation", options)
            if state != "restored":
                reason = "MissingImplementation" if state == "removed" else "NoEligibleImplementation"
                require(trace.returncode > 0 and not trace.stdout and reason in trace.stderr
                        and PROVIDER + "@1" in trace.stderr, trace.stderr)
                print(state, source.name, PROVIDER, reason, flush=True)
            else:
                require(trace.returncode == 0, trace.stderr)
                evidence = json.loads(trace.stdout)
                access = {o["object"]["name"]: o["object"]["content"]["mode"] for o in evidence["objects"]}
                require(access == {"Album (Disc 1).cue": "RandomAccess", "shared.bin": "RandomAccess",
                                   "extra.bin": "RandomAccess", "Album (Disc 2).iso": "RandomAccess",
                                   "Album (Disc 1).sbi": "Replay" if source == sources[1] else "RandomAccess"},
                        str(access))
                print(source.name, "admitted access", access, flush=True)
                bindings = evidence["native_bindings"]
                require(set(bindings) == {p for p in expected if p.endswith((".m3u", ".cue"))}, str(bindings))
                for path, binding in bindings.items():
                    op = "retromount.basic/m3u" if path.endswith(".m3u") else OPERATION
                    require(binding["operation"]["id"] == op and binding["protocol"] == 2 and binding["generation"] > 0,
                            str(binding))
                    print(source.name, path, op, flush=True)
                verify_mount(host, work, env, source, expected)


if __name__ == "__main__":
    with TemporaryDirectory(prefix="retromount-f3-", dir="/tmp") as directory:
        run(Path(directory))
