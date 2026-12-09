"""Independent OS-level oracle. Run in a bounded child so a stuck read can be interrupted."""

from hashlib import sha256
import json
import os
from pathlib import Path
import sys

OUTER = Path("Library/Lists/Listen.m3u")
PRIMARY = Path("Media/Volume/Volume.m3u")
FIRST = PRIMARY.with_name("Volume-a.bin")
SECOND = PRIMARY.with_name("Volume-b.bin")


def compare(root, source, source_digest):
    original = source.read_bytes()
    if sha256(original).hexdigest() != source_digest:
        raise ValueError("source bytes changed after fixture generation")
    half = len(original) // 2
    expected = {
        OUTER: b"../../Media/Volume/Volume.m3u\n",
        PRIMARY: b"Volume-a.bin\nVolume-b.bin\n",
        FIRST: original[:half],
        SECOND: original[half:],
    }
    paths = {path.relative_to(root) for path in root.rglob("*")}
    directories = {p for file in expected for p in file.parents if p != Path(".")}
    if paths != set(expected) | directories:
        raise ValueError(f"unexpected mounted namespace: {paths}")

    files = {}
    for relative, wanted in expected.items():
        with (root / relative).open("rb") as stream:
            size = os.fstat(stream.fileno()).st_size
            actual = stream.read()
            if size != len(wanted) or actual != wanted:
                raise ValueError(f"{relative}: expected {len(wanted)} bytes {sha256(wanted).hexdigest()}, "
                                 f"got stat size {size}, bytes {sha256(actual).hexdigest()}")
            for offset, count in [(2, 13), (7, 12), (2, 13), (size - 4, 24), (0, 1),
                                  (size, 1), (size + 97, 8), (0, 0)]:
                if os.pread(stream.fileno(), count, offset) != wanted[offset:offset + count]:
                    raise ValueError(f"{relative}: pread({count}, {offset}) mismatch")
            files[str(relative)] = {"size": size, "expected": sha256(wanted).hexdigest(),
                                    "actual": sha256(actual).hexdigest()}

    def follow(playlist):
        targets = [(playlist.parent / name).resolve(strict=True)
                   for name in playlist.read_text(encoding="utf-8").splitlines()]
        return [path.relative_to(root) for path in targets]

    primary, = follow(root / OUTER)
    siblings = follow(root / primary)
    if primary != PRIMARY or siblings != [FIRST, SECOND]:
        raise ValueError(f"wrong playlist traversal: {primary}, {siblings}")
    return {"files": files, "traversal": [str(path) for path in [OUTER, primary, *siblings]]}


if __name__ == "__main__":
    print(json.dumps(compare(Path(sys.argv[1]), Path(sys.argv[2]), sys.argv[3])))
