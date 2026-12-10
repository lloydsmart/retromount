# Phase 7H3 CUE/BIN decoding and SBI discovery

This report records the H3 implementation. H4a supersedes its eager
raw-sector scan with metadata-driven preparation and read-time validation.
[Current optical contract](phase7h4a-optical-semantic-parity.md)

The ninth production bundle, `retromount.cue-decoder`, consumes the established
`retromount.cue@1` identity. It interprets CUE syntax, selects BIN and SBI
companions, checks raw sectors and supplies live logical reads. The host
constrains companion lookup to the original object, validates reported
geometry and constructs canonical content from actual broker grants.
Recognition, normalization, rendering and publication keep their existing owners.
[Issue 230](https://github.com/lloydsmart/retromount/issues/230)

## Reference and migrated behavior

The clean checkout and fetched `origin/develop` both pointed to
`0ed59ad4c47a1910b1363a27773e33da2a311b61`. The serial locked H2 workspace run
passed 457 tests, including all 72 active native-provider integration tests.
Before editing the implementation, the F3 mixed-disc fixture was also run through
inspect loose, in a stored ZIP with deflated SBI, and with deflated CUE and SBI.
A fourth fixture used two FILE directives referring to the same BIN, with a
nonzero first-track offset. The same four complete inspect outputs matched
after excluding decoder bindings, process IDs, generations and opaque reader
identifiers. The comparison included canonical discs, indexes, original and
consumed identities, access, normalized games, encoder selections and VFS paths.

| H2 fixture or rejection | H3 behavior |
| --- | --- |
| Cooked MODE1/2048 | The encoded range includes file-backed INDEX 00. The logical slice begins at INDEX 01. Declared pregap adds no bytes. |
| Raw MODE1/2352 and MODE2/2352 Form 1 | Every playable sector validates before the logical view is offered. Unaligned reads span sectors and each open has independent state. |
| Form 2, audio and mixed discs | Encoded bytes survive. Form 2 and audio tracks have no lossless logical view. OPL rejects a disc lacking the required single logical track before grouping. |
| Shared BIN and multiple FILE directives | Each track starts at zero in its exported BIN. Adjacent tracks within a FILE meet at the same byte boundary. Each new FILE directive establishes a new extent sequence, including repeated references to the same object. |
| Sidecar | A single matching native sibling supplies its complete original bytes. No match gives an absent SBI. Multiple matches, invalid header, incomplete records, invalid packed BCD and unsupported record types give InvalidData. |
| Access | Deflated CUE and SBI are replay-backed. Stored BIN is random access. Deflated BIN gives Unsupported with the efficient-random-access diagnostic. |
| Bad layout or bytes | Invalid ranges, missing INDEX 01, unaligned BIN length, malformed sync, incorrect mode and mismatched XA subheaders give InvalidData. Unsupported FILE types and track modes give Unsupported. |

The decoder contract rejects unordered, duplicate and out-of-extent indexes
during decoding. H2 could carry some invalid indexes as far as F3's encoder
validation. Detecting these structural errors before grouping also protects
presentations that consume a logical view without rendering a CUE.

## Selection and companion authority

| Operation | Input | Product | Guarantees and required operations |
| --- | --- | --- | --- |
| `retromount.cue-decoder/cd` | Identified `retromount.cue@1`, sequential minimum | `decoded_cd` | `lossless`, `original_extent`, `decode_scoped_cd`, `brokered_reads`, `raw_projection` |

The original CUE grant fixes identity, provenance, length and access.
The name supplies a display ID and disc naming context. The parser reads
the actual metadata with correlated binary callbacks. It creates bounded
intermediate state identified by the successful parse request on its serving
generation. The host asks for one FILE reference at a time, then resolves
the reference through the same referrer's G1/G2 namespace. The host supplies
the resolved length and access for each track interpretation. Local FILE and
track ordinals select only the corresponding offers of this decode.

Sibling pages contain native leaf names from the admitted namespace.
The decoder compares stem and extension using the baseline ASCII
case-insensitive rules. The final ordinal maps back to the exact enumerated
native filename. Literal backslash names on Unix and CP437-decoded ZIP
members use their original lookup rules. Display provenance never grants
an open. The host constructs the consumed list from successfully bound
companions, preserving first use and coalescing repeated track sources.

Each namespace request settles before the decoder receives the resulting
offer. There is one decoder binding throughout. When a scan uses a remote
upstream, the host reserves the decoder and transitive reader plan together.
An already enumerated object passed to the standalone compatibility API
can have a separate source session. That path completes a bounded metadata
window read before starting the decoder operation.
[Wire contract](../architecture/native-provider-protocol.md#scoped-track-aware-cd-decoding)

## Bounds, validation and ownership

| Resource | Bound or invariant |
| --- | --- |
| Metadata | 1 MiB CUE text, 99 FILE directives, 99 tracks in total, 100 indexes per track and 8192 UTF-8 bytes per relative reference. |
| Control traffic | Ordinary negotiated control and binary ceilings, at most 64 KiB each. At most one reference or track result per reply. |
| Siblings | At most 64 names per page, limited further by negotiated control bytes. The underlying namespace bounds enumeration to 131072 objects and 64 MiB of name data. |
| Intermediate state | The provider retains at most 16 parsed discs, plus bounded in-flight operations. A host export reservation covers each parse until its request-owned resource is released. |
| Encoded content | Actual efficient random-access BIN grant. Checked source alignment, multiplication and addition, positive playable length, ordered tracks and indexes, compatible sector sizes and complete final FILE extent. |
| SBI | The original grant supplies the authoritative length. Consecutive windows of at most 64 KiB use one reader. Each byte is requested once by the decoder. G2 retains its existing replay cost for separately positioned compressed-member reads. |
| Raw validation | Up to 432 playable sectors per admitted operation, with transfers of at most 27 sectors. Host cursor, FILE/track identity and returned exclusive end must all agree. |
| Projection | The host retains a generation and the encoded track dependency. An actual open reserves transitive capacity and creates a provider lease with typed geometry. The saved source offset is never added to a track-relative read. |

MODE1 validation checks sync and mode. MODE2 also checks the repeated
subheader and distinguishes Form 1 from Form 2. Validation continues to
the final playable sector even after seeing a Form 2 sector. The provider
revalidates sectors on each positioned read. It extracts 2048 bytes per
sector starting at byte 16 for MODE1 and byte 24 for MODE2 Form 1. A cooked
track uses a checked local slice and audio exposes its encoded content.

An invalid callback permanently fails the operation even if a success
frame follows. Open and read use the persistent runtime's independent
leases, serialized mutable state, release lane and settlement accounting.
A late successful parse owns its request ID and releases the provisional
resource before the worker releases its reservation. Publishing only encoded
slices allows the decoder to exit. A published raw logical view retains the
actual generation and upstream content through the last dependent open.

## Cutover and H4 obligations

Production preview, inspect, configured views and mount preparation share
typed intake. The low-level `CueDiscDecoder` facade invokes native recognition
and decoding and adopts its returned handles for standalone callers.
The production optical registry contains only the transitional CHD decoder.
The host CUE parser and raw-sector reader compile only in tests.
The frozen `reference_decoder` is also test-only. Its `read_cue` call
provides the former low-level behavior for comparison. Production intake
logs the identified input and qualified decoder on both success and failure.
The host SBI utility serves transitional CHD. Its successor can reuse the
provider's native leaf matching and window validation. H4 must still validate
the original CHD binding, codec geometry and subchannel dependencies.

The CUE decoder and F3 encoder have separate packages, executable bundles,
signatures and failure stages. The production host depends on neither
implementation. ZIP remains outside the host production dependency closure.
The CHD codec dependency remains under the existing H4 exception.

## Acceptance matrix

| Issue and cutover obligation | Executable evidence |
| --- | --- |
| Preserve complete track bytes, source offsets, both pregaps, additional indexes, multi-disc order and consumption | `ps1_duckstation_integration`, `zip_cp437_integration`, F3 and H3 mounted output oracles |
| Resolve references inside the selected scope, including contained parent traversal, exact native leaf identity and compressed members | G1 and G2 suites, `decoded_sbi_uses_the_literal_native_leaf`, deflated metadata and sidecar in H3 |
| Enforce strict logical projection before grouping across aliases and presentation documents | `ps2_cd_opl_integration`, `catalogue_composer`, H3 mixed-mode rejection and DuckStation success |
| Validate raw sectors, logical offsets, short reads, EOF, stability and independence of unrelated files | Raw reader reference tests, optical integration suites, H3 positioned reads and staged provider termination |
| Reject incompatible selection and malformed independent results without retry | `intake::cue_decoder` process tests against the installed first-party decoder |
| Bound metadata, canonical geometry and exports | Dense F3 integration fixtures, parser bounds test and `one_generation_publishes_more_raw_projections_than_export_slots` |
| Reclaim cancelled and late resources and reject invalid callbacks followed by terminal bytes | D3, G2, `late_optical_resources_are_released_after_cancellation` and the independent projection lease regression |
| Remove only decoding, then disable, pin and restore, preserving unrelated operations | H3 isolated prefix, retained F3 encoder-removal gate and H2 control probes |
| Rebuild, install and exercise each implementation through the common composer | Locked workspace, standalone native target, staging smoke, dependency inventory and hosted Linux workflow |

The four [per-operation cutover checks](phase7-runtime-extensibility.md#cutover-rule-for-every-migrated-operation)
are covered by the four H2/H3 inspect comparisons and mounted oracles,
the staged binding and resource observations, the isolated removal probes,
and restoration with a working independent decoder in the native suite.

## Mounted output and failure isolation

In an isolated nine-bundle prefix, `retromount.intake/identify-cue`
established `retromount.cue@1` alongside generic file evidence.
`retromount.cue-decoder/cd` decoded the CD. DuckStation selected
`retromount.cue-bin/set` for both discs and `retromount.basic/m3u`
for the playlist. OPL selected `retromount.logical-iso/iso`.

| Mounted output | Bytes | SHA-256 |
| --- | ---: | --- |
| Album disc 1 CUE | 323 | `7dc75635bbb499dec77c385db9b6b22cf3ce7da68b8b6a2d7fdb47f33e3aa6d8` |
| Album disc 1 track 1, MODE1/2352 | 2352 | `0d7256589b739db578e10be27d68ec6e2c3985357ec1d4dba47eb736ece511f9` |
| Album disc 1 track 2, audio | 7056 | `7aa7d04590c5ac15e0e321eaf29e8562d65037fd2323946740c6d7e61dfa0810` |
| Album disc 1 track 3, MODE2/2352 | 2352 | `216eaed1e90309f70df3785721539ebbf1ae6429ef7ed35a9356a7fb897471f0` |
| Album disc 1 SBI | 18 | `c2ce6c2b423536d39e9304726ff76b857a1c9af224331c11c08f7efc0ac027e6` |
| Album disc 2 CUE | 88 | `195c5a95b59d4393a161e97efc158f9ec51a72370a2c9f67a11bb1a2679e4c44` |
| Album disc 2 track 1, MODE1/2048 | 4096 | `e05455bcbbec58463277e8874036e57bdcf8c49c792a23ce03d6baba0765271c` |
| Album ordered playlist | 68 | `4b205598f3a7a6e9de6fc00513c58a49de026245e93d7867aa9314e05cc53025` |
| OPL CD/Game.iso | 4096 | `519438222fb1818691ee7aac9a256bb88ee4a4204faa756d17c170c264815673` |
| Independent DVD/Test Game.iso | 8192 | `6d40b56c7f87dd69cbf896733d9eab8d631cb1d2a5b994236972700504273e3a` |

All eight Album hashes matched on loose input, stored BIN with deflated SBI,
and stored BIN with both CUE and SBI deflated. Track 2 preserved all three
encoded sectors, its declared 150-sector pregap, file-backed one-sector pregap
and INDEX 02. The gate checked the complete VFS tree, sizes, full bytes and
alternating positioned reads from two descriptors, including offsets 2043,
2047, 2347, 2351, the last three bytes, EOF and beyond EOF.

The repeated-FILE mount resolved both references to one consumed BIN.
It published a 2048-byte first track from offset 2048 and a 4096-byte
second track from offset zero. Their different sector contents matched
the independent oracle. The decoder (PID 329050) exited before either read.

In the final live run, the loose Album decoder (generation 3, PID 328368) exited
before reads and no child remained. The two ZIP mounts retained only their ZIP
processes (PIDs 328548 and 328825) for the sidecar. Both OPL source forms
retained only their actual CUE decoder (generation 3, PIDs 329159 and 329315).
Killing that process failed the already-open CD read with EIO. The DVD still
matched its full digest. Truncating the backing archive in a separate mount
also failed a dependent read. Every unmount reported zero leases, exports,
slots, bytes and generations, and every retained child was reaped.

Removing only the decoder resulted in `MissingImplementation` for
`decoder for retromount.cue@1`. Disabling it gave `NoEligibleImplementation`
and pinning an absent implementation gave `UnsatisfiedPin`. Both DuckStation
and OPL failed atomically in each case. ROM, cooked ISO and transitional CHD
preparation continued to succeed. Restoring the bundle restored the mounts.
F3 separately removed the encoder and observed the missing CUE/BIN artifact
operation. A missing BIN now includes the requested reference in the
namespace diagnostic and preserves the underlying I/O error kind.

## Performance, scaling and process tests

The H3 gate generated a 50-minute MODE1/2352 disc at 75 sectors per second.
Debug-build inspect validated 225000 playable sectors (529200000 input bytes)
and produced the complete logical extent in 15.53 seconds on this Linux host
(12.79 seconds in the earlier gate run).
The timing includes discovery, provider startup, all sector validation and
preparation. A separate regression places a malformed XA subheader at sector
432 after an entire batch of Form 2 sectors and requires its exact diagnostic.

One preparation published 129 raw CD ISO files through a single decoder
generation. The process-wide counters showed zero exports and one management
slot after publication. The test opened each ISO and read the final two bytes
across EOF, then waited for every charge to settle. A 90-track sheet spanning
multiple control windows retained all 9000 indexes through preparation and
read back track 90. Input one byte over the 1 MiB limit failed explicitly.

The independent decoder constructs its own replies. Tests selected it with
the production implementation installed, injected invalid replies and process
exits at individual stages, and checked the established identity, qualified
failure and final accounting. A gated late parse and a gated late projection
open each received cancellation while their reservations remained charged.
On settlement, the test observed exactly one release of the resulting export
or lease. The test harness limits ordinary parallel preparations to two because
an optical preparation can hold six generations under the host's 16-child
limit. D3 and G2 continue to exercise saturation explicitly.

## Reproduction

Run staging and tests sequentially. The live Linux gates need access to
`/dev/fuse` and a FUSE unmount helper.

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
python3 -B scripts/cue_decoder_gate.py
python3 -B scripts/smoke_stage.py
python3 -B scripts/test_boundaries.py
python3 -B scripts/check_boundaries.py
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets --all-features -- -D warnings
git ls-files -z --cached --others --exclude-standard '*.md' | xargs -0 markdownlint-cli2
actionlint
git diff --check
```

## Local validation results

The locked Linux workspace passed 469 tests, including all 80 active
native-provider integration tests. The independent invocation of that target
also passed all 80. Its one ignored Linux test is the D3 live FUSE case,
which passed in its explicit invocation. The final sequential run passed D3,
E4, F1, F2, F3, F4, G1, G2, H1, H2, H3 and the nine-bundle staging smoke.
H3 performed seven live mounts and finished in 45 seconds. The hosted Linux
workflow requires all eleven gates. Dependency inventory passed all nine
boundary fixtures and the resolved production dependency check. Formatting,
strict workspace Clippy, Markdown lint, Actionlint and the diff whitespace
check passed. Cargo reported the existing redundant package homepage warning.

An initial Unix literal-backslash test selected a DuckStation output name
which the existing F3 encoder rejected as an invalid stem. The corrected
test exercises the standalone CUE decoder, supplies a different display name
and reads the SBI from the exact native sibling. The mounted H3 gate also
exposed the lost missing-BIN filename that was restored in the final decoder.

### Windows reproduction

On native Windows, run the staging and Cargo commands above using `python`
and a native Rust toolchain. To build the Windows GNU tests from Linux, install
the Rust target and put the MinGW-w64 tools on PATH.

```sh
export CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER=x86_64-w64-mingw32-gcc
export CC_x86_64_pc_windows_gnu=x86_64-w64-mingw32-gcc
export AR_x86_64_pc_windows_gnu=x86_64-w64-mingw32-ar
cargo check --locked --workspace --all-targets --all-features --target x86_64-pc-windows-gnu
cargo build --locked --workspace --bins --target x86_64-pc-windows-gnu
cargo test --locked --no-run --target x86_64-pc-windows-gnu -p retromount-cue-decoder-provider
cargo test --locked --no-run --target x86_64-pc-windows-gnu -p retromount \
  --test ps2_cd_opl_integration --test ps1_duckstation_integration --test zip_cp437_integration
```

Native Windows PowerShell returned `CommandNotFoundException` for
`Get-Command cargo`. WSL2 Rust 1.100.1 and MinGW-w64 GCC 13-posix passed
the locked, offline Windows GNU all-targets check, linked the workspace
binaries and built the four local test executables. The native
run used an isolated Windows TEMP directory with nine Windows descriptors,
executables and the catalogue. All four decoder unit tests passed there,
including the dense index table and metadata limit.

PowerShell `Start-Process` reported `Access is denied`
(`InvalidOperationException,Microsoft.PowerShell.Commands.StartProcessCommand`)
when launching each of `ps1_duckstation_integration`,
`ps2_cd_opl_integration` and `zip_cp437_integration`. Each invocation
returned exit code 1 before its test harness started. Full native Windows
integration confirmation remains pending hosted CI on this branch.
