# ADR-019: Discover, build and distribute providers as local installations

## Status

Accepted

## Context

[Discovery today](../../src/output/plugin_discovery.rs) invokes executable
candidates in a supplied directory. [Debian packaging](../../Cargo.toml)
explicitly includes the host, README and example configuration. Neither path
supplies an inventory of independently installed providers, definitions and
presentations. Once the built-ins move out, a host-only package cannot
reproduce the example in Getting Started.

## Decision

Begin with one GitHub repository and Cargo workspace. Build the host and
official providers as independent executables. Related roles can share a
provider. Publish a protocol crate independent of host implementation, a
language-independent wire specification and black-box conformance fixtures.
Extract optional Rust provider SDK utilities as needed. Maintain at least one
independent provider example that uses the published protocol without the Rust
SDK. CI checks the host's transitive production and build dependencies, across
features and supported targets, for provider crates and format-specific codec
libraries. Run external integration tests against actual process boundaries.

### Inventory and negotiation

A bundle contains a mandatory static descriptor and its declared executable.
Give the bundle directory an installation-safe component chosen by its packager,
independently of the provider ID.
Read the namespaced provider ID **from the descriptor**. Its spelling confers
no preference or trust. Qualified provider and operation IDs can break a final
tie between equally ranked eligible implementations under
[ADR-017](adr-017-representation-and-capability-contracts.md).
Scan documented bundle locations to a bounded depth, in stable order. Constrain
the declared executable to the bundle, including after symlink resolution.

Discover system installation roots, XDG user roots and explicitly supplied
additional provider and catalogue roots. Support explicit-roots-only isolation.
Resolve the standard installation relative to the installed host or its
configured system prefix. Treat a missing optional user directory as empty and
report an unreadable explicit root. Never implicitly discover executables from
the working directory, input collection or PATH. A presentation file cannot
introduce an executable search root.

Inventory lists are metadata-only. Validate descriptor schema, unique active
provider identity, target OS/architecture and ABI, implementation version,
protocol range, qualified operations and referenced definitions. Apply
enablement and compatibility before execution. Distinct active compatible
bundles with the same provider ID are an error with both origins. Different
providers implementing the same operation contract are valid candidates.

Probe lazily when a candidate's advertisement is needed. Bound execution
time, process count, response size and stderr, and reap probes. Explicit
installation verification may probe every eligible installed provider.
Negotiate the actual serving process and verify identity, generation, protocol
and bound operation signatures. Changed advertisements or an incompatible
replacement fail explicitly. Freeze bindings for each session. Show searched
roots, missing assets, rejected candidates and negotiated versions in
diagnostics. Upgrades take effect on subsequent sessions.

### Catalogues and common composition

Install typed definitions, intake profiles, presentation documents and aliases
as ordinary local data, independently of executables. Coalesce equivalent
validated definitions for a typed key and contract version, retaining origins.
Compare semantic fields, defaults and significant order. Conflicting meanings
make the key unusable. Ambiguous short aliases report their targets. A
qualified document ID or an explicit file selects a document directly.

All four entry points use one runtime composer for catalogue and provider
discovery, view context, intake profile, presentation, provider policy, limits
and diagnostics. An alias and its explicit document path use the same declared
default profile. Accept explicit input-format, platform and media context.
Explicit per-view or CLI context can override defaults within the profile's
requirements. Local enablement, preferences and strict pins apply at resolution.
Profiles cannot authorize executable roots or raise administrative limits.

Preserve the CLI `--view` and configured `presenter` aliases and their conflict
checks. The current configured `encoder` field is unused. Diagnose it during
migration and introduce separate provider policy fields. Keep no-argument
configured execution's preview/logging behaviour. Resolve new configuration
paths relative to the selected config file. Implicitly loading a working-directory
view configuration gives it no authority to add executable discovery roots.
Additional executable roots require explicit user selection or established
trusted runtime configuration.

### Installation and trust

Stage one complete relative tree for development, source installations,
relocatable release archives and the initial Debian package. This example
shows the two discovery roots beneath the installation prefix.

```text
bin/retromount
lib/retromount/providers/<bundle>/provider.json
lib/retromount/providers/<bundle>/<executable>
share/retromount/catalog/{containers,inputs,platforms,representations}/
share/retromount/catalog/{intake-profiles,presentations,aliases}/
```

Stage an explicit inventory of binaries and data. Cargo building or installing
the host alone does not assemble this tree. Check extracted archives and the
installed Debian payload outside the checkout. Ship checksums, target and
component versions, and preserve executable modes. Use ordinary package
ownership or complete bundle replacement for upgrades and removal. A partial
installation must still explain missing requirements through inventory and
resolution. Keep user content separate from package-owned files.

A native provider runs with the host user's OS permissions. Process isolation
contains many failures. Protocol validation and broker grants regulate host
operations. Neither restricts native filesystem access. Trust comes from the
installation decision, package provenance and protected directory ownership.
Check executable paths and permissions before launch. Checksums can verify
integrity against a trusted release.

## Consequences

There is no online registry, automatic downloader, marketplace or bespoke
signing or sandboxing framework in Phase 7. Separate official repositories and
per-provider official packages are deferred. Executable groupings, installation
tooling, supported Linux ABI and final package implementation remain delivery
choices. The [roadmap](../roadmap/phase7-runtime-extensibility.md) requires a
complete staged installation early and tests the shipped artifacts at cutover.
