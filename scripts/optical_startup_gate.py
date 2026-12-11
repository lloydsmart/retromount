"""Measure the actual source reads made by the installed host and its brokered decoders."""
import argparse
from bisect import bisect_right
import os
from pathlib import Path
import re
import struct
import subprocess
import tempfile
import time

from basic_provider_gate import log_text, mounted
from frozen_host_gate import require
from optical_parity_gate import installed_env, user_sector, write_chd, write_cue
from stage_dev import stage


def source_reads(log, path):
    return [(int(offset), int(size)) for offset, size, name in
            re.findall(r"source_reads\] offset=(\d+) bytes=(\d+) path=([^\n]+)", log)
            if Path(name) == path]


class DiscReads:
    """Use the independent fixture map to classify file offsets as compressed payload or metadata."""
    def __init__(self, backing, sectors):
        self.backing = backing
        self.starts = []
        self.sectors = sectors
        if backing.suffix == ".chd":
            with backing.open("rb") as source:
                source.seek(108)
                for _ in range((sectors + 7) // 8):
                    offset, _, size, _, kind = struct.unpack(">QIHBB", source.read(16))
                    require(kind == 1 and size, "expected independent deflate block")
                    self.starts.append(offset)
                self.payload_end = offset + size

    def check(self, phase, elapsed, log, allowed=(), recognition=False):
        reads = source_reads(log, self.backing)
        payload = 0
        touched = set()
        for offset, size in reads:
            if self.starts:
                begin = max(offset, self.starts[0])
                end = min(offset + size, self.payload_end)
                if begin < end:
                    touched.update(range(bisect_right(self.starts, begin) - 1, bisect_right(self.starts, end - 1)))
                    payload += end - begin
            else:
                if recognition and offset == 0 and size <= 8:
                    continue
                if size:
                    touched.update(range(offset // 2352, (offset + size - 1) // 2352 + 1))
                    payload += size
        require(touched == set(allowed), (phase, sorted(touched)[:20], list(allowed)))
        total = sum(size for _, size in reads)
        if self.starts:
            # At most one initialization of the legacy map plus bounded header/metadata I/O.
            require(total - payload <= len(self.starts) * 32 + 32768, (phase, total, payload))
            # A compressed hunk may be split over broker callbacks, but is fetched once.
            allowed_bytes = sum((self.starts[i + 1] if i + 1 < len(self.starts) else self.payload_end)
                                - self.starts[i] for i in allowed)
        else:
            allowed_bytes = 2352 * len(allowed)
            require(total - payload <= 8, (phase, total))
        require(payload == allowed_bytes, (phase, payload, allowed_bytes))
        print(self.backing.name, phase, f"{elapsed:.6f}s", "file_bytes", total,
              "payload_bytes", payload, "hunks" if self.starts else "sectors", sorted(touched), flush=True)


def measured_disc(host, work, path, backing, sectors, env):
    monitor = DiscReads(backing, sectors)
    for layout in ("duckstation", "opl"):
        for cmd in ("inspect", "phase3-preview"):
            start = time.monotonic()
            args = [host, cmd, path, "--presentation", layout]
            if cmd == "inspect":
                args.append("--json")
            result = subprocess.run(args, env=env, cwd=work,
                                    capture_output=True, text=True, timeout=60)
            require(result.returncode == 0, result.stderr)
            # A positive observation ensures a disabled trace cannot pass as zero payload reads.
            require(source_reads(result.stderr, path), (cmd, "missing source trace", path))
            monitor.check(f"{layout} {cmd}", time.monotonic() - start, result.stderr, recognition=True)
        with mounted(host, path, layout, work, env) as (root, err, elapsed):
            trace = log_text(err)
            require(source_reads(trace, path), "missing mount preparation trace")
            monitor.check(layout + " mount", elapsed, trace, recognition=True)
            if layout == "duckstation":
                continue
            start = time.monotonic()
            with (root / "CD" / (path.stem + ".iso")).open("rb", buffering=0) as stream:
                latest = log_text(err)
                require(not source_reads(latest[len(trace):], backing), ("open read source", backing))
                monitor.check("open", time.monotonic() - start, latest[len(trace):])
                trace = latest
                for label, offset, size in [("first", 8*2048-7, 19), ("distant", 170003*2048+17, 31),
                                            ("cached", 170003*2048+70, 11), ("tail", sectors*2048-7, 21),
                                            ("EOF", sectors*2048, 8)]:
                    start = time.monotonic()
                    data = os.pread(stream.fileno(), size, offset)
                    elapsed = time.monotonic() - start
                    first = offset // 2048
                    end = min((offset + size + 2047)//2048, sectors)
                    indices = range(first, end)
                    expected = b"".join(user_sector(i) for i in indices)[offset % 2048:offset % 2048 + size]
                    require(data == expected, (label, len(data), offset))
                    touched = sorted({i // 8 for i in indices}) if monitor.starts else list(indices)
                    if label == "cached" and monitor.starts:
                        touched = []
                    latest = log_text(err)
                    monitor.check(label, elapsed, latest[len(trace):], touched)
                    trace = latest


def measure_startup(host, work):
    sectors = 225000
    env = installed_env(work)
    env["RUST_LOG"] += ",retromount::source_reads=trace"
    tracks = [("MODE1_RAW", sectors, 0, False, "NONE")]
    image = work / "Benchmark.chd"
    sheet = work / "Benchmark.cue"
    write_chd(image, tracks)
    write_cue(sheet, tracks)
    for path, backing in [(image, image), (sheet, work / "Benchmark-1.bin")]:
        measured_disc(host, work, path, backing, sectors, env)
    collection = work / "collection"
    collection.mkdir()
    members = []
    for game in range(4):
        for disc in (1, 2):
            path = collection / f"Game{game} (Disc {disc}).chd"
            os.link(image, path)
            members.append(path)
    with mounted(host, collection, "duckstation", work, env) as (root, err, elapsed):
        require(len(list(root.rglob("*.m3u"))) == 4 and len(list(root.rglob("*.chd"))) == 8, "incomplete game sets")
        trace = log_text(err)
        for path in members:
            require(source_reads(trace, path), ("missing collection member trace", path))
            DiscReads(path, sectors).check("collection", elapsed, trace, recognition=True)
        print("four two-disc games", f"{elapsed:.6f}s", flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--prefix", type=Path, help="use an already staged debug or release installation")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="retromount-optical-startup-") as directory:
        work = Path(directory)
        prefix = args.prefix or work / "prefix"
        if not args.prefix:
            stage(prefix, timeout=600)
        measure_startup(prefix.resolve() / "bin/retromount", work)
