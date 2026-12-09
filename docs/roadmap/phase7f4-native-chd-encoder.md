# Phase 7F4 native CHD encoder

All four first-party encoder families now run in installed executables. The
last cutover moves the validated native CHD and its optional SBI to one
structured render. DuckStation's catalogue, the input decoders and the
normalizer retain their existing contracts. The reference is the F3 merge
at `0f6fea052a06e71412725325d9ba2188cfa2cc40`, which matched fetched
`origin/develop` on 9 December 2026.
[Issue #225](https://github.com/lloydsmart/retromount/issues/225) ·
[Per-operation cutover rule](phase7-runtime-extensibility.md#cutover-rule-for-every-migrated-operation)

## Installed operation

| Field | Value |
| --- | --- |
| Bundle | `lib/retromount/providers/native-chd/` |
| Executable | `retromount-native-chd-provider` |
| Qualified operation | `retromount.native-chd/set` |
| Contract | `retromount.native-chd@1`, atomic set |
| Protocol and canonical semantic major | 2 and 1 |
| Input | `native_chd`, optional SBI, replay aggregate minimum |
| Guarantees | Lossless, preserve SBI, preserve subchannel |
| Runtime | `complete_set`, one in-flight operation, existing 32 KiB render window |

The CHD decoder admits an efficiently random-access optical source and binds
the complete encoded object. The host offers that extent and, when present,
the independently admitted SBI. The provider receives the allocated reservation,
offer indexes, lengths and access modes. Its reply names the reserved primary
and same-stem companion and returns whole slices of their respective offers.
Neither member needs a provider reader export. Rendering transfers zero image
bytes. The shared stateless serving loop also handles the bounded handshake
and reply framing. The provider's sole production dependency is the protocol
crate. [Descriptor](../../crates/native-chd-provider/provider.json) ·
[Renderer and oversized-extent test](../../crates/native-chd-provider/src/main.rs)

## Reference and migrated optical results

The clean F3 host passed all 50 tests across the DuckStation, CHD/OPL, PS2 CD,
artifact-set and publication suites. It was staged separately before changes.
The same five suites passed after migration. The staged reference and restored
hosts each mounted the following fixture from a directory and from a ZIP. A
strictly pinned native operation also passed both mounts while the in-process
encoder was still available. All three comparisons used the same fixture
generator, namespace assertions and full-byte oracle.
[Executable fixture and oracle](../../scripts/native_chd_gate.py)

The paths below are relative to `PS1/Album/`. Each mount contained exactly
these four files and their ancestor directories. SHA-256 identifies the
original bytes used for each comparison.

| Allocated path | Bytes | SHA-256 |
| --- | ---: | --- |
| `Album (Disc 2)/Album (Disc 2).chd` | 2,833 | `eba96c9fe70314e38e80a4816bf314856b560cb902c08819c5b9ce860be3c83f` |
| `Album (Disc 2)/Album (Disc 2).sbi` | 18 | `c2ce6c2b423536d39e9304726ff76b857a1c9af224331c11c08f7efc0ac027e6` |
| `Album (Disc 10)/Album (Disc 10).chd` | 2,724 | `94a7e9842bdfc9f0f7f02bd2cd156e6cbc51594cf5efb8e803093b4d3d2895e6` |
| `Album.m3u` | 70 | `9f59ea518575c513c032c216c05a996cc716cb62942ce3f3db6052f6f30098fd` |

Each source CHD has one compressed v4 hunk containing four 2,448-byte
frames. Disc 2 declares `RW_RAW` and carries 96 subchannel bytes per frame.
The other disc contains different audio and has no sidecar. Full-file reads
matched the original header, map, compressed data and metadata. The SBI
contains `534249000002000100010203040506070809` in hexadecimal.
The playlist ended both lines with LF. Following each reference reached the
expected original object despite disc 10 being created first.

```text
Album (Disc 2)/Album (Disc 2).chd
Album (Disc 10)/Album (Disc 10).chd
```

The existing v5 fixtures also returned all 29,376 bytes. The loose-file pair
used `PS1/CHD Game/CHD Game (Disc 1).{chd,sbi}`. The stored ZIP pair used
`PS1/Zip CHD/Zip CHD (Disc 1).{chd,sbi}` with both stored and deflated
18-byte companions. Their CHD digest was
`3e2b3aa431040a517e7b79df0fdb7b3edd66fd2a4eda09cda629a8a42ea29b98`.
The single protected primary `PS1/Protected/Protected (Disc 1).chd` matched
`ac35aabef4c2448d1f23d8acad62991b3c0a1a9d4e10b8afecd013592b7509bc`.
Changing decoded track provenance and replacing track handles with factories
that panic on open still produced those protected bytes.
[Optical regressions](../../tests/ps1_duckstation_integration.rs) ·
[Complete v5 fixture bytes](../../tests/support/cd_chd.rs)

Independently scoped CHD rules kept their own sets and relative playlists.
The default conflict policy rejected two disc sets requesting the same
directory, `Same`, on the reference and migrated hosts. A mixed CHD/CUE game
left the PS1 directory empty. Removing the validated binding from a disc whose
source still named an existing CHD failed preparation for the required
`NativeChd` view. Malformed or ambiguous SBI and deflated optical input
retained their admission errors.
[DuckStation selection](../../catalog/presentations/duckstation.yaml) ·
[Allocation and reference tests](../../tests/presentation_v2.rs)

## Enforcement, ownership and live reads

The representation declares `primary_is_input` and a secondary role with
`complete_extent: sbi`, cardinality 0–1, suffix `sbi` and `same_stem`.
Before candidate ranking, the host checks the validated authority for one
content extent, matching secondary cardinalities, complete coverage and
offset-readable grants. A sequential sidecar grant caused an access rejection
even for an independent provider advertising sequential support. Its executable
had zero launches. A replayable grant passed. Legacy RandomAccess feature
matching checks the actual retained media extent separately from the SBI.
[Definition](../../catalog/representations/native-chd.json) ·
[Resolution](../../src/native/resolution.rs)

Before adoption the host checks names, keys, the reserved primary, roles,
relationships, lengths and slice bounds. Each offer must supply exactly one
whole member of the specified role at offset zero. A native CHD set has empty
reference lists. The same validator enforces a generated primary with ordered
track references for F3 and a complete canonical primary for F1/F2 files.
The renderer applies the loaded representation to every candidate.
[Publication validation](../../src/native/render.rs) ·
[Wire contract](../architecture/native-provider-protocol.md#structured-file-and-complete-set-rendering)

The independent executable returned 22 malformed results against a real
decoded CD CHD binding. Cases included replacement bytes, partial and offset
slices, foreign or swapped offers, omitted and unexpected SBI, duplicate
consumption, additional roles, name/key errors, invalid primaries and
structural references. The official bundle remained eligible. Each selected
fault issued one render and failed preparation with zero leases, exports,
execution slots, management slots, charged bytes or surviving fixture children.
A valid preferred `fixture.retromount.inline-bytes/wrap` and a strict pin to
`retromount.native-chd/set` each returned both original members. Both opened
and read successfully after the prepared tree was dropped.
[Independent host conformance tests](../../tests/native_providers/native_chd.rs)

On the restored mounts, inspect recorded two protocol 2
`retromount.native-chd/set` bindings and one `retromount.basic/m3u` binding.
Both CHDs had random access. The filesystem SBI had random access and the
deflated ZIP SBI had replay access. The translated v1 DuckStation presentation
selected the same operations for both sources. The grant test also inspected
the **published** lengths, access modes and read-only rights for stored and
deflated companions. Replacing a loose SBI invalidated its open reader and
future opens while the CHD still read in full. Replacing the CHD then
invalidated its grant. [Published grants](../../src/output/v2/standard_tests.rs)

At mount readiness every host thread's child list was empty. Two independent
file descriptors per member reported the table lengths and returned all
expected bytes. Alternating descriptors served 17-byte reads at offsets 2,043,
2,047, 2,347 and 2,351, a repeated read at 2,043, backwards reads, a three-byte
tail and EOF at and beyond the published length. Traversal followed both M3U
entries to their intended primaries. Each unmount succeeded, the host exited
successfully and its process group cleared.
[Mounted read assertions](../../scripts/basic_provider_gate.py)

## Removal, compatibility and cutover audit

| Native CHD bundle | Directory and stored ZIP results |
| --- | --- |
| Removed from an isolated installation | Both failed for `retromount.native-chd@1` with `MissingImplementation`. An explicitly installed IPC v1 CHD encoder returned its six-byte `PLUGIN` marker for the historical single-file request. |
| Installed and disabled by policy | Both failed for the same contract with `NoEligibleImplementation`. |
| Restored and enabled | Both native sets, the same-stem SBI, and the ordered playlist passed mounted parity. |

Every state retained the standard catalogue and the other three bundles.
The control inputs bound `retromount.basic/source-bytes`,
`retromount.basic/m3u`, `retromount.logical-iso/iso` and
`retromount.cue-bin/set`. The historical IPC v1 CHD advertisement maps to
`retromount.encoded-chd@1`, shape file. The existing v1 client still supports
its source-backed and inline results and generated playlists.

The production source audit found one `OutputEncoder` implementation,
`PluginBackedEncoder`, the explicit IPC v1 client. The default encoder
registry is empty. The legacy materializer accepts supplied encoders or
plugin clients. The v2 adapter advertises only v1 files and has no atomic-set
conversion. The CHD passthrough module, registration and
`retromount.migration.*` encoder identities are gone from production source.
Reference encoders live under `tests/support/` and are constructed explicitly.
The generic native renderer uses indexed grants and catalogue obligations
for all installed providers. The resolved production and build graphs contain
no host dependency on any provider implementation.
[IPC v1 adapter](../../src/output/v2/adapters.rs) ·
[Dependency checks](../../scripts/check_boundaries.py)

Input implementations still run in the host. Filesystem and ZIP extraction
remain G1/G2, and the CHD codec remains a host decoder dependency until H4.
The four bundles are available through explicit development staging and the
installed prefix. Release packaging remains Phase 7I.

## Acceptance matrix

| Requirement | Executable evidence |
| --- | --- |
| #225 and cutover 1, original bytes, subchannel, SBI, ordering and exclusions | Reference and migrated `ps1_duckstation_integration`, `chd_opl_integration` and F4 directory/ZIP mounts |
| #225, validated binding and optical admission | `validated_chd_binding_is_required_even_if_tracks_name_an_existing_chd`, `native_chd_bytes_are_independent_of_track_provenance_and_decoded_views`, malformed SBI, compressed optical and mixed-game tests |
| Cutover 2, independent executable and broker lifetime | Independent builds, `published_optical_members_retain_each_admitted_grants_access`, F4 process-exit checks, D3 surviving file descriptor and teardown |
| Cutover 2, equivalent providers and terminal failures | `malformed_native_sets_fail_atomically_with_the_official_provider_available`, `sequential_sidecar_grant_is_ineligible_before_probe`, F1–F3 complete-extent and atomic publication tests |
| Cutover 3, no production fallback | Empty-registry assertion in `native_providers`, F4 bundle removal and disablement with functioning unrelated operations, explicit IPC v1 control |
| Cutover 4, restoration and installed distribution | F4 restored mounted reads and translated YAML, `smoke_stage.py`, dependency graph checks, locked workspace and D3/E4/F1–F3 gates |

## Changed files and reproduction

| Area | Files |
| --- | --- |
| Distribution | Root Cargo manifest and lockfile, `crates/native-chd-provider/`, `scripts/{stage_dev,smoke_stage}.py`, `scripts/dependency-inventory.toml`, Linux validation workflow |
| Host | Native CHD representation JSON, `src/native/{catalogue,resolution,render}.rs`, `src/engine/components.rs`, `src/output/{encoder_registry,materialize,mod,v2}.rs`, `v2/adapters.rs`, removed `chd_passthrough_encoder.rs` |
| Tests and gates | Fixture provider's `native/artifact.rs`, `tests/native_providers.rs` and its typed, CUE/BIN and native CHD suites, DuckStation integration suite, shared CD CHD fixture and test-only CHD reference, `v2/standard_tests.rs`, F3 and F4 staged scripts |
| Documentation | README, contributor guide, native protocol specification, Phase 7 roadmap and this report |

For a reference comparison, run these commands from the F4 checkout on a
Linux host with FUSE access. The archived F3 executable uses its own catalogue
and bundles.

```bash
reference=$(mktemp -d)
mkdir "$reference/source"
git archive 0f6fea052a06e71412725325d9ba2188cfa2cc40 | tar -x -C "$reference/source"
(
  cd "$reference/source"
  python3 -B scripts/stage_dev.py --cargo-provider
  cargo test --locked --all-features --test ps1_duckstation_integration \
    --test ps2_cd_opl_integration --test chd_opl_integration \
    --test artifact_set_validation --test content_publication
  python3 -B scripts/stage_dev.py "$reference/prefix"
)
python3 -B scripts/native_chd_gate.py --reference-prefix "$reference/prefix"
```

Run the migrated checks sequentially from the working tree.

```bash
cargo build --locked -p retromount --bin retromount
cargo build --locked -p retromount-native-chd-provider
python3 -B scripts/stage_dev.py --cargo-provider
cargo build --locked -p retromount-fixture-provider
cargo test --locked --workspace --all-features
cargo test --locked --test native_providers \
  brokered::persistent_gate::live_fuse_persistent_readers -- --ignored --exact --nocapture
python3 -B scripts/frozen_host_gate.py
python3 -B scripts/basic_provider_gate.py
python3 -B scripts/logical_iso_gate.py
python3 -B scripts/cue_bin_gate.py
python3 -B scripts/native_chd_gate.py
python3 -B scripts/smoke_stage.py
python3 -B scripts/test_boundaries.py
python3 -B scripts/check_boundaries.py
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets --all-features -- -D warnings
git ls-files -z --cached --others --exclude-standard '*.md' | xargs -0 markdownlint-cli2
actionlint
git diff --check
```

## Validation results

| Check | Local result |
| --- | --- |
| Locked workspace, all features | 430 passed. The one ignored device test passed separately as D3. Includes complete optical, artifact, native-provider, flat/grouped, OPL, DuckStation and explicit IPC v1 suites. |
| D3 and E4 | D3 completed both FUSE rounds with zero outstanding resources. E4 completed five mounts and rollback, with the same host SHA-256 at all 23 checkpoints. |
| F1–F4 staged gates | All passed, including independent resolution diagnostics and restored mounted reads. F4 compared all four files on both restored mounts. |
| Independent builds and distribution | Host and native CHD executable built separately. Stage smoke verified file modes, all four eligible production bundles, disabled test fixture, installed presentations and explicit IPC v1. |
| Dependency and static checks | Eight boundary tests and the resolved inventory passed. Formatting, strict workspace Clippy, Markdown lint, actionlint and whitespace checks passed. |
| Native Windows | Native Cargo 1.100.1 used a Windows-local source and target directory. Windows returned `Access is denied. (os error 5)` when Cargo attempted to execute build scripts for `zmij`, `quote`, `serde`, `serde_core`, `getrandom` and `proc-macro2`. Native execution remains for hosted Windows CI. |

The first F4 harness run exposed a missing PS1/CD context in its historical
IPC v1 control. The final control supplies that context and checks the marker
bytes before testing the missing native operation. The default-name collision
assertion matches the CLI's quoted diagnostic. All mounted checks used their
original deadlines.
