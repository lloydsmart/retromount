# Phase 7F1 basic file and playlist encoder

The four original-source operations and M3U now run in the independently
built `retromount-basic-provider` executable. The reference checkout was
clean and `origin/develop` was the expected
`84c62a72b18820b605a56b10608450abca85808a` after fetch. Its 407 workspace
tests passed before cutover. The comparison below uses the same presentations
and byte fixtures on both sides. [Issue #222](https://github.com/lloydsmart/retromount/issues/222)
and the [per-operation cutover rule](phase7-runtime-extensibility.md#cutover-rule-for-every-migrated-operation)
define acceptance.

## Installed identity and signatures

The descriptor declares provider **`retromount.basic`**, version `0.1.0`,
protocol 2, semantic major 1. Each signature produces one file with the
reserved primary role. The descriptor permits a zero-length input and
declares sequential as its minimum input access. The representation's
live-file obligation further requires replay or efficient random access
for a nonempty original. Each row is independently resolvable.

| Qualified operation | Actual input view | Representation | Required runtime operations |
| --- | --- | --- | --- |
| `retromount.basic/source-bytes` | Bytes | `retromount.source-bytes@1` | `render_file` |
| `retromount.basic/source-rom` | Bytes | `retromount.source-rom@1` | `render_file` |
| `retromount.basic/source-disc` | Bytes | `retromount.source-disc@1` | `render_file` |
| `retromount.basic/source-text` | Bytes | `retromount.source-text@1` | `render_file` |
| `retromount.basic/m3u` | OrderedPrimaries | `retromount.m3u@1` | `render_file`, `inline_utf8` |

The development prefix installs the executable and descriptor in
`lib/retromount/providers/basic-files/`. The host discovers them through
the same inventory as third-party bundles. Provider ID, bundle name and
executable name are independent. The fixture bundle has `test_only: true`.
Standard presentation documents continue to request their existing contracts.
Inspect JSON records the selected operation, generation, PID, protocol and
limits in `native_bindings`, keyed by allocated primary path.

## Before-and-after results

| Input and entry point | Output verified on the reference and native paths |
| --- | --- |
| Directory, stored ZIP and deflated ZIP through flat preparation | `Data.odd` matched all 8,197 fixture bytes, `Game.nes` matched its 1,108-byte ROM extent, `README.txt` contained the five bytes `text\n`, and `Empty.dat` had length zero. Two opens supported alternating offset reads, repeated offsets, unaligned reads, tail crossing and EOF. The directory and stored grants provided efficient random access. Deflate provided replay. |
| Nested deflated ZIP through grouped preparation | `nested/Data.weird`, `nested/README.nfo` and `nes/Game/Game.nes` retained their exact payloads. The same archive produced three leaves in flat. |
| Game without parts, single disc, duplicate titles and duplicate disc numbers | The partless game published `Empty` with the eight bytes `no parts`. The single-disc game published the three bytes `ten` under `Title (Disc 10).cue (1)` in flat and `ps1/Title (1)/Title (Disc 10).cue` in grouped. The backing fixture has an unpublished tail. |
| Multi-disc flat and grouped | The first disc numbered 2 contained `first two`, the second contained `next two`, and disc 10 contained `ten`. Both layouts emitted the exact playlist below. Grouped placed it in `ps1/Title/`. |
| Custom translated layout across directories | The playlist bytes were `../Media/Example (Disc 2).cue\n../Media/Example (Disc 10).cue\n`. DuckStation regressions also followed allocated CUE/BIN and native CHD set primaries. |

In the following byte string, each `\n` denotes one LF. There is a final
LF and no header, BOM or carriage return.

```text
Title (Disc 2).cue\nTitle (Disc 2).cue (1)\nTitle (Disc 10).cue\n
```

The compiler determines the occurrence, final name and relative reference.
The provider writes the strings in the supplied order. A source disc whose
display name ends in `.cue` still publishes its admitted source bytes. The
live fixture exposed two 6,144-byte ISO inputs under those display names.

### A playlist that exceeded binary inline framing

The reference host accepted 80 ISO parts with a common 190-byte title. The
allocated paths used 16,311 bytes and the final M3U used 16,391 bytes.
The first native byte-array implementation failed this same preparation.
It exceeded the 16 KiB inline limit, and decimal JSON byte arrays also
expanded the wire payload. The reference and migrated output had SHA-256
`b1055cd409a18ea23512f0d323579343192914c42dd4fd1e932545220cdb0bf6`.

The optional `inline_utf8` feature carries the provider's finished file
contents as one JSON string. The host checks support in the operation,
probe and serving handshake. It allows the larger control envelope only
for that negotiated render. The path budget remains 16 KiB and the list
limit remains 256. The UTF-8 file can therefore contain up to 16,640 bytes,
including LF for every path. The 64 KiB negotiated frame covers JSON escaping.
The dispatcher's existing admission charge already includes 64 KiB control
buffers per lane. Ordinary render requests retain the 32 KiB frame and
16 KiB binary-inline budgets. [Wire specification](../architecture/native-provider-protocol.md#structured-file-and-complete-set-rendering)

## Broker authority and cutover

The native renderer receives one indexed offer for an original file. Its
reply selects offer zero at offset zero for the exact length. The catalogue
property `primary_is_input` applies to byte-input file definitions. The
resolver rejects a reader-export implementation for this obligation, and
the host verifies the actual slice before adoption. A prefix, a different
offer or generated bytes fail preparation. A selected independent provider's
invalid answer failed even with the production provider available. The
provider never receives a source path, opens a backing object or reads the
image into a temporary file.

Each published source file owns a read-only broker grant to its slice.
The grant retains the underlying source factory or serving dependency.
Each open acquires a separate lease. The M3U owns independent inline bytes.
The acceptance checks read both output types after the encoder had exited.
D3 also read a remote backing past 4 GiB through the production flat
presentation and released every lease and export after unmount.

`src/output/basic_encoder.rs` and its default factory registration were
removed. The five capability translations in the old adapter registry
are now explicitly IPC v1 only. The default in-process registry contains
`logical-disc-iso`, `cue-bin` and `chd-passthrough`. A test-only IPC v1
client supplies historical prebuilt-plan tests with an explicit encoder.
The low-level legacy materializer accepts its explicit encoders and remaining
migration factories. Production flat, grouped, configured views, translated
v1 presentation documents, inspect, preview and mount use typed resolution.
The explicit v1 plugin workflow retains its locator-binding and inline
response semantics. The build graph had no basic-format codec dependency
to remove.

## Staged selection, removal and restoration

The F1 gate ran the installed host in a temporary directory outside the
checkout with isolated user data. It moved the bundle out of discovery,
restored it, disabled its stable provider ID, then prepared each output
with the provider enabled. Every missing case identified its own
representation major and returned `MissingImplementation`. Disablement
returned `NoEligibleImplementation`. Installing the fixture as an explicit
IPC v1 bytes-only encoder produced its `B5 fixture` marker while ROM, text,
disc and M3U still failed for their own contracts.

| Restored primary | Binding reported by the staged host |
| --- | --- |
| `data.odd` | `retromount.basic/source-bytes` |
| `Game.nes` | `retromount.basic/source-rom` |
| `Readme.txt` | `retromount.basic/source-text` |
| `Album (Disc 2).cue` | `retromount.basic/source-disc` |
| `PS1/Album/Album.m3u` | `retromount.basic/m3u` |

The live flat mount matched both 6,144-byte source files and the 39-byte
playlist `Album (Disc 2).cue\nAlbum (Disc 10).cue\n`. The gate checked
the complete namespace, length, full bytes and independent descriptor
reads after publication. The mounted host had no encoder child. It
unmounted cleanly.

E4 installed the production bundle for its outer `Library/Lists/Listen.m3u`.
The independently installed Rust and Python implementations still supplied
the previously unknown set. Five live mounts, one atomic rejection and
recovery passed. All 23 digest checkpoints recorded the same staged host
SHA-256, `3dac1638660736747fa62f415e26f08b3d780d11bad58ef093b64719c1a4244f`.

## Acceptance matrix

| #222 or cutover requirement | Executable evidence |
| --- | --- |
| Cutover 1, file and access parity | `basic_files_preserve_extent_authority_and_independent_offset_reads`, `nested_replay_zip_exact_original_names_and_bytes`, `standard_flat_grouped_compare_every_file_extent_name_and_playlist_byte` |
| Cutover 1, order, conflicts, relative paths and set primaries | The flat/grouped parity test, `translated_custom_rules_render_ordered_relative_references_and_reject_ambiguity`, `presents_multi_disc_ps1_as_ordered_cue_bin_sets_and_relative_m3u` and E4's outer playlist |
| Valid large playlists, bounded negotiation | `playlist_preserves_the_full_pre_cutover_path_budget_and_lf_bytes`, `ordered_primary_wire_limits_include_every_separator` |
| Cutover 2, real negotiation and installed rendering | `scripts/basic_provider_gate.py`, `scripts/smoke_stage.py`, `standard_references_across_preview_inspect_configured_and_mount` |
| Cutover 2, authority and cleanup | `original_byte_contract_rejects_partial_foreign_and_generated_primaries`, the source-file read test, the live basic gate and D3 |
| Cutover 3, registration removal, isolated removal and disablement | The five removal and five disablement preparations in `scripts/basic_provider_gate.py`, plus its bytes-only IPC v1 run |
| Actual view, extent and access eligibility | `native_source_contracts_reject_logical_and_nonempty_sequential_inputs` checks the production candidate's `View` and `Access` rejections and admits an empty sequential extent |
| Selection, strict pins and terminal failure | `native_providers/typed.rs`, `original_byte_contract_rejects_partial_foreign_and_generated_primaries`, E4 preference, pin, malformed result and recovery |
| Cutover 4, restoration and independent build | The F1 gate's five restored bindings, independent Cargo builds in staging, both dependency checks and the complete workspace suite |

## Changed files and validation

| Area | Files |
| --- | --- |
| Production executable and contracts | `crates/basic-provider/{Cargo.toml,provider.json,src/main.rs}`, workspace `Cargo.toml` and `Cargo.lock`, `catalog/representations/source-{bytes,disc,rom,text}.json` |
| Native authority, negotiation and trace | `crates/retromount-protocol/src/native/{artifact,contracts}.rs`, `src/native/{bound_view,catalogue,discovery,render,resolution}.rs`, `src/native/process/dispatch.rs`, `src/engine/pipeline.rs` |
| Cutover and reference tests | `src/output/{basic_encoder,encoder_registry,materialize,mod}.rs`, `src/output/v2/{adapters,standard_tests}.rs`, `tests/support/basic_v1.rs`, `tests/{artifact_set_validation,content_publication,presentation_compile_flat,ps1_duckstation_integration}.rs` |
| Real-process evidence and fixtures | `tests/{basic_files,catalogue_composer,native_providers}.rs`, `tests/native_providers/{atomic,brokered}.rs`, `crates/fixture-provider/src/native/artifact.rs`, process-budget test isolation in `src/native/process.rs` |
| Development installation, build and checks | `.cargo/config.toml`, `justfile`, `.github/workflows/validate-rust.yml`, `scripts/{stage_dev,smoke_stage,basic_provider_gate,frozen_host_gate,check_boundaries,test_boundaries}.py`, `scripts/dependency-inventory.toml` |
| Documentation | `README.md`, `CONTRIBUTING.md`, native provider protocol, Phase 7 roadmap and this report |

Run these commands from the workspace on Linux. The three live gates
require access to the host FUSE device and its unmount helper.

```sh
python3 -B scripts/stage_dev.py --cargo-provider
cargo test --locked --workspace --all-features
cargo test --locked --test native_providers \
  brokered::persistent_gate::live_fuse_persistent_readers -- --ignored --exact --nocapture
python3 -B scripts/frozen_host_gate.py
python3 -B scripts/basic_provider_gate.py
python3 -B scripts/smoke_stage.py
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets --all-features -- -D warnings
python3 -B scripts/test_boundaries.py
python3 -B scripts/check_boundaries.py
git ls-files -z --cached --others --exclude-standard '*.md' | xargs -0 markdownlint-cli2
actionlint
git diff --check
```

| Local validation | Result |
| --- | --- |
| Locked workspace, all features | 408 passed, zero failed. This includes the flat/grouped, optical, typed resolution, atomic publication, native subprocess, literal wire and IPC v1 suites. |
| D3 live Linux FUSE | The separately invoked device test passed. Both rounds ended with zero charged bytes, slots, leases, exports and children. |
| E4 and F1 staged gates | Five E4 mounts, one E4 rollback and one F1 mount passed. All restored bindings and exact byte checks passed. |
| Staged smoke | File modes and inventory, standard presentation aliases/IDs/files, preview, configured view, native verification and the v1 byte marker passed outside the checkout. |
| Build and boundaries | Standalone host and provider builds passed. Seven graph tests and the all-target normal/build dependency audit passed. |
| Lint and whitespace | Formatting, strict workspace Clippy, Markdown lint (53 files), actionlint 1.7.12 and `git diff --check` passed. Cargo emitted the pre-existing redundant-homepage manifest warning. |

A repeat Linux run observed a reaped fixture child whose monitor thread
was still listed in `/proc/self/task`. The teardown test still checks the
fixture lock and child PID immediately. It now allows up to one second
for the monitor entry to disappear.

## Remaining limits and integration obligations

Native Windows Cargo reached the build-script execution step in a fresh
Windows temporary target directory. Windows returned access denied
(OS error 5) before the tests ran. The hosted Windows job stages its own
production bundle before running the suite. Hosted results require a push.

F2 owns logical ISO projection. F3 owns generated CUE/BIN sets. F4 owns
native CHD and SBI passthrough. Their adapters still participate in normal
resolution. F3 and F4 must preserve allocated set primaries for the native
M3U operation and pass the existing optical and cross-directory playlist
tests at cutover. Phase 7I owns release distribution. Development runs use
the staged provider root configured by Cargo.
