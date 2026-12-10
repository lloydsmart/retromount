# Phase 7H2 cooked ISO decoding

The eighth production bundle, `retromount.cooked-iso`, interprets the full
original image under the effective media selected by the composer. It reports
metadata in a single exchange. The host validates the result and constructs
the canonical views over its admitted grant. The separate F2 logical ISO and
F3 CUE/BIN providers still own encoding. Neither the host nor the decoder
needs to scan a filesystem, reconstruct sectors or stage an intermediate image.

The checkout was clean. Fetched develop matched PR #257's merge commit
`31a06a1f2e41486fff775060414d449ea57d6d7d`. The locked H1 reference suite
passed all 452 tests including the 68 active native-provider tests. Both
hosted Windows checks for that PR succeeded.
[Issue #229](https://github.com/lloydsmart/retromount/issues/229) ·
[Windows PR check](https://github.com/lloydsmart/retromount/actions/runs/48513188779/job/149036408119) ·
[Windows push check](https://github.com/lloydsmart/retromount/actions/runs/48513181147/job/149036384819)

## Selection and protocol

| Qualified operation | Required input | Semantic output |
| --- | --- | --- |
| `retromount.cooked-iso/dvd` | `retromount.iso@1`, random access | `cooked_disc(dvd)`, logical sectors over the original |
| `retromount.cooked-iso/cd` | `retromount.iso@1`, random access | `cooked_disc(cd)`, logical sectors and one complete cooked track over the same original |

Both signatures use semantic major 1, `lossless`, `original_extent` and
`decode_cooked_disc`. A logical-sector view on its own cannot establish
media or require a CD track. The compound product makes media part of the
ordinary exact output match before runtime probing, ranking and pinning.
Basic products continue to require their existing `decode_original`
capability for original-extent adoption. Both capabilities use the bounded
metadata lane and prohibit callbacks.

Recognition, profile exclusion, explicit input context and effective media
follow H1. A filename hint can establish ISO without media. Inspect then
records `requires_media`. Forcing ISO without media fails context validation.
The provider never derives a carrier from a name, size, header or platform.
A selected operation failure terminates preparation with the qualified
binding and established identity. An independent provider can use the same
per-input preferences and pins as the basic decoder.
[Wire examples and validation](../architecture/native-provider-protocol.md#cooked-optical-decoder-requests)

## Reference and migrated behaviour

The reference run used patterned sectors without an ISO9660 filesystem.
The inspect comparison included loose and stored-ZIP images named
`Game (Disc 2).iso` and `Game (Disc 10).iso`, with an archive directory
prefix. It covered OPL and DuckStation profile defaults, explicit CD/PS1,
the general profile without media and an extensionless forced DVD.
IDs retain the full object name. Title extraction uses the final stem and
multi-disc suffix. Disc numbers 2 and 10 group under `Game` in numerical
order. The loose source retains its filesystem identity and the archive
member retains its original archive and entry identity. All seven successful
inspect snapshots matched H1 after stripping the decoder binding, PIDs and
generation numbers. The comparison included evidence, broker handle IDs,
original access, complete decoded structures, normalized games, the VFS
and encoder operation bindings. The four rejection probes retained the
expected stage and diagnostic meaning.

| Fixture | H1 semantics preserved by H2 |
| --- | --- |
| DVD, 6144-byte input | Three 2048-byte sectors, entire original, no tracks or native CHD |
| CD, same input | Same three logical sectors and one data track with MODE1/2048, zero source offset, one INDEX 01 at sector zero, logical and encoded handles equal to the original |
| CD/DVD auxiliary content | No SBI, subchannel, declared or file-backed pregap, or consumed companion sources |
| Extensionless forced ISO | Explicit input and DVD media accept the 2048-byte image as one sector |
| Empty or partial ISO | InvalidData with `must not be empty` or `whole 2048-byte sectors` |
| Deflated ISO | Unsupported with `does not provide efficient random access` |
| Multi-disc presentation | DuckStation preserves its disc folders, per-disc CUE/BIN sets and playlist. OPL retains its existing single-disc admission rule. |

## Original authority and failure isolation

The provider computes the count from a nonempty, sector-aligned offer. The
host checks the returned media, sector size, positive count and checked
product against the broker length. It validates offer zero, offset zero,
full length and unchanged random-access mode. Every successful CD track
has the same count, one correct index, number and format. The wire has one
backing for all views. The host supplies the original provenance and reader
from the admitted source. A provider cannot select an auxiliary locator or
supply an independent backing for one of the views.

The existing preparation owns provisional grants and checks used source,
intake and encoder generations before publication. Trace grants retire
with preparation. Each published open acquires an independent reader.
The stored-ZIP regression truncates the archive after preparation and
checks an existing reader and a new open. A separate DVD stays readable
until its loose source is replaced. The low-level `IsoDiscDecoder` API
delegates through recognition and native selection. For standalone callers
it admits the supplied object and publishes one original-backed grant.

## Independent implementations and installation faults

A fixture executable supplies its own operations and replies while the
official provider remains installed. Its CD and DVD results set the title
to `Independent`. The tests exercise preference, strict pins, wrong major,
wrong format, wrong media and missing probe capability. A DVD request skips
a preferred CD-only peer before launching it. Selected failures include
malformed JSON, invalid geometry or media, overflow, foreign offers,
shifted, partial and oversized extents, changed access, inline and remote
backings, malformed track indexes, counts, format, sidecars and process
termination. Cancellation gates a live exchange and checks settlement.
Process tests share the native suite's isolation lock and assert zero
leases, exports, application and management slots and charged bytes.

The H2 gate removes only `cooked-iso/` from its staged prefix. Both media
then report `MissingImplementation` at decoding. Explicit disablement gives
`NoEligibleImplementation`. A pin to an absent operation gives
`UnsatisfiedPin`. In all three states the no-media probe retains
`retromount.iso@1` and its hint. ROM, CUE and CHD control inputs still
prepare. Restoring the bundle selects the original CD and DVD operations.
The F2 gate independently removes the logical ISO encoder and exercises
failure at representation selection.

## Staged Linux mounts

All four H2 mounts used actual installed executables. The source bindings
were `retromount.filesystem/namespace` and `retromount.zip/namespace`.
The intake recognizers reported a generic file observation and an ISO
filename hint. Inspect established `retromount.iso@1`. In each independent
inspect process the cooked decoder served on generation 3 and the encoder
on generation 4, both under protocol 2.

| Sources mounted separately | Decoder | Encoder | Exact mounted files and byte lengths |
| --- | --- | --- | --- |
| Loose and stored ZIP, PS2 DVD | `retromount.cooked-iso/dvd` | `retromount.logical-iso/iso` | `DVD/Game.iso` (8192), plus the empty `CD/` directory |
| Loose and stored ZIP, PS1 CD | `retromount.cooked-iso/cd` | `retromount.cue-bin/set` | `PS1/Game/Game (Disc 1).cue` (87) and `PS1/Game/Game (Disc 1) (Track 01).bin` (8192) |

The complete BIN and ISO matched `(29*i + 7) % 251`. The CUE referred to
the published BIN, declared TRACK 01 MODE1/2048 and INDEX 01 00:00:00, and
ended with LF. Two open descriptors per file were checked against all bytes,
repeated non-contiguous and unaligned offsets, crossing the last byte,
exact EOF and beyond EOF. The mount had zero serving children at read time.
Each unmount exited cleanly, reaped its process group and reported zero
leases, exports, slots, bytes and generations. The first H2 gate run exposed
the existing empty OPL `CD/` directory. The gate now verifies that directory
as part of the exact mounted tree.
[Staged H2 gate](../../scripts/cooked_iso_gate.py)

## Production cutover audit

The shared composer passes effective media to typed intake. Preview,
inspect, configured views and mount preparation use the same resolver,
session and installed decoder. Inspect records its native binding. The
default registry contains CUE and CHD only. The former ISO module exposes
the delegating low-level facade. The encoder view contracts, normalizer,
catalogue definitions, discovery roots and executable trust checks carry
forward. ZIP belongs to its independently built container provider. The host
still has the H4 CHD codec exception. Development staging installs eight
production bundles and one disabled fixture. Release packaging belongs to 7I.

## Acceptance matrix

| #229 and per-operation cutover obligation | Executable evidence |
| --- | --- |
| Compare H1 and H2 logical geometry, naming, original data, provenance, grouping and presentations | `iso_opl_integration`, `ps1_duckstation_integration`, `zip_live_content_integration`, `basic_files` multi-disc playlist and the staged H2 exact-path/byte checks |
| Apply explicit context and defaults on every entry point, preserve exclusion and missing-media outcomes | `catalogue_composer`, `basic_files`, staging smoke and H2 removal probes |
| Require the negotiated media product, access and exact identity before preferences or pins | `original_extent_decoders_require_the_matching_capability_and_product` and `intake::cooked_disc::media_and_identity_qualify_before_preference_and_pin` |
| Reject empty/partial geometry and replay-backed input | `geometry_is_checked_without_reading_the_image`, `rejects_invalid_iso_geometry`, compressed ZIP regression and H2 live gate |
| Independently implement both products and validate backing, overflow, track and auxiliary claims | `intake::cooked_disc::independent_replies_must_describe_one_complete_admitted_disc` |
| Fail selected implementation, cancel and release all reservations, revalidate before publication | `intake::cooked_disc` process tests and D3 runtime gate |
| Publish the original checked bytes, independent opens and post-exit reads | `published_optical_views_keep_only_their_checked_original_source`, compatibility facade tests and the four H2 live mounts |
| Remove or disable the operation, fail at its own stage, restore both media and compare other families | H2 isolated-install gate and the independent F2 encoder-removal gate |
| Build and stage independently, retain all previous gates and enforce dependency boundaries | `stage_dev.py`, `smoke_stage.py`, `test_boundaries.py`, `check_boundaries.py`, locked workspace and native-provider suites |

## Obligations for H3 and H4

Both migrations inherit established typed identity, pre-ranking product
eligibility, checked geometry and backing authority, source provenance and
stability, atomic publication and independent post-preparation reads. H3
also needs the scoped source namespace, relative BIN and SBI lookup, track
ranges, both pregap forms, index ordering, consumed companions and strict
logical-projection admission before grouping. H4 must bind the verified
original CHD and preserve its actual logical or track view, subchannels and
SBI. A codec that serves derived bytes will need to retain its live reader
and upstream grants. H2 needs only the original offer.

## Reproduction

From the checkout, run these commands sequentially. The live gates require a
Linux FUSE device and an unmount helper. The Python gates create fresh
installation prefixes. Development staging builds the host and each provider
as individual Cargo packages.

```sh
python3 -B scripts/stage_dev.py --cargo-provider
cargo build --locked -p retromount-fixture-provider
cargo test --locked --workspace --all-features
cargo test --locked --test native_providers
cargo test --locked --test native_providers brokered::persistent_gate::live_fuse_persistent_readers -- --ignored --exact --nocapture
python3 -B scripts/frozen_host_gate.py
python3 -B scripts/basic_provider_gate.py
python3 -B scripts/logical_iso_gate.py
python3 -B scripts/cue_bin_gate.py
python3 -B scripts/native_chd_gate.py
python3 -B scripts/filesystem_source_gate.py
python3 -B scripts/zip_container_gate.py
python3 -B scripts/intake_gate.py
python3 -B scripts/cooked_iso_gate.py
python3 -B scripts/smoke_stage.py
python3 -B scripts/test_boundaries.py
python3 -B scripts/check_boundaries.py
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets --all-features -- -D warnings
git ls-files -z --cached --others --exclude-standard '*.md' | xargs -0 markdownlint-cli2
actionlint
git diff --check
```

The cross checks require the Windows GNU target and linker.

```sh
cargo check --locked --offline --workspace --all-targets --all-features --target x86_64-pc-windows-gnu
cargo test --no-run --locked --offline -p retromount-cooked-iso-provider -p retromount-protocol --target x86_64-pc-windows-gnu
```

## Validation results

The locked Linux workspace passed 457 tests, including all 72 active
native-provider integration tests. The one ignored test was the D3 FUSE
gate, which passed separately. All ten live gates passed sequentially.
D3 completed both rounds including reads above 4 GiB. E4 preserved the
frozen host SHA-256
`a06ae4c5817cad1e7b279c5e78121e91751031085683cb85353cf05fa29945be`
through recovery. F2 separately removed and disabled its encoder, then
mounted 8192 DVD bytes and 4096 CD bytes after restoration. The H2
mount results above were obtained with all eight production bundles
independently staged. All nine dependency-boundary tests and the resolved
production graph audit passed.

During migration, the low-level compatibility tests exposed the distinction
between an enumerated object and a broker-admitted object. The facade now
performs standalone admission and its test opens the resulting disc after
return. One H1 regression expected the retired ISO operation in its error.
It now asserts the native CD operation and the same established identity.
Production budgets, deadlines and negotiation limits stayed at their H1
values throughout validation.

The separate native-provider target passed all 72 active tests. Staging
smoke verified every production operation, the disabled test-only bundle,
the four presentations and the IPC v1 fixture. Rust formatting, strict
workspace Clippy, Markdown lint, actionlint and the whitespace check passed.
The following CI step runs H2 in addition to the previous nine live gates.
[Mandatory Linux gate](../../.github/workflows/validate-rust.yml)

### Windows validation

Windows PowerShell's `Get-Command cargo` returned `CommandNotFoundException`.
The Linux host had the GNU Windows Rust target but lacked
`x86_64-w64-mingw32-gcc`. Unpacking the Ubuntu MinGW GCC 13.2 POSIX,
binutils, import libraries and headers into a temporary directory supplied
the missing compiler. The locked Windows workspace check then passed for
all targets and features. The host, all provider binaries, protocol and
cooked-provider test binaries, and the OPL, DuckStation and ZIP optical
integration test binaries linked for `x86_64-pc-windows-gnu`.

The cooked-provider geometry unit test passed under native Windows
PowerShell. The separate protocol executable produced no test summary
before the 90-second outer PowerShell invocation timed out. A fresh Windows
temporary installation contained all eight Windows provider bundles and the
standard catalogue. The OPL harness started three tests and stopped during
`prepares_a_mount_session_for_a_filesystem_iso`. Its Windows crash dump
recorded exception `0xc0000005`. The cause remains unresolved. PowerShell
refused to launch both the DuckStation and ZIP optical harnesses with
`Access is denied` and `NativeCommandFailed`. The three PowerShell invocations
returned exit codes 5, 1 and 1 to WSL. Full native Windows confirmation
remains with the hosted job when the owner publishes the branch.
