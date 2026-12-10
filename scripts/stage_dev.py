"""Build and stage the Linux development inventory into a new directory."""

import argparse
import json
import shutil
import subprocess
from pathlib import Path
from tempfile import TemporaryDirectory

ROOT = Path(__file__).resolve().parents[1]


STANDARD_ASSETS = (
    "aliases/duckstation.json",
    "aliases/flat.json",
    "aliases/grouped.json",
    "aliases/opl.json",
    "containers/zip.json",
    "inputs/bytes.json",
    "inputs/chd.json",
    "inputs/cue.json",
    "inputs/file.json",
    "inputs/iso.json",
    "inputs/text.json",
    "intake-profiles/general.json",
    "intake-profiles/logical-optical.json",
    "intake-profiles/track-optical.json",
    "platforms/megadrive.json",
    "platforms/nes.json",
    "platforms/ps1.json",
    "platforms/ps2.json",
    "platforms/snes.json",
    "platforms/unknown.json",
    "presentations/duckstation.yaml",
    "presentations/flat.yaml",
    "presentations/grouped.yaml",
    "presentations/opl.yaml",
    "representations/cue-bin.json",
    "representations/encoded-chd.json",
    "representations/logical-iso.json",
    "representations/m3u.json",
    "representations/native-chd.json",
    "representations/source-bytes.json",
    "representations/source-disc.json",
    "representations/source-rom.json",
    "representations/source-text.json",
)


def build_binary(name, timeout=None):
    output = subprocess.check_output(
        ["cargo", "build", "--locked", "-p", name, "--bin", name,
         "--message-format=json-render-diagnostics"], cwd=ROOT, text=True, timeout=timeout,
    )
    # Cargo reports the actual executable even with a custom target directory.
    for line in output.splitlines():
        artifact = json.loads(line)
        if artifact.get("executable") and artifact["target"]["name"] == name:
            return Path(artifact["executable"])
    raise RuntimeError(f"Cargo did not report the {name} executable")


PROVIDERS = Path("lib/retromount/providers")
PRODUCTION_BUNDLES = {"chd-decoder": "chd-decoder-provider", "cue-decoder": "cue-decoder-provider", "cooked-iso": "cooked-iso-provider", "intake": "intake-provider", "zip": "zip-provider", "filesystem": "filesystem-provider", "basic-files": "basic-provider", "logical-iso": "logical-iso-provider",
                      "cue-bin": "cue-bin-provider", "native-chd": "native-chd-provider"}


def host_target(host, timeout):
    return json.loads(subprocess.check_output(
        [host, "providers", "inventory", "--explicit-roots-only"], timeout=timeout,
    ))["target"]


def install_providers(provider_root, target, timeout=None):
    for bundle, crate in PRODUCTION_BUNDLES.items():
        descriptor = json.loads((ROOT / "crates" / crate / "provider.json").read_text())
        executable = build_binary(descriptor["executable"], timeout)
        descriptor.update(target=target, executable=executable.name)
        install_bundle(provider_root / bundle, descriptor, executable)


def install_bundle(bundle, descriptor, executable):
    provider_root = bundle.parent
    provider_root.mkdir(parents=True, exist_ok=True)
    # Prepare outside the scanned root. Atomically replace complete files on
    # refresh, so an already running generation can finish with its open image.
    with TemporaryDirectory(dir=provider_root.parent) as scratch:
        pending = Path(scratch) / bundle.name
        pending.mkdir()
        binary = pending / executable.name
        shutil.copyfile(executable, binary)
        binary.chmod(0o755)
        metadata = pending / "provider.json"
        metadata.write_text(json.dumps(descriptor, indent=2) + "\n", encoding="utf-8")
        metadata.chmod(0o644)
        if bundle.exists():
            binary.replace(bundle / binary.name)
            metadata.replace(bundle / metadata.name)
        else:
            pending.rename(bundle)


def stage(prefix, timeout=None):
    if prefix.exists() or prefix.is_symlink():
        raise FileExistsError(f"Development prefix must be fresh: {prefix}")
    bundle = Path("lib/retromount/providers/inline-fixture")
    catalog = Path("share/retromount/catalog/presentations")
    host = build_binary("retromount", timeout)
    # Ask the actual compiled host for its target (including the libc ABI).
    target = host_target(host, timeout)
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
        (build_binary("retromount-fixture-provider", timeout), bundle / "retromount-fixture-provider", 0o755),
        *((ROOT / "catalog" / name, catalog.parent / name, 0o644) for name in STANDARD_ASSETS),
    ]

    prefix.mkdir()  # Exclusive creation, including when two stagers race.
    try:
        install_providers(prefix / PROVIDERS, target, timeout)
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
    parser.add_argument("prefix", type=Path, nargs="?")
    parser.add_argument("--cargo-provider", action="store_true",
                        help="prepare the explicitly configured cargo run/test provider root")
    args = parser.parse_args()
    if args.cargo_provider and args.prefix is None:
        install_providers(ROOT / "target/dev-install" / PROVIDERS, host_target(build_binary("retromount"), None))
    elif args.prefix and not args.cargo_provider:
        stage(args.prefix)
    else:
        parser.error("choose a fresh prefix or --cargo-provider")
