"""Collect redistribution texts from the packages Cargo actually compiled."""

import json
import os
import subprocess
from pathlib import Path

from stage_dev import ROOT, install_file


def licence_files(root):
    names = ("license", "licence", "copying", "copyright", "notice", "unlicense", "authors")
    return sorted(p for p in root.rglob("*") if p.is_file() and (
        p.name.lower().startswith(names) or "LICENSES" in p.relative_to(root).parts
    ))


def install_notices(doc, packages, workspace):
    install_file(ROOT / "LICENSE", doc / "LICENSE")
    sysroot = Path(subprocess.check_output([os.environ["RUSTC"], "--print", "sysroot"], cwd=ROOT, text=True).strip())
    install_file(sysroot / "share/doc/rust/COPYRIGHT-library.html", doc / "COPYRIGHT-library.html")
    zip_root = ROOT / "crates/zip-provider/vendor/zip-9.9.0"
    install_file(zip_root / "LICENSE", doc / "zip-9.9.0.LICENSE")
    dependencies = []
    with (doc / "copyright").open("wb") as out:
        out.write(b"Retromount\nCopyright 2026 Lloyd Smart and contributors\n"
                  b"GPL-3.0-only. See LICENSE for the full text.\n"
                  b"Rust standard library notices: COPYRIGHT-library.html\n")
        for pkg in sorted(packages, key=lambda p: (p["name"], p["version"])):
            name, version = pkg["name"], pkg["version"]
            dependencies.append({"name": name, "version": version, "license": pkg["license"]})
            if pkg["id"] in workspace:
                continue
            root = Path(pkg["manifest_path"]).parent
            files = [(p.relative_to(root), p) for p in licence_files(root)]
            # These published crates omit the licence from their repository root.
            if (name, version) == ("chd", "0.4.0"):
                files.append(("upstream LICENSE.md", ROOT / "scripts/notices/chd-0.4.0.LICENSE"))
            if (name, version) == ("unsafe-libyaml", "0.2.11"):
                files.append(("original libyaml License", ROOT / "scripts/notices/libyaml.LICENSE"))
            if name in {"zrip-core", "zrip-decode", "zrip-encode"}:
                zrip, = [p for p in packages if p["name"] == "zrip"]
                parent = Path(zrip["manifest_path"]).parent
                def revision(directory):
                    return json.loads((directory / ".cargo_vcs_info.json").read_text())["git"]["sha1"]
                if pkg["repository"] != zrip["repository"] or revision(root) != revision(parent):
                    raise ValueError(f"Review missing repository licence for {name}")
                files.append(("repository LICENSE", parent / "LICENSE"))
            if not files:
                raise ValueError(f"Missing notices for {name} {version}")
            out.write(f"\n=== {name} {version} ({pkg['license']}) ===\n".encode())
            for label, path in files:
                out.write(f"\n--- {label} ---\n".encode() + path.read_bytes() + b"\n")
            if name == "zstd-sys":
                # Embedded libdivsufsort carries a separate MIT notice.
                header = (root / "zstd/lib/dictBuilder/divsufsort.c").read_bytes()
                out.write(header[:header.index(b"*/") + 2] + b"\n")
    return dependencies
