#!/usr/bin/env bash
# Audit the real lock and the registry ancestor of the modified path dependency.
set -euo pipefail
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
url=https://github.com/RustSec/rustsec/releases/download/cargo-audit/v0.23.0
tool=cargo-audit-x86_64-unknown-linux-gnu-v0.23.0
curl -fsSL --retry 3 "$url/$tool.tgz" -o "$work/tool.tgz"
echo "b77993532b253fcbf550996d7716465ec3d734d4e74e7f87bfb65a19add0fb59  $work/tool.tgz" | sha256sum -c
tar -xzf "$work/tool.tgz" -C "$work" "$tool/cargo-audit"
python3 - "$work/ancestor.lock" <<'PY'
import sys
import tomllib
from pathlib import Path
lock = Path("Cargo.lock").read_text()
zip_pkg, = [p for p in tomllib.loads(lock)["package"] if p["name"] == "zip"]
vendor = Path("crates/zip-provider/vendor/zip-9.9.0/Cargo.toml")
assert zip_pkg["version"] == tomllib.loads(vendor.read_text())["package"]["version"] == "9.9.0"
assert "source" not in zip_pkg
identity = '[[package]]\nname = "zip"\nversion = "9.9.0"\n'
assert lock.count(identity) == 1
Path(sys.argv[1]).write_text(lock.replace(identity, identity +
    'source = "registry+https://github.com/rust-lang/crates.io-index"\n'
    'checksum = "07db37dec4a7c468df4723fba4cadb4822d1d0f10dbea367100b6a6881b2a9c9"\n'))
PY
rc=0
"$work/$tool/cargo-audit" audit --file Cargo.lock || rc=1
"$work/$tool/cargo-audit" audit --no-fetch --file "$work/ancestor.lock" || rc=1
exit "$rc"
