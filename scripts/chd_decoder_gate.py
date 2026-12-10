"""Exercise installed CHD decoder selection, mounted DVD reads and original-object ownership."""
import errno
import hashlib
import json
import os
from pathlib import Path
import re
import signal
import struct
import subprocess
import sys
from tempfile import TemporaryDirectory
import time
from zipfile import ZIP_DEFLATED, ZIP_STORED, ZipFile
import zlib

from basic_provider_gate import check_mount
from frozen_host_gate import require
from logical_iso_gate import optical_collection
from native_chd_gate import collection
from stage_dev import PROVIDERS, ROOT, stage


OP = "retromount.chd-decoder/disc"
BINARY = "retromount-chd-decoder-provider"
CLEAN = "unmounted native resources leases=0 exports=0 slots=0 bytes=0 generations=0"


def compressed_dvd(path):
    # V4 zlib, 32 KiB hunks, final hunk contains just one playable sector.
    # Each payload and CRC is independent. The metadata supplies v4 unit geometry.
    hunk = 32768
    count = 1025
    logical = hunk * (count - 1) + 2048
    pattern = bytes(range(251)) * (hunk // 251 + 2)
    entries, packed, plain = bytearray(), bytearray(), bytearray()
    base = 108 + 16 * (count + 1)
    for i in range(count):
        data = pattern[i % 251:i % 251 + hunk]
        codec = zlib.compressobj(wbits=-15)
        block = codec.compress(data) + codec.flush()
        entries.extend(struct.pack(">QIHBB", base + len(packed), zlib.crc32(data), len(block), 0, 1))
        packed.extend(block)
        plain.extend(data)
    metadata = base + len(packed)
    header = struct.pack(">8sIIIIIQQI", b"MComprHD", 108, 4, 0, 1, count, logical, metadata, hunk)
    geometry = b"CYLS:1,HEADS:1,SECS:1,BPS:2048\0"
    path.write_bytes(header.ljust(108, b"\0") + entries + b"EndOfListCookie\0" + packed
                     + struct.pack(">4sIQ", b"GDDD", len(geometry), metadata + 16 + len(geometry))
                     + geometry + struct.pack(">4sIQ", b"DVD ", 0, 0))
    return bytes(plain[:logical])


def check_failed_reads(stream):
    for _ in range(3):
        for positioned in (False, True):
            stream.seek(1)
            try:
                if positioned:
                    os.pread(stream.fileno(), 7, 1)
                else:
                    os.read(stream.fileno(), 7)
            except OSError as error:
                require(error.errno == errno.EIO, str(error))
            else:
                raise AssertionError(f"stale bytes from {stream.name}")


def mapping(path, mode, data, negotiated, pid=None):
    cmd = [sys.executable, "-B", str(ROOT / "scripts/fuse_mapping_probe.py"),
           str(path), mode, hashlib.sha256(data).hexdigest(), negotiated]
    if pid is not None:
        cmd.append(str(pid))
    probe = subprocess.run(cmd, text=True, capture_output=True, timeout=90)
    if probe.returncode == 77 and negotiated == "false":
        print(path.name, probe.stdout.strip(), flush=True)
        if pid is not None:
            print("Mapped post-failure access unexecuted", flush=True)
            os.kill(pid, signal.SIGKILL)
        return
    if pid is not None:
        require("decoder killed" in probe.stdout, probe.stderr)
    bus = probe.returncode == -signal.SIGBUS and pid is not None
    require(bus or probe.returncode == 0, (probe.returncode, probe.stderr))
    print(path.name, probe.stdout.strip(), "SIGBUS" if bus else "", flush=True)


def run(work):
    prefix = work / "prefix"
    stage(prefix, timeout=600)
    host = prefix / "bin/retromount"
    env = {"HOME": str(work), "XDG_DATA_HOME": str(work / "data"), "PATH": os.defpath,
           "RUST_LOG": "retromount::engine::mount=debug,retromount::mount::fuse_fs=debug"}
    bundle = prefix / PROVIDERS / "chd-decoder"
    controls = work / "controls"
    optical_collection(controls)
    basic = work / "Game.nes"
    basic.write_bytes(b"rom")
    dvd = work / "dvds"
    dvd.mkdir()
    iso = dvd / "Independent.iso"
    iso.write_bytes(bytes(4096))
    image = dvd / "Compressed.chd"
    logical = compressed_dvd(image)
    packed = image.read_bytes()
    expected = {"DVD/Compressed.iso": logical, "DVD/Independent.iso": iso.read_bytes()}
    archive = work / "dvds.zip"

    def archive_dvd(method):
        with ZipFile(archive, "w") as z:
            z.writestr(image.name, packed, method)
            z.write(iso, iso.name, ZIP_STORED)

    def inspect(source, layout, *args, failure=()):
        p = subprocess.run([host, "inspect", source, "--presentation", layout, "--json", *args],
                           capture_output=True, text=True, env=env, cwd=work, timeout=60)
        if failure:
            require(p.returncode and not p.stdout and all(word in p.stderr for word in failure), p.stderr)
            print(source.name, *failure, flush=True)
            return None
        require(p.returncode == 0, p.stderr)
        return json.loads(p.stdout)

    for state, reason, options in [
        ("removed", "MissingImplementation", []),
        ("disabled", "NoEligibleImplementation", ["--disable-provider", "retromount.chd-decoder"]),
        ("pinned", "UnsatisfiedPin", ["--pin-decoder", "chd@1=example.missing/disc"]),
    ]:
        if state == "removed":
            bundle.rename(work / "removed")
        if state == "disabled":
            (work / "removed").rename(bundle)
        for layout in ["opl", "duckstation"]:
            inspect(image, layout, *options, failure=("decoder for retromount.chd@1", reason))
        for path, layout, decoder in [(basic, "flat", "retromount.intake/decode-file-rom"),
                                      (iso, "opl", "retromount.cooked-iso/dvd"),
                                      (controls / "Game.cue", "opl", "retromount.cue-decoder/cd")]:
            obj, = inspect(path, layout, *options)["objects"]
            require(obj["decoder_binding"]["native"]["operation"]["id"] == decoder, str(obj))

    def mount(source, layout, oracle, retained, visit=None, mapped=()):
        negotiated = None
        def before_reads(root, log):
            nonlocal negotiated
            flag = re.search(r"FUSE_DIRECT_IO_ALLOW_MMAP negotiated=(true|false)", log)
            require(flag, log)
            negotiated = flag[1]
            print(os.uname().release, "direct-I/O mmap negotiated", negotiated, flush=True)
            for name in mapped:
                for mode in ("private", "shared"):
                    mapping(root / name, mode, oracle[name], negotiated)
        observed = []
        def probe(root, children):
            observed.extend(children)
            if visit:
                visit(root, children, negotiated)
        log = check_mount(host, work, env, source, ["--presentation", layout], oracle,
                          retained=retained, inspect_children=probe, before_reads=before_reads,
                          empty_directories=("CD",) if layout == "opl" else ())
        require(CLEAN in log, log)
        match = re.search(r"mount decoder retromount\.chd-decoder/disc generation=(\d+) pid=(\d+)", log)
        if layout != "flat":
            require(match and (int(match[2]) in observed) == (BINARY in retained), log)
        require(all(not Path(f"/proc/{pid}").exists() for pid in observed), str(observed))
        print(match[0] if match else source.name, "retained", observed, CLEAN, flush=True)

    def bindings(source, layout):
        started = time.monotonic()
        trace = inspect(source, layout)
        for obj in trace["objects"]:
            if obj["object"]["name"].endswith(".chd"):
                require(obj["recognition"]["identified"]["identity"] == {"id": "retromount.chd", "major": 1}
                        and obj["decoder_binding"]["native"]["operation"]["id"] == OP, str(obj))
        print("prepared", source.name, round(time.monotonic() - started, 3), "seconds",
              {k: v["operation"]["id"] for k, v in trace["native_bindings"].items()}, flush=True)

    for source in (dvd, archive):
        archive_dvd(ZIP_STORED)
        bindings(source, "opl")
        def killed(root, children, negotiated):
            pid, = children
            with (root / "DVD/Compressed.iso").open("rb", buffering=0) as stream:
                for offset in [32765, 65535, 3, len(logical) - 7, len(logical)]:
                    require(os.pread(stream.fileno(), 31, offset) == logical[offset:offset + 31], offset)
                started = time.monotonic()
                digest = hashlib.file_digest(stream, "sha256").hexdigest()
                require(digest == hashlib.sha256(logical).hexdigest(), digest)
                print("read", len(logical), digest, round(time.monotonic() - started, 3), "seconds", flush=True)
                require(os.pread(stream.fileno(), 7, 1) == logical[1:8], "prime decoded ISO")
                mapping(root / "DVD/Compressed.iso", "private", logical, negotiated, pid)
                check_failed_reads(stream)
                require((root / "DVD/Independent.iso").read_bytes() == iso.read_bytes(), "independent ISO")
        mount(source, "opl", expected, [BINARY], killed, mapped=expected)

    for replacement in [False, True]:
        archive_dvd(ZIP_STORED)
        def changed(root, _, negotiated):
            with (root / "DVD/Compressed.iso").open("rb", buffering=0) as stream:
                require(os.pread(stream.fileno(), 7, 1) == logical[1:8], "prime cache")
                if replacement:
                    other = work / "replacement.zip"
                    other.write_bytes(archive.read_bytes())
                    other.replace(archive)
                else:
                    archive.write_bytes(b"truncated")
                check_failed_reads(stream)
                try:
                    (root / "DVD/Compressed.iso").read_bytes()
                except OSError:
                    pass
                else:
                    raise AssertionError("new descriptor accepted changed archive")
        mount(archive, "opl", expected, [BINARY], changed)
    archive_dvd(ZIP_DEFLATED)
    inspect(archive, "opl", failure=("retromount.chd", "efficient random access"))

    rom_dir = work / "roms"
    rom_dir.mkdir()
    for name in ("Game.nes", "Other.nes"):
        (rom_dir / name).write_bytes(bytes(range(256)) * 32)
    roms = {p.name: p.read_bytes() for p in rom_dir.iterdir()}
    def replaced(root, _, negotiated):
        with (root / "Game.nes").open("rb", buffering=0) as stream:
            require(os.pread(stream.fileno(), 7, 1) == roms["Game.nes"][1:8], "prime ROM")
            new = work / "replacement.nes"
            new.write_bytes(roms["Game.nes"])
            new.replace(rom_dir / "Game.nes")
            check_failed_reads(stream)
            require((root / "Other.nes").read_bytes() == roms["Other.nes"], "unrelated ROM")
    mount(rom_dir, "flat", roms, [], replaced, mapped=["Game.nes"])

    sources, native = collection(work)
    def changed_original(root, _, negotiated):
        target = next(name for name in native if name.endswith("(Disc 2).chd"))
        other = next(name for name in native if name.endswith("(Disc 10).chd"))
        with (root / target).open("rb", buffering=0) as stream:
            require(os.pread(stream.fileno(), 7, 1) == native[target][1:8], "prime native CHD")
            (sources[0] / Path(target).name).write_bytes(b"truncated")
            check_failed_reads(stream)
            require((root / other).read_bytes() == native[other], "independent native CHD")
        (sources[0] / Path(target).name).write_bytes(native[target])

    for source in sources:
        bindings(source, "duckstation")
        mount(source, "duckstation", native, [] if source == sources[0] else ["retromount-zip-provider"],
              visit=changed_original if source == sources[0] else None,
              mapped=[name for name in native if name.endswith((".chd", ".sbi"))])
    bad = work / "Bad.chd"
    for mutator, reason in [("parent", "parent/delta"), ("map", "failed to open CHD"),
                            ("cycle", "metadata"), ("media", "DVD media")]:
        data = bytearray((controls / "Test Game.chd").read_bytes())
        if mutator == "parent":
            data[104] = 1
        elif mutator == "map":
            data[124:128] = bytes([255]) * 4
        elif mutator == "cycle":
            data[140:148] = struct.pack(">Q", 132)
        else:
            data[132:136] = b"ABCD"
        bad.write_bytes(data)
        inspect(bad, "opl", failure=(OP, reason))
    for target in (0, 1025):
        # A v4 self-hunk must terminate inside the declared map.
        data = bytearray(packed)
        data[108:116] = struct.pack(">Q", target)
        data[123] = 4
        bad.write_bytes(data)
        inspect(bad, "opl", failure=(OP, "failed to open CHD"))
    (sources[0] / "Album (Disc 2).sbi").write_bytes(b"bad!")
    inspect(sources[0], "duckstation", failure=(OP, "invalid header"))

    # Read the decoded CD and both subchannel formats through the staged providers.
    subprocess.run(["cargo", "test", "--locked", "--test", "native_providers",
                    "intake::chd_decoder::decoded_chd_tracks_and_subchannels_match_complete_independent_frame_oracles",
                    "--", "--exact"], cwd=ROOT, check=True, timeout=300,
                   env={**os.environ, "RETROMOUNT_PROVIDER_ROOT": str(prefix / PROVIDERS),
                        "RETROMOUNT_CATALOGUE_ROOT": str(prefix / "share/retromount/catalog")})


if __name__ == "__main__":
    with TemporaryDirectory(prefix="retromount-h4-", dir="/tmp") as directory:
        run(Path(directory))
