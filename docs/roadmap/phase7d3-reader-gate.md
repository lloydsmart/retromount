# Phase 7D3 synthetic persistent-reader gate

The Linux acceptance run passed on WSL2 kernel `6.6.87.2-microsoft-standard-WSL2` at the PR #244 baseline (`6ffa0fb`) plus the uncommitted gate changes. Two real mounts served an 8,589,934,789-byte synthetic file. The source generates just the requested transfer. The decoder gets its bytes by asking the host to read its private upstream lease. [Issue #217](https://github.com/lloydsmart/retromount/issues/217)

## Acceptance matrix

Test names below are filters for `cargo test --locked --test native_providers`. The live test has its own invocation below.

| # | Executable tests | Observed evidence |
| --- | --- | --- |
| 1. Independent readers | `independent_nested_readers_repeat_complete_sessions`, `independent_native_leases_and_bounded_extents` | Both topologies served overlapping, unaligned reads above 4 GiB. The byte oracle includes the high offset word. Interleaved reads advanced separate per-open counters. A 13-byte request returned seven bytes, a crossing read returned three, and empty and EOF reads returned zero. In the focused Linux run the largest provider peak virtual size was 207,524 KiB and the largest resident high-water mark was 3,456 KiB. |
| 2. Saturation | `admitted_callbacks_progress_and_cancellation_keeps_the_chain_charged`, `atomic_admission_rejects_each_exhausted_dimension_before_open`, `full_outbound_pipe_still_routes_an_independent_binary_reply` | Two decoder workers stopped before issuing their callbacks. Three excess roots received `WouldBlock`. Both admitted callbacks then reached a second barrier with source reply buffers filled. Another excess root received `WouldBlock`. Both uninterrupted chains delivered all 4,097 bytes within the two-second deadline. |
| 3. Cancellation | `admitted_callbacks_progress_and_cancellation_keeps_the_chain_charged`, `unsettled_lease_rejects_reuse_with_spare_capacity` | The caller returned once with `TimedOut` and its destination buffer intact. The root and child received cancellation. The source held its reply while the competing chain finished. Two slots remained charged and the original lease rejected reuse with room for another chain. Its late reply settled while a newer request remained pending. The newer caller received its own bytes and the old lease subsequently read successfully. |
| 4. Late resources and grace | `late_creations_are_released_before_capacity_returns`, `cancellation_and_completion_race_reclaims_each_open_once`, `malformed_or_unresponsive_peers_retire_only_their_generation`, `a_hung_child_does_not_retire_a_responsive_parent_generation` | Late open and export successes each had one matching release by creation ID, including after shutdown. A hung read received cancellation at its 200 ms deadline, outlasted the 250 ms grace period, and was reaped within two seconds. An independent generation still served bytes. |
| 5. Publication isolation | `c2_publication_adopts_only_required_exports_and_fails_atomically`, `inline_publication_checks_its_input_after_materialization_then_releases_it` | Losing a required source during preparation returned an error before publication. Excluding a failed provider still allowed the local-only tree. After publication, an existing dependent reader and a new open failed while `local.dat` and the materialized playlist remained readable. A fresh session republished the same fixture and read successfully while the original reader still failed. |
| 6. Lifecycle | `independent_nested_readers_repeat_complete_sessions`, `failed_probes_and_partial_handshakes_reap_direct_children`, the cancellation and timeout tests above, `explicit_shutdown_cancels_root_and_child_with_handles_alive`, and the live mount test | Three full sessions per topology reused the same broker and recipient. Released leases and revoked grants failed lookup while the broker was still live. Native accounting and every recorded direct child returned to baseline. |
| 7. Live FUSE | `brokered::persistent_gate::live_fuse_persistent_readers` | Two independent OS descriptors read the file published by the existing flat pipeline, through `MountSession` and `RetromountFuseFs`. Both rounds unmounted and joined successfully. |

## Saturation measurements

| Per session, two simultaneous roots | Separate processes | Shared process |
| --- | ---: | ---: |
| Serving generations | 2 | 1 |
| Execution slots, configured / peak reserved / observed active | 4 / 4 / 4 | 4 / 4 / 4 |
| Execution slots per endpoint, negotiated / peak reserved | 2 / 2 each | 4 / 4 |
| Byte budget / peak charged, including management | 6,817,144 / 6,817,144 | 6,554,900 / 6,554,900 |
| Application reply capacity / peak reserved (bytes) | 524,288 / 524,288 | 524,288 / 524,288 |
| Application dispatch capacity / peak reserved (entries) | 16 / 16 | 16 / 16 |
| Additional permanent management lanes / dispatch entries | 2 / 8 | 1 / 4 |
| Downstream visits available to these roots / observed active | 2 / 2 | 2 / 2 |
| Actual source reply payload held simultaneously (bytes) | 8,194 | 8,194 |
| Peak native leases / exports | 6 / 2 | 6 / 2 |

The first barrier proves root capacity is full before the children run. At the second, two decoder workers are waiting for callbacks and two source workers each hold a measured 4,097-byte reply. In the shared arrangement all four visits use one PID. The runtime reserves 1,573,164 bytes per visit and 262,244 per management lane. Its reply and dispatch peaks count reserved capacity. The payload measurement covers the two held source bodies. Transient host queue depth and total process heap occupancy were not sampled.

## Lifecycle counts

Each complete run started and ended with zero native leases, exports, application slots, charged bytes, management lanes and live fixture children. The tests inspect current counters, acquire the fixture's lifetime locks, and on Linux check each PID and monitor thread. Broker grant checks use the issued IDs.

| Path | Evidence before release or retirement | Evidence after |
| --- | --- | --- |
| Normal close | Two broker leases on one decoded grant owned four native leases and two exports. | Closing one left two native leases. Closing the other and revoking the grant left zero leases, grants and exports. Only the live generations' management bytes remained until shutdown. |
| Failed negotiation | A real probe, or a probe and a rejected serving handshake, ran before any grant or lease was issued. | Zero session charges and zero surviving recorded children across the 24 fault cases. |
| Cancellation | At cancellation both chains held four slots, six native leases and two exports. After the independent chain finished, the unsettled chain held two slots. | Settlement released those slots. Closing the readers and exports and shutting down returned host counts to zero. The source offer had already been revoked. |
| Timeout or provider exit | One live broker grant, one native lease, one export and one serving generation. | Retirement reclaimed all native charges with the reader still held. Closing the reader and revoking its grant removed the remaining broker authority. The original PID was reaped. |
| Unmount | The published remote grant retained two exports and two generations. The two OS descriptors owned four native leases. | Closing the descriptors took the lease count through two to zero. Unmount released both exports exactly once. No published grant retained either export. Both PIDs were reaped and host charges were zero. |

The broker unit test `published_transform_owns_its_bounded_input_after_origin_retires` also inspects the grant registry directly and asserts that its accounts are empty after the final published owner is released.

## Live mount evidence and reproduction

Run on Linux with access to the FUSE device and permission to mount. The test creates its own temporary bundles, source and mountpoint. A mount error fails this invocation. The Linux validation workflow runs it explicitly.

```sh
timeout 120s cargo test --locked --test native_providers \
  brokered::persistent_gate::live_fuse_persistent_readers -- --ignored --exact --nocapture
```

Both rounds of the final invocation observed device 91 while mounted and device 2096 again after unmount. The published pathname then disappeared. Each comparison used positional reads on OS file descriptors.

| Descriptor | Offset (bytes) | Requested | Matched |
| --- | ---: | ---: | ---: |
| First | 4,093 | 37 | 37 |
| Second | 4,103 | 53 | 53 |
| First | 4,294,967,307 | 31 | 31 |
| Second | 8,589,934,784 | 32 | 5 |
| First | 8,589,934,789 | 32 | 0 |
| Second, after closing first | 4,296,015,883 | 17 | 17 |

## Implementation

| Changed file | Purpose |
| --- | --- |
| `crates/fixture-provider/src/native/serving.rs` | Hold actual decoder workers and source replies at separate barriers. Generate high-word-sensitive bytes and stateful short reads. |
| `tests/native_providers.rs` | Coordinate process-wide accounting checks and check failed negotiation against its baseline. |
| `tests/native_providers/brokered.rs` | Extend the D2 saturation, settlement, late release, retirement and publication tests, including fresh-session recovery. |
| `tests/native_providers/persistent_gate.rs` | Exercise repeated broker and native reader lifecycles, measure Linux provider memory and drive mounted reads through OS descriptors. |
| `.github/workflows/validate-rust.yml` | Run the live FUSE test as an explicit Linux validation step. |
| `docs/architecture/native-provider-protocol.md` and this report | Link the protocol to gate evidence and the reproducible invocations. |

The gate exercised the merged production runtime and publication rules without requiring a production correction.

## Validation commands

```sh
cargo test --locked --test native_providers -- --nocapture
cargo test --locked --workspace --all-features
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets --all-features -- -D warnings
python3 -B scripts/test_boundaries.py
python3 -B scripts/check_boundaries.py
python3 -B scripts/smoke_stage.py
markdownlint-cli2 docs/architecture/native-provider-protocol.md docs/roadmap/phase7d3-reader-gate.md
git diff --check
```

The focused binary passed 28 tests. The workspace passed 355. Each ordinary invocation left the device-dependent test for the explicit live run above, which passed one test with zero skipped. Formatting, strict Clippy, both dependency checks, the staged installation, Markdown lint and diff checks passed. The installation smoke check negotiated both native roles and verified the v1 inline marker.

The changed Linux workflow passed actionlint with its read-only local image.

```sh
docker run --rm --pull=never --network=none --read-only --cap-drop=ALL \
  --security-opt=no-new-privileges \
  --mount "type=bind,src=$PWD/.github/workflows/validate-rust.yml,dst=/workflows/validate-rust.yml,readonly" \
  rhysd/actionlint:1.7.12@sha256:b1934ee5f1c509618f2508e6eb47ee0d3520686341fec936f3b79331f9315667 \
  /workflows/validate-rust.yml
```

Ten additional iterations ran with fail-fast shell handling. Each iteration exercised both saturating topologies, twelve cancellation/completion races and six complete session lifecycles.

```bash
set -e
for run in {1..10}; do
  cargo test --locked --test native_providers -- --nocapture \
    admitted_callbacks_progress_and_cancellation_keeps_the_chain_charged \
    cancellation_and_completion_race_reclaims_each_open_once \
    independent_nested_readers_repeat_complete_sessions
done
```

The native Windows attempt used the installed MSVC Rust 1.100.1 toolchain. Windows returned access denied (OS error 5) when Cargo tried to execute build scripts, including `retromount-protocol` and `getrandom`. Native Windows execution remains pending on hosted CI.

```powershell
$env:CARGO_TARGET_DIR = Join-Path $env:TEMP "retromount-d3-target"
cargo +1.100.1 test --locked --workspace --all-features
```
