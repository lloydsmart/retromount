# Architecture Docs

This directory records the implemented pipeline, earlier architectural reviews
and accepted design decisions. Installed runtime providers supply all production source, container, identification,
decoding and encoding operations. The explicit IPC v1 encoder interface remains
transitional until I3. [H5 acceptance](../roadmap/phase7h5-registration-audit.md)

## Accepted Phase 7 decisions

The maintainer accepted these decisions at the close of Phase 7A. The roadmap tracks implementation through Phase 7I.

* [ADR-014 — Runtime-first extensibility](adr-014-runtime-first-extensibility.md) defines the target roles and their relationship to ADR-006 through ADR-009.
* [ADR-015 — Host-brokered content](adr-015-host-brokered-content.md) defines identity, grants, extents and reader ownership.
* [ADR-016 — Persistent provider runtime](adr-016-persistent-provider-runtime.md) specifies admission, nested reads and failure handling.
* [ADR-017 — Representation and capability contracts](adr-017-representation-and-capability-contracts.md) defines eligibility and deterministic operation binding.
* [ADR-018 — Generic artifact planning](adr-018-generic-artifact-planning.md) defines structure, references and atomic publication.
* [ADR-019 — Provider discovery and distribution](adr-019-provider-discovery-and-distribution.md) defines local inventory, composition and the installed product.

The [Phase 7 roadmap](../roadmap/phase7-runtime-extensibility.md) gives each
work package its dependencies and acceptance criteria.

---

## How to use these documents

The architecture documentation is structured to provide a clear, traceable view of how Retromount evolves over time.

The documents work together as follows:

* **Review findings (`review-findings.md`)**
  Identify architectural issues, ambiguities, or areas for improvement.

* **Decisions (`decisions.md`)**
  Record the chosen approach for addressing findings, including context and consequences.

* **GitHub issues**
  Capture discussion, exploration, and implementation tracking for each finding.

* **Commits**
  Implement the decisions in the codebase.

This creates a traceable flow:

```text
Finding → Decision → Issue → Implementation
```

Or when navigating in reverse:

```text
Code → Commit → Issue → Decision → Finding
```

### How to navigate

* Start with **review findings** to understand current concerns
* Follow links to **decisions** to see how those concerns were resolved
* Use linked **issues** for detailed discussion and context
* Refer to **commits** for the actual implementation

### Why this exists

This structure ensures that:

* architectural intent is preserved over time
* decisions remain understandable after implementation
* future changes can be made with confidence
* contributors can quickly understand why the system is designed the way it is

---

## Documents

* `boundaries.md` — defines the canonical architecture, pipeline stages, and stage contracts
* `review-findings.md` — findings discovered during architecture review
* `decisions.md` — architectural decisions made during the review
* `cleanup-tracker.md` — concrete cleanup and refactor tasks arising from findings
* `../presentations.md` — versioned YAML presentation schema, selection, and
  authoring reference
* `adr-010-optical-media-contract.md` — separates source containers, input
  formats, media semantics, platforms, output representations, and
  presentations for the next optical-media capability slices
* `adr-011-compressed-container-random-access.md` — permits explicit,
  disk-backed source-entry caching for non-seekable container members while
  preserving the prohibition on hidden output conversion
* `adr-012-ps2-cd-opl-contract.md` — defines cooked ISO and CUE/BIN PlayStation
  2 CD input, live raw-sector projection, track and audio preservation, the OPL
  `CD/` compatibility boundary, and declarative sibling CD/DVD directories
* [ADR-013](adr-013-ps1-duckstation-presentation-contract.md) records the
  DuckStation CUE/BIN contract and the delivered native CHD, SBI and
  multi-disc increments.

---

## Current Architecture Overview

Retromount is built around a single, unified processing pipeline:

Input → Identify → Decode (`DecodedContent`) → Normalize (`NormalizedContent`) → Present → Encode → VFS

Preview, inspect, configured views and mount share `Composer::prepare_path`.
The host orchestrates the stages, brokers content authority, validates semantics,
normalizes content, compiles declarative plans, resolves capabilities and publishes
the VFS. Preparation reads metadata and bounded recognition bytes. Readers transform
and validate requested payload ranges on demand. [ADR-015](adr-015-host-brokered-content.md)

The VFS can be exposed to consumers via platform-specific adapters, including a Linux FUSE adapter.

There is no alternative orchestration path.

---

## Key Concepts

### Pipeline-first design

The pipeline is the core abstraction of the system. Each stage has a clearly defined responsibility and communicates through well-defined data structures.

---

### Input sources

The host selects the source from the path and installed catalogue. Filesystem
and container provider operations supply its namespace and content handles for:

* enumerating files and archive contents
* abstracting over container formats (filesystem, ZIP, etc.)
* producing a stream of input items

This replaces the earlier loader-based discovery model.

---

### Identification and decoding

Input items are:

1. identified (what might this be?)
2. decoded (what is it structurally?)

These steps transform raw input into structured data suitable for normalization.

---

### Decoded and normalized models

Retromount separates decoded content from normalized content.

Key types include:

* `DecodedContent`
* `NormalizedContent`
* `GameContent`
* `GamePart`

This split ensures that decoded artifacts and normalized semantic entities are not represented by the same top-level model.

---

### Presentation and encoding

The output stage transforms normalized content into a virtual filesystem representation.

Within that stage:

* the presentation specification declares structure, grouping, and layout
* the presentation compiler produces a concrete artifact plan
* the encoder materializes individual output files

Presentation specifications and encoders are composed through the runtime pipeline.

Installed flat and grouped specifications are selected through the presentation
catalog, and configured views can choose a presentation independently of encoder
capability resolution.

Together, they produce the final VFS tree exposed to consumers.

Key components:

* `PresentationSpec`
* `PresentationPlan::compile`
* `PresentationPlan`
* Installed encoder operations
* `VfsDirectory`
* `VfsFile`

This layer defines how the content is presented to consumers.

---

### Filesystem adapters

The VFS is exposed to external consumers via adapter layers.

Current implementation:

* Linux FUSE adapter (`fuser`-based)

  * provides read-only filesystem access
  * maps VFS nodes to inodes
  * supports directory traversal and file reads

This adapter layer is intentionally isolated from the core pipeline to preserve platform independence.

---

## Design Goals

* Single orchestration model
  All processing flows through the pipeline

* Clear separation of concerns
  Each stage has a distinct and well-defined responsibility

* Presentation-independent core model
  Internal representations are not tied to output formats

* Extensibility
  New input sources, decoders, and output formats can be added without breaking existing stages

---

## Historical Context

Earlier versions of Retromount used a loader-based architecture involving:

* Loader
* InputRegistry
* InputHandler
* VirtualFile
* GameImage

This model introduced a second orchestration path and blurred architectural boundaries.

As part of D-002, this system has been removed in favour of the unified pipeline architecture described above.

---

## Review Goals

The architecture review work in this directory aims to:

* clarify layer boundaries
* identify confusing or redundant structures
* remove obsolete or transitional code
* ensure the system is aligned with a pipeline-first design
* establish explicit composition and extension boundaries for future external plugin-style architecture

---

## Optical capability work

The implemented OPL and DuckStation workloads provide regression fixtures for
Phase 7. The remaining consumer work is tracked in the
[optical capability roadmap](../roadmap/optical-media-capabilities.md).
