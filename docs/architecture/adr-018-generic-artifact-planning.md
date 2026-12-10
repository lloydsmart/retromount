# ADR-018: Plan artifact structure and references declaratively

## Status

Accepted

## Context

The [current compiler](../../src/output/presentation_compile.rs) expands CHD and
CUE/BIN using format-specific branches. [Materialization](../../src/output/materialize.rs)
indexes ordinary files by leaf name and sets by directory and primary, losing
higher ancestors. These shortcuts reproduce familiar layouts but leave a new
representation dependent on host changes.

## Decision

Preserve `PresentationSpec → PresentationPlan → resolution → materialization → VFS`.
One generic v2 compiler consumes normalized content and declarative rules.
The host owns structural planning and provider selection remains a separate
stage under [ADR-017](adr-017-representation-and-capability-contracts.md).

| Construct | Meaning |
| --- | --- |
| Selection and repetition | Select games, individual parts or auxiliary content by typed facts, platform, media, cardinality and available native or decoded views. Distinguish a predicate on every part from emission once per selected part. |
| Ordering and placement | Preserve deterministic occurrence order, including numeric disc order with a stable tie-break. Merge directories by grouping key or reserve a distinct directory per occurrence. Declare whether a directory exists independently, per input item or on a match. |
| Emission and names | Request a file or an atomic set and separately name its representation. Use bounded, typed templates over available semantic fields. Presentation chooses placement, stem and any display-name convention. Contracts supply default suffix and primary-role metadata. |
| Relationships | Give every planned occurrence a unique ID, independent of title, display name and disc number. A file or set exposes a stable primary. A generated artifact can request ordered references to the primaries produced in its scope. |
| Alternatives | Independent rules add outputs in declaration order. An exclusive group permits one matching branch and specifies how to handle zero matches. Multiple matching alternatives are an ambiguity error. |

The host allocates components across a single namespace for files, directories
and reserved sets. Reject any collision left unresolved by the naming policy.
Index each primary by its **full allocated virtual path**. Compute relative
references from the referring file's parent to the target primary after all
names are allocated. Validate that resolution reaches the intended target
inside the root. Only the host synthesizes upward path steps. An M3U encoder
serializes the ordered paths, including separators and line endings required
by its format. A CUE/BIN encoder owns CUE syntax and its internal sibling
references. The host can validate the structural relationship without parsing
either document.

### Atomic sets

Initially a set owns one dedicated directory. The host reserves that directory,
stem and expected primary filename. Invoke the selected operation **once** to
return the complete, internally consistent set. The provider names its sibling
members within the reserved directory. For a track-aware CD this includes one
BIN per track and a same-stem SBI when the validated auxiliary is supplied.

Before adoption, check legal single-component names, containment, namespace
collisions, unique member keys and names, required roles, cardinalities and
exactly one expected primary with the reserved name. Validate all structural
references, authoritative lengths, handle grants, access, bounds and
dependencies. Reject the entire result on a violation. Renaming an individual
BIN after rendering could break its CUE. Stage results privately, publish the
namespace atomically and release provisional resources on failure. Later live
reads remain subject to source and provider availability.

### Matching, intake and compatibility

Out-of-domain content emits nothing. A matched required rule with a missing
view fails preparation. An eligible input without a capable encoder fails
resolution. An absent optional input may suppress its guarded emission. A
present malformed companion, an unfulfilled required reference or a selected
encoder's contract violation fails the operation.

Keep intake/composition profiles separate from presentation compilation.
For OPL, apply the required lossless logical projection to every admitted
optical disc **before game grouping**. Each decoder supplies canonical
content independently of the presentation name. H4a extends the original
CUE pre-grouping rule to ISO and CHD. A structurally incompatible disc
produces a preparation error even when another disc in its game is compatible.
A conditional raw logical view validates only the sectors a consumer reads.
[H4a eligibility policy](../roadmap/phase7h4a-optical-semantic-parity.md)

Ship flat, grouped, OPL and DuckStation as ordinary documents. Preserve correct
file names, relative parents, all-parts selection, ordering, live bytes and
intentional exclusions such as a mixed CHD/CUE DuckStation game. Preserve
tested display names separately from claims about encoded bytes. Diagnose
unsupported input bindings and obtain real source lengths. The existing
`.cue` disc naming convention confers no authority to advertise CUE content.

## Consequences

Translate supported presentation YAML v1 into the one v2 plan model during
migration. Keep the adapter proportionate, document corrections to erroneous
behaviour and retire legacy mappings when practical. Its lifetime is separate
from IPC v1. Shared-directory sets, arbitrary references to secondary members,
a member-description exchange and general-purpose scripting are deferred.
