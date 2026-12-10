"""Verify the inventory and exercise the staged Linux host from outside the checkout."""

import argparse
import json
import os
import shutil
import subprocess
from pathlib import Path
from stat import S_IMODE, S_ISDIR, S_ISREG
from tempfile import TemporaryDirectory

from stage_dev import PROVIDERS, ROOT, STANDARD_ASSETS, stage


def verify(prefix, work):
    bundle = Path("lib/retromount/providers/inline-fixture")
    catalog = Path("share/retromount/catalog/presentations")
    executable = "retromount-fixture-provider"
    expected = {
        Path("bin/retromount"): 0o755,
        PROVIDERS / "logical-iso/retromount-logical-iso-provider": 0o755,
        PROVIDERS / "zip/provider.json": 0o644,
        PROVIDERS / "zip/retromount-zip-provider": 0o755,
        PROVIDERS / "filesystem/provider.json": 0o644,
        PROVIDERS / "filesystem/retromount-filesystem-provider": 0o755,
        PROVIDERS / "native-chd/provider.json": 0o644,
        PROVIDERS / "native-chd/retromount-native-chd-provider": 0o755,
        PROVIDERS / "cue-bin/provider.json": 0o644,
        PROVIDERS / "cue-bin/retromount-cue-bin-provider": 0o755,
        PROVIDERS / "logical-iso/provider.json": 0o644,
        PROVIDERS / "basic-files/retromount-basic-provider": 0o755,
        PROVIDERS / "basic-files/provider.json": 0o644,
        PROVIDERS / "chd-decoder/provider.json": 0o644,
        PROVIDERS / "chd-decoder/retromount-chd-decoder-provider": 0o755,
        PROVIDERS / "cue-decoder/provider.json": 0o644,
        PROVIDERS / "cue-decoder/retromount-cue-decoder-provider": 0o755,
        PROVIDERS / "cooked-iso/provider.json": 0o644,
        PROVIDERS / "cooked-iso/retromount-cooked-iso-provider": 0o755,
        PROVIDERS / "intake/provider.json": 0o644,
        PROVIDERS / "intake/retromount-intake-provider": 0o755,
        bundle / executable: 0o755,
        bundle / "provider.json": 0o644,
        catalog.parent / "inputs/synthetic-format.json": 0o644,
        catalog.parent / "representations/wrapped-bytes.json": 0o644,
        catalog.parent / "representations/primary-list.json": 0o644,
        catalog.parent / "representations/split-set.json": 0o644,
        **{catalog.parent / name: 0o644 for name in STANDARD_ASSETS},
    }
    directories = {parent for path in expected for parent in path.parents}
    actual = {}
    for entry in prefix.rglob("*"):
        relative = entry.relative_to(prefix)
        mode = entry.lstat().st_mode
        if S_ISREG(mode):
            actual[relative] = S_IMODE(mode)
        elif not (S_ISDIR(mode) and relative in directories):
            raise ValueError(f"Unexpected staged entry: {relative}")
    if actual != expected:
        raise ValueError(f"Expected staged files and modes {expected}, found {actual}")

    for name in STANDARD_ASSETS:
        if (prefix / catalog.parent / name).read_bytes() != (ROOT / "catalog" / name).read_bytes():
            raise ValueError(f"Staged catalogue differs: {name}")

    descriptor = json.loads((prefix / bundle / "provider.json").read_text())
    if descriptor["executable"] != executable or descriptor["test_only"] is not True:
        raise ValueError(f"Incorrect fixture descriptor: {descriptor}")
    manifest = json.loads(subprocess.check_output(
        [prefix / bundle / executable], cwd=work, input=b'{"type":"get_manifest"}',
    ))
    if (manifest["type"] != "manifest" or manifest["manifest"]["plugin_id"] != descriptor["provider"]["id"]
            or manifest["manifest"]["protocol_version"] != {"major": 1, "minor": 0}):
        raise ValueError(f"Incorrect fixture manifest: {manifest}")

    provider_id = descriptor["provider"]["id"]
    env = {**os.environ, "XDG_DATA_HOME": str(work / "absent-user-data")}
    env.pop("RETROMOUNT_CATALOGUE_ROOT", None)
    env.pop("RETROMOUNT_PROVIDER_ROOT", None)
    env["PATH"] = ""
    command = [prefix / "bin/retromount", "providers"]
    inventory = json.loads(subprocess.check_output([*command, "inventory"], cwd=work, env=env))
    bundles = {"retromount.intake": ("intake", ['identify-file', 'decode-file-rom', 'decode-file-bytes', 'identify-bytes', 'decode-bytes-bytes', 'identify-text', 'decode-text-text', 'identify-cue', 'identify-iso', 'identify-chd']),
               "retromount.chd-decoder": ("chd-decoder", ["disc"]),
               "retromount.cue-decoder": ("cue-decoder", ["cd"]),
               "retromount.cooked-iso": ("cooked-iso", ["cd", "dvd"]),
               "retromount.zip": ("zip", ["namespace"]),
               "retromount.filesystem": ("filesystem", ["namespace"]),
               "retromount.basic": ("basic-files", ["source-bytes", "source-rom", "source-text", "source-disc", "m3u"]),
               "retromount.logical-iso": ("logical-iso", ["iso"]),
               "retromount.cue-bin": ("cue-bin", ["set"]),
               "retromount.native-chd": ("native-chd", ["set"])}
    entries = {e["descriptor"]["provider"]["id"]: e for e in inventory["entries"]}
    if set(entries) != {*bundles, provider_id} or len(inventory["entries"]) != len(entries):
        raise ValueError(f"Incorrect staged provider inventory: {entries}")
    for identity, (directory, _) in bundles.items():
        entry = entries[identity]
        if (entry["status"] != "eligible" or entry["operation_errors"] or entry["descriptor"]["test_only"]
                or Path(entry["origin"]) != prefix / PROVIDERS / directory):
            raise ValueError(f"Incorrect production bundle: {entry}")
    entry = entries[provider_id]
    if entry["status"] != "disabled" or Path(entry["origin"]) != prefix / bundle:
        raise ValueError(f"Expected a disabled development fixture: {entry}")
    verified = json.loads(subprocess.check_output(
        [*command, "verify", "--include-test"], cwd=work, env=env, timeout=15,
    ))["verified"]
    for identity, (_, names) in bundles.items():
        production, = [p for p in verified if p["id"] == identity]
        ops = {b["operation"]["id"] for b in production["bindings"] if b["protocol"] == 2}
        if ops != {f"{identity}/{name}" for name in names}:
            raise ValueError(f"Incomplete production inventory: {production}")
    provider, = [p for p in verified if p["id"] == provider_id]
    bindings = provider["bindings"]
    if (provider["id"] != provider_id or len(bindings) != 5
            or {b["operation"]["role"] for b in bindings} != {"source", "decoder", "encoder"}
            or len({(b["pid"], b["generation"]) for b in bindings}) != 1
            or any(b["protocol"] != 2 for b in bindings)):
        raise ValueError(f"Incorrect native session: {verified}")
    first = bindings[0]
    print(f"Verified native source, decoder and encoder on PID {first['pid']}, generation {first['generation']}")

    shutil.copyfile(ROOT / "LICENSE", work / "LICENSE")
    (work / "Game.iso").write_bytes(bytes(range(256)) * 8)
    (work / "Game.sfc").write_bytes(b"game")
    for name, source, expected_path in (
        ("flat", "Game.sfc", ["Game.sfc"]),
        ("grouped", "Game.sfc", ["snes", "Game", "Game.sfc"]),
        ("opl", "Game.iso", ["DVD", "Game.iso"]),
        ("duckstation", "Game.iso", ["PS1", "Game", "Game (Disc 1).cue"]),
    ):
        trees = []
        for ref in (name, f"retromount.{name}@1", prefix / catalog / f"{name}.yaml"):
            trace = json.loads(subprocess.check_output(
                [prefix / "bin/retromount", "inspect", source, "--json", "--presentation", ref],
                cwd=work, env=env,
            ))
            trees.append(trace["output_vfs"])
        if trees[1:] != trees[:1] * 2:
            raise ValueError(f"Reference-dependent output for {name}")
        node = trees[0]
        for component in expected_path:
            node, = [child for entry in node["children"] for child in entry.values() if child["name"] == component]
        if not node["size"]:
            raise ValueError(f"Empty staged output {expected_path}")
    host = prefix / "bin/retromount"
    preview = subprocess.check_output(
        [host, "phase3-preview", "Game.sfc", "--presentation", "grouped"], cwd=work, env=env, text=True,
    )
    config = work / "view.yaml"
    config.write_text(json.dumps([
        {"name": "dev", "source": "Game.sfc", "mount": "mnt", "presentation": "grouped"},
    ]))
    configured = subprocess.run([host, "--config", config], cwd=work, env={**env, "RUST_LOG": "info"},
                                capture_output=True, text=True, check=True, timeout=15)
    lines = [line.split("  VFS ", 1)[1] for line in configured.stderr.splitlines() if "  VFS " in line]
    if "\n".join(lines) != preview.rstrip() or "Game.sfc" not in preview:
        raise ValueError(f"Configured staged view differs from preview: {configured.stderr}")
    # An isolated partial installation must identify the missing profile.
    partial = work / "partial"
    shutil.copytree(prefix / catalog.parent, partial, ignore=shutil.ignore_patterns("intake-profiles"))
    missing = subprocess.run(
        [prefix / "bin/retromount", "inspect", "Game.iso", "--presentation", "opl",
         "--explicit-roots-only", "--catalogue-root", partial],
        cwd=work, env=env, text=True, capture_output=True, check=False,
    )
    if missing.returncode == 0 or "retromount.logical-optical" not in missing.stderr:
        raise ValueError(f"Expected a missing profile diagnostic: {missing.stderr}")
    inspect = [prefix / "bin/retromount", "inspect", "LICENSE"]
    report = subprocess.check_output([*inspect, "--presentation", "flat"], cwd=work, env=env, text=True)
    if not report.rstrip().endswith("Output VFS:\n/\n  LICENSE.bin"):
        raise ValueError(report)
    print(report[report.index("Output VFS:"):].strip())

    trace = json.loads(subprocess.check_output(
        [*inspect, "--json", "--presentation", "flat", "--plugin-dir", prefix / bundle], cwd=work, env=env,
    ))
    marker = b"B5 fixture"
    expected_file = {"name": "LICENSE.bin", "size": len(marker), "backing": {"Inline": list(marker)}}
    if trace["output_vfs"]["children"] != [{"File": expected_file}]:
        raise ValueError(f"Missing materialized fixture bytes: {trace['output_vfs']}")
    print(f"Verified v1 fixture inline bytes: {marker!r}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("prefix", nargs="?", type=Path, help="existing stage (default: create a fresh stage)")
    args = parser.parse_args()
    with TemporaryDirectory() as directory:
        scratch = Path(directory).resolve()
        if scratch.is_relative_to(ROOT):
            parser.error("Select a TMPDIR outside the checkout")
        prefix = args.prefix.resolve() if args.prefix else scratch / "stage"
        if not args.prefix:
            stage(prefix)
        work = scratch / "work"
        work.mkdir()
        verify(prefix, work)
