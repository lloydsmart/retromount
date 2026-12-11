# Phase 7H5 registration audit

The maintainer accepted H5 on 11 December 2026 at audited merge commit
`adf96e26a8fc7dc8c4f96ac29c6167e4c0c2006b`. Phase 7I.1 is authorised
following formal close-out. [Audited tree](https://github.com/lloydsmart/retromount/tree/adf96e26a8fc7dc8c4f96ac29c6167e4c0c2006b)

## Acceptance criteria

[Issue #232](https://github.com/lloydsmart/retromount/issues/232) required the audit to:

* Run the complete optical and basic suites with external production operations only.
* Audit resolved production and build dependencies across supported targets and features.
* Remove host codec exceptions, format-specific lookup branches and migrated fallback dispatch.
* Verify that installed ISO, CUE/BIN and CHD decoders satisfy the common semantic-view and admission policy accepted in [H4a](phase7h4a-optical-semantic-parity.md).
* Verify metadata-driven preparation across every production input role and on-demand payload validation. Ordinary preparation must never require a whole-ROM or whole-disc scan.

## Installed inventory and boundaries

A fresh installation negotiated 24 operations across ten production providers.
The table gives each operation's local name within its provider. The inline
test fixture was disabled. [Staging inventory](../../scripts/stage_dev.py) ·
[Installation verification](../../scripts/smoke_stage.py)

| Provider | Role | Local operation names |
| --- | --- | --- |
| `retromount.filesystem` | Source | `namespace` |
| `retromount.zip` | Container | `namespace` |
| `retromount.intake` | Identify | `identify-file`, `identify-bytes`, `identify-text`, `identify-cue`, `identify-iso`, `identify-chd` |
| `retromount.intake` | Decode | `decode-file-rom`, `decode-file-bytes`, `decode-bytes-bytes`, `decode-text-text` |
| `retromount.cooked-iso` | Decode | `cd`, `dvd` |
| `retromount.cue-decoder` | Decode | `cd` |
| `retromount.chd-decoder` | Decode | `disc` |
| `retromount.basic` | Encode | `source-rom`, `source-bytes`, `source-text`, `source-disc`, `m3u` |
| `retromount.logical-iso` | Encode | `iso` |
| `retromount.cue-bin` | Encode | `set` |
| `retromount.native-chd` | Encode | `set` |

The resolved normal and build dependency audit passed for all 14 workspace
roots across target-specific edges, with all features and with defaults disabled.
Counting each root, the host closure contained 79 distinct package records and
the public protocol closure contained 13. Both were codec-free. Only the ZIP
provider owned the production ZIP dependency, only the CHD decoder owned
`chd`, and only the CUE and CHD decoders used the optical-sidecar library.
The host uses ZIP to construct test inputs. The default encoder registry is
empty. [Boundary checker](../../scripts/check_boundaries.py) ·
[Registry](../../src/output/encoder_registry.rs)

## Original findings and independent replay

| Finding | Remediation and observed result |
| --- | --- |
| H5-POSTGAP | Unsupported CUE timing could disappear during decoding. Positive POSTGAP on a one-sector CUE and the equivalent CHD failed for OPL and DuckStation, loose and in stored ZIP. Malformed timing and duplicate PREGAP failed before publication. Valid redundant zero timing and supported track-aware pregaps survived. [PR #266](https://github.com/lloydsmart/retromount/pull/266) |
| H5-REG-01 | Compiled input identity dispatch prevented an independently installed decoder from serving a new cooked format. A Python provider installed after freezing the host recognized `finalaudit.sector@2` and mounted all 8,192 expected bytes. The replay also checked the standard ISO control, missing media, strict pins and incompatible products. [PR #267](https://github.com/lloydsmart/retromount/pull/267) |
| H5-REG-02 | Selected-container expansion depended on a compiled format identity. The same host expanded `finalaudit.flatpack@3`, resolved a relative track companion in the selected namespace and mounted all 6,144 bytes. Inspect retained the container contract, archive path and member name. Directory enumeration kept the archive as one file. Missing, conflicting, disabled and incompatible requirements produced diagnostics. [PR #267](https://github.com/lloydsmart/retromount/pull/267) |
| H5-ZIP-PREFETCH | ZIP metadata discovery prefetched member payload. The stored 32 KiB and 2 MiB ISO controls each took five backing reads totalling 106 metadata bytes and eight recognition bytes across inspect, preview, configured preparation and live readiness. First open and EOF added zero. Two reads at offset 12,285 transferred 17 bytes each and the tail transferred nine, all byte-exact. [PR #268](https://github.com/lloydsmart/retromount/pull/268) |

The frozen host retained SHA-256
`9e86048b2abaf1a5379ab0d72d0384074a299e3d6a9dab7c614a34a1c1576b9b`
through both independent installations. The shipped routing and extension
gates also passed. [Routing gate](../../scripts/input_routing_gate.py) ·
[Frozen-host gate](../../scripts/frozen_host_gate.py)

## Optical semantics and preparation

Seven equivalent ISO, CUE/BIN and CHD inputs matched the complete 38,912-byte
logical CD oracle on loose and archived mounts. DVD controls matched 8,192 bytes.
Track-aware comparisons covered 35 complete files per backing, including SBI
and original CHD content with subchannels. Strict intake rejected audio,
multiple tracks, positive pregaps, additional indexes, SBI and subchannels
before grouping. Structurally eligible raw tracks returned I/O errors for reads
touching malformed sectors or Form 2. [Parity gate](../../scripts/optical_parity_gate.py)

The audit counted actual backing-reader transfers, including repeats.
Ordinary ROM, generic file, bytes, text and cooked CD/DVD ISO preparations
read only the eight-byte prefix on the measured fixtures. A 529,200,000-byte
BIN took zero bytes at preparation and first open. A crossing read touched two
2,352-byte sectors. A 225,000-sector CHD required 450,401 metadata bytes and
zero hunk payload during preparation. First open transferred zero. The first
cross-hunk read consumed 960 compressed payload bytes, a distant read 480,
and a same-hunk repeat zero. [Startup gate](../../scripts/optical_startup_gate.py) ·
[Preparation contract](../architecture/adr-015-host-brokered-content.md)

## ZIP compatibility and maintenance

The published ZIP 9.9.0 crate matched registry SHA-256
`07db37dec4a7c468df4723fba4cadb4822d1d0f10dbea367100b6a6881b2a9c9`.
All 51 retained files matched the reviewed inventory. Local changes covered
five Rust files and two README blank lines. The upstream MIT licence matched
byte-for-byte. I1 must distribute its copyright and permission notice.
[Published crate](https://crates.io/crates/zip/9.9.0) ·
[Vendored licence](../../crates/zip-provider/vendor/zip-9.9.0/LICENSE)

Forward discovery shares a 1,024-byte allowance across ZIP32, ZIP64 and
candidate retries. An exact-fit case succeeded and one additional requested
byte failed before publication. Fixed-record large-prefix ZIP64 took seven
reads totalling 194 bytes. The backwards comment search has its own bound.
Some valid displaced layouts require repacking. The provider maintainer owns
upstream release and advisory monitoring, reviewed backports and patch
retirement once an unmodified release preserves the bounds, candidate
precedence and supported behaviour and passes the compatibility, physical-read,
lifecycle and dependency gates. [G2 policy](phase7g2-zip-container.md)

## Validation and outstanding risks

Linux passed 484 locked workspace tests on the complete rerun, the separately
invoked live FUSE persistent-reader test, all 14 installed gates and 11
architecture boundary tests. Staging smoke, resolved dependency checks,
formatting, strict Clippy, Markdown and Actions lint passed. Native Windows
Server 2025 staged the providers and passed 451 tests on the exact audited
merge commit. [Linux job](https://github.com/lloydsmart/retromount/actions/runs/48781310688/job/149970184702) ·
[Windows job](https://github.com/lloydsmart/retromount/actions/runs/48781310688/job/149970185194)

Both CodeQL analyses run on every PR to develop or main. PR #268 passed with
vendored production Rust in scope. [CodeQL result](https://github.com/lloydsmart/retromount/runs/149964737139)

| Alert | Reviewed disposition |
| --- | --- |
| [#24](https://github.com/lloydsmart/retromount/security/code-scanning/24) | Dismissed individually. The Windows ACL unit test checks GetAce success before dereferencing. |
| [#25](https://github.com/lloydsmart/retromount/security/code-scanning/25) | Dismissed individually. The fixed password is test data for AES password verification. |
| [#26](https://github.com/lloydsmart/retromount/security/code-scanning/26) | Dismissed individually. The fixed password is test data for authenticated decryption and tampering. |
| [#27](https://github.com/lloydsmart/retromount/security/code-scanning/27) | Open, non-blocking unused-parameter note in vendored extraction code. |

The first Linux workspace run hit the filesystem provider's serving deadline.
Controlled probe and serving delays reproduced the failure of each handshake
separately on the pre-H5.2 and audited hosts. Historical temporary directories
were unavailable, so the audit reconstructed the original witnesses. The
original intermittent scheduling triggers were not reproduced. Dependency
retirement affecting live readers, startup latency and intermittent WSL2
teardown remain open for installed-product conformance in I2.
[Phase 7I obligations](phase7-runtime-extensibility.md#7i-installed-distribution-conformance-and-final-cutover)

The maintainer holds the independent report, replay commands and measurements
in evidence directory `h5-final-20261211.ONQDSzZ8`. This private evidence is
held outside the repository. All 281 manifest entries verified. The SHA-256
of the checksum manifest itself is
`e140bb17f2989442f10ba47b06297fc85cc616849176089eb5662f711a7e8d2e`.
