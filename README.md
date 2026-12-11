# 🎮 RetroMount

![Rust](https://img.shields.io/badge/Rust-stable-orange)
[![CI](https://github.com/lloydsmart/retromount/actions/workflows/validate-rust.yml/badge.svg?branch=develop)](https://github.com/lloydsmart/retromount/actions/workflows/validate-rust.yml)
[![Rust Lint](https://github.com/lloydsmart/retromount/actions/workflows/lint-rust.yml/badge.svg?branch=develop)](https://github.com/lloydsmart/retromount/actions/workflows/lint-rust.yml)
[![Markdown Lint](https://github.com/lloydsmart/retromount/actions/workflows/lint-docs.yml/badge.svg?branch=develop)](https://github.com/lloydsmart/retromount/actions/workflows/lint-docs.yml)
[![Actions Lint](https://github.com/lloydsmart/retromount/actions/workflows/lint-actions.yml/badge.svg?branch=develop)](https://github.com/lloydsmart/retromount/actions/workflows/lint-actions.yml)
[![Shell Lint](https://github.com/lloydsmart/retromount/actions/workflows/lint-shell.yml/badge.svg?branch=develop)](https://github.com/lloydsmart/retromount/actions/workflows/lint-shell.yml)
[![CodeQL](https://github.com/lloydsmart/retromount/actions/workflows/scan-codeql-rust.yml/badge.svg?branch=develop)](https://github.com/lloydsmart/retromount/actions/workflows/scan-codeql-rust.yml)
[![License](https://img.shields.io/github/license/lloydsmart/retromount)](LICENSE)

> A virtual filesystem for retro game collections that can be mounted and transformed on-the-fly without duplicating files.

RetroMount is an experimental Rust project for building a **virtual filesystem over retro game collections**.

It allows ROMs, disc images, and archives to be **mounted into alternative filesystem layouts on-the-fly**, enabling different devices and emulators to view the same underlying collection in different formats without duplicating files.

Implemented examples include:

* Present supported PS2 DVD CHD/ISO inputs and PS2 CD ISO/CUE/BIN inputs as
  OPL-compatible ISO files
* Expose ROMs from ZIP archives through flat or grouped layouts
* Present supported PS1 CUE/BIN, ISO, and CHD inputs in a DuckStation layout
* Load custom presentation layouts from versioned YAML files

The long-term goal is a flexible **input → transformation → output pipeline** backed by a FUSE filesystem.

---

## What Problem Does RetroMount Solve?

Retro game collections are often stored in formats that are not ideal for every device or emulator.

For example:

| Storage format | Works well for               | Problems                                |
| -------------- | ---------------------------- | --------------------------------------- |
| ZIP archives   | ROM management               | Many emulators cannot read zipped files |
| CHD images     | Space-efficient storage      | Some tools require ISO/BIN files        |
| CUE/BIN discs  | Accurate disc representation | Some systems prefer CHD                 |
| Raw ROM sets   | Simple emulators             | Hard to manage at scale                 |

Traditionally, users solve this by **duplicating their collection in multiple formats**:

```text
ROMs/
  snes/
    game.zip
    game.sfc
```

or

```text
PS1/
  game.chd
  game.iso
```

This wastes storage space and creates maintenance headaches.

RetroMount solves this by providing a **virtual filesystem layer** that can dynamically transform game data into the format required by the target system.

Example:

```text
Storage (single copy)
    │
    ▼
/roms/ps2/game.chd
```

RetroMount can present that file through its OPL presentation as:

```text
/mnt/opl/DVD/game.iso
```

All backed by **one underlying file**.

---

## Project Status

Retromount is under active development and progressing through a structured roadmap.

### Completed

* Phase 1 — Foundations
* Phase 2 — Core abstractions and initial pipeline
* Phase 3 — Pipeline consolidation and normalized content model
* Phase 4A — Mountable filesystem (FUSE integration)
* Phase 4B — Consumer views (multiple presentations)
* Phase 4C — Naming and conflict resolution policies
* Phase 4D — Extensibility and configuration layer
* Phase 5 — Runtime encoder plugin architecture
* Phase 6 — Declarative presentation specifications
* Versioned YAML presentation files and external presentation loading
* First practical consumer target — live PS2 DVD CHD to OPL-compatible ISO
  presentation
* First PS1 consumer target — the installed `duckstation` presentation, with
  integration coverage for CUE/BIN, ISO, CHD, stored ZIP, multi-disc, and SBI
  inputs
* Phase 7A — Runtime architecture review and acceptance of ADR-014 through ADR-019

### Planned

* Phase 7B–7I — Runtime implementation, provider migration and installed-product validation
* Additional optical-disc inputs and consumer presentations after Phase 7,
  including the deferred materialized CHD and OPL/POPS work
* Performance, caching, and optimisation after representative input and media
  workloads are available
* Advanced encoders and external integrations (e.g. torrent compatibility)

---

## Getting Started (Linux)

### Authenticate a Linux release

For Ubuntu 24.04 amd64 (glibc 2.39), select a release tag. Use Bash, Git,
GnuPG, Cosign 3 and a recent authenticated GitHub CLI. The following examples
share one shell and download directory. The tag authorises the source. Its
OpenPGP primary fingerprint is `02EBB31CC0032A86C2C0401A1534542E61DC82D3`.
The trusted verifier and public key come from the repository's protected
`main`. Sigstore verification uses its public trust roots and GitHub's OIDC
issuer. [Retromount releases](https://github.com/lloydsmart/retromount/releases)

```bash
set -euo pipefail
tag=v0.1.0  # Set to the published tag you intend to use.
version=${tag#v}
repo=lloydsmart/retromount
workflow="$repo/.github/workflows/release.yml"
ref="refs/tags/$tag"
issuer=https://token.actions.githubusercontent.com
identity="https://github.com/$workflow@$ref"
work=$(mktemp -d)
git clone --quiet --branch main "https://github.com/$repo.git" "$work/policy"
git -C "$work/policy" worktree add --quiet --detach "$work/source" "$ref"
commit=$(git -C "$work/source" rev-parse HEAD)
(cd "$work/policy" && python3 -B scripts/release-policy/authorize.py \
    "$tag" "$commit" "$(git rev-parse "$ref")" "$commit")

gh release download "$tag" -R "$repo" -p SHA256SUMS -p SHA256SUMS.sigstore.json
cosign verify-blob --bundle SHA256SUMS.sigstore.json --certificate-identity "$identity" \
    --certificate-oidc-issuer "$issuer" SHA256SUMS

verify_one() {
    test -f "$1" &&
        awk -v file="$1" '$2 == file {print; count++} END {if (count != 1) exit 1}' SHA256SUMS |
        sha256sum --strict --check -
}
get_verified() {
    gh release download "$tag" -R "$repo" -p "$1" && verify_one "$1"
}
policy=(--repo "$repo" --source-ref "$ref"
    --source-digest "$commit" --cert-identity "$identity" --cert-oidc-issuer "$issuer"
    --deny-self-hosted-runners)
```

### Install the Debian package

```bash
deb_version=$version
if [[ ${version%%+*} == *-* ]]; then deb_version=${version/-/\~}; fi
deb="retromount_${deb_version}_amd64.deb"
get_verified "$deb"
sudo apt install "./$deb"
retromount --version
```

### Run the relocatable archive

```bash
archive="retromount-$version-x86_64-unknown-linux-gnu.tar.xz"
get_verified "$archive"
mkdir -p "$HOME/opt"
tar -xJf "$archive" -C "$HOME/opt"
prefix="$HOME/opt/${archive%.tar.xz}"
export PATH="$prefix/bin:$PATH"
retromount --version
```

Keep the archive's `bin`, `lib` and `share` directories together when moving it.

For either installation, run the following example from a fresh directory.

```bash
cd "$(mktemp -d)"
printf 'Retromount example\n' > LICENSE
retromount providers verify
retromount inspect LICENSE --presentation flat
```

The inspect report ends with this tree.

```text
Output VFS:
/
  LICENSE.bin
```

The host discovers ten providers and 33 catalogue files relative to its
executable. The distribution manifest under `share/retromount/distribution.json`
lists component versions, ELF requirements, file modes and SHA-256 hashes.
Mounting also requires kernel FUSE support and a mount helper.

### Obtain and rebuild the corresponding source

Each installed `share/retromount/distribution.json` records the source
filename and SHA-256, workspace and lockfile digests, Git revision and
compiler. On Ubuntu 24.04 amd64, install build-essential, binutils, dpkg-dev,
python3, gzip and xz-utils. From the release download directory:

```bash
source_name="retromount-$version-source.tar.gz"
get_verified "$source_name"
source_archive=$(realpath "$source_name")
tar -xzf "$source_archive"
workspace="${source_archive%.tar.gz}/workspace"
RUSTUP_TOOLCHAIN=$(cat "$workspace/scripts/release-builder/rust-version")
export RUSTUP_TOOLCHAIN
rustup toolchain install "$RUSTUP_TOOLCHAIN" --component rust-src,rust-docs
python3 -B "$workspace/scripts/package_linux.py" "$PWD/rebuilt" --rebuild "$source_archive"
```

The build uses a fresh extraction, empty Cargo home and target directory, and
offline Cargo resolution. For development, edit the extracted `workspace/`
and run Cargo there with `--locked --offline`. Its parent supplies the Cargo
source-replacement config and versioned crate directories. The manifest's
`rustc_verbose` commit hash identifies the corresponding `library/` revision
in the Rust repository. [Rust compiler and standard library](https://github.com/rust-lang/rust)

### Verify the SBOM and build provenance

The manifest signature authenticates the four checksums. GitHub's build
attestation binds the files to a workflow, source ref and revision. Verify
the specific artifact before using it. Substitute the archive or source
filename for the Debian filename as needed.

```bash
sbom="retromount-$version-sbom.cdx.json"
get_verified "$sbom"
gh attestation verify "$sbom" "${policy[@]}"
gh attestation verify "$deb" "${policy[@]}" --predicate-type https://slsa.dev/provenance/v1
gh attestation verify "$deb" "${policy[@]}" --predicate-type https://cyclonedx.org/bom --format json |
    jq -e --slurpfile bom "$sbom" 'any(.[]; .verificationResult.statement.predicate == $bom[0])'
gh release download "$tag" -R "$repo" -p build-evidence.json
gh attestation verify build-evidence.json "${policy[@]}"
```

Use `provenance.sigstore.json` or `sbom-attestation.sigstore.json` with the
matching `gh attestation verify --bundle FILE` command to check downloaded
bundles. The commands above fetch attestations for the current repository.
Independent reproduction runs both builds from the verified source revision
and compares the resulting bytes. From the tag checkout run
`bash scripts/reproduce_distribution.sh target/reproduction` with Docker and
the pinned toolchain. Compare its five output digests with the attested evidence.
[Release environment and reproducibility](docs/roadmap/phase7i1-installed-distribution.md#release-sbom-and-independent-builds)

### Build and stage a development checkout

You need Git, a C compiler/linker, and [Rustup](https://rustup.rs/). This
repository's `rust-toolchain.toml` selects the current stable Rust toolchain;
no minimum supported Rust version (MSRV) is declared.

To use the `mount` command, the Linux host must also provide kernel FUSE
support (`/dev/fuse`) and the `fusermount3` helper (or `fusermount` on a FUSE 2
system). On Debian or Ubuntu, install the required system packages with:

```bash
sudo apt-get update
sudo apt-get install build-essential fuse3 git python3
```

Other distributions need equivalent packages providing Git, a system linker,
and the FUSE runtime and mount helper. The current Linux build uses `fuser`'s
pure-Rust mount path, so libfuse development headers and `pkg-config` are not
required. If FUSE is installed but `/dev/fuse` is absent, load the kernel module
with `sudo modprobe fuse`.

```bash
git clone https://github.com/lloydsmart/retromount.git
cd retromount
python3 -B scripts/stage_dev.py --cargo-provider
```

Rustup reads `rust-toolchain.toml` and installs stable Rust if necessary.
For a standalone development prefix including the inline fixture, run
`python3 -B scripts/stage_dev.py /tmp/retromount-dev` with a fresh path.

Inspect the tracked `LICENSE` file with the flat presentation:

```bash
cargo run --locked -- inspect LICENSE --presentation flat
```

This runs the complete pipeline without mounting anything. The report describes
the input, decoded and normalized content, and proposed virtual filesystem. Its
final section should be:

```text
Output VFS:
/
  LICENSE.bin
```

The `.bin` entry is the name Retromount would expose; the command does not write
a new `LICENSE.bin` file to the checkout.

---

## Mounting (Linux)

RetroMount can expose a file, ZIP archive, or directory as a read-only FUSE
filesystem. The mountpoint must already exist. For example, from the repository
root:

```bash
mkdir -p /tmp/retromount
cargo run --locked -- mount LICENSE /tmp/retromount --presentation flat
```

The Retromount process stays in the foreground while the filesystem is mounted.
In another terminal, inspect it and then unmount it:

```bash
ls /tmp/retromount
fusermount3 -u /tmp/retromount
```

The `ls` command should show `LICENSE.bin`. On a FUSE 2 system, use
`fusermount -u /tmp/retromount` instead. After unmounting, the foreground
Retromount process exits.

### Reading mounted files

ROMs, native CHDs, track BINs, logical ISOs and replay-backed ZIP members
use live reader handles. Each open gets its own reader. Ordinary `read` and
`pread` on these files use FUSE direct I/O, bypassing the kernel's file-data
cache and read-ahead. A repeated read can therefore report an I/O error after
the backing file changes or a required provider exits. Applications that issue
many small reads can reduce the number of filesystem calls by buffering reads.
Inline files such as generated playlists use the normal kernel cache.

Read-only private mappings can fault pages from a live reader. Shared mappings
of reader-backed files require kernel support for `FUSE_DIRECT_IO_ALLOW_MMAP`.
RetroMount requests it when advertised. On kernels without it, applications
that require shared mmap can fail to open the mapping. When a backing fails,
a later page fault can deliver `SIGBUS`. Previously returned bytes and pages
already resident in a mapping can remain readable. Use ordinary reads when
your application needs to observe backing failures on subsequent access.
Set `RUST_LOG=retromount::mount::fuse_fs=debug` when starting the mount to
see whether the kernel and RetroMount negotiated shared direct-I/O mapping.
[Linux FUSE I/O modes](https://docs.kernel.org/filesystems/fuse/fuse-io.html)

### Notes

* FUSE mounting is Linux only
* the mounted filesystem is read-only
* output reflects the same structure shown by `phase3-preview` and `inspect`
* performance optimisations are planned in future phases

---

## CLI Reference

During development, invoke commands with `cargo run --locked --` as shown
below. If you run an installed `retromount` binary, omit that prefix. The
development Cargo configuration supplies the catalogue and staged provider roots.
Rerun the staging command after changing a production provider. An installed host
discovers both roots relative to its executable.

### `mount`

```bash
cargo run --locked -- mount <input> <mountpoint> \
  [--presentation <name-or-yaml-file>] [--plugin-dir <dir>]
```

`mount` runs the pipeline for a regular file, ZIP archive, or directory, then
serves the resulting VFS at the existing mountpoint until it is unmounted. The
default presentation is `grouped`.

### `inspect`

```bash
cargo run --locked -- inspect <path> [--json] \
  [--presentation <name-or-yaml-file>] [--plugin-dir <dir>]
```

`inspect` runs the pipeline without mounting and reports the input objects,
decoding and normalization results, and output VFS. `--json` emits the pipeline
trace as JSON instead of the text report.

The three commands accept `--presentation` or its legacy spelling `--view`.
Select an installed alias (`flat`, `grouped`, `opl`, `duckstation`), a
qualified ID such as `retromount.opl@1`, or a presentation file. Intake
overrides are `--platform`, `--media cd|dvd` and `--input-format`.
`--plugin-dir` loads explicit IPC v1 encoders. Use `--catalogue-root` for
additional data, `--provider-root` for native provider bundles and
`--explicit-roots-only` to isolate discovery.

### `phase3-preview`

```bash
cargo run --locked -- phase3-preview <path> [--presentation <alias-id-or-file>]
```

`phase3-preview` prints the VFS tree. It accepts a regular file, ZIP archive
or directory and defaults to `grouped`.

---

## Example Configuration

Running `retromount` with no arguments reads `retromount.yaml` from the current
directory. Use `retromount --config path/to/views.yaml` to select a different
configuration. Relative paths use the configuration file’s directory. For each view it builds the pipeline and logs the
resulting VFS tree at info level (`RUST_LOG=info`). This path does not mount the
tree at the configured `mount` path; use the explicit `retromount mount`
command to create a FUSE mount.

Create `retromount.yaml`:

```yaml
- name: ps1
  source: /roms/ps1/Ridge Racer.cue
  mount: /mnt/retromount/ps1
  platform: ps1
  presentation: grouped

- name: ps2-opl
  source: /roms/ps2/Test Game.chd
  mount: /mnt/retromount/ps2
  platform: ps2
  media: dvd
  presentation: opl

- name: snes
  source: /roms/snes
  mount: /mnt/retromount/snes
  platform: snes

- name: megadrive
  source: /roms/megadrive
  mount: /mnt/retromount/megadrive
  platform: megadrive
  presentation: flat
```

Fields:

| Field          | Description                                                          |
| -------------- | -------------------------------------------------------------------- |
| `name`         | Logical view name used in log output                                 |
| `source`       | Source directory, archive, or disc image                             |
| `mount`        | Required path that is currently logged but not mounted by this path  |
| `platform`     | Normalization hint (e.g. `ps1`, `ps2`, `snes`, `megadrive`)          |
| `media`        | Optional `cd`/`dvd` override for the intake profile                  |
| `presentation` | Installed alias, qualified ID or YAML path (default: `grouped`)      |
| `encoder`      | Legacy setting, diagnosed and ignored                                |

Built-in platform names accept case-insensitive friendly aliases. Each view
may also set `input_format`, `catalogue_roots`, `explicit_roots_only` and
`provider_policy`. Adding `provider_roots` or setting `runtime_limits`
requires an explicitly selected config. The mappings in `provider_policy`
enable providers by ID, prefer one provider for a representation, or pin an
exact operation. The legacy `presenter` field is an alias for `presentation`.
[Configuration and selection](docs/presentations.md#selecting-a-presentation)

---

## Architecture Overview

Retromount uses one processing model for inspection, previews, and mounts. Input
formats are interpreted before output choices are made, with a normalized
content model separating source details from consumer-specific filesystem
layouts.

```text
Input discovery and enumeration
              │
              ▼
Identification and format decoding
              │
              ▼
Normalized content model
              │
              ▼
Presentation compilation and planning
              │
              ▼
Artifact resolution and materialization
              │
              ▼
Read-only virtual filesystem (VFS)
              │
              └──► Optional Linux FUSE exposure
```

### Discovery and source interpretation

The input path first selects a source enumerator. A regular file produces one
object, a directory is walked recursively, and a ZIP archive is opened as a
container whose non-directory entries become objects. Each object retains the
metadata and byte access needed by later pipeline stages.
At this stage ZIP is a discovery concern: it determines what input objects are
available, not what those objects mean.

Installed recognizers send evidence for typed input formats. The host
establishes the identity, applies the intake profile and selects a decoder
for that exact identity. The native intake provider decodes ROM, bytes and
text as full extents of the admitted source. The cooked ISO provider uses the effective media
to return DVD logical sectors or CD logical sectors and a MODE1/2048 track.
The CUE decoder resolves BIN and SBI companions through the source namespace.
It preserves encoded tracks and serves eligible raw tracks as live logical sectors.
The CHD decoder reads metadata from the admitted original, supplies DVD logical
sectors or CD tracks and subchannels, and binds the complete original for passthrough.
Inspect shows the evidence and selected operations for each input.

### Normalized content

Decoders preserve source-format structure, but downstream presentation does not
consume decoder-specific results directly. Normalization creates a shared,
presentation-agnostic model of games, ROMs, discs, text, and bytes. It applies
semantic information such as platform and disc order, groups related discs into
games, and prevents files consumed by compound inputs from also appearing as
independent content.

This boundary lets the same interpreted content feed different consumer views
without reparsing inputs or embedding filenames, directory layouts, or output
formats in the core model.

### Presentation planning

A command or configured view selects an installed or external presentation
before the run is composed. The presentation specification itself is applied
after normalization. It declares which normalized content to select, how to
arrange and name it, and which output artifacts and formats are required.
The document selects a separate intake profile for platform, media and input
format context during identification and decoding.

The presentation compiler combines that specification with naming and conflict
policy to produce a concrete plan of directories, files, multi-file artifact
sets, and generated items such as multi-disc playlists. The plan describes the
desired result and its artifact requirements; it does not choose or implement
an encoder.

### Artifact production and VFS construction

For every planned artifact, typed resolution checks the representation major,
shape, guarantees and authoritative bound input. Local policy ranks eligible
operations from the installed encoder bundles and explicitly configured IPC v1
clients. All first-party production encoding runs in provider executables.
Installed source, container and decoder providers supply the input content.
For a native CHD set, the host publishes checked slices of the original CHD and its optional SBI.

The materialized entries become a read-only VFS tree. Inspection and preview
commands report that tree directly. On Linux, the mount path indexes the same
tree as filesystem nodes and gives it to a thin FUSE adapter, which handles
directory traversal and delegates file reads to the existing VFS reader layer.
FUSE does not repeat discovery, decoding, presentation, or encoding decisions.

For source navigation, orchestration lives in `src/engine/pipeline.rs`; input
enumeration and decoding in `src/input`; normalization, semantic content, and
VFS primitives in `src/core`; presentation planning, capability resolution, and
materialization in `src/output`; and FUSE integration in `src/mount`.

---

## Filtering

Discovery enumerates all regular files and ZIP entries; it does not
automatically exclude `.DS_Store`, `Thumbs.db`, `__MACOSX/`, or other names.

Presentation file rules can constrain normalized games with `source_formats`
and `excluded_source_formats`. The compiler derives each game part's format
from its source extension (`chd`, `iso`, `cue`, `bin`, or `zip`), and every part
must satisfy the rule. These constraints choose which presentation rule emits
an artifact; they do not filter discovery or convert the source. The standard
`duckstation` v2 presentation uses whole-game predicates to pass existing CHDs through natively
while requesting CUE/BIN artifacts for other supported PS1 sources.

---

## Documentation

* [Consumer Views (Phase 4B)](docs/consumer-views.md)
* [Presentation files](docs/presentations.md)
* [Contributing](CONTRIBUTING.md)
* [Security policy](SECURITY.md)

---

## Roadmap

### Phase 4 (completed)

* Mountable virtual filesystem (FUSE)
* Multiple consumer views
* Presentation policies (naming, conflict resolution)
* Explicit presentation configuration

### Phase 6 (completed)

* Declarative `PresentationSpec` model
* Generic presentation compiler
* Flat and grouped layout parity
* Multi-disc playlists and preserved relative paths
* Spec-native `phase3-preview`, `inspect`, `mount`, and plugin execution
* Legacy presenter implementations retired

### Phase 7 (architecture accepted)

The roadmap starts with reader and publication correctness, then introduces the
broker and persistent runtime. Existing encoders migrate before source/container
providers and decoders. The final gate exercises the installed distribution
outside the checkout. See the [architecture decisions](docs/architecture/README.md#accepted-phase-7-decisions)
and [work packages and acceptance criteria](docs/roadmap/phase7-runtime-extensibility.md).

---

## License

This project is licensed under the [GNU General Public License v3.0 only](LICENSE).
