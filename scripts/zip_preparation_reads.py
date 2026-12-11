"""Physical source-read assertions used by the installed ZIP container gate."""

from collections import Counter
import json
import os
import struct
import subprocess
import time
from threading import Timer
from unittest.mock import patch
import zipfile

from basic_provider_gate import log_text, mounted
from frozen_host_gate import contents, host_process, require
from stage_dev import PROVIDERS
from optical_parity_gate import installed_env, user_sector, write_chd, write_cue
from optical_startup_gate import DiscReads, source_reads


class ZipLayout:
    """Use Python's independent directory reader and the actual local wire lengths."""

    def __init__(self, path):
        self.path = path
        self.size = path.stat().st_size
        self.payloads = {}
        self.headers = set()
        with zipfile.ZipFile(path) as archive, path.open("rb") as raw:
            self.central = archive.start_dir
            self.eocd = self.size - 22 - len(archive.comment)
            self.comment = len(archive.comment)
            for entry in archive.infolist():
                raw.seek(entry.header_offset)
                header = raw.read(30)
                require(header[:4] == b"PK\x03\x04", entry.filename)
                name, extra = struct.unpack_from("<HH", header, 26)
                start = raw.tell() + name + extra
                self.payloads[entry.filename] = (start, start + entry.compress_size)
                self.headers.add((entry.header_offset, start))

    def check(self, phase, elapsed, reads, expected, *, replay=None):
        require(reads, (phase, "missing source trace", self.path))
        observed = Counter()
        search_overlap = 0
        payload_bytes = 0
        for offset, count in reads:
            end = offset + count
            require(0 < count <= 65536 and end <= self.size, (phase, offset, end))
            if offset >= self.central or any(a <= offset and end <= b for a, b in self.headers):
                continue
            # Only the final signature-search window can cross from the
            # directory into data in these commented fixtures.
            search = self.comment and count <= 1024 and offset <= self.eocd and self.eocd + 4 <= end
            for name, (start, stop) in self.payloads.items():
                overlap = min(stop, end) - max(start, offset)
                if overlap <= 0:
                    continue
                payload_bytes += overlap
                if search:
                    search_overlap += overlap
                else:
                    require(start <= offset and end <= stop, (phase, name, offset, end))
                    observed[name, offset - start, count] += 1
            require(search or any(start <= offset < end <= stop for start, stop in self.payloads.values()),
                    (phase, "unexplained metadata read", offset, end))
        if replay:
            # The decompressor may buffer compressed bytes for recognition.
            spans = [key for key in observed if key[0] == replay]
            require(spans and sum(n * observed[name, off, n] for name, off, n in spans) <= 65536,
                    (phase, replay, spans))
            for key in spans:
                del observed[key]
        require(observed == Counter(expected), (self.path.name, phase, observed, Counter(expected)))
        require(search_overlap <= 1020, (phase, search_overlap))
        total = sum(count for _, count in reads)
        print(self.path.name, phase, f"{elapsed:.6f}s", "metadata", total - payload_bytes,
              "payload", payload_bytes, "search_overlap", search_overlap, "source_reads", len(reads), flush=True)


def preparations(host, work, env, path, layout, media=False):
    options = ["--media", "cd"] if media else []
    config = dict(name="gate", presentation=layout, source=str(path), mount="mnt")
    if media:
        config["media"] = "cd"
    view = work / (path.name + ".view.yaml")
    view.write_text(json.dumps([config]))
    for phase, args in [("inspect", ["inspect", path, "--presentation", layout, *options, "--json"]),
                        ("preview", ["phase3-preview", path, "--presentation", layout, *options]),
                        ("configured", ["--config", view])]:
        started = time.monotonic()
        result = subprocess.run([host, *args], cwd=work, env=env, capture_output=True, text=True, timeout=90)
        require(result.returncode == 0, result.stderr)
        yield phase, time.monotonic() - started, result.stderr


def stored_isos(host, work, env):
    for label, members in [("audit", {"Game.iso": 16}), ("large", {"Game.iso": 1024}),
                           ("adjacent", {"First.iso": 1, "Second.iso": 37})]:
        path = work / (label + ".zip")
        with zipfile.ZipFile(path, "w") as writer:
            for name, sectors in members.items():
                writer.writestr(name, b"".join(user_sector(i) for i in range(sectors)))
        geometry = ZipLayout(path)
        expected = [(name, 0, 8) for name in members]
        for phase, elapsed, trace in preparations(host, work, env, path, "opl", media=True):
            geometry.check(phase, elapsed, source_reads(trace, path), expected)
        with mounted(host, path, "opl", work, env, "--media", "cd") as (root, err, elapsed):
            trace = log_text(err)
            geometry.check("mount", elapsed, source_reads(trace, path), expected)
            for name, sectors in members.items():
                start, end = geometry.payloads[name]
                with (root / "CD" / name).open("rb", buffering=0) as stream:
                    latest = log_text(err)
                    require(not source_reads(latest[len(trace):], path), ("first open", name))
                    trace = latest
                    length = end - start
                    for offset, count in [(length // 2 - 3, 17), (length - 9, 23), (length, 4)]:
                        data = os.pread(stream.fileno(), count, offset)
                        first = offset // 2048
                        wanted = b"".join(user_sector(i) for i in range(first, min(first + 2, sectors)))
                        require(data == wanted[offset % 2048:offset % 2048 + count], (name, offset))
                        latest = log_text(err)
                        want_reads = [(start + offset, len(data))] if data else []
                        require(source_reads(latest[len(trace):], path) == want_reads, (name, offset, latest[len(trace):]))
                        trace = latest


def write_collection(path):
    names = [f"games/g{i:03}.nes" for i in range(80)]
    with zipfile.ZipFile(path, "w") as writer:
        writer.writestr("games/", b"")
        writer.writestr("games/empty.nes", b"")
        for name in names:
            info = zipfile.ZipInfo(name)
            info.comment = b"C" * 1024  # Make the directory cross a 64 KiB refill.
            info.extra = struct.pack("<HH4s", 0xcafe, 4, b"test")
            writer.writestr(info, bytes(4096))
    return names


def collection(host, work, env):
    path = work / "collection.zip"
    expected = [(name, 0, 8) for name in write_collection(path)]
    geometry = ZipLayout(path)
    for phase, elapsed, trace in preparations(host, work, env, path, "flat"):
        reads = source_reads(trace, path)
        geometry.check(phase, elapsed, reads, expected)
        require(len(reads) <= len(expected) + len(geometry.headers) + 5, (phase, len(reads)))


def comments_and_zip64(host, work, env):
    for comment in (b"archive comment", b"x", b"xx", b"xxx", b"text PK\x05\x06 in a comment followed by ordinary text"):
        ordinary = work / f"comment-{len(comment)}.zip"
        with zipfile.ZipFile(ordinary, "w") as writer:
            writer.writestr("rom.nes", bytes(32768))
        # Record offsets before appending the comment. Some independent
        # readers mistake the literal signature in the text for the footer.
        geometry = ZipLayout(ordinary)
        with zipfile.ZipFile(ordinary, "a") as writer:
            writer.comment = comment
        geometry.size = ordinary.stat().st_size
        geometry.comment = len(comment)
        require(geometry.size == geometry.eocd + 22 + len(comment), "comment changed fixture layout")
        for phase, elapsed, trace in preparations(host, work, env, ordinary, "flat"):
            geometry.check(phase, elapsed, source_reads(trace, ordinary), [("rom.nes", 0, 8)])
    for length in (0, 1, 1022, 65535):
        path = work / f"zip64-{length}.zip"
        # Small, real ZIP64 sizes/offsets, EOCD64 record and locator.
        with patch.object(zipfile, "ZIP64_LIMIT", 128), zipfile.ZipFile(path, "w") as writer:
            writer.writestr("rom.nes", bytes(32768))
            writer.comment = b"c" * length
        geometry = ZipLayout(path)
        with path.open("r+b") as raw:
            raw.seek(geometry.eocd - 20)
            require(raw.read(4) == b"PK\x06\x07", "missing ZIP64 locator")
            # Python writes ordinary EOCD fields too when they fit. Set the
            # specified sentinels so the reader actually has to use ZIP64.
            raw.seek(geometry.eocd + 8)
            raw.write(b"\xff" * 12)
        for phase, elapsed, trace in preparations(host, work, env, path, "flat"):
            geometry.check(phase, elapsed, source_reads(trace, path), [("rom.nes", 0, 8)])
        if length == 0:
            # Offsets in the locator are relative to the embedded archive.
            prefixed = work / "prefixed64.zip"
            prefixed.write_bytes(b"example prefix" + path.read_bytes())
            shifted = ZipLayout(prefixed)
            for phase, elapsed, trace in preparations(host, work, env, prefixed, "flat"):
                shifted.check(phase, elapsed, source_reads(trace, prefixed), [("rom.nes", 0, 8)])


def displaced_zip64(host, work, env):
    for length, prefix in ((32768, 65536), (262144, 65536), (262144, 524288)):
        base = work / "relative64.zip"
        data = bytes(range(256)) * (length // 256)
        with patch.object(zipfile, "ZIP64_LIMIT", 128), zipfile.ZipFile(base, "w") as writer:
            writer.writestr("Game.iso", data)
        layout = ZipLayout(base)
        raw = bytearray(base.read_bytes())
        locator = layout.eocd - 20
        require(raw[locator:locator + 4] == b"PK\x06\x07", "missing locator")
        relative = struct.unpack_from("<Q", raw, locator + 8)[0]
        require(relative + 56 == locator and raw[relative:relative + 4] == b"PK\x06\x06",
                "expected fixed ZIP64 end at the relative offset")
        raw[layout.eocd + 8:layout.eocd + 20] = b"\xff" * 12
        path = work / f"displaced-{length}-{prefix}.zip"
        path.write_bytes(bytes(prefix) + raw)
        start = prefix + layout.payloads["Game.iso"][0]
        central = prefix + layout.central

        def check(trace):
            reads = source_reads(trace, path)
            require((start, 8) in reads, (path, "missing ISO recognition", reads))
            require(sum(n for _, n in reads) <= 256, (path, "discovery exceeded fixed metadata", reads))
            for offset, count in reads:
                require((offset, count) in ((relative, 4), (start, 8)) or
                        prefix <= offset < offset + count <= start or
                        central <= offset < offset + count <= path.stat().st_size,
                        (path, offset, count))

        for _, _, trace in preparations(host, work, env, path, "opl", media=True):
            check(trace)
        with mounted(host, path, "opl", work, env, "--media", "cd") as (root, err, _):
            trace = log_text(err)
            check(trace)
            with (root / "CD/Game.iso").open("rb", buffering=0) as member:
                require(not source_reads(log_text(err)[len(trace):], path), "first open read archive")
                require(os.pread(member.fileno(), 17, length - 23) == data[-23:-6], "wrong ISO slice")
                require(source_reads(log_text(err)[len(trace):], path) == [(start + length - 23, 17)],
                        "positioned read crossed ISO range")
        print(path.name, "bounded ZIP64 preparation and mounted ISO slice matched", flush=True)
        extension = struct.pack("<HI", 0xcafe, 90) + bytes(90)
        extended = raw[:locator] + extension + raw[locator:]
        struct.pack_into("<Q", extended, relative + 4, 44 + len(extension))
        extensible = work / f"extensible-{length}-{prefix}.zip"
        extensible.write_bytes(bytes(prefix) + extended)
        check_rejection(host, work, env, extensible, 102)

        gap = work / f"gap-{length}-{prefix}.zip"
        with zipfile.ZipFile(gap, "w") as writer:
            writer.writestr("Game.iso", data)
        original = ZipLayout(gap)
        wire = gap.read_bytes()
        signature_record = b"PK\x05\x05" + struct.pack("<H", 9) + b"test data"
        spaced = wire[:original.eocd] + signature_record + wire[original.eocd:]
        gap.write_bytes(bytes(prefix) + spaced)
        check_rejection(host, work, env, gap, 30)

        if length == 32768:
            # Two four-byte probes plus the entire recovery interval fit exactly.
            farthest = 1024 - 8 - (len(spaced) - 22 - original.central)
            gap = work / "gap32-one-byte-over.zip"
            gap.write_bytes(bytes(farthest + 1) + spaced)
            check_rejection(host, work, env, gap, 30)
            gap = work / "gap32-exact-fit.zip"
            gap.write_bytes(bytes(farthest) + spaced)
            check_compatible_iso(host, work, env, gap, farthest + original.payloads["Game.iso"][0], data)
            check_bind_slots(host, extensible, gap)

            extensible = work / "extensible-near64.zip"
            extensible.write_bytes(bytes(96) + extended)
            check_compatible_iso(host, work, env, extensible, 96 + layout.payloads["Game.iso"][0], data)

            # The sole candidate has the right signature and position, but its
            # declared size no longer ends at the locator.
            struct.pack_into("<Q", raw, relative + 4, 45)
            broken = work / "wrong-zip64-length.zip"
            broken.write_bytes(bytes(64) + raw)
            result = subprocess.run([host, "inspect", broken, "--presentation", "opl", "--media", "cd"],
                                    cwd=work, env=env, capture_output=True, text=True, timeout=60)
            require(result.returncode != 0 and "inconsistent length" in result.stderr and
                    source_reads(result.stderr, broken), result.stderr)


RECOVERY_DIAGNOSTIC = "metadata layout requires unsupported recovery scanning; repack the ZIP archive"


def check_rejection(host, work, env, path, max_bytes):
    mountpoint = work / "rejected-mount"
    mountpoint.mkdir(exist_ok=True)
    config = work / "rejected.view.yaml"
    config.write_text(json.dumps([dict(name="gate", source=str(path), presentation="opl",
                                       media="cd", mount=str(mountpoint))]))
    options = ["--presentation", "opl", "--media", "cd"]
    for args in (["inspect", path, *options, "--json"], ["phase3-preview", path, *options],
                 ["--config", config], ["mount", path, mountpoint, *options]):
        with host_process([host, *args], work, env) as (proc, out, err):
            status = proc.wait(timeout=30)
            trace = contents(err)
            require(status != 0 and RECOVERY_DIAGNOSTIC in trace and not contents(out), trace)
            reads = source_reads(trace, path)
            require(reads and sum(n for _, n in reads) <= max_bytes, (path, args, reads))
            require(not mountpoint.is_mount() and not list(mountpoint.iterdir()), path)
        # host_process also checks that the host's process group was reaped.
        print(path.name, args[0], "unsupported", len(reads), "reads", sum(n for _, n in reads), "bytes",
              flush=True)


def check_bind_slots(host, rejected, accepted):
    # Keep one installed provider alive, so process teardown cannot mask an index leak.
    provider = host.parent.parent / PROVIDERS / "zip/retromount-zip-provider"
    header = struct.Struct(">BQQII")
    with subprocess.Popen([provider, "--serve"], stdin=subprocess.PIPE, stdout=subprocess.PIPE) as proc:
        timeout = Timer(30, proc.kill)
        timeout.start()
        try:
            def send(data):
                proc.stdin.write(data)
                proc.stdin.flush()

            hello = json.dumps(dict(type="hello", generation=1, protocol=2,
                                    limits=dict(control_bytes=32768, in_flight=1))).encode()
            send(struct.pack(">I", len(hello)) + hello)
            size, = struct.unpack(">I", proc.stdout.read(4))
            require(json.loads(proc.stdout.read(size))["type"] == "ready", provider)

            def exchange(request, op, data):
                body = json.dumps(op).encode()
                send(header.pack(1, 1, request, 0, len(body)) + body)
                while True:
                    kind, generation, owner, child, size = header.unpack(proc.stdout.read(header.size))
                    require((generation, owner) == (1, request), (generation, owner))
                    reply = json.loads(proc.stdout.read(size))
                    if kind == 2:
                        return reply
                    require(kind == 5 and reply["dependency"] == 0, reply)
                    offset, count = reply["offset"], reply["count"]
                    chunk = data[offset:offset + count]
                    require(len(chunk) == count > 0, reply)
                    send(header.pack(6, 1, request, child, count) + chunk)

            # After five refusals all four index slots must still be simultaneously usable.
            for request, path in enumerate([rejected] * 5 + [accepted] * 4, 1):
                data = path.read_bytes()
                reply = exchange(request, dict(op="bind_archive", operation="retromount.zip/namespace",
                                               archive=dict(length=len(data), mode="random_access")), data)
                if path == rejected:
                    require(reply["result"] == "source_error" and reply["kind"] == "other"
                            and RECOVERY_DIAGNOSTIC in reply["message"], reply)
                else:
                    require(reply == dict(result="archive_bound", namespace=request, total=1, dependency=0), reply)
            for namespace in range(6, 10):
                reply = exchange(namespace + 4, dict(op="release_export", export=namespace), b"")
                require(reply == {"result": "released"}, reply)
            proc.stdin.close()
            require(proc.wait(timeout=5) == 0, provider)
        finally:
            timeout.cancel()
            if proc.poll() is None:
                proc.kill()
    print("Five rejected binds followed by four live indexes and four releases in one ZIP process", flush=True)


def repeated_candidates(host, work, env):
    path = work / "candidate-comments.zip"
    with zipfile.ZipFile(path, "w") as writer:
        writer.writestr("Game.iso", bytes(32768))
    wire = path.read_bytes()
    for positions in ((600,), (750,), (600, 750)):
        comment = bytearray(900)
        for pos in positions:
            # Each candidate refers to 550 earlier bytes wholly inside the comment.
            struct.pack_into("<4sHHHHIIH", comment, pos, b"PK\x05\x06", 0, 0, 1, 1, 46,
                             len(wire) + pos - 550, 0)
        path.write_bytes(wire[:-2] + struct.pack("<H", len(comment)) + comment)
        result = subprocess.run([host, "inspect", path, "--presentation", "opl", "--media", "cd", "--json"],
                                cwd=work, env=env, capture_output=True, text=True, timeout=30)
        reads = source_reads(result.stderr, path)
        # The reverse search can already have the first interval in the provider cursor.
        require(reads and not any(n > 1024 for _, n in reads), reads)
        if len(positions) == 1:
            require(result.returncode == 0 and "CD/Game.iso" in json.loads(result.stdout)["native_bindings"],
                    result.stderr)
        else:
            require(result.returncode and not result.stdout and RECOVERY_DIAGNOSTIC in result.stderr, result.stderr)
        print("Comment footer offsets", positions, "prepared" if result.returncode == 0 else "budget exhausted",
              flush=True)


def check_compatible_iso(host, work, env, path, start, data):
    with mounted(host, path, "opl", work, env, "--media", "cd") as (root, err, _):
        trace = log_text(err)
        reads = source_reads(trace, path)
        # The fixture has one small directory, one local header and eight recognition bytes.
        require(reads and sum(n for _, n in reads) <= 1024 + 256, (path, reads))
        with (root / "CD/Game.iso").open("rb", buffering=0) as member:
            require(os.fstat(member.fileno()).st_size == len(data), path)
            require(os.pread(member.fileno(), 17, 211) == data[211:228], path)
            require(source_reads(log_text(err)[len(trace):], path) == [(start + 211, 17)], path)
    print(path.name, "compatibility fallback served expected ISO extent", flush=True)


def zip64_precedence(host, work, env):
    # Both records describe an empty archive. Physical reads distinguish the
    # selected footer without giving the two interpretations different files.
    length = 56

    def footer(extra):
        return struct.pack("<4sQHHIIQQQQ", b"PK\x06\x06", 44 + extra, 45, 45, 0, 0, 0, 0, 0, 0)

    for prefix, valid_fixed in ((0, True), (65536, True), (96, False)):
        adjacent = footer(0 if valid_fixed else 1)
        extension = struct.pack("<HI", 0xcafe, length) + adjacent
        outer = footer(len(extension))
        locator = struct.pack("<4sIQI", b"PK\x06\x07", 0, 0, 1)
        end = struct.pack("<4sHHHHIIH", b"PK\x05\x06", 0, 0, 65535, 65535, 0xffffffff, 0xffffffff, 0)
        path = work / f"empty64-{prefix}-{valid_fixed}.zip"
        path.write_bytes(bytes(prefix) + outer + extension + locator + end)
        result = subprocess.run([host, "inspect", path, "--presentation", "flat", "--json"],
                                cwd=work, env=env, capture_output=True, text=True, timeout=60)
        require(result.returncode == 0 and json.loads(result.stdout)["objects"] == [], result.stderr)
        reads = source_reads(result.stderr, path)
        require(reads, "missing ZIP64 precedence trace")
        # The first six extensible bytes are only needed by the outer record.
        used_extension = any(o < prefix + length + 6 and o + n > prefix + length for o, n in reads)
        require(used_extension == (not prefix or not valid_fixed), (path, reads))
        if prefix and valid_fixed:
            require((prefix + length + 6, length) in reads, (path, reads))


def optical_companions(host, work, env):
    tracks = [("MODE1_RAW", 97, 0, False, "NONE")]
    for source, writer in [("Companion.cue", write_cue), ("Original.chd", write_chd)]:
        directory = work / (source + "-loose")
        directory.mkdir()
        loose = directory / source
        writer(loose, tracks)
        members = [loose] if source.endswith(".chd") else [loose, directory / "Companion-1.bin"]
        path = work / (source + ".zip")
        with zipfile.ZipFile(path, "w") as archive:
            for member in members:
                archive.write(member, "disc/" + member.name)
        geometry = ZipLayout(path)
        loose_runs = preparations(host, work, env, directory, "opl")
        zip_runs = preparations(host, work, env, path, "opl")
        for (phase, _, control), (_, elapsed, trace) in zip(loose_runs, zip_runs, strict=True):
            expected = []
            for member in members:
                reads = source_reads(control, member)
                require(reads, (phase, "missing loose control", member))
                if member.suffix == ".bin":
                    require(reads == [(0, 8)], (phase, reads))
                if member.suffix == ".chd":
                    DiscReads(member, tracks[0][1]).check(phase, elapsed, control)
                expected.extend(("disc/" + member.name, offset, count) for offset, count in reads)
            geometry.check(phase, elapsed, source_reads(trace, path), expected)


def check_preparation(host, work):
    env = installed_env(work)
    env["RUST_LOG"] += ",retromount::source_reads=trace"
    stored_isos(host, work, env)
    collection(host, work, env)
    comments_and_zip64(host, work, env)
    displaced_zip64(host, work, env)
    zip64_precedence(host, work, env)
    repeated_candidates(host, work, env)
    optical_companions(host, work, env)
    path = work / "mixed.zip"
    with zipfile.ZipFile(path, "w") as archive:
        archive.writestr("replay.nes", bytes(range(251)) * 800, zipfile.ZIP_DEFLATED)
        archive.writestr("adjacent.nes", bytes(32768))
    geometry = ZipLayout(path)
    for phase, elapsed, trace in preparations(host, work, env, path, "flat"):
        geometry.check(phase, elapsed, source_reads(trace, path), [("adjacent.nes", 0, 8)], replay="replay.nes")
