"""Compare two clean release outputs, including every individual installed file."""
import hashlib
import json
import sys
import tarfile
from pathlib import Path

from verify_distribution import MANIFEST, digest, require


def inventory(dist):
    items = {p.name: digest(p) for p in dist.iterdir()}
    archive, = dist.glob("*.tar.xz")
    with tarfile.open(archive, "r|xz") as tar:
        for item in tar:
            if item.isfile():
                name = Path(item.name).relative_to(archive.name.removesuffix(".tar.xz")).as_posix()
                with tar.extractfile(item) as f:
                    items["payload/" + name] = hashlib.file_digest(f, "sha256").hexdigest()
    require("payload/" + str(MANIFEST) in items, "Missing installation manifest")
    return items


if __name__ == "__main__":
    left, right = (inventory(Path(p)) for p in sys.argv[1:])
    print(json.dumps({p: [left.get(p), right.get(p)] for p in sorted(left.keys() | right.keys())}, indent=2))
    require(left == right, "Clean builds differ")
