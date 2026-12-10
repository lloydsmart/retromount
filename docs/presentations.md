# Presentation Files

Retromount presentations describe filesystem layout, content selection, naming,
and output artifact requirements as versioned YAML data. The generic
presentation compiler turns this data into a `PresentationPlan`; encoders then
materialize the requested artifacts.

Presentation files do not contain executable logic and do not select input
formats or named encoders.

## Selecting a presentation

Use an installed presentation alias or a qualified document ID.

```bash
retromount inspect /roms --presentation retromount.grouped@1
retromount mount /roms/ps2/Game.chd /mnt/retromount --presentation opl
```

Or provide a YAML file:

```bash
retromount inspect /roms --presentation ./my-presentation.yaml
retromount mount /roms /mnt/retromount \
  --presentation ./my-presentation.yaml
```

The older `--view` flag remains an alias for compatibility.

Configured views use the same name-or-path value:

```yaml
- name: custom
  source: /roms
  mount: /mnt/retromount
  platform: ps2
  presentation: ./my-presentation.yaml
```

The older `presenter` field remains supported as a legacy alias. A view must not
define both fields.

Preview, inspect, configured views and mount preparation load the selected
document and its intake profile through the same composer. Use `./name.yaml`
to explicitly select a file whose basename is also an installed ID. Relative
paths in a configured view use the directory containing its configuration file.
`--input-format`, `--platform` and `--media` override profile defaults within
its requirements. The matching view fields are `input_format`, `platform`
and `media`.

A local configuration can select a provider independently of the document.
`enabled` maps provider IDs to booleans. `preferred` maps representation IDs
to provider IDs. `pins` maps representation IDs to exact operation IDs and
fails preparation when the operation is ineligible. Representation keys may
include `@major` and default to major 1.

```yaml
- name: ps2
  source: games
  mount: mnt
  presentation: retromount.opl@1
  media: cd
  provider_policy:
    preferred:
      retromount.logical-iso: retromount.logical-iso
```

The CLI equivalents are `--enable-provider ID`, `--disable-provider ID`,
`--prefer-provider REPRESENTATION=PROVIDER` and
`--pin-operation REPRESENTATION=OPERATION`. An implicit view file can
supply data-only `catalogue_roots`. Additional executable `provider_roots`
and administrative `runtime_limits` require explicit `--config FILE`.
A legacy `encoder` value produces a diagnostic and is ignored.

## Schema version 1

Every file declares its schema version and presentation name:

```yaml
version: 1
name: opl
```

Unknown versions and unknown fields are rejected. This prevents misspellings
from silently changing output.

### Complete example

```yaml
version: 1
name: opl

layout:
  type: flat

files:
  - directory: DVD
    select:
      type: single_disc_games_by_platform_and_media
      platform: ps2
      media: dvd
    naming:
      type: game_title
    artifact:
      content_type: disc
      format: iso
      required_features:
        - random_access
        - lossless
```

The repository version of this presentation is
[`presentations/opl.yaml`](../presentations/opl.yaml).

## Layouts

Supported `layout.type` values:

* `flat`
* `grouped_by_platform_and_game`
* `literal_root`, with a non-empty `path`

## Rule destination directories

A file rule may declare an optional relative virtual `directory`. The compiler
creates that directory below the selected layout location:

```yaml
files:
  - directory: CD
    select:
      type: single_disc_games_by_platform_and_media
      platform: ps2
      media: cd
    naming:
      type: game_title
    artifact:
      content_type: disc
      format: iso
```

Nested directories use `/` separators. Absolute paths, drive prefixes, empty
segments, `.`, and `..` segments are rejected. Backslashes are normalized as
virtual separators when a presentation is loaded.

## Selection rules

Supported `select.type` values:

* `games`
* `games_without_parts`
* `single_disc_games`
* `single_disc_games_by_platform`
* `single_disc_games_by_platform_and_media`
* `multi_disc_games`
* `multi_disc_games_by_platform`
* `single_rom_games`
* `bytes`
* `text`

`single_disc_games_by_platform` requires `platform`.
`single_disc_games_by_platform_and_media` requires `platform` and `media`.
Schema version 1 supports the platforms and media kinds already present in the
normalized content model.

## Naming rules

Supported `naming.type` values:

* `game_title`
* `game_name`
* `part_name`
* `playlist_name`
* `source_name`
* `literal`, with a non-empty `value`

## Artifact requirements

Each rule declares a `content_type` and may declare:

* `format`
* `required_features`
* `preferred_features`
* `forbidden_features`

A feature cannot be required or preferred while also forbidden. Capability
resolution selects an encoder after the presentation has compiled.

`format: cue_bin` requests one atomic multi-file disc artifact. Its encoder
produces a generated CUE and live per-track BIN files inside one game
directory. The `multi_file` feature describes that one-to-many output and is
distinct from `multi_source`, which describes multiple encoder inputs.

## Validation before publication

Preparation checks file names, directory names and reserved set primaries as
single virtual path components. A file, directory or reserved set directory
uses one sibling name. A collision left by the naming policy fails preparation.
Nested ZIP members contribute their leaf name to file naming. The grouped
layout allocates parent directories separately.

The host translates v1 rules into v2 before it enumerates input. Each emitted
occurrence has its own plan-local ordinal. A self-contained multi-disc rule
labels the sets owned by that rule. Separate disc and playlist rules share
a label scoped to one input occurrence. Duplicate legacy targets and missing
references fail preparation. Encoders receive the final paths relative to
the referring primary's parent. Repeated disc numbers preserve input order.

A set encoder returns its entire directory in one call. All member names must
be legal and unique, and exactly one must match the reserved primary. Inline
members derive their length from their bytes. Source and reader members may
publish any prefix within the backing length, including an empty extent.
Preparation checks that length on open without reading the member's contents.
The tree stays private until every set succeeds.

The host validates member roles, cardinalities, ordered relationships and
grant-backed extents against the installed representation definition.

## Standard catalogue

The four ordinary v2 presentations are installed under
`share/retromount/catalog/presentations/`. Their aliases, intake profiles
and representation definitions are installed alongside them. Cargo supplies
the development catalogue root explicitly. Missing installed data produces
a diagnostic. [Standard documents](../catalog/presentations)

The OPL presentation declares sibling `DVD/` and `CD/` rules. Its
`logical-optical` profile defaults to PS2 and DVD. Use `media: cd` for
a cooked CD ISO. CUE/BIN and CHD supply media from the decoded disc.
The profile declares `"required_optical_view": "logical_sectors_2048"`.
Before grouping, each optical disc must have authoritative logical geometry.
Audio, multiple tracks, positive pregaps, additional indexes, SBI or embedded
subchannels require a track-aware presentation. For cooked CD or DVD data,
inspection reports `sector_compatibility: by_layout`. For raw MODE1 and
MODE2 it reports `check_on_read`. Preparation reads the metadata and leaves
the payload in the source. A request touching a malformed or MODE2 Form 2
sector fails with an I/O error. Other valid sectors remain readable. The
mount log identifies the sector and reason when started with
`RUST_LOG=retromount::mount::fuse_fs=warn`. DuckStation preserves the
original CHD or encoded tracks, including those sectors.

A profile that needs established sector compatibility can request
`known_compatible_logical_sectors_2048`. A conditional raw projection
cannot satisfy this requirement. Neither profile performs a whole-image
integrity check.

Catalogue readers translate legacy `require_cue_logical_projection: true`
to the same optical view requirement. This broadens strict admission to
CHD. False or omission imposes no requirement. A legacy false alongside
an explicit required view is a catalogue error. Equivalent translated and
current definitions coalesce. This requirement applies only to decoded discs.
[Optical eligibility and evidence](roadmap/phase7h4a-optical-semantic-parity.md)

The `duckstation` contract is defined by
[ADR-013](architecture/adr-013-ps1-duckstation-presentation-contract.md).
Unlike OPL, it consumes the complete track-aware PS1 CD and produces one
coherent artifact set containing either a native CHD or a generated CUE with
live per-track BIN files.
It supports single-disc CUE/BIN, CHD, and cooked data-only ISO input. Existing
CHDs are presented byte-for-byte with an optional same-stem SBI, preserving
embedded subchannel data without re-encoding. Cooked ISO is represented
honestly as one `MODE1/2048` track; Retromount does not synthesize absent
raw-sector headers, audio, pregaps, or subchannel data. CUE/BIN and ISO inputs
continue to produce generated CUE and live track BIN files.

Multi-disc PS1 games are allocated as one game directory containing an ordered
artifact set for each disc and a sibling M3U playlist. Existing CHDs remain
native; other supported inputs produce CUE/BIN. Playlist entries use portable
relative paths to the selected disc artifacts, so conflict-renamed game
directories remain internally coherent.

The PS1 roadmap also commits to extending the existing `opl` presentation with
POPS support. The resulting PS2 library view will retain PS2 games below
`DVD/` and `CD/` and add PS1 VCD content below `POPS/`; there will not be a
standalone POPS presentation. VCD conversion is still a separate encoder
capability and does not reuse DuckStation's CUE/BIN artifact contract. The
exact OPL, POPStarter, or POPSLoader compatibility target and storage backend
require a dedicated research ADR before the new OPL rule is fixed.

## Scope and extension

Schema version 1 intentionally exposes only concepts supported by the current
generic compiler. New fields and rule types should be added in response to a
real presentation requirement, then covered by validation and compilation
tests.

Rules may constrain `source_formats` or `excluded_source_formats`. These
filters select representations from the normalized source identity; they do
not reinterpret or convert the source. A format cannot appear in both sets on
one rule, and every part of a multi-part game must satisfy the selected rule.

## Version 2 native presentation compiler

All four host entry points compile portable v2 rules against admitted
canonical content. Installed files declare a typed `document` identity.
`intake` selects a versioned profile and defaults to `retromount.general@1`.
[Example v2 document](../crates/fixture-provider/catalog/example-v2.yaml)

A document has `version: 2`, a nonempty `name` and ordered `rules`. A rule
uses a closed `do` discriminator. Unknown fields and unsupported versions
produce errors. Documents are limited to 64 KiB and 24 levels of rule or
predicate nesting.

| Construct | Behavior |
| --- | --- |
| `for_each` | Select `items` at the root, `parts` within an item, or `sbi` within a part. Part order can be `input` or `disc_number`. Numeric ties preserve normalized part order. |
| `when` | A typed `predicate` guards nested rules. Tests include `kind`, `platform`, `media`, `part_count` with inclusive bounds, `has_view`, `all` and `every_part`, plus `not`, `any` and `source_suffix`. The `every_part` test requires a nonempty game and evaluates the predicate for every part. |
| `exclusive` | Evaluate each named branch's `when` predicate in the same scope. Run the sole match. `zero: skip` suppresses output and `zero: error` reports a missing match. Two matches identify the ambiguous branch names. |
| `directory` | `mode: shared` merges a common naming key under one parent. `mode: distinct` reserves a separate occurrence. `create: always` creates a directory each time the rule is reached. `on_output` requires a child entry. Place the rule at the root, inside an iteration or inside a guard to control its lifetime. |
| `item_parents` | Place children under the relative parents of the normalized item, up to 128 components. |
| `emit` | Request `file` or `atomic_set`, an exact representation `contract`, a `stem` and an `input`. Optional `guarantees` strengthen the contract. `suffix` overrides the default display suffix. `suffix_mode` is `append`, `if_missing` or `none`. A set may name its dedicated `set_directory` separately. |
| `input.from: view` | Select a canonical byte, logical-sector, CD-track or native-CHD view. A matched required input must exist. `optional: true` skips an absent view. A present inconsistent extent fails validation. |
| `input.from: primaries` | Require the ordered primaries carrying the specified emission `label`. The default scope is the item. Explicit `scope: part` or `scope: collection` narrows or widens the relationship. Forward references are supported. |

Templates combine literal text with `{title}`, `{platform}`, `{disc_number}`
or `{display_name}`. Available fields also include `{display_stem}`,
`{source_name}`, `{game_title}` and `{playlist_name}`. Each field must be available in the selected context.
Templates allow at most 32 tokens. After expanding the semantic fields
(up to 4 KiB of UTF-8 per template), the host applies the formatting policy.
It checks that the formatted name is a safe single component, then checks
the allocated name, including any suffix or conflict adjustment, against
the same 255-byte component limit. Shared directories use the expanded
name as their grouping key. Distinct keys that format to the same name go
through conflict resolution. Unresolved sibling collisions fail across file,
ordinary directory and reserved set names.

Occurrence IDs follow declaration and iteration order, starting at zero.
The plan indexes each full allocated primary path. It computes the common
prefix with the referring file's parent and emits the necessary upward
steps followed by the target components. It checks that traversal against
the intended primary in the virtual root. Only the host creates those steps.
The provider serializes the ordered strings according to its representation.
