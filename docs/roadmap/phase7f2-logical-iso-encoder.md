# Phase 7F2 logical ISO encoder

The rejection timing below records F2. H4a retains structural admission
and validates raw payloads during positioned reads.
[Current logical-sector contract](phase7h4a-optical-semantic-parity.md)

OPL now resolves `retromount.logical-iso@1` to an independently installed
encoder. The host still recognizes, decodes and projects optical input.
The encoder receives the admitted logical extent and returns one slice.
The host publishes that slice and can release the encoder before the first
mounted open. This implements [issue #223](https://github.com/lloydsmart/retromount/issues/223)
and the [per-operation cutover rule](phase7-runtime-extensibility.md#cutover-rule-for-every-migrated-operation).

## Installed operation

| Property | Value |
| --- | --- |
| Bundle | `lib/retromount/providers/logical-iso/` |
| Executable | `retromount-logical-iso-provider` |
| Provider and qualified operation | `retromount.logical-iso`, `retromount.logical-iso/iso` |
| Input | Canonical semantic major 1, `logical_sectors`, sector size 2048, minimum length 2048, efficient random access |
| Output | One lossless file for `retromount.logical-iso@1`, using the reserved primary name and role |
| Negotiation | Protocol 2, `render_file`, one in-flight request |
| Implementation dependencies | Public protocol crate and JSON serialization |

The explicit Cargo development root and the development prefix both stage
the logical ISO and basic-file bundles. Removing either bundle leaves the
other installed. The fixture remains test-only. The OPL document and intake
profile retain the PS2, media, single-disc and pre-grouping rules.

## Reference and migrated reads

The clean, fetched reference was `39b4510e29a857d12ad83dc73782f0d107b10f27`.
All 408 workspace tests passed there. Before switching the implementation,
the optical integration tests also compared complete fixture bytes and two
opens. The same assertions ran against the native operation. Each row below
specifies every expected logical byte. The variable `i` is the zero-based
byte offset. All sectors contain 2048 logical bytes.

| Input | Allocated path | Sectors / bytes | Complete expected contents |
| --- | --- | ---: | --- |
| DVD CHD v5, two uncompressed hunks | `DVD/Test Game.iso` | 4 / 8192 | `(17*i + 3) % 251` |
| Cooked ISO, default DVD | `DVD/Test Game.iso` | 4 / 8192 | `(29*i + 7) % 251` |
| Cooked ISO, explicit CD | `CD/Game.iso` | 2 / 4096 | Every byte `0x6c` |
| Single-track MODE1/2048 CUE/BIN | `CD/Cooked.iso` | 2 / 4096 | `i % 241` |
| Single-track MODE1/2352 CUE/BIN | `CD/Game.iso` | 2 / 4096 | First sector `0x31`, second `0x42` |
| Stored ZIP containing raw CUE/BIN | `CD/Game.iso` | 1 / 2048 | Every byte `0x71` |
| Stored ZIP containing the DVD CHD | `DVD/Test Game.iso` | 4 / 8192 | `(17*i + 3) % 251` after resolving the ZIP member and decoding both hunks |
| Stored ZIP containing cooked ISO | `DVD/Test Game.iso` | 3 / 6144 | `(31*i + 5) % 251` |
| Single-track MODE2/2352 Form 1 | `CD/XA.iso` | 1 / 2048 | Every byte `0x73` |

The shared oracle reads the whole file, then alternates 19-byte reads at
2043, 7, 2047, five bytes before the end, 2043 again, EOF and nine bytes
past EOF. The CHD test also crosses a hunk boundary and reads in reverse
offset order. Its truncation test populates the hunk cache, shortens the
underlying file, then checks stability, the existing open and a fresh open.

| Rejected fixture | Stage and diagnostic checked |
| --- | --- |
| Empty or fractional cooked ISO | ISO decoding, `InvalidData`, `must not be empty` or `whole 2048-byte sectors` |
| Non-DVD metadata, parent CHD, malformed header | CHD decoding, `Unsupported` for DVD media or parent/delta, `InvalidData` for failure to open CHD |
| Deflated ISO or BIN member | Input/decoder access check, `Unsupported`, efficient random access required |
| Mixed mode, audio, MODE2 Form 2 or multiple data tracks | CUE decoding under the OPL intake profile, `Unsupported`, required lossless 2048-byte ISO projection |
| INDEX 01 at the end of the file-backed pregap, or a partial BIN sector | CUE range validation, `InvalidData`, invalid source range or sector alignment |
| Invalid second disc beside a valid first disc | Optical admission rejects the second disc before grouping can exclude the game, including with a renamed OPL document |

## Geometry, publication and ownership

`BoundInput::Disc` derives facts from the logical reader's broker grant.
The host rejects zero geometry, multiplication overflow and any difference
between sector size times sector count and grant length. The representation
definition fixes the sector size. Neither a filename nor an offer of bytes,
tracks or original CHD can supply the requested canonical view.

A `primary_is_input` file definition can now name a single logical-sector
view. For that view the resolver requires efficient random access on the
actual grant, even when another implementation advertises sequential
input. A byte-view definition keeps its existing replay and empty-file
behaviour. The catalogue and renderer apply this rule by canonical view
and obligation. They use no production provider or representation IDs.

The renderer receives the typed sector size and the authoritative offer
length. The canonical sector count stays on the host. The renderer checks
the operation, view, reservation, extent count, content role, mode, alignment
and length. Its reply contains the reserved primary
and `Slice { offer: 0, offset: 0, length: offer.length }`. The host checks
the returned member against the full grant, derives the slice and checks
its actual mode before adoption. An independent provider's lossless
advertisement cannot authorize inline replacement bytes, a shorter prefix,
a nonzero offset or another offer. Failure after selection aborts preparation.

The adopted read-only grant retains the actual backing factory, including
the CHD hunk reader or raw-sector projection and its source. Each open owns
a separate lease. The wire exchange carries extent metadata and creates
zero exports. The existing broker also retains serving dependencies when a
slice has a remote backing. No image-sized transfer or intermediate file
is involved. [Native rendering and ownership](../architecture/native-provider-protocol.md#structured-file-and-complete-set-rendering)

## Cutover and live mount

The production logical ISO module, its default registry entry and the
logical ISO migration adapter were removed. The historical encoder in
`tests/support/reference_iso.rs` is linked only into the frozen compiler
test. The low-level legacy materializer now rejects a logical ISO plan with
its default registry. Explicit IPC v1 and the CUE/BIN and native CHD
adapters remain available. The legacy publication rollback tests now use a
live CUE/BIN set member to exercise adoption with an oversized or failed
backing. CHD and ZIP dependencies still serve input roles.

The staged gate runs the installed host outside the checkout with isolated
user data. With the logical ISO bundle removed, OPL reports
`MissingImplementation` for `retromount.logical-iso@1`. With the bundle
installed and explicitly disabled it reports `NoEligibleImplementation`.
The staged basic provider resolves `probe.dat` to
`retromount.basic/source-bytes` in all three states.

Restoration selects `retromount.logical-iso/iso` for both
`DVD/Test Game.iso` and `CD/Game.iso` in inspect JSON. The FUSE gate
checks the whole mounted namespace and both descriptor lengths, then makes
17-byte reads at 2043, three bytes before EOF, 7, 2047, 2043, EOF and five
bytes past EOF. The raw CD read at 2043 contains five `0x31` bytes followed
by twelve `0x42` bytes. Each tail read returns three bytes and both EOF
reads return zero. Both descriptors subsequently read the complete expected
8192-byte DVD or 4096-byte CD. The gate checks that every host thread has
zero children before reading, then unmounts and checks host and process-group
exit.

## Acceptance matrix

| Issue or cutover requirement | Executable evidence |
| --- | --- |
| #223 and cutover 1, optical byte and layout parity | `chd_opl_integration`, `iso_opl_integration`, `ps2_cd_opl_integration`, `zip_live_content_integration` and their shared `assert_iso` |
| Optical admission before grouping | `projection_is_required_before_grouping_even_with_a_renamed_document`, `opl_validates_mode2_audio_and_pregap_before_emission`, CUE and CHD decoder suites |
| Bound geometry, eligibility and access | `complete_sector_primary_requires_valid_geometry_and_an_efficient_grant`, `complete_input_files_require_one_byte_or_logical_view`, `native_source_contracts_reject_logical_and_nonempty_sequential_inputs` |
| Checked result, independent implementation, preference and pin | `renderer_accepts_only_one_complete_random_access_logical_offer`, `independently_selected_iso_must_return_only_the_entire_logical_extent`, `independent_document_profile_context_config_paths_and_trust` |
| Cutover 2, negotiated selection, reads and cleanup | `scripts/logical_iso_gate.py`, `cached_chd_hunks_and_future_opens_reject_a_truncated_backing`, D3 persistent-reader gate |
| Cutover 3, removal and disablement | `legacy_registry_has_no_logical_iso_fallback` and both missing-implementation checks in the F2 gate |
| Cutover 4, restoration and independent installation | F2 restored mount, staged smoke inventory, independent Cargo builds and both dependency checks |

## Changed files and reproduction

| Area | Files |
| --- | --- |
| Provider and packaging | `crates/logical-iso-provider/{Cargo.toml,provider.json,src/main.rs}`, root `Cargo.toml` and `Cargo.lock` |
| Representation and authority | `catalog/representations/logical-iso.json`, `src/native/{catalogue,render,resolution}.rs` |
| Production cutover | `src/output/{logical_disc_iso_encoder,encoder_registry,materialize,mod}.rs`, `src/output/v2/adapters.rs` |
| Parity and rollback | Optical integration suites listed above, `tests/{catalogue_composer,content_publication,legacy_compiler_reference,typed_catalogue}.rs`, `tests/support/{logical_iso,publication_track,reference_iso}.rs` |
| Independent implementation tests | `crates/fixture-provider/src/native/artifact.rs`, `tests/native_providers.rs`, `tests/native_providers/{brokered,typed,logical_iso}.rs` |
| Developer installation and gates | `scripts/{stage_dev,smoke_stage,basic_provider_gate,logical_iso_gate,check_boundaries,test_boundaries}.py`, `scripts/dependency-inventory.toml`, `justfile`, `.github/workflows/validate-rust.yml` |
| Documentation | README, CONTRIBUTING, presentation guide, native provider protocol, Phase 7 roadmap and this report |

Run from the workspace. The four live gates require Linux, FUSE and an
unmount helper. The staged build scripts invoke Cargo separately for the
host, each production executable and the fixture.

```sh
python3 -B scripts/stage_dev.py --cargo-provider
cargo test --locked --test chd_opl_integration --test iso_opl_integration \
  --test ps2_cd_opl_integration --test zip_live_content_integration
cargo test --locked --test native_providers typed::logical_iso
cargo test --locked --workspace --all-features
cargo test --locked --test native_providers \
  brokered::persistent_gate::live_fuse_persistent_readers -- --ignored --exact --nocapture
python3 -B scripts/frozen_host_gate.py
python3 -B scripts/basic_provider_gate.py
python3 -B scripts/logical_iso_gate.py
python3 -B scripts/smoke_stage.py
python3 -B scripts/test_boundaries.py
python3 -B scripts/check_boundaries.py
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets --all-features -- -D warnings
git ls-files -z --cached --others --exclude-standard '*.md' | xargs -0 markdownlint-cli2
actionlint .github/workflows/validate-rust.yml
git diff --check
```

To repeat the optical comparison, copy just the four integration tests
and their shared byte oracle into a disposable copy of the reference
tree. Both checkouts then run identical assertions against their own host
and installation.

```bash
reference=$(mktemp -d)
git archive 39b4510e29a857d12ad83dc73782f0d107b10f27 | tar -x -C "$reference"
cp tests/{chd_opl,iso_opl,ps2_cd_opl,zip_live_content}_integration.rs "$reference/tests/"
cp tests/support/logical_iso.rs "$reference/tests/support/"
(
  cd "$reference"
  python3 -B scripts/stage_dev.py --cargo-provider
  cargo test --locked --test chd_opl_integration --test iso_opl_integration \
    --test ps2_cd_opl_integration --test zip_live_content_integration
)
```

## Local validation

| Check | Observed result |
| --- | --- |
| Locked workspace | 415 passed, zero failed. The single ignored device test passed in the separate D3 run. Coverage includes the complete optical, flat/grouped, custom presentation, IPC v1 and native provider suites. |
| Reference and migrated parity | All 19 optical integration tests passed on both the reference checkout and the migrated host using the same four test files. |
| D3 live FUSE | Two mount rounds passed. Each unmount left zero leases, exports, slots, charged bytes and child processes. |
| E4 frozen host | Five mounts, atomic rejection and recovery passed. All 23 digest checkpoints reported `bb19f74a69bad7da6374e41926197cd088e4887bfafc42518410473ff4f85d83`. |
| F1 staged production gate | Removal, disablement, IPC v1 bytes-only checks and restoration passed. Both mounted 6144-byte disc files and the 39-byte playlist matched. |
| F2 staged production gate | Both restored paths bound to the installed native ISO operation. All mounted bytes, descriptor lengths, offset reads, encoder-exit and unmount checks passed. |
| Distribution and dependency checks | Independent host and provider builds passed. The staged smoke test verified the two production bundles and the test fixture, presentation aliases, configured view and v1 marker. Eight dependency regression tests and the all-target normal/build graph audit passed. |
| Lint | Rust formatting, strict workspace Clippy, Markdown lint across 54 files, actionlint 1.7.12 across all nine workflows and `git diff --check` passed. Cargo also emitted the existing redundant-homepage manifest warning. |

During overlapping builds, the existing malformed-peer test exceeded its
200 ms export deadline and a probe observed `Text file busy`. The complete
workspace suite passed on rerun after the builds finished, with the original
test deadlines.

The device gates ran with access to the Linux host's FUSE device. A
sandbox-only F2 attempt reached successful restoration before the mount
reported that `/dev/fuse` was absent.

Native Windows staging reached Cargo in a fresh Windows temporary target.
Windows denied execution of the `proc-macro2 v1.0.106`, `quote v1.0.45`
and `rustversion v1.0.22` build scripts with `Access is denied. (os error 5)`.
The native Windows tests therefore remain for the hosted Windows job.
Final release packaging belongs to Phase 7I.
