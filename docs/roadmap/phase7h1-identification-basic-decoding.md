# Phase 7H1 identification and basic decoding

H1 moves all six standard recognizers and the four basic decoding signatures
into the installed `retromount.intake` provider. Preview, inspect, configured
views and mount preparation use one inventory, session and preparation.
Normalization still owns game grouping, platform derivation and enrichment.
The starting tree was clean. The fetched develop head was the requested G2
merge, `d86392f18b046458ad29ab03a90597752a9c4217`, with no intervening
changes. Both native Windows jobs on the G2 settlement amendment passed.
[Issue #228](https://github.com/lloydsmart/retromount/issues/228) ·
[G2 Windows job](https://github.com/lloydsmart/retromount/actions/runs/48432410590/job/148762258596)

## Installation and operation contracts

The seventh production bundle, `intake/`, contains an independently built
executable with a synchronous metadata serving loop. Recognition and basic
decoding share their metadata and lifecycle. Each signature has a separate
qualified operation ID and resolves independently. The F1 basic-file and
playlist encoder can still be removed and restored independently of intake.
H2–H4 can introduce optical readers without adding codec or reader-serving
state to this executable. The host, intake provider and codec providers build
as separate Cargo packages. Only the protocol is shared.

| Role | Accepted input | Product | Negotiated runtime |
| --- | --- | --- | --- |
| Identification | Admitted source metadata, extent, access and bounded prefix | Nonmatch or one observation for the advertised typed format | `identify_prefix` |
| Decoder | Exact `identified` input contract and one original offer | Requested `rom`, `bytes` or `text` with semantic ID and full original slice | `decode_original`, canonical major 1, lossless and original-extent guarantees |

The host finishes the prefix read before entering the recognizer lane. The
CHD signature needs eight bytes. A shorter object needs no read. A compressed
member uses the existing G2 reader and its reserved transitive chain. Intake
disallows callbacks. The reply parser bounds frame size, observation text and
complexity. The host limits recognizers per object and gives each the same
display metadata. Unsolicited fields, arbitrary attribution, foreign identities
and substituted extents fail validation. The original reader-export contract
and IPC v1 encoder adapter remain available.
[Wire examples and bounds](../architecture/native-provider-protocol.md#input-identification-and-original-extent-decoding)

## Evidence, context and admission

Recognition checks eligibility and exact catalogue definitions, then calls
every eligible recognizer. One implementation of each standard format must
be eligible, even for a restrictive profile. This makes partial installation
visible before generic recognition can consume the input. Removing only the
CHD recognizer therefore fails preparation of a CHD even with the generic
recognizer installed. A positive observation must name its advertised format
and major. The host supplies its qualified source from the serving binding.

The existing evidence resolver retains the observations and chooses structural
evidence ahead of hints, then generic evidence. Equal strongest candidates
require matching explicit context. A contradictory format fails. Explicit
context can refine generic File or Unknown, preserving the former context
identifier's semantics. When format context selects File, the applicable
file observation can still request ROM. The input definition supplies the
default basic product and permits alternatives. Incompatible product claims
at the winning format's strongest applicable tier fail explicitly.

The intake profile compares exact typed formats after recognition.
An excluded object retains its established identity and evidence in inspect.
A cooked ISO without media has the existing unsupported outcome. Explicitly
forcing ISO without media fails at context validation. Platform context stays
in normalization. Media context selects ISO behaviour and the profile requests
strict CUE projection before grouping. An explicit decoder preference or pin
is keyed by input contract in local provider policy. Selection checks actual
grant access, length, input, product, guarantees, semantic major and runtime.
Execution failure carries the selected operation and identity and terminates
preparation.
[ADR-017](../architecture/adr-017-representation-and-capability-contracts.md) ·
[Local policy and staging](../../CONTRIBUTING.md#development-installation-linux)

## G2 reference and H1 parity

Before migration the 447-test locked workspace passed, including the expanded
`basic_files` comparison. The comparison runs the same fixtures on loose,
stored and deflated sources. It checks provenance, decoded kind and ID,
normalized kind, original access, published path, extent, independent opens,
positioned reads, EOF and all bytes. The first reference run established
that an extensionless input publishes with the presentation's `.bin` suffix.

| Reference family or case | Established H1 identity and evidence | Decoding and presentation |
| --- | --- | --- |
| `Game.nes`, `Data.odd` | Both `retromount.file@1`, generic file observation | ROM becomes a normalized game. An ordinary extension stays bytes. IDs retain their original spelling and extension. |
| `Bare` | Legacy Unknown maps to `retromount.bytes@1`, generic extensionless observation | Bytes, ID `Bare`, published `Bare.bin`. |
| `README.txt`, `Manual.MD`, `雪.NFO` | `retromount.text@1`, filename hint | Strip the last extension from the semantic ID. Keep the presentation spelling and original bytes. The text hint for `.MD` wins over the generic file observation suggesting ROM. |
| Empty `Empty.dat` | `retromount.file@1` | Zero-length bytes and normal independent opens. |
| Unicode and non-UTF-8 filesystem names | Recognize the same display metadata as G2 | Native source identity and the checked reader survive lossy display conversion. The Unix fixture reads the file whose native name contains byte FF. |
| ISO | `retromount.iso@1`, case-insensitive hint | `transitional/iso` checks cooked geometry under explicit media. A valid sector image needs no ISO9660 filesystem. Empty and partial images still fail. |
| CUE/BIN | `retromount.cue@1`, case-insensitive hint | `transitional/cue` uses the admitted namespace for relative tracks and SBI and preserves mixed mode, pregaps, logical projections and pre-grouping OPL admission. |
| CHD | `retromount.chd@1`, structural `MComprHD` signature or filename hint | `transitional/chd` validates the image, media, tracks, optional subchannel and original native binding. A signature alone cannot validate a disc. |

Directory and Archive remain source concepts. The G2 identifier never
returned those legacy variants for enumerated members. Presentation still
consumes normalized content. In particular, mixed CHD/CUE DuckStation games
remain excluded as a whole. The earlier E1 decoder resolution, E3 profiles
and F1 original-byte presentation fixtures continue to exercise these boundaries.
[E1](phase7e1-resolution.md) · [E3](phase7e3-catalogues.md) ·
[F1](phase7f1-basic-encoder.md) · [G1](phase7g1-filesystem-source.md) ·
[G2](phase7g2-zip-container.md)

## Authority, lifetime and cutover audit

A successful basic reply must select offer zero, offset zero, the entire
broker length, the original access mode and exactly the requested product.
The host constructs canonical content with the admitted handle and native
source reference. The decoder can return a semantic ID but cannot use a
locator to create authority. Each open gets independent state. A stored ZIP
slice retains the archive bytes and a deflated member retains its actual ZIP
reader dependency. Neither requires a remote decoder reader.

Inspect records all negotiated recognizer bindings, the established contract
and evidence, admission and the selected decoder alongside `source_binding`
and the per-output `native_bindings`. These records are snapshots. Before
publication the host checks the intake generations used by this preparation,
the source namespaces and backing stability, and the output dependencies.
An unrelated unused serving generation can exit independently.

The production composer has no BasicInputIdentifier, ContextIdentifier or
BasicInputDecoder registration. The presentation and plan-builder facades
pass their session through typed intake. Only exact major-one optical
identities reach the local registry. The former lightweight CUE/basic
implementation is compiled only in unit tests as a G2 reference. Optical
naming is shared separately. ZIP stays outside the host's production closure.
The CHD dependency retains its H4 exception.

## Installed removal, independent implementation and malformed replies

The staged gate removes the production intake bundle and installs separate
fixture recognizer and decoder advertisements. It removes each required
recognizer in turn. All six incomplete inventories fail at recognition. It
also disables the specialised CHD recognizer while the other five remain,
then removes and restores each of the four decoding signatures separately.
Missing decoders produce `MissingImplementation`, disabled decoders produce
`NoEligibleImplementation`, and restoration selects the expected operation.
Restoring the production bundle recovers all original paths and bytes.

Independent implementations compete over `fixture.synthetic-format@1` and
`retromount.text@1`. Two structural observations are ambiguous. Matching
explicit context selects the synthetic format and its independently installed
bytes decoder. Incompatible context fails before decoder selection. Lowering
the competing observation to a hint resolves the ambiguity. The profile can
exclude that identity. Preferences and pins can select an eligible implementation
but cannot bind a decoder for a different input.

The native process fixtures send wrong majors, unadvertised identities,
invalid strengths, forged attribution, oversized and excessive evidence,
an ungranted callback, failures and process exits. Decoder faults include
foreign offers, offsets, partial and oversized lengths, changed access and
a mismatched semantic product. Cancellation tests gate an outstanding
recognizer or decoder and observe the cancellation. Settlement waits bound
worker cleanup before asserting zero slots, bytes, management slots, exports
and leases. A malformed G2 callback followed by an apparent success fails
both during H1 prefix inspection and on a published short member.
[Independent runtime fixtures](../../tests/native_providers/intake.rs) ·
[Container callback regression](../../tests/native_providers/container.rs)

## Live Linux results

The staged H1 gate mounted the following exact paths twice, from a directory
and from a ZIP with alternating stored and deflated members. Each mount
checked two descriptors, sizes, repeated and unaligned positioned reads,
crossing and beyond-EOF reads and complete file contents.

| Mounted path | Bytes | Input contract | Decoder operation under `retromount.intake/` | Encoder under `retromount.basic/` |
| --- | ---: | --- | --- | --- |
| `Game.NES` | 8,201 | file@1 | decode-file-rom | source-rom |
| `Raw.odd` | 14 | file@1 | decode-file-bytes | source-bytes |
| `Manual.MD` | 11 | text@1 | decode-text-text | source-text |
| `裸.NFO` | 6 | text@1 | decode-text-text | source-text |
| `Bare.bin` | 12 | bytes@1 | decode-bytes-bytes | source-bytes |
| `Empty.dat` | 0 | file@1 | decode-file-bytes | source-bytes |

The source operations were `retromount.filesystem/namespace` and
`retromount.zip/namespace`. For `Manual.MD`, `retromount.intake/identify-file`
reported generic file evidence with product ROM, and
`retromount.intake/identify-text` reported a filename hint. The host
established `retromount.text@1` in both runs. All six recognizer bindings
and every basic decoder binding shared generation 2 in each inspect run.
The loose mount had no serving children at
read time. The mixed ZIP mount retained exactly `retromount-zip-provider`.
Both unmounts reported zero leases, exports, slots, charged bytes and
generations. The existing G2 live gate additionally killed the ZIP provider,
verified replay EIO and continued reading a stored member. D3 passed both
mounted rounds including reads above 4 GiB and final zero resource counts.
[H1 executable gate](../../scripts/intake_gate.py) ·
[Mandatory Linux CI steps](../../.github/workflows/validate-rust.yml)

## Acceptance matrix

| #228 and per-operation cutover obligation | Executable evidence |
| --- | --- |
| Establish reference outputs for each family and preserve basic products | `basic_files`, `catalogue_composer`, `iso_opl_integration`, `ps2_cd_opl_integration`, `chd_opl_integration`, `ps1_duckstation_integration` and `zip_live_content_integration` |
| Collect all eligible evidence, establish identity, handle ambiguity and explicit context | `identity_resolution` unit tests and `intake::equal_structural_identities_require_agreeing_context_before_decoder_policy` |
| Verify semantics and decoder eligibility before local preference or strict pins | `native_providers::typed` cases and the independent intake process fixtures |
| Refuse invalid replies, provider exits and cancellation without publishing or rebinding | `intake::malformed_and_failed_intake_is_terminal_and_operations_settle`, `intake::cancellation_reaches_pending_identification_and_decode`, source replacement and G2 callback tests |
| Verify complete original bytes and authority after provider exit | `basic_files`, `content_publication` and the staged H1/G2 FUSE gates |
| Remove each migrated implementation, disable it independently and restore service | `scripts/intake_gate.py`, including all six recognition and four decoding signatures |
| Verify production composition, process reuse and installation boundaries | `catalogue_composer`, seven-bundle staging smoke, dependency inventories and all nine mandatory live gates |

## Reproduction and validation

The locked Linux workspace passed 452 tests, including all 68 active
native-provider integration tests. The harness ignores the D3 FUSE test
by default. It passed when invoked separately. E4 preserved host SHA-256
`e58e78ae186ea1e27aa373e80a7508db05617b5390f79a14a861177d495abe3e`
across removal, policy changes, rejection and restoration. F1–F4,
G1, G2 and H1 each passed with staged production executables. Development
staging built the host and each provider independently. The staging smoke
exercised installed native operations and the explicit IPC v1 fixture.
All nine dependency-boundary tests and the resolved production graph audit
passed. Rust formatting, strict workspace Clippy, Markdown lint, actionlint
and the whitespace check passed.

The Linux-hosted GNU Windows toolchain checked the locked workspace with all
targets and features and linked the intake and protocol test executables.
Native PowerShell reported `The term 'cargo' is not recognized` for
`Get-Command cargo`. Both executables were copied to a fresh Windows
temporary directory. PowerShell refused to start each with `Access is denied`
and `NativeCommandFailed`. Neither binary reached its test harness. Native
Windows execution for H1 therefore awaits the hosted Windows job.

Run builds and fixture execution sequentially from the checkout. Development
staging uses the configured Cargo provider root. The live gates require a
Linux host with FUSE and a usable unmount helper.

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
python3 -B scripts/smoke_stage.py
python3 -B scripts/test_boundaries.py
python3 -B scripts/check_boundaries.py
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets --all-features -- -D warnings
git ls-files -z --cached --others --exclude-standard '*.md' | xargs -0 markdownlint-cli2
actionlint
git diff --check
```

With a configured GNU Windows cross toolchain, reproduce the compile and
link checks separately.

```sh
cargo check --locked --offline --workspace --all-targets --all-features --target x86_64-pc-windows-gnu
cargo test --locked --offline --no-run -p retromount-intake-provider -p retromount-protocol --target x86_64-pc-windows-gnu
```

## H2–H5 obligations

H2 must consume the established ISO identity and explicit media, preserve
CD/DVD sector semantics and remove only the ISO bridge. H3 inherits the
scoped source namespace, companion and SBI lookup, strict CUE admission
and exact track extents. H4 must retain native CHD and subchannel bindings,
access guarantees and media validation before retiring the host codec.
H5 audits the remaining registrations and dependencies after those cutovers.
All four inherit exact identity, negotiated serving operations, atomic
preparation, retained transitive ownership and independent mounted reads.
[Per-operation cutover criteria](phase7-runtime-extensibility.md#cutover-rule-for-every-migrated-operation)
