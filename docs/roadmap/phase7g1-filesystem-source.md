# Phase 7G1 filesystem source and namespace access

## Implementation

Issue #226 moves ordinary filesystem enumeration and companion lookup to the
independently installed `retromount-filesystem-provider`. Its schema-2
descriptor advertises `retromount.filesystem/namespace`, implementation
release 0.1.0, IPC 2, semantic major 1, source role, `collection` input
and semantic `source_object` output. The only required runtime operation is
`filesystem_namespace`. The synthetic remote-reader source remains a separate
`brokered_reads` operation. The host and provider share the public protocol
crate and build independently.

Preview, inspect, configured views and mount preparation use the composer's
inventory and session. The resolver checks typed signature, enablement, probe,
runtime operations, preference and strict operation pin. The selected serving
process repeats its advertisement at negotiation. Every object and companion
in a namespace uses this generation. Inspect JSON records the source snapshot
under `source_binding` and the downstream bindings under `native_bindings`.
The standalone file and directory facades also go through discovery and
negotiation. A selected ZIP still goes directly to the host ZIP implementation.
Directory enumeration treats contained ZIPs as regular files.

[Issue #226](https://github.com/lloydsmart/retromount/issues/226) ·
[Per-operation cutover rule](phase7-runtime-extensibility.md#cutover-rule-for-every-migrated-operation)

## Root authority, content and lifetime

The user selects the root. A selected file admits exactly its native leaf as
input and its containing directory for lookups. A directory admits its files
recursively. The provider walks the root, rejects directory ancestor cycles,
lists sibling leaves and resolves references relative to the referring member.
The host checks the expected target of a named lookup, the namespace
instance, membership of the referrer, wire generation and returned native
path. It canonicalizes the backing, checks containment and compares the
reported random-access extent with actual regular-file metadata.

Member identity includes the namespace and exact native path. The transport
preserves Unix bytes and Windows UTF-16 units. A CUE reference can use either
separator. A sibling leaf always uses its native spelling, including a literal
backslash on Unix. Display and v1 strings retain the existing spelling.
Structured inspect provenance for a non-Unicode filesystem path uses
`unix_hex` or `utf16le_hex`. Distinct native paths with identical lossy
display names keep distinct checked readers.

The first admission captures file identity. Repeated lookup rechecks the
original backing and reuses the preparation grant. The preparation owns the
namespace until publication checks complete. Traces keep weak lookup
authority. Publication adopts the existing checked local handles and their
transitive slices. Each open obtains independent reader state. An observed
length, modification time or Unix device/inode/change-time discrepancy
invalidates reads of the affected backing. A mount assumes stable inputs.
Metadata checks do not snapshot bytes, make pathname resolution race-free,
or detect every in-place change. Native executables run with the installing
user's OS privileges.

## Enumeration exchange

The provider builds a bounded sorted snapshot of member metadata. Each reply
contains at most 64 entries in native hex order. The next request echoes the
namespace, first request ID and exact entry offset. Completion carries an
explicit null cursor. The host rejects empty non-final pages, duplicate keys,
out-of-order entries, wrong offsets and foreign tokens. A single-file lookup
returns a single terminal result. The host sorts assembled inputs by display
name before normalization, using wire order to break display ties.

One pending snapshot per generation bounds retained provider state. A listing
admits up to 131,072 members and 64 MiB of encoded names. Traversal admits
256 directory levels including the root. These limits bound temporary memory,
directory handles and recursion for the existing whole-collection pipeline.
Oversized collections, individual names or metadata fail explicitly. Each
exchange uses normal application admission, the negotiated ordinary control
ceiling (at most 64 KiB), the dispatcher's pre-allocation header checks and
a 1,024-delimiter parser budget. Completion drops the snapshot. Cancellation
or invalid pagination retires the generation. A trusted provider is responsible
for reporting complete membership. The host can detect malformed continuation
and duplicate results without maintaining a second filesystem traversal.

[Wire specification](../architecture/native-provider-protocol.md#filesystem-source-namespaces)

## Reference behavior and acceptance matrix

The reference checkout was clean at `719a643d02230647cd50b4310db8a45bcb4ca405`.
The full pre-migration suite passed 432 tests, including two added source
parity tests. The same assertions exercise production entry points after
cutover.

| Requirement | Executable comparison or enforcement |
| --- | --- |
| File, directory, empty input, Unicode, duplicate leaves, stable order, relative and absolute selections | `tests/filesystem_source.rs` compares ordered names, structured origins, display strings, extents, modes and exact bytes. The directory yields `a/nested/game.cue` (3), `a/track.bin` (4), `b/track.bin` (0) and `café.txt` (5). Single selection yields only the CUE. |
| Scoped references, traversal, symlinks and native siblings | Namespace unit tests and the Unix literal-backslash SBI fixture cover contained parent steps, separator variants, absolute and drive-qualified references, root escapes and symlink cycles. The source parity tests compare non-UTF-8 origins and readers. |
| Realistic collections and continuation | The 1,025-member test checks exact membership and sibling names across at least 17 replies each, rejects cross-namespace object use and detects changed metadata on repeated lookup. |
| Untrusted replies and failure cleanup | `tests/native_providers/filesystem.rs` installs an independent source with fault modes for member identity, scope, duplicates, extent, mode, missing authority, parser cardinality, continuation, progress, provider exit and cancellation. The tests check one probe/serve pair, reaping and host accounting. |
| Independent selection and preparation lifetime | The fixture source also binds under a local preference. Its checked local file survives provider exit after preparation. A source exit while an encoder is preparing output aborts publication. |
| Basic and optical parity | The basic, ISO/OPL, CD/OPL, CHD/OPL and DuckStation suites compare complete bytes, native CHD, generated tracks, SBI, ordered M3U paths, pre-grouping admission and mixed-representation exclusion. ZIP and IPC v1 retain their regression fixtures. |
| Stability and transitive ownership | `tests/content_publication.rs`, the broker/reader tests and the G1 live gate cover independent opens, source replacement or truncation, unrelated content and release of unused dependencies. |
| Production implementation, removal and restoration | `scripts/filesystem_source_gate.py` stages five production bundles, removes only the filesystem bundle, exercises disablement and a bad strict pin, restores the operation and checks actual mounted bytes. |
| Host cutover and distribution | File and directory facades contain no directory walk. The host namespace contains no filesystem `read_dir` fallback. `stage_dev.py`, `smoke_stage.py` and the dependency inventory enumerate the independent provider. |

The four roadmap cutover checks correspond to the reference fixtures, staged
bindings and reads, removal of the host traversal with the bundle-removal
test, and the restored workspace and independent-source runs. The independent
fixture uses its own provider ID and operation. A local preference selected
it over the installed production source, and its checked file remained
readable after its process exited.

## Staged Linux results

Removing only the filesystem bundle made both the directory and selected CUE
fail at `filesystem_namespace` with `MissingImplementation`. The four encoder
bundles and catalogue remained installed. A selected `alone.ZIP` still
prepared through the transitional ZIP path. With the bundle installed,
explicit disablement produced `NoEligibleImplementation` and a strict pin to
an absent operation produced `UnsatisfiedPin` for both selections. These
failures produced no inspect trace.

After restoration, inspect and both mounts selected the pinned
`retromount.filesystem/namespace`. Inspect reported IPC 2 and a positive
generation for the source and each encoder. The directory enumerated only
`snes/Game.sfc` and `snes/Other.sfc`. The optical selection enumerated only
`Disc.cue` and resolved `track.bin` and `DISC.SbI` in its parent directory.

| Mounted file | Encoder binding | Bytes verified |
| --- | --- | ---: |
| `snes/Game/Game.sfc` | `retromount.basic/source-rom` | 8,197 |
| `snes/Other/Other.sfc` | `retromount.basic/source-rom` | 4,500 |
| `PS1/Disc/Disc (Disc 1).cue` | `retromount.cue-bin/set` primary | 87 |
| `PS1/Disc/Disc (Disc 1) (Track 01).bin` | Same set, track member | 4,096 |
| `PS1/Disc/Disc (Disc 1).sbi` | Same set, sidecar member | 18 |

The gate checked the published tree and confirmed that the host had reaped
its children before reading. For every file, two independent opens returned
the expected length and complete bytes. Alternating positioned reads covered
repeated offsets, unaligned offsets, the tail, EOF and past EOF. Truncating
`Game.sfc` made the next mounted open/read return `EIO`. The independent ROM
still returned its original 4,500 bytes. Each unmount left an empty mountpoint
and the host process group exited. Adding a second case-insensitive match
for the loose SBI then caused preparation to reject the selected CUE.

## Regression results

| Gate | Local result |
| --- | --- |
| Locked Linux workspace | 437 passed, zero failed. The one ignored test is D3, run separately below. Includes protocol negotiation, IPC v1, basic and optical conformance, ZIP, native source parity, malformed pages and cancellation. |
| D3 persistent readers | Passed both FUSE rounds, including a surviving descriptor read above 4 GiB. Each unmount finished with zero leases, exports, slots, charged bytes and children. |
| E4 frozen host | Passed five mounts and all 23 digest checkpoints, including the independent Python provider. Frozen SHA-256 was `778ac86b9189a5a77458b6960cb323c11123a9a8575c8d8233fa571c2151826c`. |
| F1 and F2 | Both staged gates passed. F1 matched two 6,144-byte disc outputs and a 39-byte ordered playlist. F2 matched the 8,192-byte DVD ISO and 4,096-byte CD ISO. |
| F3 and F4 | Both staged gates passed for loose and archived optical inputs. F3 matched generated tracks, CUE, SBI and playlist. F4 matched original 2,724- and 2,833-byte CHDs, 18-byte SBI and 70-byte ordered playlist. |
| G1 cutover | Both staged mounts, removal, disablement, strict selection, restoration, and loose SBI ambiguity passed. |
| Independent builds and distribution | Separate locked host and filesystem-provider builds passed. The isolated stage smoke test discovered all five eligible production bundles with ordinary inventory. The test-only fixture was disabled by default. |
| Static and dependency checks | Formatting, strict all-target/all-feature workspace Clippy, eight dependency-boundary tests, the resolved dependency check, Markdown lint (57 files), Actionlint and `git diff --check` passed. Cargo reported its existing redundant homepage manifest warning. |
| Windows GNU target | Linux-hosted `cargo check` passed for the locked workspace with all targets and features, including Windows-specific filename code and tests. |

The OPL fixture uses explicit roots and now passes the staged provider root
to its inspect invocation. The alias, qualified ID and renamed document each
reached the existing pre-grouping decoder check and produced the required
lossless 2048-byte ISO projection diagnostic. The Cargo test harness defaults
to four simultaneous tests, since four optical preparations can occupy the
host's 16 child slots. The test that deliberately exhausts the process-wide
admission budget runs in its own subprocess and checks that exactly one test
passed there. These changes preserve the production budgets and deadlines.

Native Windows Cargo 1.100.1 attempted the filename-unit test from a fresh
Windows-local source copy and target directory. Windows returned
`Access is denied. (os error 5)` when Cargo launched dependency build scripts
for `serde`, `serde_core`, `serde_json`, `zmij`, `quote` and `proc-macro2`.
Cargo exited 101 before tests ran. Native Windows execution on this revision
remains pending in hosted CI.

## Reproduction

Run the following from the checkout. The live gates require Linux FUSE.
Run builds and live gates sequentially.

```sh
python3 -B scripts/stage_dev.py --cargo-provider
cargo build --locked -p retromount-fixture-provider
cargo test --locked --workspace --all-features
cargo test --locked --test native_providers brokered::persistent_gate::live_fuse_persistent_readers -- --ignored --exact --nocapture
python3 -B scripts/frozen_host_gate.py
python3 -B scripts/basic_provider_gate.py
python3 -B scripts/logical_iso_gate.py
python3 -B scripts/cue_bin_gate.py
python3 -B scripts/native_chd_gate.py
python3 -B scripts/filesystem_source_gate.py
cargo build --locked -p retromount --bin retromount
cargo build --locked -p retromount-filesystem-provider
python3 -B scripts/smoke_stage.py
python3 -B scripts/test_boundaries.py
python3 -B scripts/check_boundaries.py
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets --all-features -- -D warnings
git ls-files -z --cached --others --exclude-standard '*.md' | xargs -0 markdownlint-cli2
actionlint
git diff --check
```

The Linux-hosted Windows check used the installed Rust GNU target and Zig.

```sh
CC_x86_64_pc_windows_gnu='zig cc -target x86_64-windows-gnu' \
  AR_x86_64_pc_windows_gnu='zig ar' CRATE_CC_NO_DEFAULTS=1 \
  ZIG_GLOBAL_CACHE_DIR=/tmp/retromount-g1-zig-cache \
  cargo check --locked --offline -j 3 --workspace --all-targets --all-features --target x86_64-pc-windows-gnu
```

## Implementation locations and G2 obligations

Each row lists the changed files relative to the directory in the first column.

| Directory | Changed files | Responsibility |
| --- | --- | --- |
| Repository root | `Cargo.toml`, `Cargo.lock`, `.cargo/config.toml`, `.github/workflows/validate-rust.yml`, `CONTRIBUTING.md` | Workspace membership, locked builds, test concurrency, Linux gate and development installation. |
| `crates/filesystem-provider/` | `Cargo.toml`, `provider.json`, `src/main.rs` | Standalone provider, installed descriptor, recursive enumeration and namespace operations. |
| `crates/retromount-protocol/src/` | `native.rs`, `native/artifact.rs`, `native/contracts.rs`, `native/serving.rs`, `native/source.rs` | Shared native-path encoding, typed source operation, frames and serving dispatch. |
| `src/native/` | `admission.rs`, `bound_view.rs`, `mod.rs`, `process/dispatch.rs`, `resolution.rs`, `session.rs`, `source.rs` | Budgeted exchange, typed resolution, generation binding and namespace client. |
| `src/core/` | `normalizer.rs`, `source.rs`, `source_resolver.rs`, `source_resolver/namespace.rs`, `source_resolver/namespace/filesystem.rs`, `vfs_reader.rs`, `vfs_resolver.rs` | Native provenance and display, scoped member validation, checked content grants and reader integration. |
| `src/input/` | `basic_decoder.rs`, `basic_identifier.rs`, `cue_disc_decoder.rs`, `decoder_registry.rs`, `directory_source.rs`, `file_source.rs`, `sbi_sidecar.rs`, `source.rs`, `zip_source.rs` | File and directory cutover, referrer-scoped companion calls, display names and selected ZIP dispatch. |
| `src/` | `engine/components.rs`, `engine/pipeline.rs`, `main.rs`, `output/plugin_protocol_conversion.rs` | Composer policy, preparation ownership, CLI selection and IPC v1 locator conversion. |
| `crates/fixture-provider/src/` | `native.rs`, `native/serving.rs` | Independent source implementation and malformed-response modes. |
| `tests/` | `catalogue_composer.rs`, `filesystem_source.rs`, `native_providers.rs`, `native_providers/atomic.rs`, `native_providers/filesystem.rs`, `ps1_duckstation_integration.rs` | Fixture installation and OPL composition, parity, atomic failure, cancellation and scoped optical lookup. |
| `scripts/` | `dependency-inventory.toml`, `filesystem_source_gate.py`, `frozen_host_gate.py`, `smoke_stage.py`, `stage_dev.py` | Dependency boundary, five-bundle staging, discovery checks, frozen-host fixture and mounted reads. |
| `docs/` | `architecture/native-provider-protocol.md`, `roadmap/phase7-runtime-extensibility.md`, `roadmap/phase7g1-filesystem-source.md` | Wire contract, phase status and acceptance evidence. |

G2 must supply an archive-scoped root, decoded member identities, contained
relative lookup and literal sibling leaves with deterministic ambiguity
reporting. It must preserve stored random access, compressed replay, entry
bounds, CP437 spelling, empty extents and the archive's captured identity.
Adopting a provider-owned ZIP reader would require retaining its serving
generation and upstream archive through the final published lease. Keep the
current selected-ZIP dispatch and codec until that operation passes its own
removal, restoration and mounted-byte gates.
