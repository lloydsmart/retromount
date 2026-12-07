# Contributing to RetroMount

Thank you for your interest in contributing!

This document describes the basic development workflow used by this repository.

---

## Development setup

RetroMount uses Rust stable.

The repository includes a `rust-toolchain.toml`, so Rustup will automatically install the required toolchain.

Clone the repository:

```bash
git clone https://github.com/lloydsmart/retromount
cd retromount
```

## Cargo workspace

The root `retromount` package is the default member. Existing `cargo build`
and `cargo run -- inspect LICENSE --presentation flat` commands select the
host. All members use the root `Cargo.lock` and release profile.

| Member | Owns |
| --- | --- |
| `retromount` (root) | CLI, process management, host/wire conversions, presentation, readers and VFS |
| `crates/retromount-protocol` | Public v1 wire types, compatibility and request/manifest validation. The host re-exports these at `retromount::output::plugin_protocol`. |
| `crates/fixture-provider` | Non-publishable test executable. Reads one JSON request from stdin and writes one response to stdout. Its byte marker exercises materialization. |

Build either executable independently:

```bash
cargo build --locked -p retromount --bin retromount
cargo build --locked -p retromount-fixture-provider
```

## Workspace validation

```bash
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets --all-features -- -D warnings
cargo test --locked --workspace --all-features
just boundaries
```

The fixture's subprocess test exchanges literal v1 JSON on Linux and Windows.
The existing shell fixtures also cover interoperability and plugin failures on Unix.

### Dependency review

`just boundaries` requires Python 3.11 or later. It runs graph tests and asks
`cargo tree` for each member's normal and build dependencies, with all features
and target platforms selected. It checks every path through the tree, including
Windows-specific build edges. Cargo excludes dev-only edges and their features.
The host and fixture may import the public protocol. The protocol may use
Serde and its derive dependencies.

[The inventory](scripts/dependency-inventory.toml) lists approved crates.io
package names. The lockfile pins their versions and sources. Local or Git
implementations and new registry names require explicit review. For a
dependency update, inspect the path in the diagnostic, then use
`cargo tree --locked -p retromount --target all --all-features -e normal,build`
to review the host graph before editing the inventory.

| Temporary host edge | Codec and format dependencies | Remove when |
| --- | --- | --- |
| `zip` | DEFLATE, bzip2, LZMA, PPMd, Zstandard and ZIP cryptography | G2 moves ZIP enumeration, naming and member access to the container provider. |
| `chd` | FLAC (`claxon`), Zstandard (`zrip` family), DEFLATE and LZMA | H4 moves CHD decoding and the native binding to the decoder provider. |

The inventory lists the exact additional names for each exception. A direct
host dependency on a codec from either list fails the check. Remove each
exception at its cutover and retain shared dependencies only where still needed.

### Development installation (Linux)

Run `just smoke-stage` to build, stage and check a temporary installation.
To keep the files for inspection, choose a new prefix under an existing,
writable parent:

```bash
work=$(mktemp -d)
just stage-dev "$work/prefix"
python3 -B scripts/smoke_stage.py "$work/prefix"
```

The staging task refuses existing prefixes. The smoke test checks the five
files and their modes, copies the README example's LICENSE into a separate
temporary working directory, and runs the staged host there. It then repeats
inspect with `--json --presentation flat --plugin-dir <prefix>/lib/retromount/providers/inline-fixture`
and checks the exact synthetic inline bytes.

```text
bin/retromount                                            0755
lib/retromount/providers/inline-fixture/provider.json     0644
lib/retromount/providers/inline-fixture/retromount-fixture-provider  0755
share/retromount/catalog/presentations/duckstation.yaml   0644
share/retromount/catalog/presentations/opl.yaml           0644
```

The JSON descriptor records development inventory. Today's runtime probes the
explicitly supplied bundle directory using v1. The built-in presentation aliases
still use the embedded YAML. Descriptor-driven discovery and persistent providers
belong to Phase 7D. The Debian and release workflows continue to ship the host
and its existing documentation and configuration example.

## Submitting changes

1. Create a feature branch
2. Ensure CI passes
3. Open a pull request against `develop`

Please include clear commit messages describing the purpose of the change.
