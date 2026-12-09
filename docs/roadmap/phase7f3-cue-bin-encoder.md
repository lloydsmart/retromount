# Phase 7F3 track-aware CUE/BIN encoder

The installed `retromount.cue-bin/set` operation produces one complete set per
reserved disc. The host allocates the directory and CUE path. The provider
chooses sibling names, serializes the CUE and returns ordered relationships.
The basic provider writes multi-disc M3Us from the allocated primary paths.
The reference was PR #252 at `57d191c22600f59d590d111a428937be36ca0454`.
[Issue #224](https://github.com/lloydsmart/retromount/issues/224) ·
[Cutover rule](phase7-runtime-extensibility.md#cutover-rule-for-every-migrated-operation)

## Installed operation

| Field | Value |
| --- | --- |
| Bundle and executable | `lib/retromount/providers/cue-bin/retromount-cue-bin-provider` |
| Provider and operation | `retromount.cue-bin`, `retromount.cue-bin/set` |
| Protocol and canonical major | 2 and 1 |
| Input and product | `cd_tracks` → `retromount.cue-bin@1`, `atomic_set` |
| Access and auxiliaries | Replay minimum, optional SBI, lossless and preserve-SBI guarantees |
| Required runtime operations | `complete_set`, `track_set_utf8` |

The existing decoder validates source access, extracts zero-based track
extents and normalizes indexes relative to the start of each extent.
The file-backed pregap is already present in the BIN. A declared pregap adds
one line to the CUE. Rendering exchanges geometry, names, references and
slice descriptors. The provider receives zero source paths and makes zero
optical read callbacks. The standard DuckStation document still selects the
native-CHD branch for all-CHD games and excludes mixed CHD/CUE games.

## Reference and migrated optical outputs

The initial run on the clean reference ran 41 tests in the DuckStation,
PS2 CD, set-validation and publication suites. The mixed-mode and cooked ISO
fixture below was mounted from a directory and again from a stored ZIP with
deflated SBI. The reference oracle checks every byte with two file descriptors.
The migrated path uses the same fixture generator, oracle and traversal.
[Executable fixture and expected bytes](../../scripts/cue_bin_gate.py)

Both disc directories are under `PS1/Album`. A disc member's directory has
the same name as its CUE stem. The M3U lives directly under `PS1/Album`.

| Member | Length | SHA-256 of expected bytes |
| --- | ---: | --- |
| Album (Disc 1).cue | 323 | `7dc75635bbb499dec77c385db9b6b22cf3ce7da68b8b6a2d7fdb47f33e3aa6d8` |
| Album (Disc 1) (Track 01).bin | 2,352 | `0d7256589b739db578e10be27d68ec6e2c3985357ec1d4dba47eb736ece511f9` |
| Album (Disc 1) (Track 02).bin | 7,056 | `7aa7d04590c5ac15e0e321eaf29e8562d65037fd2323946740c6d7e61dfa0810` |
| Album (Disc 1) (Track 03).bin | 2,352 | `216eaed1e90309f70df3785721539ebbf1ae6429ef7ed35a9356a7fb897471f0` |
| Album (Disc 1).sbi | 18 | `c2ce6c2b423536d39e9304726ff76b857a1c9af224331c11c08f7efc0ac027e6` |
| Album (Disc 2).cue | 88 | `195c5a95b59d4393a161e97efc158f9ec51a72370a2c9f67a11bb1a2679e4c44` |
| Album (Disc 2) (Track 01).bin | 4,096 | `e05455bcbbec58463277e8874036e57bdcf8c49c792a23ce03d6baba0765271c` |
| Album.m3u | 68 | `4b205598f3a7a6e9de6fc00513c58a49de026245e93d7867aa9314e05cc53025` |

The complete first CUE is shown below. Both CUEs and the M3U end in LF.

```text
FILE "Album (Disc 1) (Track 01).bin" BINARY
  TRACK 01 MODE1/2352
    INDEX 01 00:00:00
FILE "Album (Disc 1) (Track 02).bin" BINARY
  TRACK 02 AUDIO
    PREGAP 00:02:00
    INDEX 00 00:00:00
    INDEX 01 00:00:01
    INDEX 02 00:00:02
FILE "Album (Disc 1) (Track 03).bin" BINARY
  TRACK 03 MODE2/2352
    INDEX 01 00:00:00
```

Tracks 1 and 2 share an input file. Track 2 starts at input byte 2,352.
Its first sector is the file-backed pregap. Track 3 comes from a separate
MODE2 file. The second disc's cooked ISO has two 2,048-byte sectors.

```text
FILE "Album (Disc 2) (Track 01).bin" BINARY
  TRACK 01 MODE1/2048
    INDEX 01 00:00:00
```

```text
Album (Disc 1)/Album (Disc 1).cue
Album (Disc 2)/Album (Disc 2).cue
```

## Lossless structure and execution authority

The catalogue declares a complete extent source for each secondary role.
The track role requires 1–99 BINs referenced by the primary. The SBI role
allows one same-stem SBI. Before ranking, the resolver checks canonical
geometry, lengths against broker grants, the role cardinalities, offset-read
access and coverage of every supplied extent. A subchannel offer has no role
in this representation, including for an implementation claiming subchannel
preservation. The official signature accepts replay-backed validated SBI
alongside random-access tracks.

Before publication, the host requires a generated reserved primary, unique
portable member names and keys, and exactly one whole slice for each actual
offer. It reconstructs the expected structural references from the bound
offer indexes, roles and canonical order. The definitive source and size
of every live file come from its broker grant. The provider owns the CUE
grammar. Exact-byte tests and mounted traversal independently check its
serialized references. These obligations apply to every implementation of
the representation. [Wire contract](../architecture/native-provider-protocol.md#structured-file-and-complete-set-rendering)

The independent fixture returns 22 malformed results under local preference
with the official bundle still installed. Each rejection follows one render,
raises a preparation error and leaves zero charged resources and child
processes. A strict pin then selects the official operation. The generic
atomic-set suite also checks rollback of a previously created reader export
and settlement of cancelled renders.

## Measured transport bounds

Sizes include the complete compact JSON operation body and exclude the
25-byte binary header. The provider test serializes the public request and
actual reply, asserts the three byte counts, then resolves every primary
reference to its member and compares it with the generated FILE sequence.

| Fixture | Request bytes | Reply bytes | CUE bytes |
| --- | ---: | ---: | ---: |
| E3 90 audio tracks, 169-byte allocated stem, single index | 16,720 | 49,691 | 21,420 |
| 99 audio tracks, 240-byte stem, single index, SBI | 18,535 | 69,119 | 30,591 |
| 99 MODE2 tracks, 100 indexes per track, maximum timestamps, PREGAP, 240-byte stem, SBI | 137,434 | 297,710 | 248,688 |

The 90-track primary exceeds both the 16 KiB binary budget and the F1
16,640-byte UTF-8 budget. The 99-track single-index reply exceeds the
64 KiB F1 window. Dense geometry also exceeds that window on the request
side. For each track the longest legal CUE uses a 270-byte FILE line, a
22-byte TRACK line, a 20-byte PREGAP and one hundred 22-byte INDEX lines.
BIN names remain within the 255-byte component limit. Quotes around names
and line endings expand in JSON. The official provider uses short numeric
keys, so its reference list does not repeat the long member names.

The new opt-in feature permits one 320 KiB body in each direction and up
to 248,688 UTF-8 primary bytes. The existing 32 KiB ordinary render, 64 KiB
ordered-primary render and bootstrap ceilings continue to apply to their
respective operations. The dispatcher checks the correlated header before
body allocation, then bounds structural delimiters before tagged JSON
decoding. Each extended render reserves its dispatch lane and a further
6,815,744 bytes in the same admission transaction. The extra charge covers
eight frame-sized buffers and 512 bytes for each of the 8,192 permitted
structural delimiters in the reply. The runtime retains the charge through
settlement and VFS construction. Independent providers using large keys or
different JSON encodings must fit both their body and parser budgets.

The reference and migrated hosts both produced the 248,688-byte primary
from an actual stored ZIP with 99 BINs and a deflated SBI. This integration
fixture uses co-located supported indexes to keep its source file to one
sector. The separate wire test exercises six-digit sector positions. Both
hosts rejected a quoted stem and a declared pregap of 100 minutes. The
native representation's `max_track_time_sectors` lets the resolver reject
that pregap before probe. Its ceiling applies to timestamps, so a large
extent with representable indexes remains eligible. Decoder
regressions cover fractional geometry, malformed and ambiguous SBI, and
compressed optical media without efficient random access.

## Mounted reads, binding and ownership

Inspect recorded two protocol 2 `retromount.cue-bin/set` bindings and one
`retromount.basic/m3u` binding for each input collection. At mount readiness
the host's thread child lists in `/proc` were empty. Two independent file
descriptors per member then returned the lengths and complete bytes in the
table above. Seventeen-byte reads at 2,043, 2,047, 2,347 and 2,351 crossed
cooked and raw sector boundaries, including the file-backed pregap boundary.
The same descriptors served repeated, backwards, short-tail and EOF reads.
Following the M3U in order reached the two reserved CUEs. Following their
four FILE entries reached the expected BIN bytes. Both mounts unmounted
cleanly and the host exited successfully.

The directory and ZIP track sources admitted random access. The ZIP SBI
admitted replay. A broker test inspected the published grants for stored
and deflated sidecars and verified their lengths and original access modes.
A separate upstream-provider test used a decoy ISO path and broker-owned
content. After dropping the prepared tree, only the source generation
remained. Two BIN handles read its expected bytes across offset 2,048.
Closing the last handle reaped the source and left zero charged resources.
The independently held CUE still owned its inline bytes.

## Staged cutover

| CUE/BIN bundle in isolated prefix | Required DuckStation output for directory and ZIP |
| --- | --- |
| Removed | Preparation failed for `retromount.cue-bin@1` with `MissingImplementation`. |
| Installed and explicitly disabled | Preparation failed for the same contract with `NoEligibleImplementation`. |
| Restored and enabled | Both discs bound to the installed encoder, the playlist bound to the basic provider, and both complete mounts passed. |

In every state the flat fixture selected `retromount.basic/source-bytes`,
the OPL fixture selected `retromount.logical-iso/iso`, and DuckStation
published the original CHD with the expected name and size via native
passthrough. The removed and disabled runs failed during preparation.

## Acceptance matrix

| Requirement | Executable evidence |
| --- | --- |
| #224, cutover 1, all track bytes and timing | `ps1_duckstation_integration`, `scripts/cue_bin_gate.py`, identical reference and native mounted assertions |
| All-parts selection, native CHD, naming, independent rule scope | DuckStation multi-disc, mixed CHD/CUE, native passthrough and independent-rule tests |
| Complete track/SBI validation, terminal failure, preference and pins | `rejects_malformed_selected_track_sets_before_publication`, `extent_set_rejects_unrepresented_and_sequential_offers_before_probe` |
| Full transport range, admission, interoperability | `measured_render_frames_and_text_match_the_full_track_domain`, `dense_99_track_cue_retains_every_index_long_sibling_and_replay_sbi`, negotiation, dispatcher and admission tests, E4 and F1 gates |
| Cutover 2, provider lifetime and independent offset reads | `published_track_keeps_its_remote_source_after_cue_encoder_exit`, both F3 mounts and D3 |
| Cutover 3, removal and disablement | F3 isolated installation, default registry assertion and representation-specific preparation failures |
| Cutover 4, restored bundles, full regression coverage | Stage smoke, F1/F2/F3 gates, locked workspace and both dependency checks |

## Changed files and reproduction

| Area | Files |
| --- | --- |
| Distribution | Workspace manifests and lockfile, `crates/cue-bin-provider/`, staging and smoke scripts, dependency inventory, contributor guide and Linux workflow |
| Wire and runtime | Protocol `native/{artifact,contracts,serving}.rs`, host `src/native/{admission,catalogue,render,resolution,session}.rs` and `process/dispatch.rs`. F1, F2 and F3 use the same bounded stateless serving loop. |
| Host cutover | Removed `src/output/cue_bin_encoder.rs`, its module, registry entry and adapter translation. Only CHD passthrough remains in the default in-process registry. Optical decoding dependencies remain in use. |
| Contract and evidence | CUE/BIN representation JSON, native protocol and roadmap, Rust optical, native-provider and publication tests, fixture-provider scenarios, F1 and F3 Python gates |
| Historical plan tests | A frozen renderer under `tests/support/reference_cue.rs` is constructed explicitly for legacy plans. Production binaries do not link it. IPC v1 compatibility still has its own tests. |

Run the commands sequentially from the checkout. The four staged device
scripts and D3 require a Linux host with FUSE access.

```bash
python3 -B scripts/stage_dev.py --cargo-provider
cargo build --locked -p retromount --bin retromount
cargo build --locked -p retromount-cue-bin-provider
cargo build --locked -p retromount-fixture-provider
cargo test --locked --workspace --all-features
cargo test --locked --test native_providers \
  brokered::persistent_gate::live_fuse_persistent_readers -- --ignored --exact --nocapture
python3 -B scripts/frozen_host_gate.py
python3 -B scripts/basic_provider_gate.py
python3 -B scripts/logical_iso_gate.py
python3 -B scripts/cue_bin_gate.py
python3 -B scripts/smoke_stage.py
python3 -B scripts/test_boundaries.py
python3 -B scripts/check_boundaries.py
cargo clippy --locked --workspace --all-targets --all-features -- -D warnings
cargo fmt --all -- --check
git ls-files -z --cached --others --exclude-standard '*.md' | xargs -0 markdownlint-cli2
actionlint
git diff --check
```

To reproduce the two reference mounts, run the following from the F3
checkout with Linux FUSE access. The archived host and its providers use
a separate target directory and prefix.

```bash
reference=$(mktemp -d)
mkdir "$reference/source"
git archive 57d191c22600f59d590d111a428937be36ca0454 | tar -x -C "$reference/source"
(
  cd "$reference/source"
  python3 -B scripts/stage_dev.py --cargo-provider
  cargo test --locked --all-features --test ps1_duckstation_integration \
    --test ps2_cd_opl_integration --test artifact_set_validation --test content_publication
  python3 -B scripts/stage_dev.py "$reference/prefix"
)
PYTHONPATH=scripts python3 -B - "$reference/prefix/bin/retromount" <<'PY'
import os
import sys
from pathlib import Path
from tempfile import TemporaryDirectory
from cue_bin_gate import collection, verify_mount

with TemporaryDirectory(dir="/tmp") as scratch:
    work = Path(scratch)
    inputs, expected = collection(work)
    env = {"HOME": scratch, "XDG_DATA_HOME": scratch, "PATH": os.defpath}
    for source in inputs:
        verify_mount(Path(sys.argv[1]), work, env, source, expected)
PY
```

## Local validation

| Check | Result |
| --- | --- |
| F2 reference | 41 optical, publication and artifact tests passed. Both reference mounts matched the oracle. |
| F3 locked workspace, all features | 427 passed, zero failed. The one device-dependent test was run separately in D3. Included optical conformance, native atomic sets, CHD, OPL, flat/grouped, protocol and IPC v1. |
| D3 live reader gate | Passed both FUSE rounds. Each unmount left zero leases, exports, slots, charged bytes and children. |
| E4 frozen host | Passed five successful mounts and the failed-publication rollback. All 23 digest checkpoints returned `5265d79cc1a6bab85a6297aec000d7fca9fa301d466f51b2fee976d7021202ad`. The independent Python provider participated in selection and rendering. |
| F1 and F2 staged gates | Passed removal, disablement and restored operation. Mounted reads matched all three F1 members and both F2 sources. |
| F3 staged gate | Passed the removal and disablement diagnostics for both sources, then matched all eight members on each restored mount. |
| Distribution and dependencies | Host and production encoder built independently. Staged installation smoke passed, as did eight boundary-check tests and the complete resolved dependency inventory. |
| Static checks | Formatting, strict workspace Clippy, Markdown lint across 55 files, actionlint and `git diff --check` passed. |

The Linux workspace suite, D3 and the four staged gates ran sequentially.
The 90-track and dense 99-track cases passed at both revisions. The tested
optical workloads showed byte and reference parity.

Native Windows Cargo reached compilation using a Windows-local target
directory. Windows returned `Access is denied. (os error 5)` when Cargo
tried to launch the build scripts for `serde_json`, `getrandom`,
`retromount-protocol`, `serde`, `quote` and `zmij`. Native execution
remains for hosted Windows CI. Release packaging remains Phase 7I.
