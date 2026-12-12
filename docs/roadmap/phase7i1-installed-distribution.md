# Phase 7I.1 installed distribution

Issue #233 starts at the H5 acceptance merge
`ccff002692f20a7851d5679540ce19edb2fd16ad`. See the
[I1 acceptance record](#i1-acceptance-record) for the integrated implementation,
qualified hosted rehearsal and proposed policy corrections.
[Issue #233](https://github.com/lloydsmart/retromount/issues/233) ·
[ADR-019](../architecture/adr-019-provider-discovery-and-distribution.md)

## Payload and build

Run this on an Ubuntu 24.04 amd64 build host with release Rust (including rust-src and rust-docs), Python 3.12,
build-essential, dpkg-dev, binutils, GNU tar and xz-utils. Choose a fresh
output directory on each run.

```bash
python3 -B scripts/package_linux.py target/distribution
(cd target/distribution && sha256sum -c SHA256SUMS)
```

The development, Cargo-test and production paths use the same bundle table
and provider installer. Standalone stages share the catalogue allowlist and
host installer. The development stager adds its fixture after installing the
standard inventory. For distribution, each executable has its own locked
Cargo release build. Cargo's JSON artifact events supply the executable path
and exact package IDs, including cached builds. Cargo metadata supplies crate
versions and licences. The host reports its own compiled version and target.
[Stager](../../scripts/stage_dev.py) · [Packager](../../scripts/package_linux.py)

Both formats carry these files relative to the prefix.

| Location | Contents |
| --- | --- |
| `bin/` | Release host |
| `lib/retromount/providers/` | basic-files, chd-decoder, cooked-iso, cue-bin, cue-decoder, filesystem, intake, logical-iso, native-chd and zip. Each directory contains one executable and one static descriptor. |
| `share/retromount/catalog/` | Four aliases, one container, six inputs, three intake profiles, six platforms, four presentations and nine representations. [E3 catalogue inventory](phase7e3-catalogues.md) |
| `share/doc/retromount/` | README, example configuration under `examples/`, GPL licence, aggregate copyright notices, ZIP licence and Rust standard library notices |
| `share/retromount/distribution.json` | Component paths, versions, operation IDs, resolved build packages, target, ELF requirements and per-file modes and SHA-256 hashes |

Only the 11 binaries have mode 0755. The 50 data files have mode 0644.
Directories have mode 0755. The manifest covers every other file and the
outer `SHA256SUMS` covers both binary artifacts, the source companion and the SBOM.
Verify those hashes against a trusted release. The package additionally
supplies the standard dpkg file checksums.

GNU tar wraps the prefix in a versioned directory. For Debian, the same
tree is placed under `/usr`. Explicit `dpkg-deb --root-owner-group` assembly
can consume that tree directly. The control archive contains package fields
and md5sums. No maintainer script or user-directory installation is needed.
The packager checks every member of both finished payloads against the
intended paths, hashes, modes, types and numerical root ownership. A fresh
output directory receives the artifacts after those checks pass.

## Compatibility

The initial supported system is **Ubuntu 24.04 LTS amd64**, using the
`x86_64-unknown-linux-gnu` target and glibc 2.39. This allows native builds
on a named GitHub runner and a clean runtime test against the same LTS.
The release gate checks every binary for little-endian ELF64 x86-64,
the GNU loader at `/lib64/ld-linux-x86-64.so.2`, allowed shared libraries,
absence of embedded library search paths and all imported symbol versions.
A newer GLIBC symbol requirement fails packaging. The clean runtime also
tests the loader and libgcc symbol resolution. This evidence covers the
named baseline. Other architectures and older libc versions are unqualified.

The Debian architecture comes from dpkg's GNU target mapping. The runtime
dependencies are `libc6 (>= 2.39)`, `libgcc-s1` and `fuse3 | fuse`.
Mounts require kernel FUSE access. The archive uses the same system runtime.
The package installs no Rust toolchain or development dependencies.

## Corresponding source and provenance

The release offers a separate versioned source archive beside the binaries.
The installed README explains how to obtain and rebuild it. The archive
contains the exact project files, local ZIP patch, build and installation
scripts, licence texts, Cargo.lock and Cargo's versioned vendor directories.
Vendoring the full workspace lockfile supports Cargo's offline resolution,
including conditional targets and development dependencies. The binary notice
inventory continues to follow the production compiler events.
[GPL sections 1 and 6(d)](../../LICENSE) · [Cargo vendor](https://doc.rust-lang.org/cargo/commands/cargo-vendor.html)

The packager copies tracked working files into an isolated workspace. For a
local build, pass additional project files as individual repository-relative
paths after `--include-untracked`. A clean commit identity requires the copied
paths, executable bits and Git blob IDs to match the HEAD tree and a clean Git
status. Hosted builds additionally require the actual HEAD to equal
`GITHUB_SHA`, including PR merge revisions. A modified checkout records a
working-tree identity and its base commit. `workspace_sha256` covers sorted
path, mode and content hash triples. The source archive's SHA-256 in each
installed manifest also covers the vendored dependencies and Cargo config.

The packaging job extracts the completed source archive outside the checkout
and compiles all eleven binaries there with offline Cargo, an empty Cargo home
and a fresh target directory. Cargo's compiler and the standard-library notice
lookup use the chosen sysroot. The clean binary acceptance runs compare their
installed provenance with the source archive, workspace and lockfile. Tagged
publication checks the downloaded source's clean commit against the tag event
revision. [Source assembly](../../scripts/distribution_source.py)

## Redistribution notices

The crate list is the union of compiler artifacts from the eleven production
builds, including relevant build dependencies and procedural macros. The
packager collects upstream licence, copying, attribution and notice files,
including nested Unicode tables, crc-catalog's LICENSES directory and the
embedded libdivsufsort notice in zstd. The binary distribution retains
Retromount's GPL-3.0-only licence and the toolchain's standard-library notices.
The separate ZIP 9.9.0 MIT file is copied directly from the H5-reviewed
vendored source. [Notice collector](../../scripts/distribution_notices.py) ·
[ZIP licence](../../crates/zip-provider/vendor/zip-9.9.0/LICENSE)

The chd 0.4.0 source archive omits the repository's top-level BSD notice.
Its recorded VCS revision supplies the copy maintained here. The three zrip
subcrates share the MIT text from the published zrip root crate at their
matching Git revision. The original libyaml notice accompanies the Rust
translation at the revision identified by unsafe-libyaml 0.2.11.
[CHD upstream notice](https://github.com/SnowflakePowered/chd-rs/blob/fcab65a097299f077aae1ac2158ac055c6a8815d/LICENSE.md) ·
[libyaml upstream notice](https://github.com/yaml/libyaml/blob/2c891fc7a770e8ba2fec34fc6b545c672beb37e6/License)

## Acceptance and reproduction

The packaging workflow runs on PRs to develop and main. Its clean Ubuntu
container receives just the finished artifacts and two test scripts via
read-only mounts. It reinstates this package's documentation in the minimized
OCI image, verifies the hashes, extracts and moves the archive, then installs
the Debian package using apt. Each runtime check uses the unprivileged
`nobody` account, a fresh working directory, synthetic inputs and isolated
HOME and XDG roots. The tag workflow downloads the artifacts from that same
validated job and checks the version against the tag before publication.
[Packaging workflow and Docker command](../../.github/workflows/package-linux.yml) ·
[Clean installation gate](../../scripts/test_distribution.sh) ·
[Runtime assertions](../../scripts/verify_distribution.py)

| Issue #233 criterion | Verification |
| --- | --- |
| Complete Debian package and relocatable archive | Exhaustive member comparison with the common staged inventory, package fields and control archive |
| Modes, hashes and exact inventory | Root-owned archives, per-file SHA-256 and mode checks, full-package dpkg verification, 33 discovered catalogue origins |
| Target and version agreement | Cargo package metadata, host version and target, actual ELF headers and symbols, provider descriptor and live protocol bindings |
| Install and relocate away from checkout | Clean apt installation under `/usr`; extraction and move before any system package installation; unrelated work directories |
| Inspect example and four standard presentations | Flat `LICENSE.bin`; flat and grouped four-byte ROM; OPL empty CD directory and 2,048-byte DVD image; DuckStation 2,048-byte track and byte-exact 87-byte CUE |
| Normal production discovery | Ten eligible providers and 24 IPC v2 operations, with all provider and catalogue origins beneath the exercised prefix |

## Initial I1 results on 11 December 2026

The locked workspace passed 484 tests. The separately invoked live FUSE
persistent-reader test and all 14 existing installed gates passed. The Cargo
provider refresh, development staging smoke, 11 dependency-boundary tests
and the resolved production/build graph check passed. Rust formatting, strict
Clippy, Markdown lint, Actions lint, shell checks and whitespace checks passed.

The production build used rustc 1.100.1. Independently resolving normal and
build edges for each shipping binary produced the same 139 crate/version
records as the compiler events, including 126 third-party records. For all
eleven actual executables the only DT_NEEDED entries were libc.so.6 and
libgcc_s.so.1. The host referenced GLIBC_2.39 and the ten providers each
referenced symbols through GLIBC_2.34. All eleven reported version 0.1.0.
The shipped ZIP licence matched the vendored bytes at SHA-256
`58545fed1565e42d687aecec6897d35c6d37ccb71479a137c0deb2203e125c79`.

The clean Ubuntu 24.04 run used the package workflow's pinned image. Both the
moved archive and apt-installed `/usr` prefix passed the full runtime matrix
above as an unprivileged user. A first installation exposed documentation
filtering by the minimized image. The final test applies the package-specific
include after that filter and checks that `dpkg --verify retromount` is empty.
Seven negative controls rejected a host-only payload, missing ZIP executable,
missing ISO definition, lost executable permission, corrupted catalogue
content, incorrect target and incorrect component version.

A second locked build on this host produced byte-identical artifacts.
The initial artifacts and hashes below predate the source refinement. The maintainer's
durable review directory is `i1-233-20261211.DfBCnohn` under
`$HOME/.local/state/retromount/reviews/`. It holds the full file and notice
inventories, manifest, implementation patch, test logs, artifacts and replay
commands.

| Artifact | Bytes | SHA-256 |
| --- | ---: | --- |
| `retromount_0.1.0_amd64.deb` | 3,185,688 | `a57c1ffa4ecace1e8d1db50bb803842b92f477e2a95257c563defa738305a98a` |
| `retromount-0.1.0-x86_64-unknown-linux-gnu.tar.xz` | 3,183,528 | `571b2b150c502d910f379c30ef7ca3309084c6ec285b61f0bd24f2f4b78b2576` |

## Review boundary

I2 retains independent wire conformance, lifecycle and upgrade/removal
coverage, sustained live FUSE validation, dependency retirement while
readers remain active, provider startup/serving deadlines and intermittent
WSL2 teardown. IPC v1 remains supported. The existing installed gates remain
part of the Rust validation workflow. [Phase 7I obligations](phase7-runtime-extensibility.md#7i-installed-distribution-conformance-and-final-cutover)

## Release SBOM and independent builds

The release asset `retromount-<version>-sbom.cdx.json` uses CycloneDX JSON
1.6. Cargo's 11 individual release builds supply package IDs and activated
features. For each binary the packager reconciles these units with two
target-filtered Cargo trees, normal plus build and normal excluding procedural
macros. A reference includes its binary and feature selection. Direct edges
preserve the tree, including transitive and build dependencies. A unit used
at runtime and during the build has normal scope. The normal edge list is
also recorded per unit. Link-time optimisation can discard unused functions.
The union of the production units must equal the 139-entry notice inventory.
The source companion includes all 189 locked packages.

Cargo-cyclonedx generates Cargo-oriented BOMs. Syft can identify packages in
artifacts. The release requires compiler units, exact ELF hashes, final native
link evidence and local ZIP provenance in one dependency graph. The packager
projects those inputs into CycloneDX. The official CLI v0.33.1 checks the
result against its bundled 1.6 schema. The workflow verifies the CLI's
SHA-256 before execution. Packaging 25.0 checks SPDX expressions in the
same gate using a digest-pinned wheel. Semantic checks cover identities, licences,
closure, roles, features and references. Three mutations exercise rejection.
[Cargo CycloneDX](https://github.com/CycloneDX/cyclonedx-rust-cargo) ·
[Syft Rust cataloguing](https://oss.anchore.com/docs/capabilities/rust/) ·
[CycloneDX 1.6 schema](https://cyclonedx.org/docs/1.6/json/) ·
[Official validator](https://github.com/CycloneDX/cyclonedx-cli/releases/tag/v0.33.1)

Registry hashes identify original crate archives. The modified ZIP entry
identifies the vendored source tree by path, file mode and content hash and
identifies the registry release as its ancestor. Library inputs from rust-std
are resolved with the pinned compiler's metadata diagnostics, cross-checked
at each final compilation and identified by rlib SHA-256. Matching rust-src
supplies package versions, licences, registry checksums and in-tree sources.
These edges describe precompiled inputs to LTO. The linker map establishes
live startup objects and native Zstandard object members, and the final ELF
establishes the interpreter, shared libraries and symbol versions.
Mounts additionally require a system FUSE helper and kernel support.

The release driver selects the version in `scripts/release-builder/rust-version`
through `RUSTUP_TOOLCHAIN` and checks the exact compiler commit, rust-src
and rust-docs. The ordinary repository toolchain remains stable. The builder
uses a digest-pinned Ubuntu 24.04 base and the official Ubuntu snapshot at
`20261211T120000Z`. All 71 archives have pinned SHA-256 values. An uncached
offline Docker installation independently rechecks them and compares the
complete installed dpkg inventory. Set `RETROMOUNT_UBUNTU_PACKAGES` to a
retained directory of the exact .deb files for offline reuse. Retain that
directory, the digest-pinned base image (via Docker save), and matching
official Rust components with their distribution checksums. Canonical aims
for at least two years of snapshot availability. To refresh, deliberately
select a new timestamp and base, resolve the intended Ubuntu packages,
review every archive hash and complete dpkg inventory change, then run an
uncached assembly, both builds and installation gates before accepting the
lock. The driver never selects replacement versions.
[Builder definition](../../scripts/release-builder/Dockerfile) ·
[Canonical snapshot policy](https://snapshot.ubuntu.com/)

From a clean checkout, install the toolchain shown in the README and run:

```bash
bash scripts/reproduce_distribution.sh target/reproduction
bash scripts/validate_release_sbom.sh target/reproduction/first/dist/*-sbom.cdx.json
```

For a local working tree, append `--include-untracked` and the individual
source paths to the first command. The two source assemblies snapshot the
checkout and vendor the lockfile independently. The pinned image supplies
GNU tar and gzip. Each fresh network-disabled container then rebuilds from
its own actual source archive under a different absolute path with an empty
Cargo home and target. The release compiler remaps Rust and native C source
paths. Epoch zero is an explicit packaging input shared with the source tar.
The build fixes the locale, umask and xz thread count and emits sorted records.
GNU build IDs and source locations are retained.

In the R01 replay all eleven binary hashes and build IDs changed. The changed
sections were `.rodata`, `.text`, `.rela.dyn` and `.note.gnu.build-id`.
The binaries contained their temporary vendored source paths. ELF symbol
versions, required libraries and notices agreed. The R01 artifacts and
earlier hashes above are historical. The R02 SBOM reconciled 139 distinct
compiled package versions to 205 normal and 81 build-only occurrences across
the eleven executables. Its 329 component references and 615 direct edges
passed validation, including 19 rust-std inputs, five startup objects and
nine retained Zstandard object members. All 20 distinct declared licence
expressions passed SPDX validation.

The moved archive and clean Ubuntu installation each passed the 61-file,
ten-provider, 24-operation and 33-catalogue-file acceptance checks. Two
independent source assemblies reproduced the gzip bytes. Separate offline
release builds matched byte for byte across all 61 installed files,
including the eleven executables, manifest and notices. The Debian package,
relocatable archive, corresponding source, SBOM and SHA256SUMS also matched. The measured hashes
and current outcome are in `comparison.json` and `REPORT.md` in the durable
review directory `i1-233-sbom-repro-20261211.xceCUdzN` under
`$HOME/.local/state/retromount/reviews/`.
The R03 review repeats the comparison on the full revised working tree. Its
durable evidence includes two distribution sets, the actual builder inputs,
the comparison, installation and SBOM results, and a checked manifest. Full
release acceptance also requires the security audit and hosted rehearsal.

## Release authorisation and publication

The maintainer signs an annotated `v<package version>` tag for a commit on
protected `main`. Development continues on the default branch `develop`.
The tag verifier runs from a separately checked-out revision of `main`,
imports only the protected policy's public key in a temporary GnuPG home
and matches the primary fingerprint `02EBB31CC0032A86C2C0401A1534542E61DC82D3`.
It checks the signed tag name, direct commit target, pushed ref, event SHA,
detached candidate checkout, version and branch ancestry. GitHub event SHAs
can identify a tag object or a commit. Publication retains the tag object ID
and checks both IDs against the live ref. The release workflow definitions
must also match the approved policy. Key rotation requires review on `main`.
[Authorisation policy](../../scripts/release-policy/authorize.py)

Only the tag workflow requests release authority. Its read-only packaging
job builds the peeled revision twice, validates the SBOM and exercises
installation and relocation. The signing job requires both packaging and
the RustSec audit. A fresh protected policy checkout verifies all archive
workspace bytes and modes against the authorised Git tree. It checks the
package and SBOM identities, exact filenames and canonical four-line
checksums against the build comparison. PRs have read-only repository access.

| Release assets | Authentication and purpose |
| --- | --- |
| Debian package, Linux tar.xz, source tar.gz and CycloneDX JSON | Exact release filenames and SHA-256 entries in the deterministic manifest |
| `SHA256SUMS` | Fifth deterministic file, signed by Cosign using GitHub Actions OIDC |
| `SHA256SUMS.sigstore.json` | Keyless signature, certificate and verification material for the manifest |
| `build-evidence.json` | Actual source, lock, Rust inputs, local image ID, Ubuntu inventory and paired file digests |
| `provenance.sigstore.json` | GitHub SLSA v1 build provenance covering all five files and the structured evidence |
| `sbom-attestation.sigstore.json` | GitHub CycloneDX predicate for both binary distribution files |

Recipients verify the exact tag workflow identity and GitHub OIDC issuer,
then verify the requested file's checksum. The GitHub verification also
requires the tag ref, source commit and GitHub-hosted runner. The signed
SBOM predicate must equal the distributed JSON. The build comparison records
each installed path and artifact. The image ID describes the builder used by
that run. BuildKit timestamps may give independently assembled images different
IDs. The input digests identify the locked recipe and package set.
[Consumer commands](../../README.md#authenticate-a-linux-release) ·
[GitHub attestation action](https://github.com/actions/attest/tree/1e69f48acb82d1966a394da916b4c1698aa569d6) ·
[GitHub CLI verification policy](https://cli.github.com/manual/gh_attestation_verify)

Only the publication job receives repository contents write access. It
re-verifies the downloaded nine-file set and uploads individual files to a
draft for the verified existing tag. It checks the remote inventory, sizes,
GitHub digests and downloaded bytes, rechecks the tag, then publishes and
checks the immutable status. Re-run only a failed publication job to reuse
the original authenticated artifact and run ID. A partial matching draft can
resume. Conflicting assets, a different transaction or a published release
stop the job. A maintainer must inspect an abandoned draft before deciding
its disposition. Restrict concurrent human and app writes to drafts while
publishing. GitHub provides separate draft verification and publish calls.
[Publication implementation](../../scripts/publish_release.py) ·
[GitHub release API](https://docs.github.com/en/rest/releases/releases)

### Repository controls and rehearsal procedure

The following controls are mandatory prerequisites for tag-triggered releases.

1. Under **Settings → Rules → Rulesets**, create an active tag ruleset for
   `v*` restricting creations. Grant bypass only to the designated release
   maintainer or narrowly scoped release team. Add a second active ruleset
   for the same pattern restricting updates and deletions, with an empty
   bypass list. GitHub loads the workflow from the pushed revision before
   any in-workflow authorisation can run. Restrict who can create tags and
   check that both workflows on the candidate match reviewed `main`.
2. Under **Settings → Branches**, protect `main` and the release policy
   files through reviewed PRs, require passing packaging and policy checks
   and enforce protection for administrators. Set reviewer and bypass lists
   to the intended maintainers. Review changes to workflows, release scripts
   and the public key as changes to the trust boundary.
3. Under **Settings → Environments**, create `release-signing` and
   `release-publication`; restrict both to selected **tag** pattern `v*`,
   configure required reviewers and disable administrative bypass. Immediately
   before approving publication, confirm the tag, run ID and audit result,
   then verify that immutable releases are enabled with `gh api repos/lloydsmart/retromount/immutable-releases`
   using an administrator's read access. If disabled, an administrator can
   enable **Settings → General → Releases → Enable release immutability**.
   Keep the workflow token limited to its declared job permissions.
4. Rehearse only with separate authorisation in an isolated public test
   repository. Give the fixture its own fingerprint, repository and exact
   workflow identity throughout its policy, and use its own tag rules,
   deployment environments and immutable releases. Exercise failed gates,
   public Fulcio/Rekor issuance, both GitHub predicates, remote draft
   interruption and resume, and immutable publication there. Verify that
   the production policy rejects those bundles. The production repository,
   tag and workflow identity are fixed in consumer and CI verification.

The repository runs CodeQL for Rust and Actions and daily Dependabot updates
for Cargo and Actions. The pre-merge security policy calls for Cargo audit.
Path dependencies can escape registry advisory matching. The release job first
audits a copy of the lock with only the modified ZIP 9.9.0 path entry mapped
to its reviewed registry ancestor. It then audits the actual `Cargo.lock`
with the same advisory database and fetching disabled. This
covers upstream advisories by version. Local modifications still require code
review and tests. The R03 audit blocked ctutils 0.4.2 under RUSTSEC-2026-0385.
The targeted update to 0.4.9 clears that finding in both scans.
The focused anyhow, rustix, AES and Serde updates leave one warning in each
scan. The YAML dependency unsafe-libyaml 0.2.11 is unmaintained
(RUSTSEC-2024-0449). A future parser migration must evaluate maintained
alternatives and preserve YAML presentation and configuration behaviour.
Maintainer dependency review and a successful fresh audit are prerequisites
to signing.
[RustSec advisory](https://rustsec.org/advisories/RUSTSEC-2026-0385.html) ·
[ZIP source review](phase7h5-registration-audit.md)

## I1 acceptance record

**12 December 2026.** [PR #270](https://github.com/lloydsmart/retromount/pull/270)
integrated the reproducible Linux packages, corresponding source, SBOM and
authenticated release workflow into `develop` at
[`dcdf054931ba838bafc0c55b23e24a3f3b4cb177`](https://github.com/lloydsmart/retromount/commit/dcdf054931ba838bafc0c55b23e24a3f3b4cb177).
I1-R04 is accepted with the qualification below. I1-R05 awaits review.
The rehearsal used a separate repository, key and workflow identity.
Production publication and the decision on #233 remain with the maintainer.

### Production protections

The 11 December production read-backs showed repository-level immutable
releases enabled without owner enforcement. Protected `main` requires signed
commits, resolved conversations and up-to-date packaging and CodeQL checks
for Actions and Rust, including for administrators. Only the maintainer can
create `v*` tags. Updates and deletions have no bypass. Both
`release-signing` and `release-publication` accept only `v*` tags and require
the maintainer, with administrative bypass disabled. **Approval is not
independent.** Self-review is allowed and the branch requires zero approving
reviews. Recheck immutability before each publication approval.

### I1-R04 hosted observations

[Fixture PR packaging](https://github.com/lloydsmart/retromount-release-rehearsal/actions/runs/48877727462)
used read-only permissions and triggered no release deployments. The
[positive run](https://github.com/lloydsmart/retromount-release-rehearsal/actions/runs/48890839519)
distinguished the annotated tag object from its peeled commit. Independent
builds matched across 61 installed files and five distribution files.
Protected signing authenticated the manifest with GitHub OIDC, six SLSA
subjects and both CycloneDX subjects. The SBOM predicate matched the file.

| Fixture | Outcome |
| --- | --- |
| [v0.0.950](https://github.com/lloydsmart/retromount-release-rehearsal/releases/tag/v0.0.950) | The immediate post-create list missed the draft. Delayed visibility remains a hypothesis. [Attempt 2](https://github.com/lloydsmart/retromount-release-rehearsal/actions/runs/48890839519/attempts/2) reused the authenticated artifact and published all nine files on empty draft 479020129. |
| [v0.0.951](https://github.com/lloydsmart/retromount-release-rehearsal/releases/tag/v0.0.951) | After a deliberate interruption, the [same-run retry](https://github.com/lloydsmart/retromount-release-rehearsal/actions/runs/48910981980/attempts/2) verified and kept two uploads, added seven and published draft 479354196. Further publication was refused. |
| v0.0.941–945 | Authorisation refused lightweight, unsigned, wrong-signer, version-mismatched and [off-main](https://github.com/lloydsmart/retromount-release-rehearsal/actions/runs/48890804920) tags. |
| v0.0.946–948 | [Build mismatch](https://github.com/lloydsmart/retromount-release-rehearsal/actions/runs/48890815420), [damaged installation](https://github.com/lloydsmart/retromount-release-rehearsal/actions/runs/48890823893) and [vulnerable graph](https://github.com/lloydsmart/retromount-release-rehearsal/actions/runs/48890832273) each blocked signing and publication. |
| v0.0.952–953 and replacements | HTTP 400 during fixture setup left two empty drafts. Replacement runs rejected an [unexpected asset](https://github.com/lloydsmart/retromount-release-rehearsal/actions/runs/48972621930) and a [same-size digest conflict](https://github.com/lloydsmart/retromount-release-rehearsal/actions/runs/48972626928). |
| [v0.0.954](https://github.com/lloydsmart/retromount-release-rehearsal/actions/runs/48910962581) and [v0.0.955](https://github.com/lloydsmart/retromount-release-rehearsal/actions/runs/48910971542) | Both modified drafts were refused. GitHub also changed both REST tag names, so the earlier tag check failed. Only paired **local** replays holding the tag and target fixed isolated the edited directions and foreign run marker. |

Recipients verified all nine assets from each immutable release. The full
v0.0.950 exercise covered archive relocation, Debian installation, source
verification and an offline rebuild matching all five files. Production
identity checks rejected the fixture signature and both attestations.

### I1-R05 local regression evidence

The [publisher](../../scripts/publish_release.py) checks the live tag and
commit immediately before a single creation request. It uses the returned
positive integer ID for reads, uploads and publication. Both new and resumed
drafts must match the tag, target and complete notes including the run marker.
Reconcile an uncertain creation before retrying the failed job. The fixture
used the creation response from v0.0.951 onward. The final ID-bound uploads
and stricter response checks have local coverage only.

The [hosted audit](https://github.com/lloydsmart/retromount-release-rehearsal/actions/runs/48890839519/job/150360063937)
used the original order. Locally, cargo-audit 0.23.0 reproduced the ZIP
lookup error with exit 0. The [corrected gate](../../scripts/release-policy/audit.sh)
rejects diagnostics alongside the JSON report, auditor failures and findings
outside the accepted unsafe-libyaml 0.2.11 warning (RUSTSEC-2024-0449).
With the registry ancestor first, a cold cache resolved ZIP 9.9.0, its
reviewed checksum and `yanked=false`. Both 189-package scans retained that
one warning and both rejected the pre-#270 lock for ctutils 0.4.2
(RUSTSEC-2026-0385). Restoring the old order in a local control failed the
new gate despite two vulnerability-free reports.

All 20 [policy tests](../../scripts/test_release_policy.py) passed. The R05
packaging check uses the working tree and qualified Rust 1.100.1 builder.
No production tag or hosted R05 release was exercised.
