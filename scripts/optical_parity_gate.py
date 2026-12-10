"""Compare optical semantics with an independent deterministic sector and CHD writer."""
import errno
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import signal
import struct
import subprocess
import tempfile
import time
import zlib
from zipfile import ZIP_DEFLATED, ZIP_STORED, ZipFile

from basic_provider_gate import check_mount, log_text, mounted
from chd_decoder_gate import BINARY, CLEAN, check_failed_reads
from frozen_host_gate import require
from stage_dev import stage


def user_sector(i):
    pattern = bytes(range(251)) * 10
    return pattern[i % 251:i % 251 + 2048]


def sector(i, mode, form2=False):
    payload = user_sector(i)
    if mode == "MODE1":
        return payload
    if mode == "AUDIO":
        return bytes([i % 251]) * 2352
    header = b"\0" + bytes([255]) * 10 + bytes(4)
    if mode == "MODE1_RAW":
        return (header + b"\1" + payload).ljust(2352, b"\0")
    sub = bytes([1, 2, 32 if form2 else 0, 4])
    return (header + b"\2" + sub * 2 + payload).ljust(2352, b"\0")


def write_chd(path, tracks, form2=(), malformed=None, overrides=None, postgap=0):
    """V4, independent deflate hunks. Each track begins on a four-frame boundary."""
    hunk_frames = 8
    stride = 2448
    total = sum((frames + 3) // 4 * 4 for _, frames, *_ in tracks)
    count = (total + hunk_frames - 1) // hunk_frames
    base = 108 + 16 * (count + 1)
    entries, blocks, pending = bytearray(), bytearray(), bytearray()

    def flush():
        hunk = bytes(pending).ljust(hunk_frames * stride, b"\0")
        codec = zlib.compressobj(wbits=-15)
        block = codec.compress(hunk) + codec.flush()
        entries.extend(struct.pack(">QIHBB", base + len(blocks), zlib.crc32(hunk), len(block), 0, 1))
        blocks.extend(block)
        pending.clear()

    metadata = []
    for number, (mode, frames, gap, stored, sub) in enumerate(tracks, 1):
        pgtype = ("V" if stored else "") + mode
        metadata.append(f"TRACK:{number} TYPE:{mode} SUBTYPE:{sub} FRAMES:{frames} PREGAP:{gap} PGTYPE:{pgtype} PGSUB:NONE POSTGAP:{postgap}\0".encode())
        for i in range((frames + 3) // 4 * 4):
            data = sector(i, mode, i in form2)
            if overrides and i in overrides:
                data = overrides[i]
            if i == malformed:
                data = bytes(len(data))
            pending.extend(data.ljust(2352, b"\0"))
            pending.extend(bytes([i % 251 if sub != "NONE" else 0]) * 96)
            if len(pending) == hunk_frames * stride:
                flush()
    if pending:
        flush()
    offset = base + len(blocks)
    header = struct.pack(">8sIIIIIQQI", b"MComprHD", 108, 4, 0, 1, count, total * stride,
                         offset, hunk_frames * stride)
    with path.open("wb") as stream:
        stream.write(header.ljust(108, b"\0") + entries + b"EndOfListCookie\0" + blocks)
        for i, record in enumerate(metadata):
            offset += 16 + len(record)
            stream.write(struct.pack(">4sIQ", b"CHT2", len(record), offset if i + 1 < len(metadata) else 0) + record)


MODES = {"MODE1": "MODE1/2048", "MODE1_RAW": "MODE1/2352", "MODE2_RAW": "MODE2/2352", "AUDIO": "AUDIO"}


def write_cue(path, tracks, form2=(), extra_index=False, malformed=None, overrides=None):
    lines = []
    for number, (mode, frames, gap, stored, _) in enumerate(tracks, 1):
        binary = path.with_name(f"{path.stem}-{number}.bin")
        with binary.open("wb") as stream:
            for i in range(frames if stored else frames - gap):
                data = sector(i, mode, i in form2)
                if overrides and i in overrides:
                    data = overrides[i]
                stream.write(bytes(len(data)) if i == malformed else data)
        lines.extend([f'FILE "{binary.name}" BINARY', f"  TRACK {number:02} {MODES[mode]}"])
        if gap:
            lines.append("    INDEX 00 00:00:00" if stored else f"    PREGAP 00:00:{gap:02}")
        lines.append(f"    INDEX 01 00:00:{gap if stored else 0:02}")
        if extra_index:
            lines.append("    INDEX 02 00:00:03")
    path.write_text("\n".join(lines) + "\n")


def inputs(root):
    root.mkdir()
    simple = ("MODE1", 19, 0, False, "NONE")
    cases = {}
    for stem, mode in zip(("Cooked", "Raw", "Form1", "Audio"), MODES, strict=True):
        cases[stem] = ([(mode, *simple[1:])], ())
    cases.update({
        "Form2": ([("MODE2_RAW", *simple[1:])], range(19)),
        "Forms": ([("MODE2_RAW", *simple[1:])], [1]),
        "Mixed": ([simple, ("AUDIO", *simple[1:])], ()),
        "Multiple": ([simple, simple], ()),
        "Filegap": ([("MODE1_RAW", 19, 2, True, "NONE")], ()),
        "Declared": ([("MODE1_RAW", 19, 2, False, "NONE")], ()),
        "Sbi": ([simple], ()),
        "Indexes": ([simple], ()),
        "NormalSub": ([("MODE1", 19, 0, False, "RW")], ()),
        "RawSub": ([("MODE1", 19, 0, False, "RW_RAW")], ()),
        "Malformed": ([("MODE2_RAW", *simple[1:])], [1]),
    })
    for stem, (tracks, form2) in cases.items():
        for ext, writer in [("chd", write_chd), ("cue", write_cue)]:
            if stem == "Indexes" and ext == "chd" or stem.endswith("Sub") and ext == "cue":
                continue
            path = root / f"{stem}-{ext}.{ext}"
            writer(path, tracks, form2, malformed=18 if stem == "Malformed" else None,
                   **({"extra_index": stem == "Indexes"} if ext == "cue" else {}))
            if stem == "Sbi":
                path.with_suffix(".sbi").write_bytes(b"SBI\0")
    (root / "Iso.iso").write_bytes(b"".join(user_sector(i) for i in range(19)))


def installed_env(work):
    return {"HOME": str(work), "XDG_DATA_HOME": str(work / "data"), "PATH": os.defpath,
            "RUST_LOG": "retromount::engine::mount=debug"}


def inspect(host, path, layout, *args):
    return subprocess.run([host, "inspect", path, "--presentation", layout, "--json", *args],
                          cwd=path.parent, env=installed_env(path.parent),
                          text=True, capture_output=True, timeout=180)


def matrix(prefix, root):
    for path in sorted(root.iterdir()):
        if path.suffix not in (".chd", ".cue", ".iso"):
            continue
        for layout in ("duckstation", "opl"):
            result = inspect(prefix / "bin/retromount", path, layout, "--media", "cd")
            if result.returncode:
                print(path.name, layout, result.stderr.strip().splitlines()[-1])
                continue
            trace = json.loads(result.stdout)
            obj = trace["objects"][0]
            disc = obj["decoded"][0]["Disc"]
            game = trace["normalized"][0]["Game"]
            print(json.dumps({
                "source": path.name, "identity": obj["recognition"]["identified"]["identity"],
                "decoder": obj["decoder_binding"]["native"]["operation"]["id"],
                "original": disc["original"], "native": disc["native_chd"] is not None,
                "cd": disc["cd_disc"], "logical": disc["logical_disc"], "profile_output": layout,
                "admission": obj["admission"], "platform": game["platform"], "parts": len(game["parts"]),
                "vfs": trace["output_vfs"],
            }), flush=True)


def check_matrix(host, root):
    reasons = {
        "Audio": "audio", "Mixed": "exactly one", "Multiple": "exactly one",
        "Filegap": "file-backed pregap",
        "Declared": "declared pregap", "Indexes": "indexes", "Sbi": "SBI",
        "NormalSub": "subchannels", "RawSub": "subchannels",
    }
    operations = {"iso": "retromount.cooked-iso/cd", "cue": "retromount.cue-decoder/cd",
                  "chd": "retromount.chd-decoder/disc"}
    for path in sorted(root.iterdir()):
        ext = path.suffix[1:]
        if ext not in operations:
            continue
        stem = path.stem.split("-")[0]
        for layout in ("duckstation", "opl"):
            result = inspect(host, path, layout, *(["--media", "cd"] if ext == "iso" else []))
            if layout == "opl" and stem in reasons:
                reason = reasons[stem]
                required = [reason, operations[ext], "retromount." + ext]
                required.append("required lossless 2048-byte ISO projection")
                require(result.returncode and not result.stdout and all(r in result.stderr for r in required),
                        (path, result.stderr))
                print(path.name, layout, "rejected", reason, flush=True)
                continue
            require(result.returncode == 0, result.stderr)
            trace = json.loads(result.stdout)
            obj, = trace["objects"]
            disc = obj["decoded"][0]["Disc"]
            game = trace["normalized"][0]["Game"]
            require(obj["recognition"]["identified"]["identity"] == {"id": "retromount." + ext, "major": 1}
                    and obj["decoder_binding"]["native"]["operation"]["id"] == operations[ext]
                    and obj["admission"] == "admitted", str(obj))
            require(disc["original"]["size"] == path.stat().st_size
                    and (disc["native_chd"] is not None) == (ext == "chd")
                    and disc["source"] == str(path), str(disc))
            cd = disc["cd_disc"]
            tracks = cd["tracks"]
            require([t["logical_content"] is not None for t in tracks] ==
                    {"Mixed": [True, False], "Multiple": [True, True], "Audio": [False]}.get(stem, [True]), str(tracks))
            require((cd["sbi"] is not None) == (stem == "Sbi"), str(cd))
            track = tracks[0]
            require(track["sector_count"] == (17 if stem == "Declared" else 19)
                    and track["file_backed_pregap_sectors"] == (2 if stem == "Filegap" else 0)
                    and track["declared_pregap_sectors"] == (2 if stem == "Declared" else 0)
                    and track["subchannel_format"] == {"NormalSub": "Normal", "RawSub": "Raw"}.get(stem),
                    str(track))
            logical = disc["logical_disc"]
            require((logical is None) == (stem in reasons), str(disc))
            for part in tracks:
                expected = {"Audio2352": None, "Mode1_2048": "by_layout"}.get(part["sector_format"], "check_on_read")
                require(part["logical_compatibility"] == expected, str(part))
            if logical:
                require(logical["sector_compatibility"] == track["logical_compatibility"], str(logical))
                require((logical["sector_count"], logical["sector_size"], logical["media"], logical["content"]) ==
                        (19, 2048, "cd", track["logical_content"]), str(logical))
            require(len(game["parts"]) == 1 and game["platform"] == ("Ps2" if layout == "opl" else "Ps1"),
                    str(game))
            primary, = trace["native_bindings"]
            require(primary == (f"CD/{path.stem}.iso" if layout == "opl" else
                                f"PS1/{path.stem}/{path.stem} (Disc 1).{'chd' if ext == 'chd' else 'cue'}"), primary)
            print(path.name, layout, primary, flush=True)


def known_compatibility_profile(host, prefix, work, fixtures):
    catalogue = work / "known-catalogue"
    profiles = catalogue / "intake-profiles"
    profiles.mkdir(parents=True)
    standard = prefix / "share/retromount/catalog"
    profile = json.loads((standard / "intake-profiles/logical-optical.json").read_text())
    profile["contract"]["id"] = "test.known"
    profile["required_optical_view"] = "known_compatible_logical_sectors_2048"
    (profiles / "known.json").write_text(json.dumps(profile))
    presentation = work / "known.yaml"
    presentation.write_text((standard / "presentations/opl.yaml").read_text().replace("retromount.logical-optical", "test.known"))
    for ext in ("cue", "chd"):
        for mode in ("Cooked", "Raw", "Form1"):
            result = inspect(host, fixtures / f"{mode}-{ext}.{ext}", presentation, "--catalogue-root", catalogue)
            if mode == "Cooked":
                require(result.returncode == 0, result.stderr)
            else:
                require(result.returncode and "raw sector compatibility is checked on read" in result.stderr, result.stderr)


def dvd_controls(host, work):
    source = work / "dvd"
    source.mkdir()
    payload = b"".join(user_sector(i) for i in range(4))
    (source / "DvdIso.iso").write_bytes(payload)
    header = struct.pack(">8sII16xQQQII", b"MComprHD", 124, 5, len(payload), 124, 132, 4096, 2048)
    metadata = struct.pack(">II4sIQ", 1, 2, b"DVD ", 0, 0)
    (source / "DvdChd.chd").write_bytes((header.ljust(124, b"\0") + metadata).ljust(4096, b"\0") + payload)
    result = inspect(host, source, "opl")
    require(result.returncode == 0, result.stderr)
    for obj in json.loads(result.stdout)["objects"]:
        disc = obj["decoded"][0]["Disc"]
        logical = disc["logical_disc"]
        require(disc["cd_disc"] is None and (logical["media"], logical["sector_size"], logical["sector_count"])
                == ("dvd", 2048, 4), str(disc))
        print(obj["recognition"]["identified"]["identity"], obj["decoder_binding"]["native"]["operation"]["id"],
              disc["original"]["size"], logical, flush=True)
    check_mount(host, work, installed_env(work), source, ["--presentation", "opl"],
                {f"DVD/{p.stem}.iso": payload for p in source.iterdir()},
                retained=[BINARY], empty_directories=["CD"])


def reference(prefix, work):
    fixtures = work / "cases"
    inputs(fixtures)
    matrix(prefix, fixtures)
    dvd_controls(prefix / "bin/retromount", work)
    loose = work / "admitted"
    loose.mkdir()
    expected = {}
    for stem, positions in {
        "Iso": range(19), "Cooked-cue": range(19), "Raw-cue": range(19), "Form1-cue": range(19),
        "Sbi-cue": range(19), "Indexes-cue": range(19), "Declared-cue": range(17), "Filegap-cue": range(2, 19),
    }.items():
        for path in fixtures.glob(stem + "*"):
            shutil.copyfile(path, loose / path.name)
        expected[f"CD/{stem}.iso"] = b"".join(user_sector(i) for i in positions)
    check_mount(prefix / "bin/retromount", work, installed_env(work), loose,
                ["--presentation", "opl", "--media", "cd"], expected,
                retained=["retromount-cue-decoder-provider"], empty_directories=["DVD"])


def reject_postgap(host, work):
    tracks = [("MODE1", 19, 0, False, "NONE")]
    for ext, writer, decoder in [("cue", write_cue, "retromount.cue-decoder/cd"),
                                 ("chd", write_chd, "retromount.chd-decoder/disc")]:
        root = work / f"postgap-{ext}"
        root.mkdir()
        writer(root / f"Album (Disc 1).{ext}", tracks)
        second = root / f"Album (Disc 2).{ext}"
        if ext == "cue":
            write_cue(second, tracks)
            with second.open("a") as sheet:
                sheet.write("    POSTGAP 00:00:01\n")
        else:
            write_chd(second, tracks, postgap=1)
        archive = root.with_suffix(".zip")
        with ZipFile(archive, "w", ZIP_STORED) as members:
            for path in sorted(root.iterdir()):
                members.write(path, path.name)
        for source in (root, archive):
            for layout in ("duckstation", "opl"):
                result = inspect(host, source, layout)
                require(result.returncode and not result.stdout and decoder in result.stderr
                        and "postgap" in result.stderr.lower(), (source, layout, result.stderr))
                if ext == "cue":
                    require(second.name in result.stderr and "CUE line 4" in result.stderr, result.stderr)


def reject_malformed_cue_timing(host, work):
    sheet = work / "Timing.cue"
    archive = work / "timing.zip"
    # An unavailable BIN makes a premature companion lookup fail with a different diagnostic.
    header = 'FILE "unavailable.bin" BINARY\n  TRACK 01 MODE1/2048\n'
    index = "    INDEX 01 00:00:00\n"
    for timing, diagnostic in [
        ("PREGAP 00:00:01\npReGaP 00:00:02\n" + index, "CUE line 4: duplicate PREGAP"),
        ("PREGAP 00:00:01\nPREGAP 00:00:01\n" + index, "CUE line 4: duplicate PREGAP"),
        ("PREGAP 00:00:00\nPREGAP 00:00:00\n" + index, "CUE line 4: duplicate PREGAP"),
        (index + "pReGaP\n", "CUE line 4: invalid PREGAP directive"),
        (index + "iNdEx\n", "CUE line 4: invalid INDEX directive"),
    ]:
        sheet.write_text(header + timing)
        with ZipFile(archive, "w", ZIP_STORED) as members:
            members.write(sheet, sheet.name)
        for source in (sheet, archive):
            for layout in ("opl", "duckstation"):
                result = inspect(host, source, layout)
                require(result.returncode and not result.stdout and sheet.name in result.stderr
                        and "retromount.cue-decoder/cd" in result.stderr and diagnostic in result.stderr,
                        (source, layout, timing, result.stderr))


def mixed_game(host, work):
    for ext, writer in [("cue", write_cue), ("chd", write_chd)]:
        root = work / ext
        root.mkdir()
        data = ("MODE1_RAW", 19, 0, False, "NONE")
        writer(root / f"Album (Disc 1).{ext}", [data])
        writer(root / f"Album (Disc 2).{ext}", [data, ("AUDIO", *data[1:])])
        archive = work / (ext + ".zip")
        with ZipFile(archive, "w") as members:
            for path in root.iterdir():
                members.write(path, path.name, ZIP_DEFLATED if path.suffix == ".cue" else ZIP_STORED)
        for source in (root, archive):
            result = inspect(host, source, "opl")
            require(result.returncode and not result.stdout and "required lossless 2048-byte ISO projection" in result.stderr
                    and "exactly one data track" in result.stderr and "retromount." + ext in result.stderr, result.stderr)
            result = inspect(host, source, "duckstation")
            require(result.returncode == 0, result.stderr)
            require("PS1/Album/Album.m3u" in json.loads(result.stdout)["native_bindings"], str(source))
            print(source.name, "rejected before grouping in OPL and retained both discs for DuckStation", flush=True)


def track_only_mounts(host, work, fixtures, env):
    source = work / "track-aware"
    source.mkdir()
    expected = {}
    for path in sorted(fixtures.iterdir()):
        if path.suffix not in (".chd", ".cue") or path.name.startswith(("Cooked-", "Raw-", "Form1-")):
            continue
        shutil.copyfile(path, source / path.name)
        stem = path.stem + " (Disc 1)"
        parent = f"PS1/{path.stem}/"
        if path.suffix == ".cue":
            sheet = path.read_text()
            for number, binary in enumerate(sorted(fixtures.glob(path.stem + "-*.bin")), 1):
                shutil.copyfile(binary, source / binary.name)
                published = f"{stem} (Track {number:02}).bin"
                expected[parent + published] = binary.read_bytes()
                sheet = sheet.replace('"' + binary.name + '"', '"' + published + '"')
            expected[parent + stem + ".cue"] = sheet.encode()
        else:
            expected[parent + stem + ".chd"] = path.read_bytes()
        side = path.with_suffix(".sbi")
        if side.exists():
            shutil.copyfile(side, source / side.name)
            expected[parent + stem + ".sbi"] = side.read_bytes()
    archive = work / "track-aware.zip"
    with ZipFile(archive, "w") as writer:
        for path in source.iterdir():
            writer.write(path, path.name, ZIP_DEFLATED if path.suffix in (".cue", ".sbi") else ZIP_STORED)
    for backing, retained in [(source, []), (archive, ["retromount-zip-provider"])]:
        log = check_mount(host, work, env, backing, ["--presentation", "duckstation"], expected, retained=retained)
        require(CLEAN in log, log)
        print(backing.name, len(expected), "complete track-aware files", retained, CLEAN, flush=True)


def payload_failures(host, work):
    source = work / "payload-faults"
    source.mkdir()
    subheader = bytearray(sector(4, "MODE2_RAW"))
    subheader[20] ^= 1
    changes = {3: sector(3, "MODE1_RAW"), 4: subheader}
    for ext, writer in [("chd", write_chd), ("cue", write_cue)]:
        writer(source / f"Late-{ext}.{ext}", [("MODE2_RAW", 513, 0, False, "NONE")], form2=[1], malformed=512, overrides=changes)
        writer(source / f"Form2-{ext}.{ext}", [("MODE2_RAW", 19, 0, False, "NONE")], form2=range(19))
    archive = work / "payload-faults.zip"
    with ZipFile(archive, "w") as members:
        for path in source.iterdir():
            members.write(path, path.name, ZIP_DEFLATED if path.suffix == ".cue" else ZIP_STORED)
    env = installed_env(work)
    env["RUST_LOG"] += ",retromount::mount::fuse_fs=warn"
    for backing in (source, archive):
        with mounted(host, backing, "opl", work, env) as (root, err, _):
            for ext in ("cue", "chd"):
                path = root / "CD" / f"Late-{ext}.iso"
                with path.open("rb", buffering=0) as first, path.open("rb", buffering=0) as second:
                    for stream in (first, second):
                        for offset, reason in [(2048, "sector 1: MODE2 Form 2"),
                                               (2044, "sector 1: MODE2 Form 2"),
                                               (3 * 2048, "sector 3: expected MODE2 sector"),
                                               (4 * 2048, "sector 4: MODE2 subheader copies do not match"),
                                               (512 * 2048 - 2, "sector 512: invalid sync pattern")]:
                            before = len(log_text(err))
                            try:
                                os.pread(stream.fileno(), 17, offset)
                            except OSError as exc:
                                require(exc.errno == errno.EIO and reason in log_text(err)[before:], (exc, reason, log_text(err)[before:]))
                            else:
                                raise AssertionError(f"{path} unexpectedly read offset {offset}")
                        require(os.pread(stream.fileno(), 9, 2*2048) == user_sector(2)[:9], "valid sector after read error")
                with (root / "CD" / f"Form2-{ext}.iso").open("rb", buffering=0) as stream:
                    for offset in (0, 18 * 2048):
                        try:
                            os.pread(stream.fileno(), 1, offset)
                        except OSError as exc:
                            require(exc.errno == errno.EIO, exc)
                        else:
                            raise AssertionError(f"Form 2 read succeeded at {offset}")
            print(backing.name, "isolated read errors on Form 2, spanning requests and damaged sector 512", flush=True)


def benchmark(host, work, reference_host=None):
    tracks = [("MODE1_RAW", 225000, 0, False, "NONE")]
    for ext, writer in [("chd", write_chd), ("cue", write_cue)]:
        path = work / f"Benchmark.{ext}"
        writer(path, tracks)
        backing = path if ext == "chd" else work / "Benchmark-1.bin"
        if reference_host and ext == "chd":
            started = time.monotonic()
            result = inspect(reference_host, path, "duckstation")
            require(result.returncode == 0, result.stderr)
            print("H4 duckstation", f"{time.monotonic() - started:.3f} seconds", flush=True)
        for layout in ("opl", "duckstation") if ext == "chd" else ("opl",):
            started = time.monotonic()
            result = inspect(host, path, layout)
            elapsed = time.monotonic() - started
            require(result.returncode == 0, result.stderr)
            disc = json.loads(result.stdout)["objects"][0]["decoded"][0]["Disc"]
            require(disc["logical_disc"]["sector_count"] == 225000, str(disc))
            print(ext, layout, "225000 sectors, logical", 225000 * 2048, "encoded track", 225000 * 2352,
                  "backing bytes", backing.stat().st_size,
                  f"{elapsed:.3f} seconds", flush=True)


def run(work):
    prefix = work / "prefix"
    stage(prefix, timeout=600)
    host = prefix / "bin/retromount"
    env = installed_env(work)
    fixtures = work / "cases"
    inputs(fixtures)
    check_matrix(host, fixtures)
    reject_postgap(host, work)
    reject_malformed_cue_timing(host, work)
    known_compatibility_profile(host, prefix, work, fixtures)
    dvd_controls(host, work)
    track_only_mounts(host, work, fixtures, env)
    mixed_game(host, work)
    payload_failures(host, work)
    payload = (fixtures / "Iso.iso").read_bytes()
    print("logical oracle", len(payload), hashlib.sha256(payload).hexdigest(), flush=True)
    loose = work / "compatible"
    loose.mkdir()
    for p in fixtures.iterdir():
        if p.name.startswith(("Cooked-", "Raw-", "Form1-", "Iso.")):
            shutil.copyfile(p, loose / p.name)
    archive = work / "compatible.zip"
    with ZipFile(archive, "w") as writer:
        for p in loose.iterdir():
            writer.write(p, p.name, ZIP_DEFLATED if p.suffix == ".cue" else ZIP_STORED)
    expected = {f"CD/{p.stem}.iso": payload for p in loose.iterdir() if p.suffix != ".bin"}
    target = "CD/Raw-chd.iso"

    def mount(source, layout, oracle, retained, visit, before=None):
        seen = []
        def after(root, children):
            seen.extend(children)
            visit(root, children)
        options = ["--presentation", layout]
        if layout == "opl":
            options.extend(["--media", "cd"])
        log = check_mount(host, work, env, source, options, oracle, retained=retained,
                          inspect_children=after, before_reads=before,
                          empty_directories=("DVD",) if layout == "opl" else ())
        require(CLEAN in log and all(not Path(f"/proc/{pid}").exists() for pid in seen), log)
        print(source.name, retained, seen, CLEAN, flush=True)

    def killed(root, children):
        pid, = [p for p in children if Path(f"/proc/{p}/exe").resolve().name == BINARY]
        with (root / target).open("rb", buffering=0) as stream:
            for at in (8 * 2048 - 3, 17, 16 * 2048 - 5, len(payload) - 1, len(payload)):
                require(os.pread(stream.fileno(), 31, at) == payload[at:at + 31], at)
            os.kill(pid, signal.SIGKILL)
            check_failed_reads(stream)
            for independent in ("CD/Iso.iso", "CD/Raw-cue.iso"):
                require((root / independent).read_bytes() == payload, independent)

    serving = [BINARY, "retromount-cue-decoder-provider"]
    for source in (loose, archive):
        mount(source, "opl", expected, serving, killed)
    for change in ("replace", "truncate"):
        path = loose / "Raw-chd.chd"
        def changed(root, _):
            with (root / target).open("rb", buffering=0) as stream:
                require(os.pread(stream.fileno(), 1, 0) == payload[:1], "prime reader")
                if change == "replace":
                    replacement = work / "replacement.chd"
                    shutil.copyfile(path, replacement)
                    replacement.replace(path)
                else:
                    path.write_bytes(b"truncated")
                check_failed_reads(stream)
                require((root / "CD/Iso.iso").read_bytes() == payload, "unrelated ISO")
        mount(loose, "opl", expected, serving, changed)

    native = fixtures / "RawSub-chd.chd"
    native_path = f"PS1/{native.stem}/{native.stem} (Disc 1).chd"
    def retired(_, log):
        entry = re.search(r"mount decoder retromount\.chd-decoder/disc generation=(\d+) pid=(\d+)", log)
        require(entry and not Path("/proc", entry[2]).exists(), log)
        print("native CHD after decoder exit", entry[0], flush=True)
    mount(native, "duckstation", {native_path: native.read_bytes()}, [], lambda *_: None, retired)


if __name__ == "__main__":
    import argparse
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--benchmark-prefix", type=Path, help="measure an existing H4a installation")
    parser.add_argument("--reference-prefix", type=Path, help="print the reference matrix for an H4 installation")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="retromount-h4a-") as directory:
        work = Path(directory)
        if args.benchmark_prefix:
            benchmark(args.benchmark_prefix.resolve() / "bin/retromount", work,
                      args.reference_prefix.resolve() / "bin/retromount" if args.reference_prefix else None)
        elif args.reference_prefix:
            reference(args.reference_prefix.resolve(), work)
        else:
            run(work)
