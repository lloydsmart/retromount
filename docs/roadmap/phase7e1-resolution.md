# Phase 7E1 typed contract resolution

Issue #218 adds an installation boundary for representation identity. A real
fixture test installs `independent.payload` at major 3, resolves it using
existing byte semantics, negotiates an encoder and reads `payload` back
through the broker. Two independently discovered providers implement that one
definition. The host has no enum variant or selection branch for the ID.
The starting commit was `606db140aa3617ea1300991eee8810d294b2b8cb`.

## Public contracts and migration

`Discovery::catalogue` loads local definitions without visiting provider
bundles. `Discovery::scan` validates operation references against its own
catalogue snapshot. `providers inventory` exposes definitions, conflicts,
origins and operation errors without starting children. Container, input
format, representation and platform keys use separate validated ID types.

The staged example defines `fixture.wrapped-bytes` major 1 as a file with a
payload primary, default suffix `bin`, canonical byte input and a lossless
implementation obligation. Schema 1 definitions can be installed independently
of schema 2 native descriptors. The descriptor change replaces untyped
contract triples with individual input/product signatures. Both the probe and
serving advertisements carry the full signatures and runtime operation set.
The host implements canonical semantic major 1 and uses IPC protocol 2.
Existing schema 1 native bundles require coordinated descriptor and executable
updates. [Example definition](../../crates/fixture-provider/catalog/representations/wrapped-bytes.json)
and [wire specification](../architecture/native-provider-protocol.md).

`Session::resolve` accepts a typed representation or decoder request, a
canonical binding and local policy. It checks references, the exact major,
view, geometry, granted extents, access, auxiliary bindings, shape and promises.
It probes statically eligible, unexcluded candidates for required runtime
operations. Among eligible candidates it applies an exact operation pin, local
provider preference, descending local priority and finally ascending provider
and operation IDs. Only the winner enters serving negotiation. Its failure
includes the qualified operation and terminates binding. The resulting report
retains the request, bound facts, policy, candidate signatures and rejection
reasons. A missing definition, conflict, unsupported shape, invalid binding,
missing implementation and unsatisfied pin have distinct outcomes.

`input::identity_resolution::recognize` resolves structural evidence before
hints and generic observations. An explicit input-format context is a hint
and can disambiguate the strongest candidates. Ambiguity includes the actual
observations. The selected identity becomes the input contract for decoder
selection and accompanies a selected decoder's execution error.

The production presentation pipeline continues to use its existing v1
capabilities, encoders and input handlers. E2 can consume the typed request
and resolution evidence directly. Each later provider cutover can retire the
corresponding legacy matcher use. Native operations requiring complete atomic
set return or a content-dependent provider check fail eligibility until their
bounded runtime messages exist. The catalogue contains fixture definitions.
Production catalogue composition, provider extraction and the mounted
extension gate remain later packages.

## Acceptance matrix

All tests in this table passed on Linux.

| Requirement | Executable evidence | Observed result |
| --- | --- | --- |
| Independent definitions, identity domains, coalescing, conflicts and order | `typed_catalogue::independent_definitions_coalesce_defaults_and_sets_but_preserve_naming_order` | Empty provider inventory. The same spelling resolves independently in four domains. Two origins share one meaning. Explicit defaults and reordered sets coalesce. Changed suffix order, role, guarantees or input views conflict in both root orders. |
| Discovery isolation and diagnostics | The other three tests in `tests/typed_catalogue.rs` | System and user roots plus an explicit root expose three definitions. Isolation exposes one. Missing roots, invalid and unsupported data, executable fields and directory/file symlinks produce diagnostics. |
| Exact contracts, obligations and unsupported requests | `contract_domains_and_operation_products_validate_on_the_wire` and `typed::wrong_major_conflicting_and_incomplete_implementations_cannot_bind` | Invalid wire values fail. Wrong major, short input, a missing guarantee and conflicting definitions are distinguishable. Direct binding also rejects an unresolved definition before launch. |
| Canonical optical bindings | `typed::optical_signatures_require_bound_sector_geometry_and_complete_set_runtime` and `typed_native_chd_view_uses_the_decoders_original_broker_grant` | Logical ISO binds for 2048-byte sectors. Bad geometry and mismatched lengths fail. The real CHD decoder retains the original extent and revoking it invalidates the view. Tracks, indexes and SBI extents are checked. Valid tracks still require a complete-set runtime. |
| Eligibility before ranking, strict pins, multiple implementations and deterministic ties | `typed::external_definition_bindings_rank_only_eligible_operations_and_serve_bytes` | Reversing the bundle order selects the same qualified operation. A preferred high-priority provider requiring efficient random access never launches on replay input. Pinning it fails. Eligible preferences, priorities and pins select their expected providers. The selected file reads back byte-for-byte. |
| Mandatory decoder runtime before selection | `typed::brokered_source_and_decoder_requirements_are_checked_at_discovery` and `typed::brokered_decoder_eligibility_precedes_preference_and_pin` | Discovery rejected source and decoder signatures with empty requirements before launch. A preferred decoder declared brokered reads but lacked them at probe time. Direct binding and its strict pin failed. The eligible alternative served the seven expected bytes. |
| Actual serving negotiation and frozen failures | `typed::broken_selected_provider_has_one_terminal_binding_failure`, `failed_probes_and_partial_handshakes_reap_direct_children` and `literal_client_reads_raw_bytes_after_ready` | Serving advertisement drift fails and remains failed on retry. The alternative receives a probe only. The literal client checks the schema 2 product and reads a protocol 2 binary frame. |
| Recognition, ambiguity and decoder execution failure | `strongest_evidence_wins_and_only_matching_context_settles_a_tie` and `typed::established_identity_constrains_native_decoding_and_survives_execution_failure` | Equal structural evidence reports both observations. Matching context resolves it. A real decoder's invalid export fails under the established identity and qualified operation. |

## Changed files

| Area | Files |
| --- | --- |
| Protocol and synthetic provider | `crates/retromount-protocol/src/native.rs`, `native/contracts.rs` under that source directory, `crates/fixture-provider/provider.json`, its `src/native.rs`, `src/native/serving.rs`, `tests/serving.rs`, `catalog/inputs/synthetic-format.json` and `catalog/representations/wrapped-bytes.json` |
| Host | `src/native/{bound_view,catalogue,discovery,mod,resolution,session}.rs`, `src/native_cli.rs`, `src/core/content_broker.rs`, `src/input/{identity_resolution,mod}.rs` |
| Integration tests | `tests/chd_opl_integration.rs`, `tests/native_providers.rs`, `tests/native_providers/typed.rs`, `tests/typed_catalogue.rs` |
| Installation and documentation | `scripts/stage_dev.py`, `scripts/smoke_stage.py`, `CONTRIBUTING.md`, `docs/architecture/native-provider-protocol.md` and this report |

## Validation

```sh
cargo test --locked -p retromount-protocol contract_domains_and_operation_products_validate_on_the_wire
cargo test --locked --test typed_catalogue
cargo test --locked --lib input::identity_resolution
cargo test --locked --test native_providers typed::
cargo test --locked --test native_providers
cargo test --locked --workspace --all-features
timeout 120s cargo test --locked --test native_providers \
  brokered::persistent_gate::live_fuse_persistent_readers -- --ignored --exact --nocapture
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets --all-features -- -D warnings
python3 -B scripts/test_boundaries.py
python3 -B scripts/check_boundaries.py
git ls-files -z --cached --others --exclude-standard '*.md' | xargs -0 markdownlint-cli2
python3 -B scripts/smoke_stage.py
git diff --check
```

The ordinary workspace run passed 369 tests. The native provider test binary
passed 35, with the live FUSE test reserved for its explicit invocation. That
invocation passed both mount rounds on the Linux host. Reads across 4 GiB and
at the tail matched. After each unmount the gate recorded zero children,
leases, exports, slots and charged bytes. The sandbox lacked the FUSE device.
Formatting, strict Clippy, both dependency checks, Markdown lint, staging and
diff checks passed. Staging verified all three roles on one generation and
materialized the v1 marker.

The Windows GNU cross-target check passed with
`cargo check --locked --workspace --all-targets --all-features --target x86_64-pc-windows-gnu`,
using `CC_x86_64_pc_windows_gnu="zig cc -target x86_64-windows-gnu"`,
`AR_x86_64_pc_windows_gnu="zig ar"` and `CRATE_CC_NO_DEFAULTS=1`.
Native Windows Cargo attempted
`cargo +1.100.1 test --locked --workspace --all-features` with a Windows
temporary target directory. Windows denied execution of dependency build
scripts and the protocol build script with OS error 5. Native Windows test
execution remains pending hosted CI.
