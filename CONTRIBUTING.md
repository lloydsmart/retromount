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
| `crates/zip-provider` | Production container for brokered archives, checked member slices and replay readers. |
| `crates/filesystem-provider` | Production source for file and directory enumeration, scoped companion lookup and sibling names. |
| `crates/chd-decoder-provider` | CHD media inspection, decompression and live DVD, CD track and subchannel readers. |
| `crates/optical-sidecar` | Dependency-free SBI name matching and validation shared by the two optical providers. |
| `crates/cue-decoder-provider` | Scoped CUE/BIN and SBI decoding and live raw-sector projection. |
| `crates/cooked-iso-provider` | Media-specific cooked ISO decoding over original broker extents. |
| `crates/intake-provider` | Standard recognition and original-extent ROM, bytes and text decoding. |
| `crates/basic-provider` | Production native encoder for source bytes, ROM, text, source-backed discs and M3U. |
| `crates/cue-bin-provider` | Production native encoder for the complete track-aware DuckStation CUE/BIN set and optional SBI. |
| `crates/logical-iso-provider` | Production native encoder for the complete 2048-byte logical-sector view used by OPL. |
| `crates/native-chd-provider` | Production native encoder for the bound original CHD and optional SBI. |
| `crates/fixture-provider` | Non-publishable test executable. The v1 byte marker exercises materialization. Native probe and serve modes advertise synthetic source, decoder and encoder roles. |

Build the executables independently.

```bash
cargo build --locked -p retromount --bin retromount
cargo build --locked -p retromount-zip-provider
cargo build --locked -p retromount-filesystem-provider
cargo build --locked -p retromount-basic-provider
cargo build --locked -p retromount-logical-iso-provider
cargo build --locked -p retromount-cue-bin-provider
cargo build --locked -p retromount-intake-provider
cargo build --locked -p retromount-cooked-iso-provider
cargo build --locked -p retromount-cue-decoder-provider
cargo build --locked -p retromount-chd-decoder-provider
cargo build --locked -p retromount-native-chd-provider
cargo build --locked -p retromount-fixture-provider
```

## Workspace validation

```bash
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets --all-features -- -D warnings
python3 -B scripts/stage_dev.py --cargo-provider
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
The host and independent providers may import the public protocol. The protocol may use
Serde, JSON and semantic-version parsing with their reviewed dependencies.

[The inventory](scripts/dependency-inventory.toml) lists approved crates.io
package names. The lockfile pins their versions and sources. Local or Git
implementations and new registry names require explicit review. For a
dependency update, inspect the path in the diagnostic, then use
`cargo tree --locked -p retromount --target all --all-features -e normal,build`
to review the host graph before editing the inventory.

The host production graph has no CHD or ZIP codec exception. The inventory
permits the reviewed codec closures through the CHD decoder's direct `chd`
edge and the ZIP container's direct ZIP edge. The two optical decoders may
import the standalone SBI utility. The graph tests exercise each edge rule.

### Development installation (Linux)

Run `just smoke-stage` to build, stage and check a temporary installation.
To keep the files for inspection, choose a new prefix under an existing,
writable parent:

```bash
work=$(mktemp -d)
just stage-dev "$work/prefix"
python3 -B scripts/smoke_stage.py "$work/prefix"
```

The stage contains the host under `bin/` and the standard data under
`share/retromount/catalog/`. Under `lib/retromount/providers/`, the ten
production bundles are `chd-decoder/`, `cue-decoder/`, `cooked-iso/`, `intake/`, `zip/`, `filesystem/`, `basic-files/`, `logical-iso/`, `cue-bin/`
and `native-chd/`. The same directory contains the test-only `inline-fixture/`
bundle. Executables have mode 0755 and data files 0644.
The stager lists every asset explicitly and requires a fresh prefix.
[Staging inventory](scripts/stage_dev.py)

The smoke test runs the staged host in a separate temporary directory with an
empty PATH and isolated user data. It checks each presentation by alias, ID
and file, removes the profiles from a copy to test the diagnostic, verifies
the native serving generation and checks the exact IPC v1 fixture bytes.
Cargo sets absolute catalogue and provider roots for the checkout. Run
`just dev-provider` after provider changes. `just test` stages all ten production bundles before
testing. Direct host invocations can select both roots with `--catalogue-root`
and `--provider-root` or run from an installed prefix.
[Native provider contract](docs/architecture/native-provider-protocol.md)

Use `--prefer-decoder file@1=retromount.intake` to prefer an eligible
basic decoder, or `--pin-decoder file@1=retromount.intake/decode-file-rom`
to require that operation. A pin applies to every admitted object of that
input format, so a ROM-only pin will reject an ordinary bytes product.
View configuration uses `provider_policy.preferred_decoders` and
`provider_policy.decoder_pins`, keyed by input contract. Inspect JSON records
observations and recognizer generations in each object's `recognition`,
alongside its `admission` and `decoder_binding`. Run the installed acceptance
gates with `python3 -B scripts/intake_gate.py` and
`python3 -B scripts/cooked_iso_gate.py` on Linux with FUSE.

ZIP container selection accepts `--prefer-container ID` and
`--pin-container PROVIDER/OPERATION`. The corresponding view settings are
`provider_policy.preferred_container` and `provider_policy.container_pin`.
Inspect JSON records the selected operation and generation under `source_binding`.

Filesystem source selection uses the configured provider roots. Set
`provider_policy.preferred_source` to a provider ID or `provider_policy.source_pin`
to a qualified operation in a view configuration. CLI preparations accept
`--prefer-source ID` and `--pin-source PROVIDER/OPERATION`. Inspect JSON includes
the selected `source_binding` alongside the per-output encoder bindings.

Run `python3 -B scripts/logical_iso_gate.py` on Linux with FUSE to check
provider removal, disablement, restoration and mounted OPL reads.
[Phase 7F2 acceptance](docs/roadmap/phase7f2-logical-iso-encoder.md)

Run `python3 -B scripts/cue_bin_gate.py` on Linux with FUSE to verify the
installed track encoder, provider removal, and both mixed-mode mounts.
[Phase 7F3 acceptance](docs/roadmap/phase7f3-cue-bin-encoder.md)

Run `python3 -B scripts/native_chd_gate.py` on Linux with FUSE to check both
original compressed CHDs, the optional SBI and ordered playlist after cutover.
[Phase 7F4 acceptance](docs/roadmap/phase7f4-native-chd-encoder.md)

Run `python3 -B scripts/filesystem_source_gate.py` on Linux with FUSE to check
source removal, disablement and restoration, directory reads and a selected
CUE with adjacent companions.
[Phase 7G1 acceptance](docs/roadmap/phase7g1-filesystem-source.md)

Run `python3 -B scripts/chd_decoder_gate.py` on Linux with FUSE to verify
decoder selection, complete mounted DVD bytes, decoded CD tracks and
subchannels, and native CHD passthrough after the decoder exits.
[Phase 7H4 acceptance](docs/roadmap/phase7h4-chd-decoder.md)

## Submitting changes

1. Create a feature branch
2. Ensure CI passes
3. Open a pull request against `develop`

Please include clear commit messages describing the purpose of the change.
