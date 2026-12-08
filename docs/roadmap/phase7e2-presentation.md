# Phase 7E2 presentation compilation and atomic publication

Issue #219 adds a v2 library entry point from normalized input through typed
native resolution to a published VFS. The synthetic split representation
returns an index and two broker-backed members in one request. In the
installation test the host also accepts the independently named
`independent.segments` major 1 with suffix `index`. A second emission consumes
its allocated primary path, including the changed suffix.

The branch starts at the requested PR #247 merge
`d9b1f281204f0c559bd3bed9e1a3d75d14514726`.
At fetch time, develop had advanced by one dependency update to
`d36867109a9e73693ba3da05cca6f8560fc4675b`.

## From presentation to publication

1. `PresentationSpec::parse` validates v2 YAML. Iteration selects items,
   parts or SBI content. Predicates, exclusive alternatives and directory
   creation scope determine which emissions enter the plan. The example
   declares a forward reference in `Lists` and requests its target set under
   `Media`. [Executable example](../../crates/fixture-provider/catalog/example-v2.yaml)
   and [presentation vocabulary](../presentations.md#version-2-native-presentation-compiler)
2. `PresentationPlan::compile` assigns one ordinal to each emitted
   occurrence. Labels index those ordinals in collection, item and part
   scopes. The compiler walks one sibling namespace for files, ordinary
   directories and dedicated sets. Shared directory keys retain the resolved
   directory name across rules. Distinct directories and outputs go through
   the conflict policy. The compiler resolves references after allocation
   and replays each traversal from the referring primary's parent to verify
   its intended destination.
3. `run_pipeline_v2` reuses the existing admission, decoding, normalization
   and consumed-input suppression. The caller supplies discovery and local
   policy independently. For each occurrence, the resolver validates actual
   input handles and records geometry, roles and granted lengths. Selection
   returns the retained serving instance and exact operation alongside this
   authority. The diagnostic report remains available on failure. Every
   occurrence resolves before the first materialization request.
4. The renderer uses the selected generation and the retained handles.
   Structured `render` returns one `rendered` reply containing the complete
   result. The host checks roles, cardinalities, names, ordered structural
   obligations and offered slice bounds. B4 validates the reserved primary,
   sibling namespace and materialized extents. A provider can describe
   inline bytes or checked slices. A foreign locator, grant or export cannot
   introduce a reader. The protocol document includes literal request and
   reply examples. [Wire contract and limits](../architecture/native-provider-protocol.md#structured-file-and-complete-set-rendering)
5. C2 adopts every live file into an independent read-only account in the
   private tree. Selected inputs consumed into inline outputs participate in
   the final provider check. Excluded inputs do not participate. Published
   slices retain the transitive owner of their backing. Inline bytes have
   no reader or encoder owner. A failed validation, cancellation or selected
   provider failure unwinds the candidate and its provisional resources.

The P2 amendment checks offset-read capability at the E2 result boundary.
The v1 pipeline also calls C2 tree adoption. E2 checks the actual grant for
each returned slice and each negotiated reader export before adoption. A
nonempty live file requires replay or efficient random access. The resolver
can enforce that floor before ranking when a partition, preserved auxiliary
extent or reader-export path already requires live backing. A metadata-only
renderer may still consume a sequential grant and return inline bytes.

For the nine-byte fixture input `012345678`, the two slices read `0123` and
`45678`. The file at `Lists/sample.dat.m3u` contains
`../Media/sample.dat/sample.dat.index` followed by LF. Both sibling names
in the set primary were produced by the fixture. The same compiled host
performed this run with the independent contract definition.

## Acceptance matrix

The named tests ran on Linux. The native atomic tests launch an independently
built fixture executable.

| Requirement | Executable evidence | Observation |
| --- | --- | --- |
| Bounded schema, typed templates and portability | `schema_rejects_unportable_fields_versions_and_templates` | Unknown instructions, provider/search fields, invalid template syntax, unsafe components, bad scope and unsupported versions failed. |
| Formatting before name allocation (PR #248) | `formatted_names_share_by_expansion_and_references_follow_allocations`, `long_expansions_can_be_shortened_within_the_intermediate_byte_limit`, `unsafe_formatted_proposals_and_invalid_allocated_primaries_fail` | Titles and display names containing slashes or colons produced safe file and directory names. Two shared-directory keys both formatted to `A_B`. Numbering allocated `A_B-2` for the second key and primary references followed it. A formatter shortened a 4 KiB expansion. Larger expansions, unsafe formatted components, unresolved collisions and overlong suffixed primaries failed. |
| Generic shapes, occurrence identity and ordering | `ordered_scoped_primaries_follow_allocated_ancestors_and_unique_occurrences`, `equal_disc_numbers_preserve_normalized_part_order` | Two identically named games produced ten distinct occurrence IDs. Disc 2 preceded disc 10 and the two disc-2 inputs retained their original order. Independent rules accumulated file and set outputs. |
| Predicates, repetition and optional inputs | `required_optional_malformed_and_out_of_domain_are_distinct`, `auxiliary_iteration_and_all_parts_guards_preserve_absence_and_malformed_inputs` | An all-disc predicate excluded a mixed game. Repeating over SBI selected only the part with a companion. Missing required views and present inconsistent grants failed. Absent optional views and out-of-domain items emitted nothing. |
| Exclusive rules, naming and directory creation | `alternatives_and_namespace_conflicts_fail_before_resolution`, `explicit_empty_directories_and_missing_implementation_run_without_a_provider` | Zero-match policies, a single winner and a two-name ambiguity were exercised. Unresolved file/file, file/directory and file/set collisions failed. Root and per-item directories appeared when explicitly requested. Suppressed directories stayed absent. A valid definition without an operation failed resolution. |
| Ordered references after allocation | `collection_and_part_scopes_keep_same_leaf_names_distinct`, `ordered_scoped_primaries_follow_allocated_ancestors_and_unique_occurrences`, `alternatives_and_namespace_conflicts_fail_before_resolution` | The plan distinguished identical primary leaf names under different ancestors, resolved forward references across directories after suffix allocation and rejected missing and self-referential targets. |
| Independent representation, exact operation and bytes | `one_render_publishes_slices_and_forward_reference_for_installed_contract`, `literal_client_reads_raw_bytes_after_ready` | The test observed two render invocations for one reference file and one three-member set. It compared the full primary and both slices. The independent literal protocol client verified correlation, the second extent and ordered keys. |
| Atomic validation and frozen provider selection | `invalid_complete_results_and_selected_exit_release_earlier_export`, `bounded_render_arrays_reject_oversized_or_foreign_backings` | Twelve fault scenarios covered illegal or duplicate names/keys, wrong, absent or multiple primaries, relationships, cardinality, slice authority, overflow, partition order and process exit. Each failure released an earlier reader export. The alternative provider only received its probe. Malformed wire types and excessive arrays failed decoding. |
| Cancellation, admission and late success | `cancelled_and_late_set_results_settle_with_no_member_resources` and the existing D2 brokered settlement tests | Cooperative cancellation, late success and forced retirement all released the earlier export. Each session finished with zero charged resources. The E2 regression passed three additional consecutive runs. |
| Selective publication and lifetime | `selected_remote_inputs_stay_required_until_inline_publication`, `live_slices_retain_only_actual_source_and_survive_encoder_retirement`, `c2_publication_adopts_only_required_exports_and_fails_atomically` | Losing a selected remote input at the render barrier aborted inline publication. Losing an excluded input allowed publication. A published slice survived encoder retirement and failed after losing its actual source. Local slices and an inline playlist stayed readable. |
| Sequential input and typed eligibility | `sequential_source_excludes_mandatory_live_outputs_before_ranking`, `selected_remote_inputs_stay_required_until_inline_publication` | A real remote source rejected a cursor jump. Both a partition encoder advertising sequential access and a reader-producing encoder were ineligible. An inline size encoder accepted the sequential source and its published file still read `9` after shutdown. |
| Actual member and export grants | `actual_slice_grants_reject_only_nonempty_sequential_members`, `downgraded_reader_export_is_rejected_and_released` | An optional-slice result failed on its second, nonempty sequential member and released an earlier export. Two empty slices returned EOF at offset 123. An encoder that returned sequential access to a replay request failed preparation. Its export was released, the captured preparation grant and lease were unusable, and the caller's source remained readable. |
| Published replay semantics | `replay_slices_and_reader_export_support_repeated_noncontiguous_reads` | For a replay-only remote source and a deflated ZIP entry, the reader export and both split members returned the expected two bytes at offsets 2, 0, 2 and 1 on a single open per file. |
| Runtime eligibility and track-aware bounds | `optical_signatures_require_bound_sector_geometry_and_complete_set_runtime`, `check_input_remains_ineligible_for_a_complete_set`, `full_track_view_preserves_all_199_offers_and_geometry` | A probe missing complete-set support was ineligible. A dynamic check requirement failed before launch. A 99-track view retained 99 tracks, 99 subchannels and its SBI, with track/index context and no truncation. |
| Existing production and mount behavior | Locked workspace, staging smoke and mandatory `live_fuse_persistent_readers` | All ordinary tests passed. The staged host verified five operations on one generation and materialized the v1 marker. Both live FUSE rounds compared unaligned, above-4-GiB, tail, EOF and surviving-descriptor reads. Each unmount recorded zero leases, exports, slots, charged bytes and children. |

## Changed files

| Area | Paths |
| --- | --- |
| Compiler | `src/output/v2.rs`, `src/output/v2/{schema,selection,compile}.rs`, `src/output/mod.rs`, `src/output/materialize.rs`, `src/output/materialize/namespace.rs` |
| Pipeline and authority | `src/core/{content,content_broker}.rs`, `src/engine/pipeline.rs`, `src/native/{admission,bound_view,catalogue,mod,remote,render,resolution,session}.rs`, `src/native/process/dispatch.rs` |
| Wire | `crates/retromount-protocol/src/native.rs` and `src/native/{artifact,contracts,serving}.rs` in that crate |
| Fixture | `crates/fixture-provider/provider.json`, its `src/native.rs`, `src/native/{artifact,serving}.rs`, `tests/serving.rs`, `catalog/example-v2.yaml` and `catalog/representations/{primary-list,split-set}.json` |
| Acceptance and staging | `tests/presentation_v2.rs`, `tests/native_providers/{atomic,brokered,published_access,typed}.rs`, `scripts/{stage_dev,smoke_stage}.py` |
| Documentation | `docs/presentations.md`, `docs/architecture/native-provider-protocol.md`, the Phase 7 roadmap and this report |

## Validation

At PR #248 HEAD `d227e905` with the local naming correction, all **10**
focused presentation tests and **392** locked Linux workspace tests passed.
The workspace run skipped the separately invoked live FUSE gate. Formatting,
strict workspace Clippy, Markdown lint and `git diff --check` passed.

Before the PR #248 naming correction, the locked Linux workspace passed
**389 tests**. The native subprocess suite passed **46**. Its one ignored
test passed in two live mount rounds
on the host. The focused runs passed seven planning, four catalogue, eight typed
resolution, ten atomic preparation and one literal serving interoperability
test. The four new offset-read regressions also passed three consecutive
repeat runs. Formatting, strict Clippy, boundary checks, Markdown lint,
staged installation and the whitespace check passed.

```sh
cargo test --locked --test presentation_v2
cargo test --locked --test typed_catalogue
cargo test --locked --test native_providers typed::
cargo test --locked --test native_providers brokered::atomic::
cargo test --locked -p retromount-fixture-provider --test serving
cargo test --locked --test native_providers
cargo test --locked --workspace --all-features
timeout 120s cargo test --locked --test native_providers \
  brokered::persistent_gate::live_fuse_persistent_readers -- --ignored --exact --nocapture
for run in 1 2 3; do
  cargo test --locked --test native_providers \
    brokered::atomic::cancelled_and_late_set_results_settle_with_no_member_resources -- --exact
  cargo test --locked --test native_providers brokered::atomic::published_access::
done
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets --all-features -- -D warnings
python3 -B scripts/test_boundaries.py
python3 -B scripts/check_boundaries.py
git ls-files -z --cached --others --exclude-standard '*.md' | xargs -0 markdownlint-cli2
python3 -B scripts/smoke_stage.py
git diff --check
```

The Windows GNU cross-target check passed with the following command.

```sh
CC_x86_64_pc_windows_gnu="zig cc -target x86_64-windows-gnu" \
  AR_x86_64_pc_windows_gnu="zig ar" CRATE_CC_NO_DEFAULTS=1 \
  cargo check --locked --workspace --all-targets --all-features --target x86_64-pc-windows-gnu
```

Native Windows Cargo attempted
`cargo +1.100.1 test --locked --workspace --all-features` with a fresh target
directory under Windows TEMP. Windows denied execution of build scripts for
dependencies and the protocol crate with OS error 5. Native execution
remains pending hosted Windows CI.

## Follow-on integration

E3 can supply normalized content from the standard intake profiles, translate
supported v1 documents into v2 rules and route aliases, file paths, inspect,
preview and mount through the common composer. The current v2 entry point is
the library pipeline. E4 still owns the frozen-host installation and mounted
extension demonstration. The live Linux test here is the mandatory D3
regression gate.

Structured rendering is metadata-only and bounded by the negotiated control
frame and a 32 KiB ceiling. Each reply supports up to 201 members and 16 KiB
of aggregate inline data. Encoded geometry and names can exhaust the frame
before reaching the element limits. Large tables fail explicitly. File
reader exports retain their existing bounded dependency graph. A set member
can retain a pre-existing remote input through a broker slice. Later
extractions needing freshly created remote member exports, upstream callbacks
during rendering, or larger semantic tables must extend negotiation,
admission and settlement together. Encoding-specific byte fidelity continues
to need provider conformance fixtures.
