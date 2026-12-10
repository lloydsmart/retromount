# Phase 7H4a optical semantic parity

Phase 7H4a derives whole-disc ISO eligibility from canonical CD tracks.
The installed OPL and DuckStation presentations consume their existing views.
[Issue #260](https://github.com/lloydsmart/retromount/issues/260) ·
[Phase 7 roadmap](phase7-runtime-extensibility.md)

## H4 reference run

The reference installation was built from develop at
`637d158aef33c28f505c382ce8cd7c2386c34196` before implementation.
The fixture writer in `scripts/optical_parity_gate.py` generated the same
19 playable user sectors for ISO, CUE/BIN and compressed CHD. Each
sector starts at a different position in a repeating 251-byte sequence.
The uncompressed track oracle is 38,912 bytes. CUE binds its sheet as
original, ISO binds the original file, and CHD binds its entire compressed
object. A CHD frame occupies 2,448 decompressed bytes. Its track projection
removes the frame padding and exposes 2,048 or 2,352 bytes per sector.

| CD fixture | H4 CUE track / whole-disc logical | H4 CHD track / whole-disc logical | H4 OPL |
| --- | --- | --- | --- |
| Cooked MODE1, raw MODE1, MODE2 Form 1 | Yes / yes | No / no | CUE under CD. CHD missing view at presentation. |
| MODE2 Form 2, mixed forms, audio | No / no | No / no | CUE rejected by decoder. CHD missing view at presentation. |
| Mixed data/audio or two data tracks | Compatible data tracks only / no | No / no | Same failures as Form 2. |
| Positive file-backed or declared pregap | Yes / yes | No / no | CUE under CD, losing pregap. CHD missing view. |
| Additional INDEX 02 | Yes / yes | No equivalent CHD field | CUE under CD, losing index. |
| SBI on single cooked data track | Yes / yes | No / no | CUE under CD, losing SBI. CHD missing view. |
| Normal or raw embedded subchannels | No equivalent CUE field | No / no | CHD missing view. |
| Malformed playable sector after Form 2 | Decoder error at sector 18 | No / no | Native CHD accepted the malformed payload. |

Each successful DuckStation run grouped one PS1 game, retained its source,
and emitted the native CHD or canonical CUE set under
`PS1/<title>/<title> (Disc 1)`. Source identities were `retromount.iso@1`,
`retromount.cue@1` and `retromount.chd@1`. The selected operations were
`retromount.cooked-iso/cd`, `retromount.cue-decoder/cd` and
`retromount.chd-decoder/disc`. Explicit CD ISO produced `CD/Iso.iso`.
The DVD controls use equivalent four-sector ISO and CHD inputs, one
2,048-byte logical-sector view, zero CD tracks and `DVD/<title>.iso`.
The H4 OPL mount compared all eight successful CD files in the table.
Both positive pregaps yielded 34,816 playable bytes. The other six files
yielded 38,912 bytes each. Both DVD controls yielded 8,192 bytes.

## Canonical views and admission

H3 scanned every playable raw BIN sector during preparation. The original
H4a extended that scan to CHD and decompressed the playable track even for
native DuckStation passthrough. The maintainer rejected that preparation
work for all production input roles. The amended host inspects metadata and
publishes authoritative extents. Full-image verification would require a
separate, explicitly requested operation.
[H4a decision](https://github.com/lloydsmart/retromount/issues/260) ·
[H5 audit](https://github.com/lloydsmart/retromount/issues/232)

The playable track begins at INDEX 01. The encoded track independently
retains all file-backed pregap bytes. `logical_compatibility` on each
inspected track and `sector_compatibility` on the logical disc and bound
view distinguish two cases. `by_layout` means the cooked extent itself
supplies the requested sector layout. `check_on_read` means a raw reader
must inspect the sectors touched by each request. Neither value establishes
the integrity of unseen compressed blocks or a checksum for the full image.
Audio has no logical reader. Reading a valid range does not promote the
whole object to verified status.

Whole-disc eligibility requires one nonempty data track numbered 1, complete
random-access encoded and logical extents, and compatible structure. The
canonical layer checks both lengths against the issued grants and uses
checked sector arithmetic. It clones the track's logical handle, preserving
the same backing, and declares CD media with 2,048-byte sectors. DVD decoding
continues to supply a logical disc directly.

| Structure | ISO eligibility and consequence |
| --- | --- |
| Ordinary INDEX 01 at sector zero | Compatible. It identifies the first byte of the playable view. |
| Zero-length declared pregap, coincident INDEX 00 and INDEX 01 at zero | Compatible. Neither designates any additional sector or moves the playable start. The track view retains the indexes. |
| File-backed or declared pregap with positive length | Incompatible. ISO would lose recorded sectors or declared time. |
| Additional index, even if coincident | Incompatible. It names an independently addressable index. |
| Single nonstandard track number | Incompatible. ISO cannot distinguish that track from track 1. |
| SBI, normal subchannels or raw subchannels | Incompatible. ISO has no place for the auxiliary data. |
| Sector framing, ECC, CHD compression and four-frame storage padding | Compatible. These encode the source representation. The canonical playable sector count defines the output. |

Source provenance includes the original object, the actual referenced
companions and their offsets. For example, a CUE FILE can refer to a
track beginning partway through a BIN. Unreferenced prefix bytes are
outside that canonical track. An explicit file-backed INDEX 00 belongs to
the track. These two uses of an offset have different preservation obligations.

| Migrated inputs | Per-track logical sectors | Whole-disc view and output |
| --- | --- | --- |
| CD ISO, cooked MODE1 CUE/CHD, raw MODE1 CUE/CHD, MODE2 Form 1 CUE/CHD | All 19 sectors | CD, 19 × 2,048 bytes, `CD/<title>.iso` |
| Audio | None | Strict intake rejects. DuckStation retains the original CHD or full CUE set. |
| Form 2 or mixed Form 1/Form 2 | Conditional | Structurally eligible single data track appears in OPL. Any requested range touching Form 2 fails. |
| Data plus audio, two data tracks | Each compatible data track | Strict intake rejects before grouping either game. |
| Pregaps, extra indexes, SBI or subchannels on compatible data | Yes, playable extent only | Strict intake rejects with the specific reason. Track-aware output retains the complete structure. |
| Malformed playable raw data | Conditional | OPL admits eligible geometry. Reads touching malformed sectors fail. DuckStation preserves original bytes. |
| DVD ISO and DVD CHD | No CD tracks | DVD logical extent, `DVD/<title>.iso` |

The stricter CUE cases above previously passed OPL while discarding structure.
Even a header-only, valid SBI represents an explicit auxiliary object that
DuckStation can publish. Both optical decoders require track numbers in the
canonical range 1–99 during adoption.
The standalone strict CUE decoder now returns the same reason as intake.
The ordinary standalone decoders publish each returned track, logical view
and auxiliary handle. Pipeline publication adopts only the selected VFS
backings. A later encoder cannot recover or silently omit an inadmissible
disc. ISO still needs effective media context. CHD's inspected media decides
whether an admitted PS2 game appears under CD or DVD.

The installed profile declares `required_optical_view: logical_sectors_2048`.
The composer applies it to decoded discs after authoritative adoption and
before normalization. The old boolean translates to this requirement when
true and broadens its historical CUE-only scope. False supplies no requirement.
A profile can instead require `known_compatible_logical_sectors_2048`.
That requirement rejects all conditional raw inputs before grouping and
admits cooked layouts. The public `lossless_logical_track()` also excludes
conditional raw tracks. The ordinary strict CUE facade accepts them and
uses the same on-read contract as OPL. Conflicting declarations fail
catalogue loading. Equivalent
definitions coalesce after translation. Errors identify the recognized format,
selected decoder, required lossless 2048-byte ISO projection and failed
predicate. Ordinary files and excluded formats follow the existing intake path.
[Catalogue](../../catalog/intake-profiles/logical-optical.json) ·
[Canonical policy](../../src/core/cd.rs) · [Intake](../../src/input/intake.rs)

## Provider reads, validation and ownership

The host slices a cooked track at its playable offset. CUE binds the
actual random-access BIN extent. Raw CHD binds the actual compressed
object and the first playable frame, count and mode. Preparation opens
neither raw logical projection. The former `verify_raw` exchange, batch
continuations, scanner lease, CHD scan state and second decoder visit
have been removed. A consumer opens an independent reader. Its first
CHD read initializes the map and bounded four-hunk cache. Later reads
reuse that reader and cache. An unopened projection owns no export or lease.

Both decoders require negotiated `read_validated_raw`. A successful raw
read returns the entire requested range up to EOF. An invalid sector returns
a bounded diagnostic on the correlated request. The host verifies the lease
type, sector range and diagnostic before returning an error to the caller.
A rejected upstream callback overrides a terminal reply. Mounted callers
receive EIO. The host logs the sector and reason with
`RUST_LOG=retromount::mount::fuse_fs=warn`. No partial user bytes
are copied for the rejected read.

The additional `chd_raw_logical` capability is required in the descriptor and
serving negotiation. Older CHD operations remain recognizable. A strict pin
cannot select an H4-only implementation. Final logical reads use a distinct
`raw_logical` projection from the original CHD on the selected generation.
The frame is the first playable frame. The sector count and mode are typed.
Open verifies the echoed geometry, original dependency and checked byte
length. First read initializes the private reader, checks the geometry against
metadata and uses the bounded cache. Each touched sector is validated before
copying its requested user bytes. Independent opens have private readers.

The two decoders use the dependency-free `optical-sidecar::raw` module for
sync, mode, subheader and Form 1/Form 2 interpretation. MODE1 user bytes
start at 16 and MODE2 Form 1 user bytes start at 24. No codec or sector
parser is linked into the host or the wire crate. The host authenticates
grants, replies and declared geometry. The selected codec interprets
the sector bytes. Runtime limits, source stability checks, cancellation,
direct I/O and conditional mmap use the established H3/H4 mechanisms.
[Protocol](../architecture/native-provider-protocol.md#chd-logical-cd-sectors) ·
[Raw sector interpretation](../../crates/optical-sidecar/src/raw.rs)

## Installed bytes and lifetime

The Linux FUSE gate mounted seven equivalent CD inputs together through OPL.
It exercised loose files and a ZIP with stored data and deflated CUE sheets.
Each published file had length 38,912 and SHA-256
`2f25994f9b9743704b36c752b4243601bed8151b0d5da4cfedc48ea7f9d52be3`.
The seven outputs were the CD ISO, three CUE modes and three CHD modes in
the migrated matrix. Independent descriptors matched the full oracle and
positioned reads across logical sector and compressed hunk boundaries,
including the final partial hunk and EOF.

Both DuckStation runs compared 35 complete files, including original bytes
from structurally incompatible discs and discs with invalid raw payloads. The loose mount retained no serving children.
The ZIP mount retained only the ZIP provider for replay-backed SBI. The
oracle covered the original CHDs, canonical CUE sheets with their indexes
and pregaps, encoded BIN tracks and both SBI files. On loose and archived
two-disc games, either a CUE or CHD incompatible second disc rejected the
entire OPL preparation. DuckStation kept both discs and the playlist.
Separate CUE and CHD inputs placed Form 2 at sector 1 and damaged sector
512. Reads touching either sector failed on loose and stored-ZIP mounts,
including reads starting in the preceding valid sector. Two independent
descriptors still read sector 2 correctly. Incorrect mode at sector 3 and
unequal XA subheaders at sector 4 produced distinct diagnostics. Entirely Form 2 tracks also
failed on first and final sector reads.

| Equivalent 19-sector fixture | Original ISO bytes | Original CUE sheet bytes | BIN / canonical encoded track bytes | Original compressed CHD bytes | Mounted logical bytes |
| --- | ---: | ---: | ---: | ---: | ---: |
| Cooked MODE1 | 38,912 | 75 | 38,912 | 1,598 | 38,912 |
| Raw MODE1 | — | 72 | 44,688 | 1,669 | 38,912 |
| Raw MODE2 Form 1 | — | 74 | 44,688 | 1,694 | 38,912 |

The mixed OPL mount retained the CHD and CUE decoder generations. After
SIGKILL of the CHD decoder, an already-open raw CHD logical descriptor
returned EIO on repeated reads. The plain ISO and raw CUE outputs continued
to match their oracles. Separate runs replaced and truncated the backing.
Cached reads of the affected CHD failed, and the independent ISO stayed
readable. The native-only DuckStation mount read all 1,660 original bytes
of a compressed CHD with embedded raw subchannels after the logged decoder
PID exited. Each unmount logged zero leases, exports, slots, charged bytes
and generations. All observed serving children were reaped.

The collection test prepared 129 distinct raw CHD logical projections in
4.455 seconds in the debug build (7.136 seconds before the amendment). The published collection owned one CHD
generation, zero exports and zero open leases. It opened and read the tail
of every published file, then dropped the tree and checked resource settlement.

## Preparation measurements

These are single wall-clock measurements of installed CLI inspection on
Linux 6.6.87.2-microsoft-standard-WSL2, using Cargo's unoptimized debug
build with debug information. The input models a 50-minute CD with 225,000
MODE1_RAW sectors. The playable stream is 460,800,000 bytes. The encoded
track is 529,200,000 bytes. The V4 CHD has 28,125 independently deflated
eight-frame hunks and occupies 13,940,602 bytes. The fixture's repeated
pattern compresses unusually well. These times include discovery, process
startup, decoding, normalization and presentation preparation.

| Installation and output | Seconds |
| --- | ---: |
| H4 native CHD, DuckStation | 0.648 |
| Original H4a logical CD CHD, OPL | 72.395 |
| Original H4a native CHD, DuckStation | 63.204 |
| Original H4a equivalent raw CUE/BIN, OPL | 11.352 |
| Corrected H4a native CHD, DuckStation | 0.191 |
| Corrected H4a logical CD CHD, OPL | 0.151 |
| Corrected H4a equivalent raw CUE/BIN, OPL | 0.124 |

The original H4a rows record the rejected eager implementation. The former scan
added 62.556 seconds to native-only CHD inspection. The corrected startup
gate independently classifies every underlying file read against the V4
fixture's map. Each measured operation runs the installed host and ordinary
production providers. The gate also compares the returned user bytes and
requires evidence that its trace is active. Times exclude fixture generation.

### Corrected startup and reader measurements

The corrected debug and optimized release installations used the same 225,000
sector fixture, layouts and commands. Values are seconds from individual
runs with source tracing enabled. CLI inspection used JSON output. Mount
times end at FUSE readiness. First-read timing begins with an open descriptor.
The source counts below matched in both builds.

| Backing and operation | Debug (s) | Release (s) | Backing bytes read | Payload bytes read |
| --- | ---: | ---: | ---: | ---: |
| CHD, duckstation inspect | 0.190551 | 0.289807 | 450,401 | 0 |
| CHD, duckstation phase3-preview | 0.156262 | 0.147269 | 450,401 | 0 |
| CHD, duckstation mount | 0.165915 | 0.134462 | 450,401 | 0 |
| CHD, opl inspect | 0.150750 | 0.130264 | 450,401 | 0 |
| CHD, opl phase3-preview | 0.171339 | 0.116910 | 450,401 | 0 |
| CHD, opl mount | 0.175470 | 0.113080 | 450,401 | 0 |
| CHD, open | 0.002951 | 0.003427 | 0 | 0 |
| CHD, first | 0.053767 | 0.027753 | 451,353 | 960 |
| CHD, distant | 0.003819 | 0.002710 | 480 | 480 |
| CHD, cached | 0.002201 | 0.001562 | 0 | 0 |
| CHD, tail | 0.004105 | 0.002640 | 480 | 480 |
| CHD, EOF | 0.000248 | 0.000042 | 0 | 0 |
| BIN, duckstation inspect | 0.124371 | 0.118573 | 0 | 0 |
| BIN, duckstation phase3-preview | 0.114002 | 0.095310 | 0 | 0 |
| BIN, duckstation mount | 0.113910 | 0.143917 | 0 | 0 |
| BIN, opl inspect | 0.123595 | 0.098360 | 0 | 0 |
| BIN, opl phase3-preview | 0.110810 | 0.095913 | 0 | 0 |
| BIN, opl mount | 0.113453 | 0.102854 | 0 | 0 |
| BIN, open | 0.002778 | 0.002522 | 0 | 0 |
| BIN, first | 0.002992 | 0.002990 | 4,704 | 4,704 |
| BIN, distant | 0.003101 | 0.002681 | 2,352 | 2,352 |
| BIN, cached | 0.002898 | 0.002605 | 2,352 | 2,352 |
| BIN, tail | 0.002725 | 0.002524 | 2,352 | 2,352 |
| BIN, EOF | 0.000058 | 0.000037 | 0 | 0 |

CHD preparation read its header, metadata and 28,125-entry map. None of
those reads intersected the compressed payload. A logical open consumed
zero source bytes. The first 19-byte read straddled sectors 7 and 8.
The private CHD reader initialized its metadata and fetched 960 compressed
bytes from hunks 0 and 1. A distant read fetched 480 bytes from hunk
21,250. Another read in that hunk used the four-hunk cache. The tail
read fetched hunk 28,124. The BIN reader fetched exactly the touched
2,352-byte sectors, including both sectors for the boundary read.
The BIN column excludes the small CUE sheet, which the decoder parsed.

The multi-disc fixture used eight individually named, hard-linked CHDs
grouped as four two-disc games. Each path produced its own source trace.
The mount read 3,603,208 bytes of metadata across the eight paths and
zero compressed payload bytes. It was ready in 0.431 s (debug) and
0.581 s (release). Filesystem caching and provider process startup
affect elapsed times. The gate asserts byte ranges and counts independently
of timing. CHD map interpretation remains proportional to hunk count.
First read of a new lease pays map initialization again. The measurements
cover a synthetic V4 deflate image on the stated machine.

## Acceptance matrix

| Issue #260 obligation | Executable evidence |
| --- | --- |
| Reference, identity and decoded semantic parity | `optical_parity_gate.py --reference-prefix`, migrated gate matrix, `decoded_chd_tracks_and_subchannels_match_complete_independent_frame_oracles` |
| Common eligibility, exact lengths, zero/redundant metadata and strict API | `core::cd::tests`, `strict_facade_preserves_redundant_zero_indexes_and_rejects_loss_of_structure`, `cp437_cue_resolves_bin_and_reads_sbi_in_a_cp437_directory` |
| On-read sector validation, complete playable extent after INDEX 01 | `raw_projection_must_match_the_playable_track_after_padding`, `independent_reads_report_the_affected_raw_sector`, `payload_failures`, `decoded_chd_tracks_and_subchannels_match_complete_independent_frame_oracles` |
| Strict before grouping, effective CD media in OPL and DVD controls | `check_matrix`, `mixed_game`, `dvd_controls`, `ps2_cd_opl_integration`, `chd_opl_integration`, `catalogue_composer` |
| Legacy profile translation and contradictory declarations | `legacy_optical_profiles_coalesce_after_translation_and_reject_conflicts` |
| Native and track-aware original bytes, SBI, both subchannel encodings, pregaps, indexes and playlists | `ps1_duckstation_integration`, `cue_bin_gate.py`, `native_chd_gate.py`, `cue_decoder_gate.py`, `chd_decoder_gate.py`, H4a gate |
| Missing capability, identity, semantic major, strict pin and serving handshake | `competing_chd_contract_must_match_identity_major_and_runtime` with the official bundle installed beside the independent peer |
| Invalid geometry, foreign original, sidecar associations and failed callbacks | `independently_selected_chd_requires_complete_original_and_canonical_geometry`, `independent_stages_reject_foreign_authority_and_invalid_geometry`, `chd_raw_read_uses_one_selected_visit_and_settles_on_failure` |
| Read cancellation, wrong geometry, short success, foreign callback and out-of-range sector errors | `chd_raw_read_uses_one_selected_visit_and_settles_on_failure` uses one visit to the pinned decoder |
| Metadata-driven startup, first open, distant reads, collection and known compatibility requirement | `optical_startup_gate.py`, `known_compatibility_profile`, `payload_failures` |
| Late resource creation, cancellation during map or hunk reads, positive short reads | `chd_late_resources_and_denied_projection_callbacks_settle`, `cancelling_real_inspection_initialization_and_compressed_hunk_reads_settles` |
| Ownership, backing replacement, decoder termination, unaffected files and zero settlement | H4a, H3 and H4 live gates, `both_chd_representations_follow_their_admitted_backing`, `raw_cd_collection_publishes_129_logical_views_without_open_exports` |
| Installed operations, remove/disable/restore, independently built peers and codec-free host | F2–F4, H2–H4 gates, `smoke_stage.py`, `test_boundaries.py` and `check_boundaries.py` |

The existing CP437 ZIP test now reads its cooked bytes through the track
and expects strict rejection of its same-stem SBI. This retains the
original test's CP437 companion resolution, deflation and byte comparisons.
The independent CUE fault tests exercise malformed SBI reports using
DuckStation, where a valid sidecar succeeds. This makes those errors
distinguishable from the new OPL policy rejection.

## Reproduction

Run from the repository root. The gate scripts create fresh staged
installations. Run provider builds and fixture suites sequentially.

```sh
python3 -B scripts/stage_dev.py --cargo-provider
cargo build --locked -p retromount-fixture-provider
cargo test --locked --test native_providers
cargo test --locked --workspace --all-features
cargo test --locked --test native_providers brokered::persistent_gate::live_fuse_persistent_readers -- --ignored --exact --nocapture
for gate in basic_provider logical_iso cue_bin native_chd filesystem_source zip_container intake cooked_iso cue_decoder chd_decoder frozen_host optical_parity optical_startup
do
  python3 -B "scripts/${gate}_gate.py" || exit 1
done
python3 -B scripts/smoke_stage.py
python3 -B scripts/test_boundaries.py
python3 -B scripts/check_boundaries.py
cargo build --locked -p retromount-optical-sidecar
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets --all-features -- -D warnings
git ls-files -z --cached --others --exclude-standard '*.md' | xargs -0 markdownlint-cli2
actionlint
git diff --check
```

To reproduce the reference byte comparison and benchmark, build the two
installations into fresh directories. Use a FUSE-capable Linux host for
the reference mount and live gates.

```sh
work=$(mktemp -d)
mkdir "$work/reference"
git archive 637d158aef33c28f505c382ce8cd7c2386c34196 | tar -x -C "$work/reference"
python3 -B "$work/reference/scripts/stage_dev.py" "$work/h4"
python3 -B scripts/stage_dev.py "$work/h4a"
python3 -B scripts/optical_parity_gate.py --reference-prefix "$work/h4"
python3 -B scripts/optical_startup_gate.py --prefix "$work/h4a"
```

For the release measurement, replace the executables in a private copy of
the staged tree with the corresponding optimized binaries, preserving
descriptors and catalogue data.

```sh
cargo build --locked --release --workspace --bins
cp -a "$work/h4a" "$work/release"
cp target/release/retromount "$work/release/bin/retromount"
for exe in "$work/release"/lib/retromount/providers/*/retromount-*
do
  cp "target/release/${exe##*/}" "$exe" || exit 1
done
python3 -B scripts/optical_startup_gate.py --prefix "$work/release"
```

## Platform validation

The locked, all-feature Linux workspace passed 480 tests. The separate
native-provider target passed all 91 active cases. Its one ignored case
ran explicitly under Linux FUSE. All thirteen installed live Linux gates
passed, as did the additional instrumented startup gate. The ten-bundle staging smoke, standalone
optical utility build, eleven dependency-boundary tests and production
dependency graph checks passed. Strict workspace Clippy passed.
Cargo formatting, Markdown lint across 63 files, Actionlint and the diff
whitespace check passed. Cargo reported its existing redundant homepage
manifest warning.

An intermediate workspace run picked up the previous independent fixture
binary while executing the newly added short-response case. That assertion
failed and poisoned the shared process-test lock. After rebuilding the
fixture, the focused one-visit fault test, the full native-provider target
and the full workspace passed in sequence. All production deadlines and
resource ceilings retained their prior values.

The Windows GNU all-targets, all-features check passed. The cross-build
linked the workspace binaries and all 38 test executables. The commands
below require the Rust target and matching MinGW-w64 toolchain.

```sh
export CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER=x86_64-w64-mingw32-gcc
export CC_x86_64_pc_windows_gnu=x86_64-w64-mingw32-gcc
export AR_x86_64_pc_windows_gnu=x86_64-w64-mingw32-ar
cargo check --locked --offline --workspace --all-targets --all-features --target x86_64-pc-windows-gnu
cargo build --locked --offline --workspace --bins --target x86_64-pc-windows-gnu
cargo test --locked --offline --workspace --all-features --no-run --target x86_64-pc-windows-gnu
```

Native PowerShell was available on Windows NT 10.0.26100.0.
`Get-Command cargo` could not locate Cargo. A fresh Windows TEMP directory
held the cross-built host, ten Windows bundles, catalogue and raw CD CHD.
PowerShell `Start-Process` returned `Access is denied` and exit code 1
before launching each of five programs. These were CLI inspection through
OPL, the CHD provider unit harness, the PS2 CD and CHD OPL integrations,
and the native-provider CHD frame-oracle test. The cross-build verifies
compilation and linking. Native execution remains pending hosted Windows CI.

## H5 audit obligations

H5 must inventory every production registration and normal/build dependency
closure across supported targets and features. Check that external providers
own all migrated operations, that the host and protocol remain codec-free,
and that the shared raw-sector parser is reachable only through the CUE and
CHD decoder providers. Review format-specific lookup and fallback dispatch
using provider removal, disablement and strict pins.

Rerun the external-only basic and optical suites, including the H4a gate,
against the audited installation. Verify strict admission before grouping,
track-aware and native preservation, and lazy ownership after publication.
For each production input role, audit normal preview, inspect, mount,
first open and positioned reads. Require evidence of metadata-scale
preparation and bounded read-time transformation. A background or
deferred whole-payload scan violates the same decision.
I3 retains H4a as a mandatory dependency for Phase 7 completion.
