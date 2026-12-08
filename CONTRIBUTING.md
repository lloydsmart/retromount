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
| `crates/retromount-protocol` | Legacy v1 wire types and validation, plus native descriptors, frames and negotiation under `native`. The host re-exports v1 at `retromount::output::plugin_protocol`. |
| `crates/fixture-provider` | Non-publishable test executable. The v1 byte marker exercises materialization. Native probe and serve modes advertise synthetic source, decoder and encoder roles. |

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

The fixture's subprocess tests exchange literal v1 JSON. The portable host tests build the fixture independently and exercise native discovery, negotiation and teardown on Linux and Windows.
The existing shell fixtures also cover interoperability and plugin failures on Unix.

### Dependency review

`just boundaries` requires Python 3.11 or later. It runs graph tests and asks
`cargo tree` for each member's normal and build dependencies, with all features
and target platforms selected. It checks every path through the tree, including
Windows-specific build edges. Cargo excludes dev-only edges and their features.
The host and fixture may import the public protocol. The protocol may use
Serde, JSON and semantic-version parsing with their reviewed dependencies.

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

The staging task refuses existing prefixes. The smoke test checks the seven
files and their modes, copies the README example's LICENSE into a separate
temporary working directory, and runs the staged host there. It then repeats
inspect with `--json --presentation flat --plugin-dir <prefix>/lib/retromount/providers/inline-fixture`
and checks the exact synthetic inline bytes. It inventories the staged native bundle, explicitly enables the fixture and verifies all three roles on one serving PID and generation.

```text
bin/retromount                                            0755
lib/retromount/providers/inline-fixture/provider.json     0644
lib/retromount/providers/inline-fixture/retromount-fixture-provider  0755
share/retromount/catalog/inputs/synthetic-format.json     0644
share/retromount/catalog/representations/wrapped-bytes.json  0644
share/retromount/catalog/presentations/duckstation.yaml   0644
share/retromount/catalog/presentations/opl.yaml           0644
```

For the descriptor, search roots, CLI flags and negotiation frames, see the
[native provider contract](docs/architecture/native-provider-protocol.md).
The built-in presentation aliases use the embedded YAML. Official packages
exclude the synthetic fixture.

## Submitting changes

1. Create a feature branch
2. Ensure CI passes
3. Open a pull request against `develop`

Please include clear commit messages describing the purpose of the change.
