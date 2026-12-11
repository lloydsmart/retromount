"""Materialize the hash-locked Ubuntu archive set; reuse verified retained files offline."""
import concurrent.futures
import hashlib
import os
import subprocess
import sys
from pathlib import Path
from tempfile import NamedTemporaryFile

here = Path(__file__).resolve().parent
snapshot = (here / "snapshot").read_text().strip()
destination = Path(sys.argv[1])
destination.mkdir(parents=True, exist_ok=True)
entries = [line.split() for line in (here / "archives.tsv").read_text().splitlines()]


def check(path, expected):
    with path.open("rb") as stream:
        if hashlib.file_digest(stream, "sha256").hexdigest() != expected:
            raise ValueError(f"Ubuntu archive checksum mismatch: {path.name}")


def materialize(entry):
    expected, relative = entry
    path = destination / Path(relative).name
    if not path.exists():
        with NamedTemporaryFile(dir=destination.parent) as tmp:
            subprocess.run(["curl", "--fail", "--silent", "--show-error", "--location", "--retry", "6", "--retry-delay", "5",
                            "--max-time", "180", "--output", tmp.name, f"{snapshot}/{relative}"], check=True)
            check(Path(tmp.name), expected)
            try:
                os.link(tmp.name, path)
            except FileExistsError:
                pass  # A concurrent download may have published the verified bytes.
    check(path, expected)
    return path.name


with concurrent.futures.ThreadPoolExecutor(max_workers=3) as pool:
    names = list(pool.map(materialize, entries))
if len(set(names)) != len(entries) or set(destination.iterdir()) != {destination / name for name in names}:
    raise ValueError("Unexpected builder input inventory")
print(f"Verified {len(names)} locked archives from {snapshot}")
