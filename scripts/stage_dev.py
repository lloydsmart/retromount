"""Build and stage the Linux development inventory into a new directory."""

import argparse
import json
import shutil
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]


def build_binary(name):
    output = subprocess.check_output(
        ["cargo", "build", "--locked", "-p", name, "--bin", name,
         "--message-format=json-render-diagnostics"], cwd=ROOT, text=True,
    )
    # Cargo reports the actual executable even with a custom target directory.
    for line in output.splitlines():
        artifact = json.loads(line)
        if artifact.get("executable") and artifact["target"]["name"] == name:
            return Path(artifact["executable"])
    raise RuntimeError(f"Cargo did not report the {name} executable")


def stage(prefix):
    if prefix.exists() or prefix.is_symlink():
        raise FileExistsError(f"Development prefix must be fresh: {prefix}")
    bundle = Path("lib/retromount/providers/inline-fixture")
    catalog = Path("share/retromount/catalog/presentations")
    host = build_binary("retromount")
    # Ask the actual compiled host for its target (including the libc ABI).
    target = json.loads(subprocess.check_output(
        [host, "providers", "inventory", "--explicit-roots-only"],
    ))["target"]
    descriptor = json.loads((ROOT / "crates/fixture-provider/provider.json").read_text())
    descriptor["target"] = target
    files = [
        (ROOT / "crates/fixture-provider/catalog/inputs/synthetic-format.json",
         catalog.parent / "inputs/synthetic-format.json", 0o644),
        (ROOT / "crates/fixture-provider/catalog/representations/wrapped-bytes.json",
         catalog.parent / "representations/wrapped-bytes.json", 0o644),
        (ROOT / "crates/fixture-provider/catalog/representations/primary-list.json",
         catalog.parent / "representations/primary-list.json", 0o644),
        (ROOT / "crates/fixture-provider/catalog/representations/split-set.json",
         catalog.parent / "representations/split-set.json", 0o644),
        (host, Path("bin/retromount"), 0o755),
        (build_binary("retromount-fixture-provider"), bundle / "retromount-fixture-provider", 0o755),
        (ROOT / "presentations/duckstation.yaml", catalog / "duckstation.yaml", 0o644),
        (ROOT / "presentations/opl.yaml", catalog / "opl.yaml", 0o644),
    ]

    prefix.mkdir()  # Exclusive creation, including when two stagers race.
    try:
        for source, relative, mode in files:
            destination = prefix / relative
            destination.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(source, destination)
            destination.chmod(mode)
        metadata = prefix / bundle / "provider.json"
        metadata.write_text(json.dumps(descriptor, indent=2) + "\n", encoding="utf-8")
        metadata.chmod(0o644)
    except BaseException:
        shutil.rmtree(prefix)
        raise


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("prefix", type=Path)
    stage(parser.parse_args().prefix)
