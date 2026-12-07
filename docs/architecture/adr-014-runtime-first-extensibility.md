# ADR-014: Move format implementations into runtime providers

## Status

Accepted

The maintainer approved ADR-014 through ADR-019 and the Phase 7 roadmap
at the close of the Phase 7A architecture review.

## Context

At the Phase 7 baseline (`19038db`), the host creates input sources and
decoders, compiles presentations, and registers four in-process production
encoders. The v1 subprocess adapter can also serve encoder requests. A
working mount with an optional plugin installed therefore does little to prove
that an independently supplied implementation can serve an entire role.
[Input composition](../../src/engine/components.rs) and the
[encoder registry](../../src/output/encoder_registry.rs) show these boundaries.

## Decision

Preview, inspect, configured views and mount share the following target pipeline.

```text
Source/container providers → Identification/decoder providers
    → Host normalization and canonical content → Declarative presentation engine
    → Capability resolution → Encoder providers → Core VFS → Filesystem adapter
```

The host orchestrates every stage. It validates canonical semantics, groups
parts, compiles the presentation, selects operations, brokers content, supervises
processes and publishes the VFS. The source role enumerates objects and their
namespace. Identification provides evidence for interpreting an object. Decoders
supply typed views. Encoders materialize the requested output. One executable
can implement several roles. Filesystem adapters expose the resulting tree and
route opens and reads through the same content boundary.

Extract **all** existing format-specific implementations, beginning with
encoders. Official and independently installed providers must succeed through
the same native executable contract. At each cutover, remove the production
in-process registration and its fallback for that operation. Generic host
operations, such as checking a byte range or opening a granted local file,
remain part of the broker. ZIP interpretation, CHD decoding and CUE generation
belong to providers.

### Relationship to earlier decisions

| Record | Effect of this decision |
| --- | --- |
| [ADR-006](adr-006-plugin-runtime-model.md) | Retains the subprocess and language-independent protocol boundary. Phase 7 specifies how native executables serve live content. Possible future WASM support places no requirements on this protocol. |
| [ADR-007](adr-007-declarative-presentation-specifications.md) | Retains declarative presentations. ADR-018 makes structure and relationships portable across independently installed representations. |
| [ADR-008](adr-008-runtime-encoder-plugins-as-output-mechanism.md) | Extends runtime encoders from the primary extension mechanism to the sole production format-encoding path at final cutover. Its allowance for built-in encoders describes the transition. |
| [ADR-009](adr-009-defer-input-plugin-architecture.md) | Concludes the Phase 6 deferral of input plugin design. Source/container and identification/decoder remain distinct roles. They migrate after encoders. |
| [ADR-010](adr-010-optical-media-contract.md), [ADR-012](adr-012-ps2-cd-opl-contract.md) and [ADR-013](adr-013-ps1-duckstation-presentation-contract.md) | The delivered optical semantics and consumer layouts supply regression cases. Further optical capability work follows Phase 7. |

## Consequences

A complete installation must deliver working official executables and data.
Removing a required provider must produce a diagnostic, even for a first-party
presentation. The [roadmap](../roadmap/phase7-runtime-extensibility.md)
defines the proof required to remove each in-process implementation.

Phase 7 defers new formats, POPS/VCD, consumer-specific expansion, new
filesystem exposure adapters and WASM. It changes the delivery sequence for
outstanding optical work while preserving its recorded requirements.
