"""Check each workspace member's resolved production and build dependencies."""

from pathlib import Path
import subprocess
import sys
import tomllib

ROOT = Path(__file__).resolve().parents[1]
HOST = "retromount"
SIDECAR = "retromount-optical-sidecar"
PROTOCOL = "retromount-protocol"
INVENTORY = tomllib.loads((ROOT / "scripts/dependency-inventory.toml").read_text())
PROVIDERS = INVENTORY["providers"]


def production_tree(root, package):
    # Keep repeated paths: acceptance beneath zip/chd cannot hide a second edge.
    return subprocess.check_output([
        "cargo", "tree", "--locked", "-p", package, "--all-features", "--target", "all",
        "--edges", "normal,build", "--no-dedupe", "--prefix", "depth", "--format", "|{p}",
        "--color", "never",
    ], cwd=root, text=True)


def violations(tree, policy, protocol_dir):
    path = []
    errors = set()
    migrations = policy.get("migration", {})
    seen_migrations = set()
    for line in tree.splitlines():
        depth, package = line.split("|", 1)
        depth = int(depth)
        # Cargo appends a source in parentheses for local/Git/alternate-registry
        # packages. Local edges must match their reviewed owner and path.
        name, version_and_source = package.removesuffix(" (proc-macro)").split(" ", 1)
        _, _, source = version_and_source.partition(" ")
        del path[depth:]
        path.append(name)
        if depth == 0:
            continue
        member = path[0]
        branch = path[1]
        if (member in (HOST, *PROVIDERS) and depth == 1 and name == PROTOCOL
                and source == f"({protocol_dir})"):
            continue
        if (depth == 1 and name == SIDECAR and member in ("retromount-cue-decoder-provider", "retromount-chd-decoder-provider")
                and source == f"({protocol_dir.parent / 'optical-sidecar'})"):
            continue
        if member == SIDECAR or branch == SIDECAR:
            allowed = set()
        elif member == PROTOCOL or branch == PROTOCOL:
            allowed = policy["protocol"]
        elif member == "retromount-zip-provider" and branch == "zip":
            allowed = policy.get("zip", set())
            vendor = protocol_dir.parent / "zip-provider/vendor/zip-9.9.0"
            if depth == 1 and package == f"zip v9.9.0 ({vendor})":
                source = ""
        elif member == "retromount-chd-decoder-provider" and branch == "chd":
            allowed = policy.get("chd", set())
        elif member in PROVIDERS:
            allowed = policy["provider"]
        elif member == HOST and branch in migrations:
            allowed = policy["host"] | migrations[branch]
            seen_migrations.add(branch)
        else:
            allowed = policy["host"]
        if source or name not in allowed:
            errors.add(f"{' -> '.join(path)}: {package}")
    if path[0] == HOST:
        for name in migrations.keys() - seen_migrations:
            errors.add(f"Remove unused host migration exception: {name}")
    return sorted(errors)


def main():
    policy = {k: set(INVENTORY[k].split()) for k in ("host", "provider", "protocol")}
    policy.update({k: set(v.split()) for k, v in INVENTORY["provider_codecs"].items()})
    errors = []
    for package in (HOST, PROTOCOL, SIDECAR, *PROVIDERS):
        errors.extend(violations(production_tree(ROOT, package), policy, ROOT / "crates" / PROTOCOL))
    if errors:
        sys.exit("Dependency boundary violations:\n" + "\n".join(errors))
    print("Host, protocol and provider dependency boundaries passed.")


if __name__ == "__main__":
    main()
