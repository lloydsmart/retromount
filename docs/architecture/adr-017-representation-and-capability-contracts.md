# ADR-017: Resolve typed operation signatures against local representation contracts

## Status

Accepted

## Context

The [current capability model](../../src/output/capabilities.rs) uses a closed
format enum and broad feature lists. Matching a disc and an output format
does not establish that an encoder accepts the bound input or can return an
atomic set. Input recognition, output identity and structural eligibility
must survive the move to independently installed providers.

## Decision

Keep the canonical semantic contracts strongly typed, versioned and owned by
the host. Examples include a game with ordered parts, a track-aware CD with
indexes and pregaps, and a logical disc with validated sector geometry.
Normalization assembles games and retains available views, native bindings and
provenance. Extend these semantics deliberately when an actual workload needs
a new concept. Opaque provider-specific semantic views are deferred.

Use separate validated identifier types for containers, input formats, output
representations and platforms. A ZIP container may contain a CHD input for a
PS1 game whose requested output is a CUE/BIN set. These four choices have
different meanings. Use namespaced identifiers and versioned representation
definitions. Initially match the **exact contract major** and check every
required feature and semantic guarantee within it. Neither a matching suffix
nor a provider's release version establishes representation compatibility.

A local definition describes the representation, legal structural shapes,
primary role, naming metadata such as a default suffix, and the obligations
shared by its implementations. Definitions can be installed without an
implementation. Different providers may reference the same definition.
[ADR-019](adr-019-provider-discovery-and-distribution.md) governs identity,
definition conflicts and discovery.

### Input recognition

Establish the input identity before ranking decoder implementations. Positive
structural evidence carries the most weight. Filename or contextual hints
come next. Generic recognition applies only when neither stronger tier yields
an interpretation. If the strongest evidence supports conflicting identities,
require explicit disambiguating context or report the candidates and their
evidence. Provider priority, preference and ID cannot decide input identity.

### Eligibility and binding

1. Advertise each operation as one signature with a provider-local operation
   ID, role, accepted input views, produced semantic view or representation,
   file/set shape where applicable, access, guarantees and required runtime
   operations. Preserve the association between inputs and outputs. Advertising
   both native passthrough and track conversion does not imply every combination.
2. Evaluate that signature against the actual bindings and their lengths,
   geometry, access, auxiliary data and requested guarantees. For example,
   lossless logical ISO needs a qualifying 2048-byte sector view. Native CHD
   needs the validated original handle. A CUE/BIN set needs a track view and
   a runtime capable of returning the complete set. A bounded provider check
   can settle format-specific preconditions that static metadata cannot establish.
3. Exclude disabled, incompatible and ineligible operations before ranking.
   Confirm the operation is available under the serving negotiation before
   final binding. Apply local preferences and deterministic scoring among
   eligible candidates, with qualified provider and operation IDs as the final
   deterministic tie-breakers. A strict local pin must be satisfied or fail. Portable
   presentations request capabilities and do not carry these provider choices.
4. Record the request, rejection reasons and qualified binding. Distinguish a
   nonmatch, an unsupported request, and a broken selected provider. A failure
   after binding is reported at that stage. Never retry under a different
   representation or silently substitute another provider. A selected decoder
   failure must surface as a decoding error for the established identity.
   Reclassifying the input as generic bytes would conceal that failure.

### Logical sector compatibility (H4a amendment)

`logical_sectors` identifies the user-data layout and authoritative extent.
For a cooked layout, metadata establishes compatibility. For raw MODE1
and MODE2, the host binds a conditional reader and reports `check_on_read`
in canonical content and bound-view diagnostics. Each successful read must
return the exact requested user bytes. `lossless` guarantees fidelity for
the bound view on successful reads. It supplies no evidence of whole-payload
verification. A profile requiring known compatibility excludes conditional
raw views before grouping. A structural incompatibility fails at admission.
A bad sector fails the read which touches it.
[Optical eligibility](../roadmap/phase7h4a-optical-semantic-parity.md)

## Consequences

A new output representation using existing canonical semantics can be
installed and requested without adding a host enum variant. That claim has a
testable boundary. Introducing a new semantic concept still requires a
reviewed host contract. Contract major, semantic schema version, plugin
protocol version and implementation release version evolve independently.
