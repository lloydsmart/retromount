# Phase 7H4. CHD decoder and native binding

The tenth installed provider, `retromount.chd-decoder/disc`, interprets CHD
media and serves decoded bytes. The existing `retromount.native-chd/set`
encoder publishes the independently bound original and optional SBI. A
DuckStation game can therefore outlive its decoder. An OPL logical ISO keeps
its decoder and its original backing for the lifetime of the output.

The starting checkout was clean. Fetch confirmed H3 at `f9c038e`. The only
intervening merge on develop was PR #261 at `22b646d`, which added the H4a
semantic-view parity requirement to the roadmap. H4 uses that develop
revision. The H3 reference had 469 passing workspace tests, 80 active native
integration tests, eleven Linux gates and nine production bundles.
[Issue #231](https://github.com/lloydsmart/retromount/issues/231) ·
[H4a roadmap change](https://github.com/lloydsmart/retromount/pull/261)

## Contract and authority

H1 recognition establishes `retromount.chd@1`. Resolution requires semantic
major 1, the `decoded_chd` product, actual random access, `decode_chd`,
`chd_projection`, `brokered_reads`, `lossless` and `original_extent`. The
ordinary preference and strict-pin rules select one serving generation.
Its metadata determines media. An error retains the established identity and
selected operation. A deflated ZIP member fails the random-access requirement.

The broker sends the original offer and a native leaf name. The provider's
seekable adapter can fetch any checked range in that offer on dependency zero.
Each correlated callback has a positive count up to 64 KiB, and positive short
replies advance the cursor by their actual length. A zero-progress upstream
read inside the extent fails the operation. The host reserves all known
upstream generations, checks the backing on entry and completion, and latches
any callback error. H3's raw and SBI inspection still use forward-only
windows. Positioning applies only to CHD inspection.

The report echoes the creating request ID and a typed original extent. The
host checks the offer, starting offset, exact length and access against the
actual grant. It validates the canonical media report, obtains any CD sidecar
in the admitted namespace, then constructs `ValidatedChd` from the original
object and its native origin. The host derives each projection from that same
grant. Track provenance, filenames, returned paths and reader IDs cannot
supply original-byte authority. The standalone facade preserves a caller's
revocable grant. C2 publication retains only handles used by the output.
[Wire contract](../architecture/native-provider-protocol.md#chd-decoding-and-positioned-inspection) ·
[Host validation](../../src/native/chd_disc.rs)

## Media and reader semantics

| View | Canonical geometry and ownership |
| --- | --- |
| DVD | DVD metadata, 2048-byte units and nonempty whole sectors. One logical extent starts at zero. |
| CD track | MODE1 outputs 2048 bytes per sector. MODE1_RAW, MODE2_RAW and AUDIO output 2352. Internal frames have 2448 bytes. Ordered track numbers, data/audio kind and exact original provenance survive. Exposed track offsets start at zero. |
| Pregap and padding | A declared pregap reduces the encoded sector count. A file-backed pregap stays in the encoded view and supplies INDEX 00 at zero and INDEX 01 at the first playable sector. Every track has playable content. The next internal track starts after the declared frame count rounded up to four. |
| Subchannel | RW and RW_RAW retain their normal and raw classifications. Each subchannel view takes 96 bytes starting at byte 2352 of each encoded frame. DuckStation preserves the same bytes inside the original CHD. |
| SBI | CD inspection pages same-directory native leaf names. The provider selects a unique ASCII-case-insensitive stem and extension. The host checks that ordinal against the actual eligible leaf. The provider validates the complete header, 14-byte records, BCD positions and Q record type in bounded windows. Publication retains the complete sidecar grant, including replay access. |

The host checks count, order, both pregaps, unit size and checked padded extent
arithmetic. It derives indexes and lengths from a closed wire schema. Unknown
fields and media tags fail decoding. The provider rejects parent/delta images,
unsupported media, postgaps and unsupported track or subchannel types. CD CHD
retains its historical track and subchannel views. H4a owns logical CD
projections and cross-format admission policy.

A lazy handle carries the selected generation, one original dependency and
typed DVD, track or subchannel geometry. Open echoes dependency zero, geometry
and length. It allocates only a lease descriptor. The first admitted read
initializes `chd::Chd` and the lease's private four-hunk LRU. Each read
installs its own correlated callback context on the dispatch thread. A single
lease reads the final projected bytes, including unaligned accesses and the
partial last logical hunk. Separate opens have independent cursors, maps and
caches. Completed inspections release their temporary exports immediately.
[Provider](../../crates/chd-decoder-provider/src/main.rs) ·
[Hunk reader](../../crates/chd-decoder-provider/src/reader.rs) ·
[Shared SBI implementation](../../crates/optical-sidecar/src/lib.rs)

## Allocation, admission and cancellation

Pinned `chd` 0.4.0 builds its map and codecs during open. Compressed v5 maps
can hold both packed input and expanded entries. Legacy map conversion can
hold two representations. Metadata references lead to length-sized
allocations, CD codecs can allocate hunk-sized scratch, and reading a hunk
needs both a destination and compressed working storage. These allocations
live in the provider, outside the host's transport byte accounting.

| Provider check before allocation | Bound |
| --- | --- |
| Logical extent, hunk size, hunk count | 128 GiB, 1 MiB and 4,194,304 respectively. Legacy declared count must agree with the logical geometry. |
| Packed v5 map | 64 MiB, with its complete extent inside the original. Plain and legacy map extents are also checked. |
| Metadata | At most 1024 distinct records and 1 MiB aggregate payload. Every link header and payload must fit. Cyclic links fail. |
| Hunk entries | Stored blocks have the expected hunk size. Compressed blocks are bounded by twice the hunk size plus 4096 and by the source extent. Self references must resolve to a valid terminal hunk. They are flattened before any library read. |
| Initialized reader or inspection | Reserve 4, 32 or 64 bytes per hunk for plain v5, compressed v5 or legacy maps respectively, plus packed map bytes, 24 hunk sizes and 4 MiB. Atomic reservations across one provider generation total at most 512 MiB. Dropping an image returns its reservation. |
| Unopened views | No decoder map, hunk cache, open lease or persistent export per view. The standard host endpoint export limit remains 128. |

A provider unit test holds reservations from two threads, reaches the
generation ceiling, releases both images and reacquires the entire budget.
The estimates cover known map expansion, codec and cache work. They are
admission limits for trusted provider code. Allocator overhead and internal
third-party codec allocations can differ from the estimate. The checks leave
room for a dual-layer DVD with ordinary 32 KiB hunks, while an image exceeding
the bounds fails explicitly. Parsed metadata and image state are private to
an inspection or a reader. There is no process-wide image cache.

A gated short-read backing exercised cancellation during actual inspection,
lazy reader initialization and the compressed-hunk fetch of a logical read.
A different native peer returned a successful parsed export or open lease
after cancellation. Both remained charged until settlement and received one
release. The ADR-016 grace period and process reaping bound an uncooperative
library call. CPU work inside an individual codec call has no cooperative
interrupt. D3 exercises saturation, transitive admission and retirement
separately. In the 129-DVD collection, the published tree held zero leases,
zero exports and one decoder generation. Each view subsequently opened and
returned its expected tail. Final host usage returned to zero.
[Preflight](../../crates/chd-decoder-provider/src/image.rs) ·
[Runtime and scale tests](../../tests/native_providers/chd_decoder.rs)

## Reference comparison and mounted evidence

Before editing, all 34 H3 tests in the OPL CHD, DuckStation and ZIP live
integration targets passed. The same targets passed after migration. Three
complete inspect snapshots were also compared at identical source paths.
Comparison omitted process IDs, generations, decoder binding and opaque reader
handle IDs. Naming, provenance, recognition, selection, canonical geometry,
normalized content, output names, lengths and encoder operations compared
equal. The digest is SHA-256 over sorted, indented comparison JSON.

| Reference and migrated input | Comparison digest |
| --- | --- |
| Loose two-disc DuckStation set | `1eebf056d710349974f66732dfc5e926f584bae15e92895d79aa12d88a834d86` |
| Stored-ZIP two-disc DuckStation set | `1efe7e068b2e69407fc18d062613546c0d3d05e993f8226e45b97f394d49a196` |
| Stored-hunk v5 DVD | `6aa35757f1a5fc8c8261da239c6add856773a142deb2ad019395f1b83c31cd79` |

Ten additional inspect comparisons held the other nine providers constant
and ran the original H3 host against H4 on identical paths. They covered
loose and stored-ZIP variants of three two-track v5 CDs (MODE1/RW,
MODE1_RAW/RW_RAW and MODE2_RAW/RW, each followed by audio) and two
32 MiB compressed DVDs (v3 and v4). The CDs included four-frame padding,
declared and file-backed pregaps, and stored or deflated SBI. Each H3 trace
selected `transitional/chd`, each H4 trace selected
`retromount.chd-decoder/disc`, and all ten normalized snapshots matched.

The H4 gate compressed 1025 v4 zlib hunks with a repeating deterministic
pattern. Only one 2048-byte sector of the last 32 KiB hunk is logical.
Both descriptors, non-contiguous reads, sector and hunk crossings, tail and
EOF matched. A full reread of 33,556,480 bytes yielded SHA-256
`4e00ee2ce03f65d992cf36402a5dd7be4b9dda5b9a3aad98ab3e2e22421e31fa`.
Measured local debug-build preparation took 0.162 s for loose input and
0.174 s for stored ZIP. Full mounted rereads took 2.816 s and 2.598 s.
The dual-layer-sized v5 test represented 8,543,795,200 logical bytes in
130,582 encoded bytes using one compressed hunk and a 260,736-entry map.
It exercised independent leases and offsets above 4 GiB. One local run took
0.201 s to prepare and 0.245 s for two cold reads and a cached tail read.
These fixtures measure map handling and deterministic reads. Corpus-wide
codec throughput and physical-disc compression ratios remain unmeasured.

| Mounted presentation | Bindings, lifetime and bytes |
| --- | --- |
| OPL, loose and stored ZIP | `retromount.chd-decoder/disc` generation 3, PIDs 485349 and 488585. `retromount.logical-iso/iso` exited after publishing. Killing the decoder failed a read on the primed descriptor. The independent 4096-byte ISO remained readable. |
| OPL, changed stored ZIP | Decoder PIDs 491817 and 493960. Truncating or replacing the archive failed an already cached read and a new open. |
| DuckStation, loose | Decoder PID 496226 and both encoders exited before reads. No serving children remained. The original Disc 10 CHD (2724 bytes), Disc 2 CHD (2833), SBI (18) and ordered relative M3U (70) all matched. |
| DuckStation, stored ZIP | Decoder PID 496371 exited. ZIP PID 496354 served the deflated SBI. Both CHDs and the playlist matched loose bytes. The selected encoders were `retromount.native-chd/set` and `retromount.basic/m3u`. |

The original SHA-256 digests were
`94a7e9842bdfc9f0f7f02bd2cd156e6cbc51594cf5efb8e803093b4d3d2895e6` (Disc 10),
`eba96c9fe70314e38e80a4816bf314856b560cb902c08819c5b9ce860be3c83f` (Disc 2)
and `c2ce6c2b423536d39e9304726ff76b857a1c9af224331c11c08f7efc0ac027e6` (SBI).
Every H4 unmount reported zero leases, exports, slots, bytes and generations
and reaped its children. The separate decoded CD fixture compares *every*
encoded track and subchannel byte against the manufactured 2448-byte frames,
including both subchannel formats, loose and stored-ZIP input, both pregaps,
independent descriptors and the four-frame track boundary.
[Live gate](../../scripts/chd_decoder_gate.py) ·
[Decoded CD oracle](../../tests/native_providers/chd_decoder.rs)

Parent/delta images and unsupported media, track types, subchannel types and
postgaps produced unsupported-format errors. Truncated or malformed headers,
maps, track metadata and SBI records failed validation with invalid-data
errors. A DVD tag still requires the parser to accept any accompanying CD
metadata. The preflight moves malformed map offsets and cyclic self references
to preparation-time rejection, before they can cause an out-of-bounds or
recursive library read. Deflated CHD members failed access eligibility with
the established CHD identity. Decoder removal and encoder removal reached
their respective resolution stages.

### Owner review of the Linux FUSE reader policy

The unit of selection is the published VFS backing at open. Native rendering
converts broker slices and remote readers into `ReaderBacked` artifacts.
Publication adopts those handles. Inline bytes and UTF-8 become `Inline`.
Publication rejects an unbound `Source` locator. The FUSE adapter sets
`FOPEN_DIRECT_IO` on each `FileBacking::Reader` open. An extension,
presentation name or provider ID plays no part in the decision.
[Rendering](../../src/native/render.rs) · [Publication](../../src/core/content_broker.rs) ·
[FUSE open](../../src/mount/fuse_fs.rs)

| Published content | Backing and ordinary reads |
| --- | --- |
| Basic ROM, bytes and text passthrough | Reader over the admitted extent, direct I/O. |
| Cooked ISO, native CHD, original SBI and CUE/BIN track slices | Reader over the original file or archive member, direct I/O even after the decoder exits. |
| Decoded DVD logical ISO and raw-track logical projection | Reader retaining its selected decoder and backing dependencies, direct I/O even on an internal hunk-cache hit. |
| Deflated ZIP content, including a replay-backed SBI | Reader retaining the actual replay dependency, direct I/O. Access costs and restrictions of that reader still apply. |
| Generated inline M3U or CUE text | Inline VFS bytes, ordinary kernel caching. |

With H3's cached-open policy, the initial H4 regression test read a primed
range successfully after its decoder died. Direct I/O sends ordinary reads through the FUSE reader and bypasses
FUSE file-data caching and kernel read-ahead for those reads. Each independent
open gets a private reader. A read advances its file offset and pread leaves
it in place. Both allow unaligned reads.
Source-file OS caches, provider buffers and userspace buffering can still
affect timing. Memory mappings fault pages independently. Bytes already
returned to the application, including resident mapped pages, cannot be
revoked by this policy.
[Linux FUSE I/O modes](https://docs.kernel.org/filesystems/fuse/fuse-io.html)

### Mapping and failure evidence

The H4 gate records the actual INIT negotiation per mount. On x86-64 Linux
`6.6.87.2-microsoft-standard-WSL2`, the kernel offered
`FUSE_DIRECT_IO_ALLOW_MMAP` and the host included it in its reply.
The probes opened files read-only, used `PROT_READ` and SHA-256 compared
the entire mapping with independently generated expected bytes.

| Probe | Ordinary access | MAP_PRIVATE | MAP_SHARED |
| --- | --- | --- | --- |
| 8192-byte loose ROM | Independent descriptors matched. After same-byte replacement, repeated reads on the original open returned EIO. A second ROM remained readable. | Matched | Matched |
| 4096-byte cooked ISO, loose and stored ZIP | Independent descriptors matched. Readable after the CHD decoder exited. | Matched | Matched |
| 33,556,480-byte decoded DVD ISO, loose and stored ZIP | Independent descriptors, unaligned reads and complete rereads matched. Repeated reads on a primed descriptor failed after decoder termination. Archive replacement and truncation also failed existing reads and fresh opens. | Matched | Matched |
| 2724- and 2833-byte native CHDs, loose and stored ZIP | Original bytes matched with the decoder already gone. Truncating loose Disc 2 failed repeated reads while Disc 10 remained readable. | Matched | Matched |
| 18-byte SBI, loose and replay-backed ZIP | Original bytes matched. The ZIP provider remained for replay. | Matched | Matched |
| Kernel without the INIT capability | Ordinary direct-I/O policy still selected by the adapter. This configuration was unexecuted locally. | Unexecuted | Unexecuted. Linux normally rejects this mapping with ENODEV. |

For a failure check the gate primes bytes 1–7 and repeats both `read` and
`pread` three times on the same unbuffered descriptor, requiring EIO each
time. The private-mapping fault probe runs in its own subprocess. On both DVD
mounts it read the resident first byte after killing the decoder and received
SIGBUS on access to the last byte. The healthy shared mappings were closed
before this failure probe. These observations do not establish when a page
will be evicted. Kernel fault-around or read-ahead for a mapping can populate
pages that the application has yet to touch.

On an older kernel the gate reports each ENODEV refusal as unsupported. It
skips the post-failure mapping probe if private mapping itself is unavailable
and still checks dependent ordinary reads. The adapter keeps direct I/O. An
application that requires shared mmap must use a capable kernel or support a
different read path. Enabling ordinary page caching for that application would
require reliable invalidation across source changes and provider death to
preserve the existing failure contract.
[Live regression](../../scripts/chd_decoder_gate.py) ·
[Isolated probe](../../scripts/fuse_mapping_probe.py)

### Cached and direct-I/O mount timings

Both hosts and their providers were independently built with locked Cargo
dev profiles and rustc 1.100.1. The cached host was built from
`22b646dc2b672059fcb58fd2e98c703adb9f2955` (H3 plus roadmap changes).
The H4 host used the amended working tree. Both mounted the same 8,388,608-byte
`Bench.nes` via the flat presentation on WSL2, Intel Core i7-1365U, x86-64,
with the loose source in Linux ext4 temporary storage. Neither mount retained
a provider child during the timed reads. This measures the passthrough path.

Elapsed milliseconds are shown separately for each round. Each workload
started on a fresh mount and repeated on the same unbuffered descriptor.
Round 1 ran H3 first and round 2 ran H4 first. The original source had just
been written and the underlying OS cache was left alone. “First” means the
first consumer read on that mount, with no claim of cold physical storage.
Timing includes Python's syscall and buffer handling. Byte checks ran outside
the timed interval.

| Accesses per pass | Phase | H3 cached, rounds 1 / 2 (ms) | H4 direct, rounds 1 / 2 (ms) |
| --- | --- | ---: | ---: |
| 1024 × 64-byte pread, 65,536 bytes | First | 2.384 / 0.758 | 50.936 / 76.566 |
| Same 1024 preads | Repeat | 0.414 / 0.290 | 50.388 / 50.355 |
| 64 × 128 KiB read, 8,388,608 bytes | First | 6.093 / 8.336 | 10.434 / 9.403 |
| Same full sequential read | Repeat | 2.775 / 2.749 | 8.329 / 7.487 |

The positioned loop visits 16 pages repeatedly in a fixed permuted order
at offset 11 within each page. H3 can serve nearly all these reads from
the FUSE page cache. H4 incurred about 49 µs per call on each repeat pass,
a material regression for this access pattern. The sequential repeat was
2.7–3.0 times slower. All eight benchmark mounts returned the complete
expected bytes and settled to zero retained native resources.

Retain direct I/O for live reader-backed files. It preserves source and
provider failure visibility through ordinary reads across formats. Inline
outputs can continue using cached reads. A per-format exception would expose
the same failure on file-backed ROMs or native passthrough. An invalidation
design would have to detect both provider retirement and out-of-process
backing changes and invalidate affected kernel pages before another read.
Clients requiring shared mmap depend on the negotiated capability. The local
machine exercised the capability-present path.
[Benchmark](../../scripts/fuse_io_benchmark.py)

To reproduce the comparison on a FUSE-capable Linux host, run from the H4
working tree using fresh prefixes and the same Cargo profile for both builds.

```sh
work=$(mktemp -d)
mkdir "$work/src"
git archive 22b646dc2b672059fcb58fd2e98c703adb9f2955 | tar -x -C "$work/src"
python3 -B "$work/src/scripts/stage_dev.py" "$work/h3"
python3 -B scripts/stage_dev.py "$work/h4"
python3 -B scripts/fuse_io_benchmark.py "$work/h3" "$work/h4"
python3 -B scripts/chd_decoder_gate.py
```

## Per-operation cutover and acceptance matrix

| Requirement | Executable evidence |
| --- | --- |
| #231 §§1, 5, 7, 15. Canonical behavior and complete bytes | `chd_opl_integration`, `ps1_duckstation_integration`, `zip_live_content_integration`, provider cache unit tests and H4 gate. Covers stored/deflated SBI, stored/compressed hunks, all-parts, ordered multi-disc, mixed CHD/CUE exclusion and malformed/unsupported inputs. |
| §§2–4, 11. Selected contract and original authority | `competing_chd_contract_must_match_identity_major_and_runtime`, `independently_selected_chd_requires_complete_original_and_canonical_geometry` and `typed_native_chd_view_uses_the_decoders_original_broker_grant`. The official provider stays installed beside the pinned independent peer. Tests reject partial or shifted offers, wrong modes/IDs, extra fields, invalid DVD/CD units/counts, ordering, pregaps, forged indexes, subchannel format and foreign SBI. |
| §§6, 9–10. Reads and resource ownership | `chd_late_resources_and_denied_projection_callbacks_settle` checks late resources, forged open dependency/geometry/length and forbidden callbacks followed by terminal bytes. The actual short-read source, shared-original, 129-view and dual-layer tests exercise private leases, cancellation, stability and final accounting. D3 and G2 retain transitive saturation coverage. |
| §8. Scoped SBI | H3/CUE, DuckStation and H4 suites exercise unique and ambiguous same-stem names, malformed records, stored and replay-backed bytes, original scope and an otherwise valid foreign sibling. |
| §§12–13. Production delegation and packaging | `stage_dev.py`, `smoke_stage.py`, `test_boundaries.py`, `check_boundaries.py`. Host and provider build independently. Only the CHD decoder's direct `chd` edge authorizes its reviewed codec closure. ZIP retains its separately scoped edge. |
| §14. Remove, disable, pin, restore | H4 stages ten bundles, removes only `chd-decoder`, then exercises disablement and an unsatisfied strict pin. The established `retromount.chd@1` reports `MissingImplementation`, `NoEligibleImplementation` and `UnsatisfiedPin` respectively. Basic, ISO and CUE preparations succeed in each state. Restoring normal discovery prepares and mounts CHD. F4 separately removes the native encoder. |
| §15 and the roadmap cutover rule | H4 mounts actual installed providers. H1, H2, H3 and F2 verify binding transitions for mixed inputs. F4, H4 and the independent CD oracle compare published bytes through real opens. Linux CI requires all twelve gates. |

Preview, inspect, configured runs and mount preparation share native intake.
The production registration and `transitional/chd` dispatch have been removed.
`ChdDiscDecoder` delegates to native recognition, resolution and publication.
`ValidatedChd::verified` has one construction site after canonical validation.
The old host hunk reader was moved into the provider. Generic reader cursors,
sector readers and canonical content types remain available to their callers.
The host SBI reference is test-only. Production CUE and CHD reference the
small dependency-free SBI utility. Neither provider depends on the host.
The host normal and build graph has no CHD codec, across all features and
targets. The inventory's former host exception has been removed.

## Reproduction

Use a Rust development checkout with Python 3.11 or newer. The mount gates
require Linux, accessible FUSE and a working unmount helper. Run builds and
fixture suites sequentially.

```sh
python3 -B scripts/stage_dev.py --cargo-provider
cargo build --locked -p retromount-fixture-provider
cargo test --locked --test chd_opl_integration --test ps1_duckstation_integration --test zip_live_content_integration
cargo test --locked --test native_providers intake::chd_decoder -- --nocapture
cargo test --locked --test native_providers
cargo test --locked --workspace --all-features
cargo test --locked --test native_providers brokered::persistent_gate::live_fuse_persistent_readers -- --ignored --exact --nocapture
for gate in frozen_host basic_provider logical_iso cue_bin native_chd filesystem_source zip_container intake cooked_iso cue_decoder chd_decoder
do
  python3 -B "scripts/${gate}_gate.py" || exit 1
done
python3 -B scripts/smoke_stage.py
python3 -B scripts/test_boundaries.py
python3 -B scripts/check_boundaries.py
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets --all-features -- -D warnings
git ls-files -z --cached --others --exclude-standard '*.md' | xargs -0 markdownlint-cli2
actionlint
git diff --check
```

To repeat the historical comparison, stage `f9c038e` and H4 into separate
prefixes with `scripts/stage_dev.py PREFIX` from their respective checkouts.
Use `collection` from `scripts/native_chd_gate.py` to make the loose and ZIP
DuckStation inputs. Use `optical_collection` from `scripts/logical_iso_gate.py`
for `Test Game.chd`. Run each prefix's `bin/retromount inspect INPUT
--presentation duckstation --json` or `--presentation opl` against the
same absolute paths, using each prefix's catalogue and provider root. Check
the old and new decoder bindings first, then compare the remaining JSON as
described above. The stored snapshot digests include the original source
paths, so a different fixture directory changes the digests on both sides.

For Windows GNU cross-validation, use the matching MinGW-w64 C compiler and
archiver. The local build used the following locked, offline commands.

```sh
export CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER=x86_64-w64-mingw32-gcc
export CC_x86_64_pc_windows_gnu=x86_64-w64-mingw32-gcc
export AR_x86_64_pc_windows_gnu=x86_64-w64-mingw32-ar
cargo check --locked --offline --workspace --all-targets --all-features --target x86_64-pc-windows-gnu
cargo build --locked --offline --workspace --bins --target x86_64-pc-windows-gnu
cargo test --locked --offline --no-run --target x86_64-pc-windows-gnu -p retromount-chd-decoder-provider
cargo test --locked --offline --no-run --target x86_64-pc-windows-gnu -p retromount --test chd_opl_integration --test native_providers --test ps1_duckstation_integration
```

## Platform validation

The locked Linux workspace passed 475 tests, including all 89 active
native-provider integration cases. A separate invocation of the native-provider
target also passed all 89. The single ignored case passed in its explicit D3
FUSE invocation. A final sequential run passed D3, E4, F1–F4, G1, G2,
H1–H4 and ten-bundle staging smoke. Ten dependency-boundary tests and the
all-target, all-feature normal/build graph passed. Formatting, strict workspace
Clippy, Markdown lint, Actionlint and the diff whitespace check passed. Cargo
also reported the existing redundant package homepage warning.

The Windows GNU all-targets check, workspace binary links and four test
executable links passed. Native Windows PowerShell could not find Cargo
(`Get-Command cargo` returned `CommandNotFoundException`). A native run used
a fresh Windows TEMP directory containing the catalogue, ten Windows provider
descriptors and their executables. PowerShell `Start-Process` reported
`Access is denied` for the CHD provider unit harness, `chd_opl_integration`,
`native_providers` and `ps1_duckstation_integration`. Each invocation exited
with code 1 before the test harness started. Native Windows execution on H4
remains pending hosted CI.

## Remaining roadmap work

H4a owns equivalent canonical logical views across ISO, CUE/BIN and CHD,
whole-disc eligibility and format-independent optical admission. H5 audits
all registrations, all target/feature production dependency closures,
remaining format-specific lookup and the post-H4a external-only suites.
I1 owns final distribution packaging and I3 owns IPC v1 retirement.
