# Phase 7G2 ZIP container operation

## Reference behaviour

The starting tree was clean. Fetched `origin/develop` was exactly
`5d9f315182a0376a72f09646ffb5bf00cf29839d` (PR #255). The locked G1
workspace run passed 437 tests. A further executable reference,
`selected_container_and_directory_collection_have_distinct_membership`,
passed on G1 with native provider execution on the host. Its first sandboxed
invocation reached the directory assertion and hit the filesystem probe deadline.

| Reference case | Observed G1 result and parity assertion |
| --- | --- |
| Selection and enumeration | A selected uppercase `.ZIP` expands. Its parent directory lists one `library.ZIP`. Empty archives yield zero objects. Directory entries are excluded. Empty stored and deflated members have length zero and immediately reach EOF. |
| Relative namespace | The fixture enumerates `./d/a.bin`, `d/e.txt`, `other/e.txt` in that order. The first keeps its original spelling. Both separator conventions resolve contained parent steps. Listing from `d/e.txt` gives only `a.bin` and `e.txt`. Escaping, absolute, drive-qualified and UNC references fail. |
| Names and ambiguity | The CP437 fixture reads `café.rom`, Japanese UTF-8 names and ASCII controls. Valid unflagged UTF-8 participates in decoded collisions in either archive order. Missing, case-different and canonically distinct Unicode names return `NotFound`. Duplicate canonical paths return `InvalidData`. |
| Member bytes | B1 tests stop at the first member's end, including adjacent members, empty buffers and offsets at or beyond EOF. Replay serves repeated and noncontiguous offsets. An already open reader detects archive replacement or truncation. |
| Optical | The optical suites validate complete stored ISO, CUE/BIN, native CHD and SBI output, including deflated SBI, relative sidecars, generated CUE references and CHD subchannels. Compressed optical input requiring efficient random access fails with the existing decoder diagnostic. |

## Authority and lifecycle

The selected filename identifies an ordinary catalogue contract. The common
preparation session resolves `retromount.zip@1` and records the selected
provider, operation, generation and PID in `source_binding`. The installed
provider advertises `retromount.zip/namespace`. The archive is opened through
checked host OS access independently of the filesystem provider. Only length,
mode and request-scoped broker authority cross the wire.

The provider reads the central directory through a bounded seekable callback
adapter. It sorts portable keys, preserves decoded names, and owns the
relative and sibling queries. G1's platform-specific filename encoding remains
confined to filesystem sources. The host validates each row, pins its backing
and rejects replacement metadata on subsequent lookup. Collected objects
follow the existing whole-collection preparation and publication path.
Traces have weak preparation lookup authority.

The provider validates stored sizes, the data start, checked end, central
directory boundary and adjacent local-header boundaries. The host validates
the extent again against the admitted archive and derives a checked slice.
A stored output can keep reading after the provider exits. Replay content
shares an archive export and immutable codec metadata. Opening it creates
a distinct lease with its own upstream archive reader. A positioned read
replays to the offset with bounded scratch space. The host checks the actual
archive before and after the operation. An invalidated archive requires a
fresh mount. The OS identity checks detect observable changes and do not
provide snapshot consistency.

The runtime charges one export per archive. Metadata discovery runs within a
reserved application lane. Member opens require no codec I/O. Each callback
during a read uses the already reserved plan. Independent leases can progress
concurrently. Existing generation retirement and cancellation settlement own
late resource releases. The installed executable runs with the user's OS
permissions. The wire contract and message bounds are documented in the
[protocol](../architecture/native-provider-protocol.md#brokered-archive-namespaces).

## Bounds and scalability

The protocol bounds a page to 64 members, the collection to 131,072 entries
and names to 64 MiB in aggregate. The negotiated ordinary control limit also
applies to each page. The provider uses ZIP 9.9.0's iterable central-directory
API so these checks occur as it builds the index. The codec dependency is
pinned to the implementation that exposes this API. A directory record
contains three variable fields with 16-bit lengths. Parsing holds at most
one such temporary record before charging its complete wire length. A record
crossing the central-directory budget fails the bind. The provider also
bounds the number of retained records, sorted
lookup keys, sibling ordinals and temporary extent pairs. The H5.3 provider
reads local headers on demand and buffers the selected central directory in
windows of up to 64 KiB. A replay uses one window within the member's
compressed extent, codec state, an 8 KiB skip buffer and at most 64 KiB of
reply data.

The scaling regression prepares 145 compressed ROMs with an export budget
of **one** and reads members across the first, second and third pages.
The unchanged default is 128 exports per endpoint. Each ZIP process admits
at most four indexes, including parsers in flight, and 256 open leases.
Application work and the serial release lane have independent limits.

### H5.3 preparation reads

The H5 audit fixture has a 30-byte fixed header, the eight-byte name
`Game.iso`, 32,768 stored bytes, a 54-byte central directory and a 22-byte
end-of-central-directory record (EOCD). At baseline `4cf9e6c`, two
independent reads brought member data into the indexer. The ZIP library
requested the final 1,024 bytes to search for the EOCD. The provider fetched
the remainder of the archive when the library asked for the fixed local
header at offset zero. Inspect, preview, configured preparation and live
mount produced the same physical reads.

| Operation | Library or consumer request | Baseline backing reads | H5.3 backing reads |
| --- | --- | --- | --- |
| EOCD search and parse | A reverse-search window, then the fixed 22-byte record | [31858, 32882) with 948 payload bytes | [32860, 32882), with the parse served from that window |
| Directory discovery and traversal | Four signature bytes at 32806, the 46-byte fixed record there, then eight filename bytes at 32852 | Served from the search window | [32806, 32810), [32810, 32860) |
| Local data start | [0, 30), then seek past the name and local extra fields | [0, 32882) | [0, 30) |
| Input recognition | Member [0, 8) | [38, 46) | [38, 46) |
| First open | Allocate the reader | Zero bytes | Zero bytes |
| Positioned reads | 17 bytes at 12285, 23 at 32759, four at EOF | [12323, 12340), [32797, 32806), zero bytes | Same offsets and bytes |

The original 2 MiB control read 65,498 distinct payload bytes in the
local-header refill and 948 at the tail. Eight recognition bytes repeated
part of the first refill. The repaired control transfers eight payload bytes
in total.

| Fixture | ZIP metadata bytes, before → after | Member bytes transferred, before → after | ZIP bind callbacks, before → after | All backing reads, before → after | Live preparation, before → after |
| --- | ---: | ---: | ---: | ---: | ---: |
| 32 KiB stored ISO | 190 → 106 | 33,724 → 8 | 2 → 4 | 3 → 5 | 169 → 162 ms |
| 2 MiB stored ISO | 114 → 106 | 66,454 → 8 | 2 → 4 | 3 → 5 | 135 → 159 ms |
| 80 stored ROMs, one empty member and one directory | 92,760 → 89,955 | 324,079 → 640 | 8 → 86 | 88 → 166 | 1,235 → 1,391 ms |

These Linux debug-build timings are single observations. Byte totals include
repeated transfers. The collection has an 87,473-byte directory with entry
comments and extra fields. Its 86 bind callbacks cover the EOCD, a directory
signature, two directory refills and 82 fixed local headers. Recognition adds
80 independent eight-byte reads.

**Dependency patch.** The upstream 9.9.0 iterable constructor always starts
the backwards finder with a 1,024-byte window. Its configuration exposes
archive offset detection only. The vendored copy starts that finder in the
last 22 bytes and exposes the selected directory's declared size to bound
read-ahead. A missed signature resumes the existing 1,024-byte reverse
windows with three bytes of overlap. The existing comment-length search
limit and candidate validation still apply. The displaced ZIP64 candidate
order and remaining forward searches are described below.
[Upstream iterable reader](https://github.com/zip-rs/zip2/blob/14ded2960736eac53da02675114679892cf686b3/src/read/zip_iterable.rs)

The source, manifest, README and MIT license come from the published
`zip-9.9.0` crate, SHA-256
`07db37dec4a7c468df4723fba4cadb4822d1d0f10dbea367100b6a6881b2a9c9`.
The Rust changes are in `read/{magic_finder,zip_iterable,zip_archive}.rs`
and `format/{mod,find_central_directory}.rs`. The vendored
README adds two blank lines for Markdown lint. The boundary gate checks the
exact local codec path under the ZIP provider.

**Comment overlap.** A reverse window can reach member bytes while locating
a variable-length comment. With the ZIP64 gate's 1-byte and 1,022-byte
comments, the window containing the signature touches 871 payload bytes in
each fixture. A 65,535-byte comment takes 73 source reads and touches zero
payload bytes during discovery. An unprefixed, commentless ZIP64 control
also requires zero member bytes for discovery. The gate accounts for the
signature window separately from recognition and rejects a local-header
refill into a payload.

**Companions and replay.** In the stored CUE/BIN fixture, preparation reads
the eight-byte prefix of each member and the 74-byte cue sheet. The stored
CHD fixture reads 605 bytes of recognition, header, map and track metadata,
with zero compressed hunks touched. Each range matches the corresponding
loose collection member. Compressed ROM recognition can consume buffered
codec input. The mixed fixture reads the 1,098-byte Deflate extent and eight
bytes from its adjacent stored ROM. Stored slices retain their host-backed
positioned reads after ZIP provider exit. Replay seeks and cancellation
checks still run through the leased provider.

The installed ZIP gate derives payload boundaries from Python's directory
reader and the name and extra lengths in the physical local headers. It
checks source trace presence, metadata-search overlap, recognition, first
open, positioned data, EOF and lease settlement. H5 requires separate final
architectural verification before Phase 7I.

#### H53-R01 displaced footers

A ZIP64 locator stores an offset relative to the archive. After prepending
64 KiB, that offset can point before the first member. Upstream 9.9.0
indexes signatures from that offset to the physical locator and tries the
records ending there in ascending offset order. Its 1,024-byte search
windows bound individual reads. The total forward search grows with the
displacement.

For automatic offset detection, the vendored finder tries the declared
offset first. If that fails, it tries the 56-byte fixed record immediately
preceding the locator, provided it lies beyond the declared offset. It
passes the candidate through the existing signature, exact length, disk,
count and offset checks. Directory and member validation follow as before.
R01 retained the ascending search for displaced extensible records after
a failed fixed probe. The discovery budget below now limits that search.

This order is an explicit interpretation decision. When a displaced fixed
record and an earlier extensible record both validate and end at the same
locator, the fixed record now wins. Upstream preferred the earlier record.
The installed gate distinguishes those cases by reading an empty archive
with two candidate positions. It also checks declared-offset priority, a
valid extensible fallback and rejection of a lone wrong-length candidate.

| Stored ISO / prefix | Distinct ISO bytes, baseline | H5.3 before R01 | H5.3 after R01 | Physical source reads, before → after R01 |
| --- | ---: | ---: | ---: | ---: |
| 32 KiB / 64 KiB | 32,768 | 32,768 | 8 | 70 → 7 |
| 32 KiB / 256 KiB | 32,768 | 32,768 | 8 | 262 → 7 |
| 256 KiB / 64 KiB | 130,963 | 65,493 | 12 | 70 → 7 |
| 256 KiB / 512 KiB | 262,144 | 262,144 | 8 | 519 → 7 |

Each refined fixed-record fixture transfers 194 source bytes. Eight ISO
bytes are recognition. In the 12-byte case, the four-byte declared-offset
probe also lands inside the ISO. For the 32 KiB / 64 KiB fixture, the ISO
occupies [65594, 98362), the relative probe is at 32880, and the fixed
record occupies [98416, 98472).

Two R01 compatibility cases still incurred payload-scale discovery. A displaced record
with 96 extensible bytes and a prefixed ZIP32 directory separated from the
EOCD by a 15-byte signature record each touched all 32,768 ISO bytes. The
same extensible ZIP64 without a prefix touched eight. The ZIP32 gap without
a prefix touched eleven, including the forward finder's three-byte overlap.
The prefixed, abutting ZIP32 control touched eight. The fixed-record
precedence decision applies only to ZIP64. The following admission rule now bounds both forward searches.

The backwards comment search has a different bound. A literal false EOCD
signature in the comment still selected the real directory. Comments of one,
two and three bytes split the real signature across the first window
boundary at each possible byte. All four cases selected `Game.iso` and
touched at most 974 distinct ISO bytes for discovery and recognition combined.

#### Metadata discovery boundary

Retromount allows **1,024 bytes of speculative forward discovery per archive
open**. This is the size of one upstream finder window. Each four-byte
signature probe, 20-byte ZIP64 locator attempt, 56-byte ZIP64 header attempt
and complete forward recovery interval draws from the same allowance. It
counts requested bytes even when a previous read already buffered them.
Neither a new footer candidate nor a retry after directory validation
renews it. The separately bounded backwards comment search starts with 22
bytes, then uses 1,024-byte windows with three bytes of overlap within the
upstream comment tail. Reading a selected directory, declared extensible
metadata and member recognition bytes is separate from forward discovery.

ZIP32 tries the abutting directory. If it misses, a signature at the
declared offset is the earliest possible match. Otherwise the entire
interval from that offset up to the EOCD must fit. ZIP64 tries the declared
record, then the adjacent fixed record. Its remaining interval runs from
the declared record offset up to the physical locator. A fitting interval
is read once and searched in ascending order. ZIP64 candidates are size
checked and validated against the buffered bytes. If the interval exceeds
the remaining budget, preparation stops before reading any of it. Skipping
an earlier candidate could select a different directory.

This intentionally excludes some valid prefixed archives with displaced
extensible ZIP64 records or non-abutting ZIP32 directories. Several
plausible footers in a comment can also exhaust the shared budget. The
provider reports “metadata layout requires unsupported recovery scanning;
repack the ZIP archive”. Repacking with ordinary contiguous metadata
allows these inputs to be mounted.

| Stored ISO / prefix | Layout | Inspect outcome | Physical source bytes / callbacks | ISO bytes transferred |
| --- | --- | --- | ---: | ---: |
| 32 KiB / 64 KiB or 256 KiB / 512 KiB | Displaced ZIP64, 96 extensible bytes | Unsupported | 102 / 4 | 0 |
| Same sizes | ZIP32, 15-byte gap | Unsupported | 30 / 3 | 0 |
| 32 KiB / 96 bytes | Displaced extensible ZIP64 | Prepared | 388 / 7 | 54 |
| 32 KiB / 96 bytes | ZIP32 with gap | Prepared | 229 / 6 | 104 |
| 32 KiB / 0 | Extensible ZIP64 at declared offset | Prepared | 286 / 8 | 8 |
| 32 KiB / 0 | ZIP32 with gap at declared offset | Prepared | 118 / 6 | 8 |

The installed gate also checks an exactly fitting ZIP32 recovery interval
and the one-byte-over refusal, repeated footer candidates, first open and
positioned reads. It exercises inspect, preview, configured preparation
and mount refusal with an empty mountpoint. Five refused binds in the same
provider are followed by four simultaneous index reservations and their
release.

#### Maintaining the vendored ZIP dependency

The ZIP provider maintainer should compare the vendored version with published
crate releases during dependency review and before a Retromount release.
Review upstream security notices and RustSec entries for the Cargo package
`zip` as they appear, including affected versions, enabled features and
fixed versions. The repository's Cargo Dependabot configuration can update
registry dependencies. The local path override needs an explicit source
comparison. [Upstream releases](https://github.com/zip-rs/zip2/releases) ·
[Upstream security advisories](https://github.com/zip-rs/zip2/security/advisories) ·
[RustSec advisory database](https://rustsec.org/advisories/)

For an applicable fix, record its advisory or upstream revision, review the
diff against the published crate, and update or backport it with a fresh
source checksum and test results. To retire the patch, verify that a
published registry release supplies equivalent directory bounds, footer
search costs, cumulative recovery limits and accepted candidate precedence. Run the physical-range,
compatibility, malformed-archive, live ZIP and dependency-boundary gates
against the unmodified release. Resolve any precedence difference explicitly.
Then remove the path override, vendored tree and path-specific boundary
exception, and restore the registry source and checksum in the lockfile.

## Obligations for H1 and subsequent decoders

Future identifier and decoder providers must consume scoped source objects,
negotiate the actual bound access, and retain the archive dependency of every
adopted member. Companion resolution starts at the referring member. A
compressed optical image still needs the efficient-random-access diagnostic.
SBI matching, native CHD binding, media geometry and presentation remain
decoder or presentation responsibilities.

## Acceptance matrix

| Issue #227 and per-operation cutover | Executable evidence |
| --- | --- |
| Select and bind an installed implementation | `zip_container_gate.py` isolates the staged installation and exercises detection, failed resolution and restoration. The native `container` tests prefer or pin an independent fixture with the same signature and reject a missing negotiated capability. |
| Decoded identity, portable lookup and spelling | `zip_cp437_integration`, `zip_selection` and the namespace unit tests cover exact Unicode, CP437, unflagged UTF-8, literal LF/tab/U+001F, ambiguity in either order, normalized aliases, relative traversal, missing members and siblings. |
| Prevent authority substitution | `native_providers/container.rs` uses an independent process and deliberately non-ZIP archive bytes. The host rejects foreign archives, dependencies, members and lookup results, duplicate/missing dependencies, inconsistent extent or mode, overflow and out-of-range slices. |
| Complete enumeration within budgets | The fixture returns oversized, stale, duplicate, skipped and non-progressing pages. The 145-member real ZIP test prepares the whole collection, with three pages and one export. |
| Lease, generation, cancellation and settlement | Failed bind/page/open, foreign lease metadata, cancellation during bind/page/open, late successes and a foreign read callback exercise the dispatcher. The fixture tests check process reaping and release accounting. D3 separately exercises saturation, independent readers and nested reservations. |
| Stored extent and replay byte semantics | ZIP reader unit tests, the adjacent-header regression, the provider overflow test and the real G2 mount check lengths, EOF, repeat reads, noncontiguous offsets, concurrent opens, invalidation and retained dependencies. |
| Basic and optical parity | `basic_files`, `catalogue_composer`, `zip_live_content_integration`, `ps2_cd_opl_integration`, `chd_opl_integration` and `ps1_duckstation_integration` cover flat and grouped layouts, ISO, CHD subchannel data, scoped sidecars, mixed-media exclusion and pre-grouping OPL rejection. F3, F4 and G2 verify complete mounted bytes. |
| Legacy locators, publication and IPC v1 | The CP437 suite reads via every public facade. Source-backed VFS tests use the migrated decoder, the D3 published replay-slice test adopts an actual ZIP dependency, and the explicit IPC v1 compatibility suites and F1/F4 staged fixtures check the existing adapter. |
| Standalone provider, six bundles and host cutover | `stage_dev.py` builds the host and each provider as independent Cargo packages. `smoke_stage.py` checks installed inventory. `test_boundaries.py` and `check_boundaries.py` enforce the resolved graph across targets and features. |

The standalone difference was reproduced by compiling a clean archive of
the G1 commit. In an archive containing `track.bin`, `./track.bin` and
`unrelated.nes`, G1 enumeration failed but its standalone reader returned
the bytes of `unrelated.nes`. The migrated regression requires both
operations to report ambiguity. The legacy `zip_entry_content` facade
still reports member-selection errors at open. A separate literal-control-name fixture
passed against both G1 and the migrated provider.

Two additional malformed archives exposed gaps in G1. Identical raw names
holding `first` and `other` produced one G1 object and a standalone read of
`other`. G2 rejects both enumeration and direct lookup as ambiguous. In
the second archive, a four-byte stored member declared a five-byte extent
crossing its neighbour's local header. G1 enumerated two objects and read
`1234P` from the first. G2 rejects that geometry before publishing any
member. Valid adjacent and zero-length members preserve their G1 read
results.

## Host and dependency audit

The engine selects the standard container contract from its catalogue
identity and file extension. The active catalogue must still supply the
definition. `ZipInputSource` delegates enumeration to this selection's
native implementation. `ZipReader`, `open_source_ref`, `resolve_source_ref`
and `zip_entry_content` all converge on native exact-member binding. The
old internal `zip_content`, on-host central-directory index and decoded-name
parser have been removed. Source-backed VFS opens retain the existing
locator compatibility path. IPC v1 materialization continues to validate its
returned source references against the host's publication authority.
Local decoder code still handles CUE, SBI, CHD and ISO.

The locked all-target, all-feature normal/build closure contained 97
distinct package names for the host and 85 for the ZIP provider, including
each root. Of the provider's packages, 53 were absent from the host. These
included the provider executable, `zip`, `deflate64`, `bzip2`, `ppmd-rust`,
`zstd`, `zstd-sys`, `aes` and `zopfli`. The checked inventory authorizes
the provider codec subtree only below the provider's direct `zip` edge.
Shared CHD support includes `flate2`, `lzma-rust2`, `miniz_oxide` and
`zlib-rs`. The pre-existing H4 exception continues to cover CHD. All uses of
the Rust `zip` crate under host `src/` are fixture writers in test modules.

## Staged Linux acceptance

The restored inspection selected `retromount.zip/namespace`, protocol 2,
generation 1, PID 526603. The flat outputs used encoder generation 2 for
`retromount.basic/source-rom` and `retromount.basic/source-text`.
The inspect invocation and each mount ran in separate host processes.

| Mount | Observed result |
| --- | --- |
| Loose reference and selected ZIP | Both produced two byte-exact 140,321-byte ROMs and a 132-byte text file. The stored ROM reported `RandomAccess`. The deflated ROM and text reported `Replay`. Two descriptors per output matched complete contents, alternating unaligned reads and both EOF cases. |
| Retained generation failure | The only child at mount readiness was ZIP generation 1, PID 526642. Four workers made 24 positioned reads through the compressed member. After killing this PID, an already-open replay descriptor returned `EIO` and an already-open stored descriptor returned all 140,321 expected bytes. |
| New binding and truncation | Remount selected generation 1 in a fresh host, PID 526819. The gate opened all three outputs before truncating the original ZIP. All three descriptors returned `EIO` on their next positioned read. |
| Archived DuckStation set | ZIP generation 1, PID 526880, served the deflated 18-byte SBI. The mounted CUEs were 323 and 88 bytes. Four stored tracks were 2,352, 7,056, 2,352 and 4,096 bytes. The ordered playlist was 68 bytes. Every byte matched the same oracle used by the loose F3 gate. |
| Cleanup | Each archive mount logged zero leases, exports, slots, charged bytes and management generations on unmount. Each host process group exited. All render-only encoders had already exited at mount readiness. |
| Removal and restoration | Removing the container definition returned `Definition(Missing)`. Removing only the ZIP executable bundle returned `MissingImplementation` for `retromount.zip@1`. Loose selections and directories still prepared. Disablement and incompatible contract or semantic majors returned `NoEligibleImplementation`. An unavailable strict pin returned `UnsatisfiedPin`. Restoring the bundle and pinning its operation produced the outputs above. G1 independently prepared the selected ZIP with the filesystem bundle removed. |

The locked Linux workspace passed **447 tests**, with the ignored D3 gate
run separately. All eight live gates and the six-bundle staging smoke
passed. D3 completed two mounts with reads above 4 GiB and zero residual
resources. E4 checked 23 digest checkpoints across five mounts, keeping
the frozen host SHA-256 at
`2b684b32fc1736f8ad0ed40e7cd7c31b7bcc5000a3f341f1539eba9d767a9ea0`.
F1 matched two 6,144-byte disc outputs and a 39-byte playlist. F2 matched
8,192-byte DVD and 4,096-byte CD ISOs. F4 matched both original CHDs
(2,724 and 2,833 bytes), the 18-byte SBI and the 70-byte ordered playlist
from loose and archived input, including embedded subchannels. F3 selected
`retromount.cue-bin/set` for both discs and `retromount.basic/m3u` for
the playlist.

## Platform and validation notes

Formatting, strict workspace Clippy, nine boundary tests, the full resolved
dependency check, Markdown lint (58 files), Actionlint and `git diff --check`
passed. The independent host and ZIP-provider builds both passed. Cargo
reported the baseline redundant homepage manifest warning.

The first full migration run exposed an isolated D3 replay test that
installed only its synthetic provider. Its input now needs the real ZIP
bundle and catalogue. The test installation was corrected and the original
nested-admission assertions passed. Separate target directories are useful
when reproducing G1. Sharing the target directory for the extra G1
comparison left a stale protocol artifact. Rebuilding the G2 protocol
restored the independent host build and the final staged ZIP gate.

The Linux-hosted Windows GNU check passed for the complete locked
workspace, all targets and all features. It used the installed Rust target
`x86_64-pc-windows-gnu` and Zig for C dependencies.

Windows PowerShell extracted the working tree to a fresh local temporary
directory and ran `py -3 -B scripts/stage_dev.py --cargo-provider`.
Windows Python failed to start Cargo with
`FileNotFoundError: [WinError 2] The system cannot find the file specified`.
Cargo was absent from the Windows PATH and the local fixed drive.

To exercise Windows directly, the Linux GNU toolchain linked the protocol
and ZIP-provider test executables using Zig and the Ubuntu MinGW import
libraries. The same toolchain also linked the host, all six production
executables and the three ZIP integration test binaries. PowerShell copied both executables to a fresh local Windows
temporary directory. All **13 protocol tests passed on Windows**, including
the filename-unit transport test. PowerShell then reported
`Program 'retromount_zip_provider-a01f092fefbc630b.exe' failed to run: Access is denied`
(`NativeCommandFailed`). The ZIP-provider test and the full native Windows
suite remain for hosted CI. G1's dependency build-script error came from
the previous revision.

Reader-adapter review found that `ReaderCursor` advances by the actual
read count. SBI and raw-sector consumers already loop on short reads.
The G2 descriptor checks crossed the 64 KiB wire bound and verified
complete output. Positioned replay reconstructs the codec from the start
of a member. Late offsets can require substantial repeated work and remain
subject to the negotiated operation deadline. There is no archive snapshot
or isolation of native code from the user's OS permissions.

## Owner-review amendment for archive read callbacks

The independent fixture requested `MAX_READ + 1` archive bytes during a
one-byte member read. It received `UpstreamFailed` and then returned a
successful one-byte response containing `42`. Before the fix, the focused
regression failed with `archive-read-oversized returned Ok(1) with [42]`.

Archive-member reads now apply the same callback checks as archive binding.
A foreign dependency, a zero count or a count above `MAX_READ` invalidates
the read. The dispatcher settles the request before the host retires the
generation and discards the successful response.

The regression runs each fault in a fresh serving generation. For each
fault it verifies that the fixture observed the callback failure, the read
failed with the caller's buffer intact, and the process was reaped while the
reader and published trace were still live. A second read also failed.
Dropping the owners left zero execution slots, charged bytes, management
slots, exports and leases.

The focused regression passed for all three cases after the fix. The
native-provider target passed 63 tests and the complete locked workspace
passed 447. D3, ignored by the ordinary test harness, passed both live FUSE
rounds with zero retained resources or children. The staged G2 gate passed
all three archive mounts with zero retained resources on each unmount.
Formatting, strict all-target/all-feature workspace Clippy, all nine
dependency-boundary tests, the resolved dependency audit and
`git diff --check` passed.

## Windows push-job settlement failure on PR 256

At `ddd190f`, the push Windows job reported 39 passes and 22 failures in
`native_providers`. The first failure was the strict zero-resource assertion
in `container_binding_failures_abort_and_release_all_resources`. The other
21 failed on the poisoned `PROCESS_TEST` mutex. The PR-triggered Windows job
passed. The failed log recorded the counters but omitted the fixture case.
[Windows job 148742389232](https://github.com/lloydsmart/retromount/actions/runs/48426776070/job/148742389232)

The observed 1,835,408 bytes are one application lane (1,573,164) and one
generation management lane (262,244). During `BindArchive` the worker also
holds one provisional export and has opened no member lease. A malformed
wire reply or provider exit can abort the pending request. ADR-016 allows
the caller to observe that failure before the worker has settled. Dropping
the preparation session still leaves the worker's reference to the instance.
The dispatcher reaps its child, retires the generation charge and then drops
its pending requests. The worker unwinds and releases its reservation.

A temporary test barrier held the dispatcher between child reaping and
generation retirement. With a single test running, the Windows lifetime-lock
check succeeded at that point. The five columns below use the order of
the failing assertion (slots, bytes, management slots, exports, leases).

| Fault exercised | While teardown was paused | After settlement |
| --- | --- | --- |
| `exit-archive`, initial experiment | 1, 1835408, 1, 1, 0 | 0, 0, 0, 0, 0 |
| `missing-dependency` | 1, 1835408, 1, 1, 0 | 0, 0, 0, 0, 0 |
| `duplicate-dependency` | 1, 1835408, 1, 1, 0 | 0, 0, 0, 0, 0 |
| `exit-archive`, independent repeat | 1, 1835408, 1, 1, 0 | 0, 0, 0, 0, 0 |

All three faults can explain the recorded state. Linux's additional monitor
thread check narrows the observation window, but worker settlement can follow
monitor exit. The barrier was removed after the experiment.

The malformed-container and cancellation tests now wait up to four seconds
for the application and management lane counts to reach zero. They then
apply the original five-counter assertion and check process reaping. A
deadline with outstanding charges fails the same strict assertion. Captured
output identifies the fault, preparation error, launches and accounting.
The two other in-process tests that attempt binding during prelaunch
revalidation or failed handshakes now take the same mutex. They do not issue
archive exports. CLI-only tests use separate processes and accounting.

Five scheduled Linux runs exercised all 24 malformed cases each after
removing the instrumentation. Each row counts fixture cases that reached
all five zero counters and passed the reaping check.

| Run | Cases passed | Test time |
| --- | --- | --- |
| 1 | 24/24 | 5.10 s |
| 2 | 24/24 | 1.55 s |
| 3 | 24/24 | 1.36 s |
| 4 | 24/24 | 4.03 s |
| 5 | 24/24 | 1.98 s |

The four targeted container tests passed. The full native-provider target
passed 63 tests and the locked all-feature workspace passed 447. The
separately invoked D3 gate passed both live FUSE rounds with zero residual
resources and children. G2 passed all three staged archive mounts with zero
residual charges. Formatting, strict workspace Clippy, all nine dependency
boundary tests, the resolved dependency audit and `git diff --check` passed.

Native Windows PowerShell could access the checkout but could not start
`cargo test --locked --test native_providers container::`. It reported
`The term 'cargo' is not recognized`. Confirmation of the amended Windows
integration test remains for hosted CI.

## Implementation locations

| Area | Changed paths |
| --- | --- |
| Executable and inventory | `crates/zip-provider/{Cargo.toml,provider.json,src/main.rs,src/archive.rs}`, `catalog/containers/zip.json`, root `Cargo.toml` and `Cargo.lock` |
| Typed operations and wire frames | `crates/retromount-protocol/src/native.rs` and its `contracts`, `container`, `serving` and `source` modules |
| Host execution and ownership | `src/native/{mod,bound_view,catalogue,resolution,session,remote}.rs`, `src/native/remote/archive.rs`, `src/native/process/dispatch.rs`, `src/core/content_broker.rs` |
| Namespace and former ZIP implementations | `src/core/source_resolver.rs` and its `namespace`, `namespace/container`, `namespace/filesystem` modules, `src/input/{mod,source,container_source,zip_source}.rs`, `src/readers/{mod,zip_reader}.rs` and the deleted `src/readers/zip_entry.rs` |
| Selection, lifecycle and diagnostics | `src/main.rs` and `src/engine/{components,inspect,mount,pipeline,preview}.rs` |
| Test fixtures and conformance | `crates/fixture-provider/src/native{,/serving}.rs`, `tests/native_providers{,/container,/published_access}.rs`, `tests/zip_selection.rs` and `tests/zip_cp437_integration.rs` |
| Staging and acceptance | `scripts/{stage_dev,smoke_stage,check_boundaries,test_boundaries,basic_provider_gate,cue_bin_gate,native_chd_gate,filesystem_source_gate,zip_container_gate}.py`, `scripts/dependency-inventory.toml` and `.github/workflows/validate-rust.yml` |
| Documentation | `CONTRIBUTING.md`, `docs/zip-entry-names.md`, the native provider protocol, the Phase 7 roadmap and this report |

## Reproduction

Run the independent builds and stage before starting the workspace suite.
Use a Linux host with FUSE access for the live gates. Each stage uses its own
installation prefix. The frozen-host gate separately installs independent
providers and checks the host digest through removal and recovery.

```sh
cargo build --locked -p retromount --bin retromount
cargo build --locked -p retromount-zip-provider --bin retromount-zip-provider
python3 -B scripts/stage_dev.py --cargo-provider
cargo build --locked -p retromount-fixture-provider
cargo test --locked --workspace --all-features
cargo test --locked --test native_providers brokered::persistent_gate::live_fuse_persistent_readers -- --ignored --exact --nocapture
python3 -B scripts/zip_container_gate.py
python3 -B scripts/filesystem_source_gate.py
python3 -B scripts/cue_bin_gate.py
python3 -B scripts/native_chd_gate.py
python3 -B scripts/logical_iso_gate.py
python3 -B scripts/basic_provider_gate.py
python3 -B scripts/frozen_host_gate.py
python3 -B scripts/smoke_stage.py
python3 -B scripts/test_boundaries.py
python3 -B scripts/check_boundaries.py
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets --all-features -- -D warnings
git ls-files -z --cached --others --exclude-standard '*.md' | xargs -0 markdownlint-cli2
actionlint
git diff --check
```

The Linux-hosted Windows compile check used the following environment.

```sh
CC_x86_64_pc_windows_gnu='zig cc -target x86_64-windows-gnu' \
  AR_x86_64_pc_windows_gnu='zig ar' CRATE_CC_NO_DEFAULTS=1 \
  ZIG_GLOBAL_CACHE_DIR=/tmp/retromount-g2-zig-cache \
  cargo check --locked --offline -j 3 --workspace --all-targets --all-features --target x86_64-pc-windows-gnu
```

For a focused comparison, run the G1 workspace suite on the baseline commit
after staging its five providers. Copy the imports and
`selected_container_and_directory_collection_have_distinct_membership` from
`tests/zip_selection.rs` into a G1 integration test and run it there.
The migrated-only scaling and authority tests require the G2 runtime.
