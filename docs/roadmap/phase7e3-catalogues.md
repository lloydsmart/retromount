# Phase 7E3 standard catalogues and runtime composition

The host prepares previews, inspection reports, configured views and mounts
from the same installed data. The four presentation names are aliases for
ordinary v2 documents. Copying a document to another filename preserves its
intake defaults and output. The branch starts at the PR #248 merge,
`6da6a11d5f2bfdf3dc2f7456e9835f3761464b6d`, which matched fetched
`origin/develop`. The baseline had 392 passing workspace tests.
[Issue #220](https://github.com/lloydsmart/retromount/issues/220)

## Installed data

The development stager installs 33 standard files in the ADR-019 layout. Each
row below is relative to `share/retromount/catalog/`. Standard qualified IDs
have the `retromount.` prefix and contract major 1. Schema versions for the
files are independent of those contract majors.

| Directory | Installed standard data |
| --- | --- |
| `containers/` | ZIP container identity |
| `inputs/` | Bytes, file, text, CUE, CHD and cooked ISO identities |
| `platforms/` | NES, SNES, Mega Drive, PS1, PS2 and unknown platform identities |
| `representations/` | Source bytes, ROM, disc and text files, ordered M3U, logical ISO, CUE/BIN set, native CHD set and the single-file encoded CHD contract used by IPC v1 |
| `intake-profiles/` | `general`, `logical-optical` and `track-optical` |
| `presentations/` | [flat](../../catalog/presentations/flat.yaml), [grouped](../../catalog/presentations/grouped.yaml), [OPL](../../catalog/presentations/opl.yaml) and [DuckStation](../../catalog/presentations/duckstation.yaml) |
| `aliases/` | `flat`, `grouped`, `opl` and `duckstation`, each naming a qualified document and exact major |

The existing catalogue loader scans immediate files in the seven domains.
It bounds each domain at 1,024 definitions and each file at 64 KiB. It
records origins, equivalent validated definitions, conflicts and missing
references. Defaulted fields compare by their parsed value, sets by
membership, and rules and suffix preference by order. Ambiguous aliases
list their targets. A qualified ID such as `retromount.opl@1` selects an
installed key. An explicit path such as `./my-opl.yaml` selects that file.
Provider inventory reads metadata without starting an executable.

## Intake and composition

| Profile | Defaults and admission | Consumers |
| --- | --- | --- |
| `general` | Local identification, with no forced platform, format or carrier. Cooked ISO decoding needs media context. | Flat, grouped, translated v1 and v2 documents that omit `intake` |
| `logical-optical` | PS2 and DVD by default. A cooked CD ISO can override the carrier. E3 required a qualifying CUE projection. [H4a](phase7h4a-optical-semantic-parity.md) applies the lossless 2048-byte disc requirement across optical formats. | OPL |
| `track-optical` | PS1 and CD by default. CD is required for the configured carrier. Decoding retains native bindings, track structure and validated SBI. | DuckStation |

The composer loads the document and its profile, validates typed context and
combines explicit input format, platform and media with the profile defaults
and requirements. The local identifier can use a format hint for otherwise
generic data. A conflicting recognised identity or unsupported local format
produces a preparation error. Known platforms map to their existing canonical
values. An installed platform with a new qualified ID and major travels across
the normalization boundary as a typed key. Legacy config spellings for
Dreamcast, GameCube, Wii and PC retain their historical unknown-platform hint.

The pipeline still enumerates, identifies and decodes before normalization.
The CUE decoder applies the lossless projection requirement to each admitted
object at that point. Even an unsupported second disc that would later be
grouped away causes an error. DuckStation's whole-game decision belongs to
presentation. Its exclusive rules require every part to qualify for the same
family. A mixed native CHD and CUE game emits no set or playlist.

All four entry points call `Composer::prepare`. It builds the discovery
inventory and session, applies administrative limits, and supplies the
profile-specific input components, naming policy and local per-contract
selection policy to the pipeline. Inspect reports the trace, preview prints
the tree, configured execution logs it, and mount preparation indexes the
same materialized VFS. Config-relative paths use the selected file's parent.
The default alias is `grouped`. Supplying both selection spellings is an
error. The old configured `encoder` field produces a diagnostic.

System and user roots retain their existing trust rules. An explicit
`--config` or CLI option can select executable roots. Implicit view files
may specify data roots and local selection policy. The loader rejects
executable roots and administrative limits in portable documents or
profiles. Explicit-roots-only mode omits system, user and Cargo development
roots. Direct binary execution discovers the installed data relative to its
prefix. [Configuration examples](../presentations.md#selecting-a-presentation)

## Plans, adapters and retirement

After normalization the generic compiler expands selection and naming fields,
allocates directories and primaries, and resolves ordered references against
the allocated paths. Display suffixes can be appended, filled when missing or
left alone. A source-backed disc with a display name ending in `.cue` requests
the bytes of its original binding. Only an explicit CUE/BIN set requests
generated CUE syntax. Relative item parents, typed platform predicates and
whole-game predicates express the standard layouts in data.

The resolver evaluates the requested contract major, shape, actual input
authority, extent, access and required guarantees before ranking eligible
operations. A preferred provider can lose eligibility. An unsatisfied
operation pin fails. Every occurrence resolves before materialization starts.
The migration boundary converts a selected occurrence to a call to the
existing encoder. Set encoders return the whole directory in one call. The
adapter maps its returned handles to the offered grants and checks names,
roles, extent lengths, cardinality, relationships and the reserved primary.
Publication adopts only the dependencies used by the resulting private tree.

| Cutover | Current provider ID | Operation suffixes after the provider ID and slash | Required replacement |
| --- | --- | --- | --- |
| F1 | `retromount.migration.basic` | `source-bytes`, `source-rom`, `source-disc`, `source-text`, `m3u` | Original bound extents and ordered primary strings |
| F2 | `retromount.migration.logical-disc-iso` | `logical-iso` | Lossless random-access ISO from validated logical sectors |
| F3 | `retromount.migration.cue-bin` | `cue-bin` | Complete CUE, track BINs and optional SBI |
| F4 | `retromount.migration.chd-passthrough` | `native-chd` | Complete native CHD and optional SBI, preserving embedded subchannel data |

For example the F2 operation ID is
`retromount.migration.logical-disc-iso/logical-iso`. Each cutover replaces
its adapter with an installed provider advertising the same contract. The
presentation documents contain only the contract key. Explicit IPC v1
plugins retain their manifest and materialization protocol. Compatible
single-file and playlist capabilities get `ipc-v1.<plugin-id>` provider IDs.
Their operation suffix is the capability ID with dots changed to hyphens,
followed by a hyphen and the representation name. Encoded single-file CHD
uses a separate contract from validated native CHD passthrough.

## YAML v1 translation and compatibility corrections

V1 files pass through their existing closed parser and translate to v2
before intake. Flat, grouped and literal-root layouts, nested rule
destinations, game/part/bytes/text selectors, platform and media filters,
source-format inclusions and exclusions, literal and semantic names, disc
rules and playlists use the same v2 compiler as installed documents.
Required, preferred and forbidden legacy features participate in resolution.
The pre-E3 compiler and its original documents provide test references.
Production file selection has no v1 compiler dispatch.

- Standalone v1 files use the general profile. Supply optical context where
  needed. The installed v2 documents declare their own optical defaults.
- Each source file keeps its display suffix, including a compound filename.
  Generated artifact identity comes from a typed request and validated view.
  Missing required views, unsupported artifact/selector combinations and
  ineligible operations receive errors. A filename cannot supply a missing
  native CHD binding.
- For recognized v1 part formats, a native binding establishes CHD. Otherwise
  the old case-insensitive CUE, ISO, BIN, ZIP and CHD suffixes apply.
  Excluding one recognized format still requires a recognized part format.
- Rule-owned sets have distinct labels. Separate v1 disc and playlist rules
  bind per input occurrence and sorted part. Duplicate targets for one part
  and missing relationships fail preparation. Paths are relative to the
  referrer's final parent, including after formatting and conflict resolution.
- A game without parts can publish its admitted original extent. V1
  combinations without an applicable production representation receive a
  rule-indexed error. YAML migration and the lifetime of IPC v1 are independent.

## Byte comparisons

In the grouped duplicate-title fixture, the first two disc numbers tie at 2.
The second primary receives a conflict suffix and the playlist contains these
three lines, each terminated by LF. The test also reads the three primaries
and compares them to `first two`, `next two` and `ten`, respectively.
[Golden paths and bound extents](../../src/output/v2/standard_tests.rs)

```text
Title (Disc 2).cue
Title (Disc 2).cue (1)
Title (Disc 10).cue
```

The OPL raw MODE1/2352 fixture reads the 2048-byte user data projection.
DuckStation exposes the full mixed-mode tracks from its fixture. Its second
BIN includes the file-backed pregap followed by audio, while the generated
CUE also preserves the declared pregap and INDEX 00/01. The native CHD cases
compare against the entire original compressed object and its SBI, including
after stored-ZIP intake.
[OPL fixture](../../tests/ps2_cd_opl_integration.rs) and
[DuckStation fixtures](../../tests/ps1_duckstation_integration.rs)

### P2 optical adapter compatibility

The native CHD and CUE/BIN migration operations require replay access to the
least capable offered extent. The decoders still require efficient random
access to CHD and track data, and the logical ISO operation still requires
random access to logical sectors. A validated deflated SBI can therefore
retain its replay grant alongside stored optical data. Publication checks
the original grants and lengths and requires offset reads for nonempty live
files.

Both mixed-compression ZIP fixtures originally failed resolution with an
access rejection. After the correction, DuckStation mount preparation
publishes the expected CHD or generated CUE, track BIN and SBI bytes. Each
fixture reads the SBI out of order and revisits an offset on the same open
reader. Deflating the CHD or track BIN still fails decoder admission.

A separate 90-track fixture reproduced a local CUE failure at the native
render reply's aggregate inline limit. The 16 KiB budget is enforced at
the native wire boundary. The in-process encoder publishes the complete
CUE through the shared structural and extent checks. The fixture compares
every output CUE byte. [Production-path regressions](../../tests/ps1_duckstation_integration.rs)

## Acceptance matrix

| Issue #220 requirement | Executable evidence | Observed result |
| --- | --- | --- |
| Ordinary data, discovery, coalescing, conflicts and qualified lookup | `typed_catalogue`, `catalogue_composer::catalogue_coalescing_alias_ambiguity_conflicts_and_partial_installation`, staged smoke | Equivalent files coalesce, conflicting targets are named, explicit files and qualified IDs remain selectable, and missing data is diagnosed. |
| Shared preview, inspect, configured views and mount preparation | `catalogue_composer::standard_references_across_preview_inspect_configured_and_mount` | For every standard document, CLI preview, inspect and configured logging agree for alias, qualified ID and file. All three mount preparations publish identical file maps and bytes. |
| Profiles, overrides, legacy aliases, config-relative paths and trust | `independent_document_profile_context_config_paths_and_trust`, `context_and_policy_diagnostics_precede_input_preparation` | A separately supplied document, profile and major-2 platform work through the composer. The tests check the ignored encoder diagnostic, selection conflicts, a strict pin, incompatible context and restrictions on implicit configuration. |
| Explicit enablement, preference and strict pins | `native_providers::configured_composer_selects_enabled_native_provider_and_enforces_a_pin`, `native_providers::typed` | Real subprocess launch records distinguish the preferred serving provider from its competitor. A pin selects the other provider. Disabling it then fails the pin. |
| V1 schema, translation, features, independent targets and names | `presentation_file_integration`, `translated_custom_rules_render_ordered_relative_references_and_reject_ambiguity`, `independent_multi_disc_{cue,chd}_rules_reference_their_own_sets`, `plugin_integration` | External YAML loads through the CLI. Cross-directory references target the allocated files. Duplicate legacy labels fail and independent rules retain their own sets. |
| Flat/grouped files, directories, ordering and bytes | `standard_flat_grouped_compare_every_file_extent_name_and_playlist_byte`, `nested_replay_zip_exact_original_names_and_bytes`, `standard_directory_lifetimes_on_an_empty_collection` | Checks source ROM, bytes and text names, stored original extents, no-part and single-disc games, grouped relative parents, distinct duplicate-title directories and empty input. A disc numbered 10 follows two discs numbered 2 in stable order. The exact newline-terminated M3U references the conflict-renamed file. Unpublished backing tails remain outside the VFS. |
| OPL geometry and pre-grouping rejection | `iso_opl_integration`, `chd_opl_integration`, `ps2_cd_opl_integration`, `projection_is_required_before_grouping_even_with_a_renamed_document` | Checks CD/DVD placement, unaligned and tail ISO reads, DVD CHD logical bytes, raw sector payload extraction and stored ZIP input. Compressed random-access input, mixed-mode and unsupported multi-track CUE fail explicitly. |
| DuckStation optical conformance | `ps1_duckstation_integration` and CUE decoder/encoder unit tests | Reads native CHD and SBI byte-for-byte including embedded subchannel. Compares mixed-mode BIN bytes, CUE indexes and pregaps, per-disc atomic directories, stored ZIP and ordered relative M3U. Covers missing native authority, malformed or ambiguous companions and mixed CHD/CUE exclusion. |
| Typed resolution, authority, atomic publication and failure isolation | `presentation_v2`, `artifact_set_validation`, `content_publication`, `native_providers` | Exercises missing or ineligible operations, exact majors, atomic sets, replay/offset reads, scoped dependency adoption, malformed providers and private-tree rollback. |
| Installation, no checkout dependency, IPC v1 compatibility | `scripts/smoke_stage.py`, `plugin_integration` | Verifies installed file modes and contents, all four presentation triples, a partial installation, five native bindings across three roles on one generation, and the exact IPC v1 inline payload `B5 fixture`. |

## Changed files and validation

The installed catalogue is under `catalog/`. The loader and resolver changes
are in `src/native/` and the protocol's two new ID domains are in
`crates/retromount-protocol/src/native/contracts.rs`. The entry points and
composer are in `src/engine/`, `src/main.rs` and `src/lib.rs`. Narrow input
changes are in `src/input/` and `src/core/`. Translation, placement, naming
and adapters are in `src/output/v2/`. The former compiler lives under
`tests/support/`. The staging inventory and checks are in `scripts/`.
User-facing flags and examples are in the README, presentation reference
and `retromount.yaml.example`.

| Validation command | Result |
| --- | --- |
| `cargo test --locked --test ps1_duckstation_integration --test ps2_cd_opl_integration --test chd_opl_integration --test iso_opl_integration` | 36 optical conformance tests passed, including the four P2 regressions. |
| `cargo test --locked --workspace --all-features` | 407 passed, 0 failed, 1 ignored. The ignored live FUSE test passed separately below. |
| `cargo test --locked --test native_providers brokered::persistent_gate::live_fuse_persistent_readers -- --ignored --exact --nocapture` | Passed on Linux with access to the real FUSE device. Both rounds exercised offsets above 4 GiB, EOF, a surviving file descriptor and resource reclamation. |
| `cargo fmt --all -- --check` and `cargo clippy --locked --workspace --all-targets --all-features -- -D warnings` | Passed. |
| `python3 -B scripts/test_boundaries.py` and `python3 -B scripts/check_boundaries.py` | Seven graph tests passed. The host, protocol and fixture dependency boundaries passed. |
| `python3 -B scripts/smoke_stage.py` | Passed from a temporary working directory outside the checkout with an empty PATH, isolated user data and the Cargo catalogue environment removed. |
| `git ls-files -z --cached --others --exclude-standard '*.md' \| xargs -0 markdownlint-cli2` and `git diff --check` | Passed. |
| `cargo check --locked --workspace --all-targets --all-features --target x86_64-pc-windows-gnu` | Initial E3 Windows GNU cross-check passed with Zig as the target C compiler and archiver. |
| Native Windows `cargo +1.100.1 test --locked --workspace --all-features` | Windows denied execution of build scripts in the Windows temporary target directory, including the protocol build script (OS error 5). Native Windows test execution remains pending hosted CI. |

## Remaining work

E4 must record a frozen staged host digest, install an independent contract
and implementations, and read the independently introduced set and its
ordered cross-directory references through a live mount. The E3 installation
smoke and the existing live persistent-reader gate cover different cases.
F1–F4 own the production encoder cutovers. G/H own production input roles.
Release installation and Debian payload verification remain in 7I.
[Phase 7 roadmap](phase7-runtime-extensibility.md)
