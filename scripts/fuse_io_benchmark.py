"""Compare two independently staged Linux hosts on identical reader-backed ROM bytes."""
import argparse
import json
import os
from pathlib import Path
from tempfile import TemporaryDirectory
import time

from basic_provider_gate import check_mount
from frozen_host_gate import require


SIZE = 8 * 1024 * 1024
CHUNK = 128 * 1024


def measure(path, data, pattern, label, round_number):
    # The callback runs on a fresh mount before check_mount opens any output file.
    offsets = [4096 * ((n * 7) % 16) + 11 for n in range(1024)]
    with path.open("rb", buffering=0) as f:
        for phase in ("first", "repeat"):
            f.seek(0)
            start = time.perf_counter_ns()
            if pattern == "positioned":
                blocks = [os.pread(f.fileno(), 64, offset) for offset in offsets]
            else:
                blocks = [os.read(f.fileno(), CHUNK) for _ in range(SIZE // CHUNK)]
            seconds = (time.perf_counter_ns() - start) / 1e9
            if pattern == "positioned":
                require(all(b == data[o:o+64] for b, o in zip(blocks, offsets)), pattern)
            else:
                require(b"".join(blocks) == data and f.read(1) == b"", pattern)
            print(json.dumps(dict(host=label, round=round_number, pattern=pattern, phase=phase,
                                  bytes=sum(map(len, blocks)), calls=len(blocks), seconds=seconds)), flush=True)


def compare(work, cached, direct):
    source = work / "Bench.nes"
    data = (bytes(range(251)) * (SIZE // 251 + 1))[:SIZE]
    source.write_bytes(data)
    env = {"PATH": os.defpath, "HOME": str(work), "XDG_DATA_HOME": str(work / "data"),
           "RUST_LOG": "retromount::engine::mount=debug"}
    hosts = [("H3", cached), ("H4", direct)]
    print("kernel", os.uname().release, "architecture", os.uname().machine, flush=True)
    for number, order in enumerate([hosts, hosts[::-1]], 1):
        for label, prefix in order:
            for pattern in ("positioned", "sequential"):
                def benchmark(root, log):
                    measure(root / source.name, data, pattern, label, number)
                log = check_mount(prefix / "bin/retromount", work, env, source,
                                  ["--presentation", "flat"], {source.name: data},
                                  before_reads=benchmark)
                require("unmounted native resources leases=0 exports=0 slots=0 bytes=0 generations=0" in log, log)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("h3_prefix", type=Path)
    parser.add_argument("h4_prefix", type=Path)
    args = parser.parse_args()
    with TemporaryDirectory(prefix="retromount-fuse-io-") as tmp:
        compare(Path(tmp), args.h3_prefix.resolve(), args.h4_prefix.resolve())
