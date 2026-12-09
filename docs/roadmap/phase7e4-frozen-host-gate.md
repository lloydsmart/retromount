# Phase 7E4 frozen-host extension gate

On 9 December 2026, one staged Retromount executable mounted the same
independently installed presentation with two external encoders. All five
successful Linux FUSE mounts exposed the same four files, lengths, references
and bytes. The malformed-set mount command released an earlier
reader export and left an empty mountpoint. The final successful mount exercised
recovery. [Issue #221](https://github.com/lloydsmart/retromount/issues/221)

## Installation and host identity

The checkout was clean before branching. Fetched `origin/develop` matched the
expected E3 merge, `55f1baae9649fb662926ee7c6e21ee7186014b57`.
PR #249's hosted Linux and Windows test jobs succeeded. The local E4 run
used WSL2 Linux 6.6.87.2, rustc 1.100.1 and Python 3.12.3.
[Baseline PR](https://github.com/lloydsmart/retromount/pull/249)

The development stager installed the host, standard catalogues and stock
development fixture. The gate froze
`/tmp/retromount-e4-0rwf9g57/stage/bin/retromount` before installing extension
data. Every subsequent host command used this absolute path. All **23** checks,
from freeze through final teardown, returned SHA-256
`1d33719c9039b7f462db861a8729c5eba7120ea0ccd6396e3dd2e79eb9663485`.
The gate also checked the device, inode and modification time. A fresh build
records its own digest.

The host ran from the temporary directory with a fresh home, explicit XDG
locations and a system PATH. Its environment had no Cargo checkout catalogue.
Inventory reported exactly the staged catalogue, the extension catalogue and
one authorised provider directory. The last directory started empty. The stock
development bundle was outside the provider search path.

| Change to the installation, in order | Checkpoints with the frozen digest |
| --- | --- |
| Stage host and standard data | Freeze |
| Install `representations/two-sides.json`, then `presentations/listening-room.yaml` | After each copy and after the data-only rejection |
| Publish Rust bundle `first-encoder` by directory rename | Installation, inventory, verification, first preparation, first mount |
| Publish Python bundle `second-encoder` by directory rename | Installation, inventory, verification, default preparation, repeated default mount, preferred mount, pinned mount and unavailable pin |
| Install `presentations/rollback.yaml` and enable the Rust fixture's reversed-slices fault | After the document copy, after the fault setting and after rejection |
| Restore the valid Rust renderer | After the setting change, after the recovery mount and at completion |

## Contracts and negotiation

The external schema-1 definition `fixture.e4.two-sides@1` consumes canonical
semantic-major-1 bytes and promises lossless output. It requires an atomic
set with one reserved `index` primary, default suffix `m3u`, and exactly two
`slice` members. The primary references both slices in partition order.
The host checks coverage, lengths and authority against the offered extent.
Both operation signatures require at least replay access and the negotiated
`complete_set` operation. The providers own the BIN names and M3U syntax.
The mounted conformance check tests those names and bytes.
[Definition](../../tests/fixtures/e4/representations/two-sides.json)

The v2 document `fixture.e4.listening-room@1` selects byte items, reserves
`Media/Volume` for each set, and requests a standard `retromount.m3u@1` file
in `Library/Lists`. Its forward reference names the set's occurrence label.
The host calculates the relative path after name allocation. The document
contains only representation and layout choices.
[Presentation](../../tests/fixtures/e4/presentations/listening-room.yaml)

With only those two files installed, inventory returned one available origin for
each ID and zero provider entries. Selecting the qualified document with
`inspect --json` reached typed resolution and exited with empty stdout. The
diagnostic contained `resolve Media/Volume/Volume.m3u as fixture.e4.two-sides@1:
MissingImplementation` and `candidates []`. The authorised executable root
was still empty.

| Implementation and build | Qualified operation | Verified serving binding |
| --- | --- | --- |
| Rust development fixture, built with `cargo build --locked -p retromount-fixture-provider --bin retromount-fixture-provider`. The test bundle configures its set signature and provider ID. It links the protocol crate and uses its existing structured renderer. | `fixture.e4.rust/wrap-set` | First installation, protocol 2, generation 1, PID 108035 |
| Independently written Python standard-library provider, built as an executable zipapp. It implements the big-endian bootstrap and operational frames, negotiates one render lane, and constructs its own inline primary and two positional slice descriptors. | `fixture.e4.python/partition` | Dual installation, protocol 2, generation 2, PID 108072. Rust also bound on generation 1, PID 108068. |

Both descriptors are test-only. The composer explicitly enables the installed
IDs. Python returns the primary first and serialises the secondary members in
reverse order, with its own member keys. Their declared structural references
still order the two halves correctly. Both bundles use the one previously
installed representation definition. Inventory checks its sole origin again
after each installation. [Python wire implementation](../../tests/fixtures/e4/python/__main__.py)
and [Rust renderer](../../crates/fixture-provider/src/native/artifact.rs)

## Observed provider selection

Each successful preparation below caused exactly one complete-set render.
The operation names came from serving-process render events. Probe and serve
launch records distinguish eligible candidates from the process that executed
the request. The option values apply to `fixture.e4.two-sides@1`.

| Staged command and local policy | Actual qualified operation | Serving PID |
| --- | --- | ---: |
| First `inspect`, then first `mount`, Rust installed | `fixture.e4.rust/wrap-set` | 108040, 108047 |
| Both installed, default `inspect`, then default `mount` in a fresh process | `fixture.e4.python/partition` | 108077, 108083 |
| `mount --prefer-provider` selecting Rust | `fixture.e4.rust/wrap-set` | 108095 |
| Same preference with `--pin-operation` selecting Python | `fixture.e4.python/partition` | 108108 |
| `inspect --pin-operation` selecting `fixture.e4.python/unavailable` | `UnsatisfiedPin` named the pin and both candidates. Zero renders. | None |
| Malformed mount, Rust preferred | `fixture.e4.rust/wrap-set` | 108120 |
| Recovery mount, same preference | `fixture.e4.rust/wrap-set` | 108131 |

The Rust bundle sorts first in discovery order. Python's provider ID sorts
first in the resolver's default tie-break. Both default commands selected
Python and exercised a new probe and serving handshake.

## Live bytes and path traversal

The input contained 16,387 bytes. Byte `i` equalled
`(37 * i + (i >> 7)) % 256`, giving SHA-256
`40c603dd6c6bf87071dc510cb60eab66c98cc469f53013b56adef2a89370f5a6`.
An independent process checked the source digest, divided the input at byte 8,193
and compared every mounted byte. The gate verified filesystem type `fuse`
in Linux mountinfo before starting the reader.
[Mounted filesystem checks](../../tests/fixtures/e4/read_mount.py)

| Mounted path | Authoritative bytes | Expected and actual SHA-256 on all five mounts |
| --- | ---: | --- |
| `Library/Lists/Listen.m3u` | 30 | `4451b1d8d6aea27410d2d5cdca2beab3be988871ee431b5c2539e4cf921cbf82` |
| `Media/Volume/Volume.m3u` | 26 | `bca8467e3e37baacfa2672329dbd459e0e4de1c47abe6374fe849c313c66f4a9` |
| `Media/Volume/Volume-a.bin` | 8,193 | `a67cfcecfdf02c00fe7f3b8db1a990e4516d7967ca62ff9adebb009f9efa2c3d` |
| `Media/Volume/Volume-b.bin` | 8,194 | `b8d49d863509e5910fba3218ae4b76fac642073e63e16450194fd7451c393489` |

The outer file contained exactly `../../Media/Volume/Volume.m3u\n`.
Following that line from `Library/Lists` reached the one reserved primary.
Its complete content was `Volume-a.bin\nVolume-b.bin\n` (each `\n` is LF).
Following those two lines from the primary's directory resolved to the two
expected BINs inside the mounted root. The reader enumerated the complete
namespace, checked each open file's size with `fstat`, and used `pread` for
overlapping reads at offsets 2 and 7, a repeat at 2, a read across EOF, a
return to offset 0, and reads at and beyond EOF. A zero-length request also
returned zero bytes. Descriptors closed before normal unmount. Each host
exited successfully and each mountpoint returned to an empty directory.

## Atomic rejection and recovery

The rollback document requested `Earlier.bin` from the Rust fixture's reader
operation before requesting the set. The selected Rust renderer reversed the
primary's structural references. Both slices individually stayed within their
grant, but the first reference started halfway through the input. The host
reported `materialize Volume/Volume.m3u: input partition gap, overlap or
ordering error`. The mount command failed with empty stdout. The mount
observer saw no FUSE namespace and the underlying directory remained empty.
[Rollback presentation](../../tests/fixtures/e4/presentations/rollback.yaml)

The actual Rust event sequence was `export 1`, `render 2`,
`rendered:fixture.e4.rust/wrap-set 2`, `released-export 1`. The last event
comes from removing the export from the serving provider's registry. Python
was probed (PID 108123) and received zero serve or render calls. The failed
host (PID 108118) and the Rust serving PID were reaped. After clearing the
fault, host PID 108128 mounted the original presentation and passed every
byte and namespace check again. Across the entire gate, all 27 logged
provider child PIDs disappeared from `/proc`, and every host process group
was empty after its command.

## Acceptance matrix

| #221 requirement | Executable evidence |
| --- | --- |
| Same installed host throughout, isolated installation, reproducible change log | `Gate.checkpoint`, `Gate.inventory` and `host_process` check the staged file, search roots and command lifetimes. Each installation and scenario emits JSON Lines evidence. |
| Install and describe a new contract and independent presentation with data alone | `Gate.install_data` compares the returned definition, qualified document and origins, then checks the missing implementation diagnostic and empty provider root. |
| Separate build, negotiation, typed selection and complete atomic render | `Gate.install`, `Gate.inspect` and `Gate.processes` exercise provider verification and the common composer and check the serving process's actual operation and render count. |
| Real mounted primary, two checked slices, extents, repeated reads and ordered path traversal | `Gate.mount` and `read_mount.compare` drive the normal mount command and check the full tree and both playlists through OS paths and descriptors. |
| Two independent implementations, deterministic default, local preference, strict and unavailable pins, equivalent output, one definition | `Gate.run` drives the policy cases above. `Gate.definition` checks the single origin. Each mounted result is compared both to the byte oracle and to the first mount. |
| Reject a malformed selected set atomically, release resources, avoid fallback, recover | `Gate.mount` with the rollback document checks the failure and empty namespace. `Gate.processes` checks export release, actual render and PID disappearance. Existing `invalid_complete_results_and_selected_exit_release_earlier_export` also checks session accounting across twelve faults. |
| Mandatory, bounded Linux gate and regression coverage | The Linux validation job runs D3 and E4 as separate required steps. E4 fails on a missing FUSE device or unsuccessful mount. Host commands, mount readiness, readers and unmount operations have deadlines. Cleanup reaps the host and detaches any residual mount on error. |

## Reproduction, changed files and validation

Run from the checkout on Linux with a working FUSE device, a FUSE unmount
helper, the workspace Rust toolchain and Python 3.11 or newer. The gate
creates and removes its own development prefix under `/tmp`. Standard error
carries build and failure diagnostics. The hosted Linux step retains stdout
as the `frozen-host-evidence` artifact, including both hashes for every file,
all digest checkpoints, binding generations, PIDs and rollback events.

```bash
set -o pipefail
python3 -B scripts/frozen_host_gate.py | tee /tmp/retromount-e4-final.jsonl
```

The focused Linux invocation covers all four optical suites in the same run.

```sh
cargo test --locked --test typed_catalogue --test catalogue_composer \
  --test native_providers --test artifact_set_validation --test content_publication \
  --test presentation_v2 --test presentation_file_integration \
  --test presentation_compile_flat --test presentation_compile_grouped \
  --test plugin_integration --test ps1_duckstation_integration \
  --test ps2_cd_opl_integration --test iso_opl_integration --test chd_opl_integration
```

| Changed files | Purpose |
| --- | --- |
| `scripts/frozen_host_gate.py`, `scripts/stage_dev.py` | Execute and record the gate. Bound the shared staging builds and target query. |
| `tests/fixtures/e4/representations/two-sides.json`, `presentations/listening-room.yaml`, `presentations/rollback.yaml` under the same fixture root | Install the independent contract, listening layout and rollback-only layout. |
| `tests/fixtures/e4/python/{__main__.py,provider.json}`, `tests/fixtures/e4/read_mount.py` | Supply the second wire implementation, its descriptor and the independent byte oracle. |
| `crates/fixture-provider/src/native.rs`, `crates/fixture-provider/src/native/serving.rs` | Configure the Rust fixture's set signature separately from its reader signature and record the rendered operation. |
| `.github/workflows/validate-rust.yml`, `docs/roadmap/phase7-runtime-extensibility.md`, this report | Run E4 in Linux CI, preserve evidence and link it from section 7E. |

| Validation performed locally | Result |
| --- | --- |
| Complete E4 command above | Five successful real mounts, one expected atomic rejection, 23 identical host digest checks. |
| Focused Cargo invocation above | 142 passed, including 47 native provider tests and 36 optical conformance tests. |
| `cargo test --locked -p retromount-fixture-provider --tests` | Literal serving interoperability and IPC v1 subprocess tests passed. |
| `cargo test --locked --workspace --all-features` | 407 passed, 0 failed, one live test run separately. |
| `cargo test --locked --test native_providers brokered::persistent_gate::live_fuse_persistent_readers -- --ignored --exact --nocapture` | Both D3 rounds passed. Each round ended with zero leases, exports, slots, charged bytes and children. |
| `cargo fmt --all -- --check`, `cargo clippy --locked --workspace --all-targets --all-features -- -D warnings` | Passed. Cargo also printed the existing package-homepage manifest warning. |
| `python3 -B scripts/test_boundaries.py`, `python3 -B scripts/check_boundaries.py`, `python3 -B scripts/smoke_stage.py` | Seven graph tests, host/protocol/fixture boundary audit and staged installation smoke passed. |
| `git ls-files -z --cached --others --exclude-standard '*.md' \| xargs -0 markdownlint-cli2`, `actionlint` 1.7.12, `git diff --check` | 52 Markdown files passed lint. Workflow lint and whitespace checks passed. |

The local native Windows attempt used
`cargo +1.100.1 test --locked --workspace --all-features` with a fresh Windows
temporary target directory. Windows denied execution of Cargo build scripts
(OS error 5) before the tests ran. Hosted E4 branch validation is pending
review and push. The E4 Linux run required changes only to fixtures,
validation infrastructure and documentation.
