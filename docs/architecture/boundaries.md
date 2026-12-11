# Architecture Boundaries

These stage boundaries date from the Phase 3 consolidation. Phase 7 moved production format operations from host implementations to installed runtime providers. [H5 acceptance](../roadmap/phase7h5-registration-audit.md)

---

## Canonical Orchestration Model

Retromount uses a single orchestration model based on the Phase 3 pipeline:

1. Input
2. Identify
3. Decode
4. Normalize (Core Model)
5. Present (structure)
6. Encode (materialization → VFS)

Preview, inspect, configured views and mount share `Composer::prepare_path`. The host takes one inventory snapshot, brokers authority, validates semantic views, normalizes content, compiles the presentation, binds operations and publishes the VFS. [Composer](../../src/engine/components.rs) · [Pipeline](../../src/engine/pipeline.rs)

---

## Pipeline Stages

### 1. Input

The host selects a source in `src/input` and binds an installed namespace operation.

Responsible for:

* enumerating content from sources (directories, archives, files)
* abstracting over container formats
* producing a stream of input items for processing

Key components:

* `InputSource`
* `retromount.filesystem/namespace`
* Installed container operations, including `retromount.zip/namespace`
* `InputContent`
* `SourceOrigin`
* `source_resolver`

Each enumerated `SourceObject` carries:

* a stable `SourceRef` identity;
* a structured source origin for relative resolution;
* an opaque live reader handle;
* its encoded byte length;
* a declared sequential or random-access capability.

Filesystem and container addressing is resolved at this boundary. Identifiers
and decoders must not parse encoded ZIP source strings or reopen filesystem
paths independently.

This stage answers:

> “What content is available for processing?”

---

### 2. Identify

Responsible for:

* determining what each input item might represent
* establishing a typed input identity from provider evidence and context

Key components:

* `InputIdentifier`
* `NativeIdentifier` and installed recognition operations

This stage answers:

> “What is this likely to be?”

---

### 3. Decode

Responsible for:

* parsing input into structured representations
* interpreting formats (ROMs, CUE/BIN, etc.)

Key components:

* `TypedDecoder` binds an installed operation for the established identity and requested product
* External decoders supply the semantic views and their backing grants
* live `InputContent` and `ReaderHandle` capabilities

Preparation uses bounded recognition, declared metadata and geometry. Readers transform payloads and validate conditional raw sectors on demand. [ADR-015](adr-015-host-brokered-content.md)

Key optical-media types:

* `CdDisc` and `CdTrack` preserve track layout, sector encoding, indexes,
  pregaps, source ranges, and audio tracks
* `LogicalDisc` exposes a contiguous consumer-ready 2048-byte view only when
  that projection is safe

This stage answers:

> “What is this, structurally?”

---

### 4. Normalize (Decoded → Normalized Boundary)

Implemented in: `src/core`

Responsible for:

* producing normalized, presentation-agnostic representations of content
* modelling games, discs, and other semantic entities

Key types:

* `DecodedContent`
* `NormalizedContent`
* `GameContent`
* `GamePart`

This stage answers:

> “What is this content, independent of how it will be shown?”

---

### 5. Present (structure)

Responsible for:

* defining output structure (directories and hierarchy)
* grouping related content (e.g. multi-disc games)
* determining layout decisions (e.g. root vs nested placement)
* deciding when compound artifacts are required (e.g. playlists)
* constructing the logical VFS tree

Key components:

* `PresentationSpec`
* `PresentationPlan::compile`
* `PresentationPlan`

This stage answers:

> “What should the output look like?”

The presentation compiler must **not**:

* generate filenames or extensions
* determine file backing (inline vs source-backed)
* generate file contents
* perform representation-specific transformations
* expand logical content into concrete file sets

Presentation specifications operate on logical content and declare structure,
selection, naming, and artifact requirements.

Expansion of logical content into one or more output artifacts (e.g. multi-disc outputs, playlists) is an output-layer concern and occurs outside of presentation structure decisions.

Conceptually:

* presentation owns structure and layout decisions
* expansion determines what output artifacts exist
* encoding owns file materialization

---

### 6. Encode (materialization → VFS)

Responsible for:

* generating filenames and extensions
* mapping content to file representations
* determining file backing (inline vs source-backed)
* generating file contents (e.g. playlists)
* applying representation-specific transformations

Phase 5 supported built-in and subprocess encoders. Installed native provider operations now supply every production encoding contract. The explicit IPC v1 encoder interface remains transitional until I3.

Encoder selection is performed via **capability resolution**, based on the requirements expressed by the presentation layer.

Key components:

* Installed encoder operation and its negotiated binding
* Broker publication of validated artifact backings
* `VfsFile`

This stage answers:

> “How is this specific item represented?”

The Encoder must **not**:

* define directory structure or layout
* group content into collections
* make global presentation decisions

Encoders may produce one or more output files for a logical item, but do not control where those files are placed.

---

## Policy Layer (Phase 4C)

Phase 4C introduces policy as a cross-cutting concern influencing naming, formatting, and conflict handling.

Policy:

* does not define structure
* does not mutate normalized content
* does not replace presentation or encoder responsibilities

Policy is applied at **output boundaries**, particularly:

* filename derivation
* formatting/sanitization
* conflict resolution between sibling entries

Conflict resolution is applied when inserting entries into a namespace, not by the core VFS itself.

---

## Stage Contracts

### Input → Identify

* Input produces raw content items
* No semantic interpretation occurs here
* Must not depend on content type assumptions

---

### Identify → Decode

* Identify suggests possible content type(s)
* Decode performs actual parsing and validation

---

### Decode → Normalize

* Decode produces `DecodedContent`
* Normalize consumes `DecodedContent` and produces `NormalizedContent`
* Source provenance may be retained where needed for semantic interpretation
* Normalized content must not encode presentation decisions such as filenames, extensions, or naming conventions
* Normalization is the only stage where decoded artifacts may be aggregated, merged, or transformed into higher-level semantic entities (e.g. discs → games)

---

### Normalized Model → Presenter

* Presenter consumes `NormalizedContent`
* Must not re-interpret raw inputs
* Must not depend on decoder-specific details
* Must not derive representation-level artifacts

---

### Presenter → Encoder

* Presenter defines structure and grouping
* Expansion determines the set of output artifacts
* Encoder selection is resolved via capability matching against the bound view and installed operations
* Policy determines naming and conflict behaviour

Responsibilities remain strictly separated:

* Presenter must not implement representation logic
* Encoder must not influence structure
* Policy must not define structure or representation

---

## Design Principles

* **Single orchestration model**
  All processing flows through the pipeline

* **Strict separation of concerns**

  * Input handles enumeration
  * Identify/Decode handle interpretation
  * Core model represents semantics
  * Presenter defines structure
  * Encoder defines representation
  * Policy defines naming and conflict behaviour

* **Presentation independence**
  The core model must not encode output-specific assumptions

* **Policy isolation**
  Naming, formatting, and conflict handling must not leak into core model or VFS primitives

* **Extensibility**
  Each stage should be replaceable or extensible without affecting others, including runtime extension via plugins

---

## Known Boundary Concerns

* [x] F-001: input vs inputs naming ambiguity (resolved via `builtin_inputs` rename)
* [x] F-002: loader vs pipeline orchestration ambiguity (resolved via D-002)
* [x] F-003: presenter vs encoder responsibility boundary (resolved via D-003)
* [x] F-004: core model presentation leakage (resolved via D-004)
* [x] F-005: decoded vs normalized content boundary defined (D-005 implemented)

---

## Decode → Normalize Boundary

Following D-005, Retromount separates decoded content from normalized content.

### Decoded content

The decode stage produces `DecodedContent`, representing raw interpreted artifacts from input sources.

```rust
pub enum DecodedContent {
    Bytes(BytesContent),
    Rom(DecodedRomContent),
    Disc(DecodedDiscContent),
    Text(TextContent),
}
```

### Normalized content

The normalize stage produces `NormalizedContent`, representing semantic entities valid for presentation.

```rust
pub enum NormalizedContent {
    Bytes(BytesContent),
    Game(GameContent),
    Text(TextContent),
}
```

### Pipeline contracts

* decoder → `Vec<DecodedContent>`
* normalizer → `Vec<NormalizedContent>`
* presentation compiler → consumes `NormalizedContent`
* encoder → consumes the selected occurrence’s bound inputs

Pre-normalized artifacts such as ROMs and discs are not visible beyond the normalization stage.

### Rationale

This boundary ensures:

* explicit stage contracts
* elimination of impossible post-normalization states
* clearer plugin and extension boundaries
