# Native provider discovery, negotiation and serving

Retromount's `providers inventory` command reads installed metadata.
`providers verify` additionally probes each eligible executable, negotiates
its operations on one live serving process, and retires that process
before checking the next bundle. Both commands produce JSON.
Verification exits unsuccessfully for root errors, rejected or incompatible
bundles, and execution or negotiation failures. Disabled bundles remain visible.

```sh
retromount providers inventory
retromount providers verify --system-prefix /opt/retromount
retromount providers verify --explicit-roots-only --provider-root /opt/dev/providers --catalogue-root /opt/dev/catalog --include-test
```

## Roots and trust

| Source | Provider root |
| --- | --- |
| Installation | `<prefix>/lib/retromount/providers`. The default prefix is the parent of the installed host's binary directory. `--system-prefix DIR` selects a prefix explicitly. |
| Per user | `$XDG_DATA_HOME/retromount/providers` with an absolute data home. The fallback is `$HOME/.local/share/retromount/providers` on Unix or `%LOCALAPPDATA%\retromount\providers` on Windows, with an absolute base. |
| Additional installation | Each explicit `--provider-root DIR` names a directory of bundles. Relative arguments resolve against the caller's working directory. |
| Development | An explicitly configured absolute `RETROMOUNT_PROVIDER_ROOT` adds a bundle root when using default discovery. Cargo sets it to its development staging tree. |
| Isolation | `--explicit-roots-only` searches exclusively the supplied provider roots. With zero supplied roots, inventory is empty. |

Roots and their immediate bundle directories are visited in path order.
Aliases of a previously scanned canonical root appear once as searched.
Inventory reads `<root>/<bundle>/provider.json`. The directory name is
chosen by the packager. Loose executable files are ignored. Missing
descriptors, directory aliases, malformed bundles and unreadable roots have
diagnostics. Absent standard and user roots are reported as missing. An absent
explicit root is an error. The executable search excludes PATH, input
collections, working-directory view configuration and presentation documents.

Installation grants native code the host user's OS permissions. Protect the
roots and bundles through ordinary installation ownership and provenance.
Canonical containment, file identity and protocol checks assume a trusted
installation directory. They provide no OS sandbox or protection against a
writer racing pathname resolution and process creation.

## Local definitions

Catalogue discovery uses `<prefix>/share/retromount/catalog`, the user data
home's `retromount/catalog`, and each explicit `--catalogue-root DIR`.
`--explicit-roots-only` applies to both kinds of root. Within a catalogue the
host reads immediate `*.json` files under `containers`, `inputs`, `platforms`
and `representations`, plus `aliases` and `intake-profiles`. It parses v2
YAML or JSON under `presentations`. Each directory admits up to 1,024 definition files of
up to 65,536 bytes each. The domain directories and files must resolve in
place. Definitions confer no authority to discover or execute programs.

Each directory defines its own typed identity domain. A key comprises a
namespaced ID and a positive 16-bit contract major. An identity definition
contains `schema_version: 1`, `contract` and a nonempty display `name`.
A container definition may give an alphanumeric `extension`. For a selected
file, the host matches the extension case-insensitively against the session's
installed definitions. Equivalent definitions coalesce. Conflicting definitions
for a matching key or multiple keys claiming a suffix fail selection. A match
requires an eligible collection operation for that exact container contract.
Directory members retain their ordinary input identities. Member provenance
records the archive, contract and member name. Standard ZIP retains its
historical locator and missing-definition diagnostic.
Representation definitions use the following schema instead.

```json
{
  "schema_version": 1,
  "semantic_major": 1,
  "contract": {"id": "fixture.wrapped-bytes", "major": 1},
  "inputs": [{"kind": "bytes"}],
  "shapes": ["file"],
  "primary_role": "payload",
  "suffixes": ["bin"],
  "guarantees": ["lossless"]
}
```

`inputs` and `shapes` are nonempty sets of permitted canonical views and
structures. A provider advertises one concrete pairing per operation.
`guarantees` lists the minimum promises every implementation must make
and defaults to the empty set. The primary role is a nonempty ASCII name
using letters, digits, underscores or hyphens. Suffixes are distinct nonempty
ASCII alphanumeric components in preference order, with the default first.
Inventory groups equal validated definitions by domain, ID and exact major
and lists every origin. It compares sets by membership and suffixes in order.
Different validated meanings appear together with status `conflict`. A
request for that key fails even when an installed provider references it.
Missing or invalid files, unsupported schema versions and root errors carry
path diagnostics. The fixture stages one input definition and three representation definitions.

Presentation identities and intake profiles use exact contract majors. A
short alias lists a qualified target. An ambiguity reports the targets.
Profile defaults and requirements participate in definition equality.
Presentation rule order is significant. Metadata inventory records document
identities, names and origins. Loading it never executes a presentation.
[Standard data and composition](../roadmap/phase7e3-catalogues.md)

## Descriptor schema 2

The descriptor is a UTF-8 JSON object of at most 65,536 bytes. Unknown fields
and missing required fields are errors. The
[synthetic bundle](../../crates/fixture-provider/provider.json) is a complete
example with source, decoder and encoder operations. Schema 2 replaces the D1
descriptor's untyped reference triples. Schema 1 native bundles require an
updated descriptor and executable and receive an unsupported-schema diagnostic.
Representation contract major, canonical semantic major, definition schema,
provider release and IPC protocol each have a separate compatibility check.

| Field | Type and meaning |
| --- | --- |
| `schema_version` | Integer `2`. |
| `provider.id` | Namespaced, case-sensitive provider ID. |
| `provider.implementation_version` | Semantic Versioning 2.0 release string. Compared exactly, including build metadata. |
| `executable` | Slash-separated path relative to the bundle. Each component uses ASCII letters, digits, dot, underscore or hyphen. Empty components and dot or parent steps are invalid. |
| `target` | Object with `os`, `arch`, and `abi`. All three must match the inventory's host target exactly. OS and architecture use Rust target names such as `linux`, `windows`, `x86_64` and `aarch64`. ABI joins the nonempty target environment and target ABI with a hyphen, e.g. `gnu`, `gnu-eabihf`, `musl` or `msvc`. An empty pair uses `native`. |
| `test_only` | Required boolean. Development providers set this to true and require `--include-test`. Local `--disable-provider ID` takes precedence. |
| `provider.protocol` | Inclusive `min` and `max`, positive unsigned 16-bit protocol versions, in ascending order. This host supports version 2. |
| `provider.operations` | Nonempty array of unique operations qualified within this provider. |

A namespaced ID has at least two dot-separated tokens and at most 255 ASCII
bytes. A token starts with a lowercase ASCII letter, followed by lowercase
letters, digits, underscores or hyphens, up to 64 bytes total. Target fields
also use tokens. Each operation contains the following fields.

| Field | Meaning |
| --- | --- |
| `id` | `<provider.id>/<local-token>`. The prefix must match the enclosing provider. |
| `role` | One of `source`, `container`, `identification`, `decoder` or `encoder`. |
| `signature` | One input, one output and the eligibility requirements below. |

A signature requires the following fields.

| Field | Meaning |
| --- | --- |
| `semantic_major` | Host canonical semantics version, currently 1. |
| `input` | A tagged view object. Source and decoder fixtures use `collection` and `identified`. An identified view includes a typed input-format `format` key. Other kinds include `source_object`, `bytes`, `native_chd`, `cd_tracks`, `ordered_primaries` and `logical_sectors`. Logical sectors require a positive 32-bit `sector_size` in bytes. |
| `output` | Either `{"kind":"semantic","view":VIEW}` or an encoder product `{"kind":"representation","contract":KEY,"shape":"file"}`. The other shape is `atomic_set`. |
| `access` | Minimum access to the required input extents, ordered `sequential`, `replay`, `random_access`. |
| `requires` | Reader-export sources, decoders and reader-producing file encoders declare `brokered_reads`. Filesystem namespace sources declare `filesystem_namespace`. Structured file encoders declare `render_file`, including all operations consuming `ordered_primaries`. Atomic-set encoders declare `complete_set`. Providers can declare additional requirements, such as `check_input` for a dynamic precondition. |
| `min_length` | Optional minimum input length in bytes, default zero. A track view counts its encoded track extents. An ordered-primary view measures cardinality in paths. |
| `sbi` | Optional SBI acceptance on track or native views. Values are `absent` (default), `optional` and `required`. |
| `guarantees` | Optional set of promises from `lossless`, `preserve_sbi` and `preserve_subchannel`. Defaults to empty. |

Discovery rejects a descriptor that omits a mandatory runtime operation.
Before ranking, the host checks every declared requirement against both the
host runtime and the provider's probe advertisement. A strict pin must pass
the same checks.

Typed references in the input and product identify the necessary local
definitions. Inventory records per-operation reference and contract errors.
A different eligible operation in the same bundle can still bind.

Different providers can implement the same signature. Duplicate eligible
provider IDs reject every conflicting origin. Test-only and locally disabled
bundles cannot be selected. Inventory checks the declared regular executable's file identity and canonical
containment. Unix checks execute access with the host's effective credentials. Windows requires an executable ending in `.exe`. Before each launch
the host rereads the descriptor, resolves the executable again, and checks
path, file size, modification time and OS file identity (device/inode or
volume/file index). Ordinary upgrades take effect in a new inventory.

## Bootstrap frames

Both modes use standard input/output byte streams. Stdout carries only
protocol traffic. Each frame starts with an unsigned 32-bit big-endian payload
length, followed immediately by exactly that many bytes of UTF-8 JSON. The
length excludes the four-byte header and must be 1 through 65,536 inclusive.
No separator or terminator follows the payload. For example, the header for
a 300-byte payload is `00 00 01 2c` in hexadecimal. Readers check the length
before allocating the payload. Field names and enum strings are case-sensitive.

| Mode | Exchange |
| --- | --- |
| `--probe` | Stdin is closed. Write one `advertisement` frame, close stdout and exit successfully. Extra bytes, an incomplete frame or a nonzero exit invalidate the probe. |
| `--serve` | Read one host `hello` frame, write one `ready` frame and remain alive with the same stdin/stdout pair. EOF on stdin requests graceful shutdown. |

The probe frame has the following shape. Here `PROVIDER` denotes the complete
`provider` object from schema 2, including all its operations.

```text
{"type":"advertisement","advertisement":{"runtime_operations":["brokered_reads"],"provider":PROVIDER,"limits":{"control_bytes":32768,"in_flight":4}}}
```

The host chooses the protocol and a fresh, nonzero unsigned 64-bit generation.
Implementations must preserve integer precision. The following hello offers
the D1 host limits.

```json
{"type":"hello","generation":42,"protocol":2,"limits":{"control_bytes":65536,"in_flight":16}}
```

The serving process echoes generation and protocol, returns its full
advertisement, and accepts the componentwise minimum of the two offers.

```text
{"type":"ready","generation":42,"protocol":2,"limits":{"control_bytes":32768,"in_flight":4},"advertisement":{"runtime_operations":["brokered_reads"],"provider":PROVIDER,"limits":{"control_bytes":32768,"in_flight":4}}}
```

`control_bytes` is a positive unsigned 32-bit payload ceiling and `in_flight`
is a positive unsigned 16-bit request ceiling for subsequent operations. The
fixed bootstrap limit applies while these values are being negotiated.
The live identity, release, protocol range, qualified operations, roles,
signatures and typed references must agree with both descriptor and probe. The
serving limits must agree with the probe and the accepted minima. JSON object
order, operation order, set order and whitespace carry no meaning.
A session freezes this validated set of operations.

## Typed selection

Host callers use `Session::resolve` with a representation and shape or an
established input identity and desired decoder product. They supply a bound
canonical view and local policy. The host consults live broker grants for
length, access and authority to delegate dependencies. For logical sectors it
checks the exact sector size and checked extent. For track views it checks
the encoded extents, indexes, pregaps and subchannel bindings. For native
CHD it takes the decoder's verified original. A present SBI must be accepted
and its granted extent checked. Lossless track conversion with subchannel
data requires an explicit preservation guarantee, as does a lossless operation
with a supplied SBI. File names and serialized reader labels have no role in
these checks.

The response records the request, bound facts, policy and candidate
signatures with rejections. A required definition can be absent or conflicted,
a shape unsupported, or a bound view invalid. A request with a definition
can lack an implementation, or its implementations can all fail eligibility.
An exact operation pin restricts the candidates and fails if unsatisfied.
Among eligible operations the locally preferred provider sorts first, then
higher local provider priority (default zero), then ascending provider and
qualified operation IDs. Only the winner serves. Its handshake or process
failure identifies the broken operation and terminates selection. The binding
records the serving generation. Low-level exact binding remains available for
installation verification and persistent runtime tests.

Input recognition ranks observations by structural evidence, filename or
contextual hints, then generic recognition. An explicit disambiguation must
agree with a strongest identity. Ties report identities and observations.
The established identity constrains decoder selection and accompanies a
selected decoder's execution error. The production identifier, decoders and
v1 presentation capability matcher retain their current entry points during
migration. V2 preparation keeps the chosen live operation and the validated
grant for each extent alongside its semantic role. The diagnostic report can
be serialized independently of that executable authority.

## Ownership, deadlines and cleanup

An immutable inventory can supply several independent host sessions. Each
session caches one lazy probe outcome and one startup outcome per eligible
provider. A per-provider initialization latch serializes competing starts.
Different providers can start independently. All roles of a provider share
its negotiated generation and PID. A binding records the exact operation
and limits. Subsequent binds check the actual process. Failed or dead
instances stay retired, and recovery requires a new session. Generation
numbers are unique within the host process lifetime and fail on exhaustion.

| Bound | D1 behaviour |
| --- | --- |
| Direct children | At most 16 live probe and serving children combined across all native sessions in a host. Admission fails at capacity. |
| Probe | 2 seconds for response, stdout closure and successful exit together. |
| Serving startup | A separate 2 seconds for hello and ready. The exchange uses one absolute deadline across reads, writes and diagnostic draining. |
| Stderr | Retain the first 4,096 bytes per process for diagnostics and drain excess in bounded batches, including while serving. |
| Shutdown | Close stdin, allow up to 250 ms per serving child, then terminate and wait for the direct child. Failed startups terminate immediately. |

Negotiation polls host pipe ends with a 5 ms retry interval. Unix uses
nonblocking file descriptors. Windows peeks its exclusively owned reader pipes
and uses nonblocking byte-pipe writes. A dispatcher per negotiated process retains those pipe modes, drains diagnostics,
checks process exit and owns shutdown. Explicit session shutdown joins the
dispatchers and reaps the children. Dropping a preparation session releases
its ownership. Each adopted export keeps its own generation alive until its
final owner releases it.

The supervisor owns direct children. Provider-created descendants must manage
their own lifetimes. An inherited pipe cannot keep a host reader thread stuck
waiting for EOF. An inherited probe stdout that remains open causes a probe
timeout. Forced shutdown targets the direct PID. OS process creation,
termination and reaping still depend on the operating system and a responsive
installation filesystem.

The explicit `--plugin-dir` encoder workflow continues to use v1. Production
basic files, M3U, logical ISO, CUE/BIN and native CHD sets use installed
protocol 2 providers. The v1 single-file CHD capability maps to
`retromount.encoded-chd@1`.

## Operational framing

Schema 2 providers declare `runtime_operations` in their probe and ready
advertisements. The host checks each requirement against its own implemented
operations and the bounded probe before ranking. The entire advertisement
must agree in the serving handshake. The host and fixture implement
`brokered_reads`, `complete_set` and `render_file`. Requiring `check_input`
produces an ineligible-operation diagnostic.
Protocol 2 retains the bootstrap framing, hello, ready limits, generation and
operational messages. The schema selects the advertisement vocabulary.

Each subsequent frame starts with this 25-byte header. Unsigned integers use
big-endian byte order with no padding. Preserve all 64 bits of identities,
extents and offsets when implementing a JSON reader.

| Byte offset | Size | Field |
| --- | --- | --- |
| 0 | 1 | Kind from the table below |
| 1 | 8 | Live generation echoed in ready |
| 9 | 8 | Host request identity, starting at 1 and increasing by one per new request in wire order |
| 17 | 4 | Callback ordinal starting at 1 for each parent, or zero for the parent itself |
| 21 | 4 | Body length in bytes, excluding the header |

| Kind | Sender | Body |
| --- | --- | --- |
| 1 | Host | UTF-8 JSON request |
| 2 | Provider | UTF-8 JSON success for export, open or release |
| 3 | Provider | Empty. The operation failed and settled |
| 4 | Provider | Raw bytes completing the identified read |
| 5 | Provider | UTF-8 JSON upstream read on the identified parent and ordinal |
| 6 | Host | Raw bytes completing that callback |
| 7 | Host | Empty. That callback failed |
| 8 | Host | Empty. Cancel the original request |

JSON bodies occupy 1 through the negotiated `control_bytes`. Each raw transfer
is at most 65,536 bytes. Messages have no delimiter. For example, this is a
complete successful three-byte read on generation 42, request 7. Spaces and
line breaks here separate hexadecimal octets for display.

```text
04 00 00 00 00 00 00 00 2a  00 00 00 00 00 00 00 07
00 00 00 00  00 00 00 03  00 ff 80
```

The dispatcher retains a partial header and one partial body. Before allocating
the body it checks direction, generation, the outstanding request, its expected
reply kind, callback state and length. An issued read accepts 1 through its
requested count. A partial frame at EOF, unsolicited reply, wrong ordinal or
invalid success type retires the generation. A partial inbound frame also
has a two-second deadline. The event loop attempts an input and an output step
on every pass, even while a large outgoing write has stopped making progress.
Application execution and upstream reader calls run outside this loop.

## Operations and authority

The following are literal JSON bodies. The host selected the qualified decoder
operation through the negotiated session. Its creation request carries an
ordered list of at most four upstream offers. Each position names a grant in
the host's requesting recipient account, with read, derive and delegate
authority. Grant numbers and source paths stay in the host.

```json
{"op":"export","operation":"fixture.retromount.inline-bytes/decode","maximum":8192,"mode":"replay","offers":[{"length":8192,"mode":"replay"}]}
```

```json
{"result":"exported","length":8192,"mode":"replay","dependencies":[0]}
```

A successful export takes its **creating request ID** as its generation-local
export ID. The host caps returned length and mode by the operation's offer,
revalidates the selected grants and retains exactly those immutable content
nodes. Repeated or unknown positions, foreign native sessions and retired
generations fail adoption. Every edge points to content that existed before
the request. The new export has no address in the offer list and existing
nodes cannot acquire edges to it. The host bounds remote depth at eight,
fan-out at four and the expanded plan at 32 remote visits. Local transforms
in a dependency are traversed to identify the underlying remote generation.

The requested mode is a ceiling. For a v2 file backed by an encoder export,
the host also checks the actual grant before publication. A nonempty file
requires at least `replay` so one open reader can serve arbitrary offsets,
including repeated reads. A provider may return `replay` to a
`random_access` request. Returning `sequential` for a nonempty file fails
the entire preparation and releases the provisional export. Sequential
exports remain valid for consumers whose operation permits sequential reads.

The following exchange opens export 7. The successful request ID, here 8,
also names the new lease. An open acquires a separate upstream reader for each
selected dependency. All upstream readers belong to that specific open.

```json
{"op":"open","export":7,"mode":"replay"}
```

```json
{"result":"opened"}
```

```json
{"op":"read","lease":8,"offset":4097,"count":256}
```

While this read is live, kind 5 may request one read on a declared dependency.
The host routes it through the private reader in that parent's lease. A
second simultaneous callback, a callback on a creation or release, or reuse
of an ordinal breaks correlation. A denied dependency or read receives kind
7. Sequential dependencies enforce their own cursor. Replay permits arbitrary
offsets at replay cost. Random access permits efficient offset reads.

```json
{"dependency":0,"offset":4097,"count":256}
```

Empty requests and EOF yield zero. The host clamps crossing reads to the
remaining extent before converting a size to the bounded transfer count.
Positive short replies advance by the returned count. Early zero progress and
responses larger than the available buffer are errors. For root reads the host
handles empty requests and EOF locally. A callback can receive an empty kind
6 body at EOF.

Closing a reader and releasing an export each use a fresh request ID. Both
complete with `{"result":"released"}`. Providers must service these controls
and cancellation while their application slots are occupied.

```json
{"op":"release_lease","lease":8}
```

```json
{"op":"release_export","export":7}
```

## Structured file and complete-set rendering

Protocol 2 kind 1 accepts one `render` request for a selected encoder. Kind
2 returns one `rendered` reply under the original request ID and generation.
The definition supplies the primary role and default suffix. The host
reserves the private directory, stem and primary before dispatch. The
provider receives virtual names and indexed offers. An offer carries the
authoritative length and access mode of one validated extent. This example
splits nine bytes into two siblings. The inline primary contains filenames
and newlines encoded by the fixture.

```json
{
  "op": "render",
  "artifact": {
    "operation": "fixture.retromount.inline-bytes/wrap-set",
    "reservation": {
      "contract": {"id": "fixture.split-set", "major": 1},
      "shape": "atomic_set", "stem": "X", "primary": "X.m3u", "primary_role": "index"
    },
    "view": {"kind": "bytes"},
    "extents": [{"role": {"kind": "content"}, "offer": {"length": 9, "mode": "replay"}}],
    "references": []
  }
}
```

```json
{
  "result": "rendered",
  "members": [
    {"key":"a","name":"X-a.bin","role":"slice","references":[],
     "backing":{"kind":"slice","offer":0,"offset":0,"length":4}},
    {"key":"b","name":"X-b.bin","role":"slice","references":[],
     "backing":{"kind":"slice","offer":0,"offset":4,"length":5}},
    {"key":"primary","name":"X.m3u","role":"index","references":["a","b"],
     "backing":{"kind":"inline","bytes":[88,45,97,46,98,105,110,10,88,45,98,46,98,105,110,10]}}
  ]
}
```

Member keys address siblings in this result. Every component and member key
must be unique in its respective namespace. Each set contains exactly one
member with the reserved primary name and role. A definition can declare
secondary roles with `min`, `max`, and `referenced_by_primary`. The primary
must reference each designated sibling exactly once. Secondary members have
empty reference lists. A byte representation can additionally declare
`partitions_input: true` on a designated role. Slices with that role must
cover the entire input contiguously in primary reference order. A
preservation guarantee for a supplied SBI or subchannel requires a retained
full extent for that input. Other semantic encoding promises are checked
through signature eligibility and provider conformance. The host validates
structure and grants without interpreting document syntax.

A file definition with `primary_is_input: true` declares one input view,
either `bytes` or `logical_sectors` of a specified sector size. The host
matches the canonical view and its broker grant before ranking. A nonempty
byte input needs at least replay access. A logical-sector input needs a
nonzero checked sector count times sector size equal to the grant length,
and efficient random access. Native implementations must use `render_file`.
The reserved primary must select content offer zero at offset zero for the
entire grant. The host checks the derived backing's access before publication.

A slice inherits its offered grant's access mode. When a partition or a
preservation guarantee requires live slices, the resolver checks each
required nonempty extent for at least `replay` before ranking candidates.
The same check applies to the input that caps a file encoder's reader
export. Structured operations that can return independent inline bytes can
still take sequential input. For each slice actually returned, the host
checks the derived grant's length and mode in the private tree. Any
nonempty sequential slice fails the whole preparation, including earlier
outputs. Empty slices can return EOF at any offset. Replay-backed remote
content and compressed ZIP entries can serve offset reads at replay cost.

`render_file` uses the same envelope with shape `file` and exactly one member.
The host-owned `ordered_primaries` view carries the allocated relative paths
in `references` and has zero byte extents. In a track view, each track offer
identifies its number, sector format, sector count, ordered index pairs,
file-backed pregap and declared pregap. Each subchannel names its track and
raw/normal encoding. SBI has a separate extent. Offset zero addresses the
beginning of each offered extent.

| Limit | Bound |
| --- | --- |
| Structured control request or reply | Smaller of the negotiated control size and 32 KiB, including JSON syntax. Negotiated `inline_utf8` file renders admit 64 KiB. Negotiated `track_set_utf8` track sets admit 320 KiB. |
| Extents | 199 positional offers, enough for 99 tracks, 99 subchannels and one SBI |
| Members | 201 per reply |
| References | 256 per list, with a 16 KiB total UTF-8 path budget for ordered primaries |
| Inline payload | 16 KiB of byte arrays across the result. The negotiated UTF-8 primary admits 16,640 bytes for ordered primaries or 248,688 bytes for track sets. All backings must fit the operation frame. |
| Generated names and keys | Single virtual components up to 255 UTF-8 bytes |

The optional `inline_utf8` runtime operation accompanies `render_file` on
an `ordered_primaries` file signature. The host requires probe and ready
agreement and sets `inline_utf8: true` on that render request. Its single
member can use `{"kind":"inline_utf8","text":"one.cue\ntwo.cue\n"}` as
backing. The host publishes the decoded UTF-8 bytes verbatim. This fits
16 KiB of path bytes plus one LF for each of 256 references. JSON strings
avoid the expansion of a numeric byte array. The larger negotiated frame
also accommodates escaped quotes in paths. Dispatch checks the ceiling for
the outstanding request before allocating a reply. Its existing admission
lane already charges for 64 KiB controls. Older operations keep the 32 KiB
ceiling and byte-array encoding.

A `cd_tracks` encoder can require `complete_set` and `track_set_utf8`
together on an atomic-set signature. Both probe and ready must advertise
the feature and a control window of at least 327,680 bytes. The host sets
`track_set_utf8: true` only on that operation. Its reserved primary can
return `{"kind":"inline_utf8","text":"..."}`. Each of 99 tracks can have
100 canonical indexes, numbered 00 through 99. A 255-byte sibling name,
the longest mode line, PREGAP and all index lines give a maximum primary
size of 248,688 UTF-8 bytes. The window covers the repeated sibling names,
JSON-escaped line endings and quotes, ordered keys and extent descriptors.
The limit includes the serialized JSON body and excludes the 25-byte header.

The receiver checks the outstanding operation, generation, kind and body
length before allocating the reply. Extended replies permit at most 8,192
opening brackets/braces, commas and colons outside JSON strings combined.
This bounds tagged-enum parser storage independently of text length. The
host charges 6,815,744 additional bytes per extended render, covering eight
320 KiB buffers and 512 bytes per permitted structural delimiter. This
charge covers worker settlement and the returned descriptors during VFS
construction. A published inline primary owns its bytes. The regular
application lane, session byte budget and process-wide ceiling also apply.
Bootstrap, export, read callbacks, other complete sets and M3U keep their
existing frame limits.

A representation can declare a complete extent mapping through its secondary
roles on an `atomic_set`. Each secondary role declares a distinct
`complete_extent` source. A `cd_tracks` set has a nonempty generated primary
and maps `track` and optional `sbi` offers to secondaries. A `native_chd` set
declares `primary_is_input: true`. Its reserved primary consumes the one
`content` offer and the optional `sbi` role consumes the companion. The host
obtains that content handle from the decoder's validated native binding.
Embedded subchannels travel within the original object. Both sets use
`complete_set`. Every offered extent must have exactly one member of its designated
role with offset zero and the full offered length. A supplied subchannel has
no matching role in the CUE/BIN definition and fails eligibility. The host
checks cardinalities and offset-read support on the actual offers before
selection. A track role can specify `max_track_time_sectors`. It bounds each
track-relative index and declared pregap. The CUE/BIN definition uses 449,999
sectors (99:59:74). Longer payloads remain legal when their reported indexes
fit. For roles with `referenced_by_primary`, the primary lists the
member keys in canonical offer order. Member-array position carries no such
meaning. A role can require an alphanumeric `suffix` and `same_stem: true`
beside that suffix to match the reserved primary's stem. The provider owns
the serialized references inside its generated primary.
[Measured CUE/BIN frames and fixtures](../roadmap/phase7f3-cue-bin-encoder.md)

Rendering occupies one admitted application visit, one request/reply lane
and its existing execution, byte and dispatch reservations. The host checks
the length before receiving the reply body and bounds request serialization.
Render workers produce metadata, inline bytes or slices and have no child
read callbacks. A slice retains its offered broker backing. Opening that
backing for B4 validation or a later read uses the existing reader admission
and transitive dependency graph. Export creation retains its four-offer
limit. The separate 199-offer render limit controls metadata describing
independent members. If the geometry or result exceeds a frame, the operation
fails in full. A future extraction needing larger index tables or newly
created remote member readers needs a bounded wire and accounting extension.

A rendered reply creates zero provider-side resources. Cancellation and late
success settle on the original request before the worker relinquishes the
visit. The host drops unadopted slices with the preparation account. It
checks selected remote inputs and required serving generations through
publication. Inline bytes require no serving process after publication.

These are extensions to descriptor schema 2, definition schema 1 and
protocol 2. Older providers advertising only brokered reads remain usable
for those operations. An older strict host can reject a definition,
descriptor or advertisement using the new fields or enum values. Install
the updated fixture descriptor and executable together. IPC v1 continues
to use its existing wire messages.

## Admission, cancellation and publication

Before spawning a root worker, the host expands the export's actual dependency
graph and counts every visit to each generation. It conservatively reserves
all branches. Under a session lock and the process-wide accounting lock, it
checks every endpoint and the aggregate budget, then charges the complete
plan. For an open it also reserves the long-lived lease capacity at every
remote node in the same transaction. An excess root receives a resource-busy
error. Synchronous child calls on the root worker consume that root's reserved
visits and inherit its absolute deadline. A second role in the same process
uses another visit while the first role waits.

| Resource | Host bound |
| --- | --- |
| Application visits | Up to the negotiated `in_flight` per endpoint, 32 per default session and 64 across all sessions |
| Per visit | One application execution slot, a host request and one concurrent callback identity, two 64 KiB reply buffers and four outbound dispatch entries |
| Buffer budget | 1,573,164 bytes per visit conservatively cover control, binary, parsing and routing copies. Each active generation reserves a further 262,244 bytes for its serial release/ack lane. Both count towards the configured session byte ceiling |
| Retained resources | At most 128 exports and 256 leases per generation, including provisional creations. Smaller host budgets may be configured |
| Time | Two-second default application deadline, configurable up to 30 seconds. Queuing a cancellation starts a 250 ms settlement grace period before forced retirement. Release waits up to two seconds for its management lane and 250 ms for its acknowledgement |

The slot limit counts application operations. Advertising brokered reads also
promises one independent release/ack lane. Its processing needs no application
worker. A live generation reserves this lane even when idle. Session and
process-wide counters expose current and peak reserved slots, bytes, exports,
leases and management slots. Reply capacity and application dispatch entries
are fixed per visit. Each management slot also covers four dispatch entries,
including room for the single writer's partially transmitted cancellation
header (25 bytes). These figures measure reservations. OS pipe capacity,
thread stacks and memory internal to a trusted local reader are separate.

A root has a single caller outcome protected by a mutex. The worker owns its
reservation and the affected mutable lease through wire settlement. Explicit
cancellation or deadline expiry can complete the caller immediately. The host
queues kind 8 for each outstanding request in its chain. The dispatcher can
fail a pending callback immediately while its worker settles the actual child.
Exactly one side claims the callback reply. The provider waits for outstanding
callback replies before sending its terminal, including after cancellation.
New callbacks racing with cancellation receive failure. A terminal reply still
belongs to its original request. If the terminal arrives before the first
cancellation byte is written, the dispatcher removes that cancellation. It
finishes a partially written header, and the peer may ignore the late cancel.
A panic during a trusted upstream reader call poisons its private reader lock
and cancels the chain. The worker waits for each issued request's terminal or
for generation retirement and reaping. An open or export that succeeds late
is released with acknowledgement before the worker returns its reservation.
A sequential reader requires reopening after cancellation or a failed final
stability check because its remote cursor may already have advanced.

Dropping the preparation owner releases unselected grants and its references
to serving processes. An unopened published handle owns its validated export.
An open keeps the export, its private upstream readers and its exact provider
generation. Publication rechecks required providers before returning the private
candidate tree. Subsequent generation loss makes dependent opens and in-range
reads fail. Independent live content and materialized inline bytes retain their
own lifetimes. Remounting establishes fresh authority. Explicit shutdown closes
admission, cancels outstanding work, joins dispatchers and reaps direct children.

An explicit stability check walks the lease's private upstream readers on
the reserved worker. Each in-range read checks those readers before the wire
request and again before delivering its bytes, including callback-free replies.
The walk uses each backing's existing checks and shares the root deadline.
Changes after the last check remain possible.

Trusted local file and codec calls use the existing synchronous reader
interface. A kernel or local reader stuck in an uninterruptible operation can
outlive caller cancellation and the bounded shutdown wait. Its worker keeps
its reservation until that call returns. Native pipe progress, cancellation
and direct-child reaping run independently. The direct-child operating system
limitations above continue to apply.

The literal interoperability test drives the fixture executable without using
the protocol crate. The host regressions cover C2 publication, saturated
same-process and cross-process callbacks, pipe backpressure, cancellation and
late resource release. The [D3 acceptance gate](../roadmap/phase7d3-reader-gate.md)
records saturated reservations, observed nested work, repeated session teardown
and byte comparisons through a live Linux mount.

## Filesystem source namespaces

A source signature with semantic major 1, input `collection`, semantic output
`source_object`, access `sequential` and requirement `filesystem_namespace`
accepts an authorized filesystem selection. The collection has no byte extent.
The access field expresses the lowest input requirement. Each resolved regular
file independently offers `random_access`. A reader-export source still
requires `brokered_reads`. The filesystem operation can advertise just
`filesystem_namespace`. The descriptor schema is 2 and the IPC version is 2.

After Ready, the host sends a normal JSON request with `op: "namespace"`,
the selected qualified `operation`, a positive host-issued `namespace` and
a tagged `query`. The operational header supplies the serving generation
and unique request number. Each namespace belongs to one selected root and
generation for its lifetime. A member key is a native relative path in that
namespace. Paths in this exchange are lowercase hex of the exact OS string,
Unix octets or little-endian Windows UTF-16 code units. A root is an absolute
canonical directory. A member uses native separators between normal components
and its original native spelling. Components must join back to the identical
string. NUL, empty members, parent steps, prefixes and redundant separators
are invalid in returned keys.

| Query action | Fields and result |
| --- | --- |
| `enumerate` | `root` and `selected`. A null selection lists regular files recursively. A selected native leaf returns exactly that file. |
| `resolve` | `root`, admitted member `from` and UTF-8 `reference`. Resolve relative to the member's parent. Both slash conventions, dot and contained parent steps are supported. Return one file. |
| `siblings` | `root` and `from`. Return only native regular-file leaf names from that member's parent directory. |
| `sibling` | `root`, `from` and native `leaf`. Resolve the literal leaf without CUE separator conversion and return one file. |
| `continue` | Echo the active `cursor` under the same operation and namespace. |

A success is `{"result":"source_page","page":{"namespace":1,"entries":[],"next":null}}`.
Each entry contains `member` and `backing`. A file requires
`{"length":N,"mode":"random_access"}`. A sibling name requires null. The
host validates the selected leaf or requested lookup target, normal member
components, regular file metadata, extent, access and canonical containment
before binding a checked local file. Returning a name in a sibling listing
does not grant its content. Display provenance and v1 locators confer no
namespace authority. The host validates the referring object's namespace
identity as well as its membership.

Pages are strictly increasing in bytewise lexicographic order of the encoded
member string, including across page boundaries. One page has at most 64
entries. A non-final page must make progress. Its `next` contains `first`
(the first listing request number) and `offset` (the exact cumulative entry
count). Terminal pages explicitly set `next` to null. A single-file or
single-target query requires one terminal page with one entry. After complete
enumeration the host orders pipeline inputs by their existing display names,
preserving wire order for ties.

A nominal application visit covers each request and reply. The negotiated
control limit and the ordinary 65,536-byte control ceiling apply, including
JSON overhead. Before deserializing a namespace reply the host limits opening
brackets/braces, commas and colons outside strings to 1,024. The decoder
bounds the entry array while reading it. A collection or sibling listing can
carry at most 131,072 entries and 64 MiB of encoded member names in aggregate.
These limits bound the sorted snapshot and the pre-normalization object list.
A member too large for one negotiated frame fails the listing. The installed
provider also bounds recursive ancestry to 256 directories and retains at most
one unfinished snapshot. Exceeding a bound returns an error. Completion frees
the snapshot. A cancelled exchange or malformed continuation retires the
generation and releases pending state. Providers may use another bounded
traversal strategy under the same wire contract.

A terminal namespace error can return `result: "source_error"`, a `message`
and `kind` of `not_found`, `permission_denied`, `invalid_input` or `other`.
It leaves no cursor for that listing. Framing or execution failure uses the
ordinary generation and failure rules. The host checks the required source
through publication. After preparation, local file grants support independent
reads without a live namespace. Installed executables have the host user's
OS permissions. Broker checks govern which bytes the host grants. An
adversarial mutation racing OS pathname resolution remains outside the
stable-backing assumption.

## Brokered archive namespaces

A schema 2 container operation takes the typed view
`{"kind":"archive","contract":{"id":"retromount.zip","major":1}}` and produces
the semantic `collection` view. It requires `container_namespace` and
`brokered_reads`, semantic major 1 and random access to the archive.
Local selection uses ordinary catalogue, capability, policy and handshake checks.

| Request | Success reply and authority |
| --- | --- |
| `bind_archive(operation, archive)` | The sole offer gives the archive length and mode. Correlated upstream reads may use dependency 0. `archive_bound(namespace,total,dependency)` must echo the creating request ID and dependency 0. |
| `archive_page(namespace,query,offset)` | `archive_page(page)` echoes namespace and offset. Each page gives a total, ordered entries and either the exact next offset or null. Queries are `all`, `resolve(from,reference)` and `siblings(from)`. Member selectors are numeric IDs scoped to the immutable namespace. |
| `open_member(namespace,member,mode)` | `member_opened(namespace,member,length,mode)` confirms the exact selected replay binding and requested mode. The open request ID becomes the lease. |
| `read`, `release_lease`, `release_export` | The existing read and release frames operate on the member lease and archive export. Each lease has a private upstream reader. The last owner releases the archive export. |

An archive binding is scoped to its serving generation and the actual
admitted dependency. Names and provenance convey no read authority. Each
enumerated row carries an ordinal ID, the exact decoded spelling, a canonical
relative key, a length, a mode, dependency 0 and either a slice offset or a
reader binding. Archive names travel as Unicode JSON strings. Relative lookup
accepts both separator conventions, resolves against the referring member's
parent and rejects absolute or escaping references. The host checks lookup
results against admitted membership, including the returned backing.

The first page starts at offset zero. The host repeats the same query with
its returned offset against the same namespace. The total must stay fixed.
The provider indexes an immutable listing, so continuation requires no
additional provider cursor resource. The protocol allows 64 rows per page,
131,072 objects, 64 MiB of combined decoded and canonical name bytes and a
65,536-byte control frame. A member which cannot fit in a page fails explicitly.
Ordinary lookup errors carry a source error kind. Invalid archive data can
return `invalid_data` on this negotiated operation.

Binding reserves a charged export and an application lane before dispatch.
The archive comes from a checked local OS grant. The only callback target
during binding is that grant, which needs no downstream execution lane.
The provider parses the index during binding. Page exchange and lease open
use the retained index and need no callbacks. Reads use the ordinary bounded
remote dependency plan, one outstanding correlated callback and the existing
settlement deadline. Late successful bind and open replies create RAII owners
on the settling worker so cancellation releases the allocated resource.

## Input identification and original-extent decoding

Protocol 2 negotiates `identify_prefix` and `decode_original` independently.
The descriptor, probe and serving advertisement must agree. Existing reader
exports and encoder operations retain their existing messages.

### Recognition requests

An identification operation accepts `source_object` and advertises one
`semantic` product with an `identified` view and an exact input contract.
The host checks the input definition, canonical major, operation requirements,
access mode, minimum length and local enablement. Each admitted object requires
coverage of all six standard format contracts, including formats its intake
profile will exclude. This permits the host to diagnose incomplete standard
installations before a generic observation could win. Independent formats can
contribute eligible recognizers alongside the standard ones.

The `identify` request contains the qualified `operation`, UTF-8 display
`name`, an `original` offer with authoritative `length` and `mode`, and a
`prefix` byte array. The host reads bytes 0 through 7 once per object with
at least eight bytes. For shorter objects the array is empty. It completes
this read on the existing broker before dispatch. Compressed archive reads
use their normal dependency reservations. Intake operations have no reader
callbacks or namespace authority.

There are at most 32 candidate runtime probes and recognition requests per
object, with up to 8,192 UTF-8 name bytes per request. Each operation can
return one positive observation or an explicit nonmatch. The host caps
recognition reply frames at 2,048 bytes and observation text at 256 UTF-8
bytes. Both intake replies have an additional JSON complexity bound. The
ordinary negotiated control ceiling, admission, deadlines and cancellation
also apply.

```json
{"result":"recognized","evidence":{"identity":{"id":"retromount.file","major":1},"strength":"generic","observation":"file with extension","product":"rom"}}
```

A negative observation is `{"result":"nonmatch"}`. Failure frames, process
exit, invalid observations and unsolicited callbacks abort the operation.
The host records the negotiated qualified operation as evidence attribution.
The returned identity must equal the one declared by the operation.
Evidence strength is `structural`, `hint` or `generic`, in descending order.
The resolver collects all eligible observations before choosing the strongest
tier. A specific explicit format can refine generic evidence. When a hint or
structural observation exists, explicit context must agree with an identity
in the strongest tier. Equal competing identities without such context are
reported together. Profiles compare the resulting exact typed identity.

An input definition can specify a `default_product` and a set of
`alternate_products`. The basic products are `bytes`, `rom` and `text`.
The default is bytes for existing schema 1 input definitions. Standard optical
definitions use a null default. The optional evidence `product` must be
permitted by the definition. The strongest observations for the winning
identity must agree on the requested basic product. When explicit context
alone supplies the winning identity its definition supplies the default.

A null `default_product` requests optical decoding. The optional
`optical_product` restricts the protocol to `cooked_disc`, `decoded_cd` or
`decoded_chd`. A declared optical protocol requires a null default and excludes
alternate basic products. A schema 1 definition with a null default can still
name a basic alternative explicitly selected by recognition. A profile requiring
a logical disc rejects that alternative. With a null recognized product and
no protocol restriction, the resolver considers installed
optical decoder signatures for the exact input contract. A cooked product
requires the effective CD or DVD context. A general profile can report
`requires_media` for an implicitly identified cooked input. An explicit
input context or a required logical view needs a media choice to proceed.
With missing media, an otherwise statically eligible pinned cooked operation
reports the same need for context. An absent or ineligible strict pin yields
`UnsatisfiedPin`. These decisions use the installed signatures. The serving
process negotiates the operation once media is supplied.

The host applies the same access, guarantee, semantic-major, runtime and
provider policy checks to these requests as to an exact decoder request.
It validates the selected protocol's reply, then checks any required
logical projection before grouping. The `decoded_chd` protocol still
requires the established CHD identity to bind the native original.

### Basic decoder requests

The operation accepts `identified` with the exact established input contract
and produces one canonical semantic view. Basic intake requires both
`lossless` and `original_extent`, and the `decode_original` runtime capability.
The host resolves eligible decoders with local preference and pin policy.

```json
{"op":"decode_original","operation":"retromount.intake/decode-file-rom","identity":{"id":"retromount.file","major":1},"product":"rom","name":"Game.nes","original":{"length":6,"mode":"replay"}}
```

```json
{"result":"decoded_original","product":"rom","id":"Game.nes","backing":{"offer":0,"offset":0,"length":6,"mode":"replay"}}
```

The reply carries a nonempty semantic content ID bounded by the name limit.
The host requires the requested product, offer zero, offset zero, the full
length and the original mode. A successful reply describes the admitted
handle. The host retains its original native provenance, upstream dependencies
and independent opens. The name and content ID convey no read authority.
The intake process owns no reader export. Publication verifies the serving
generations used in intake and the stability of admitted filesystem and
archive backings. Failure preserves the established identity and operation.

### Cooked optical decoder requests

A decoder can negotiate `decode_cooked_disc` on the existing metadata lane.
Its semantic output is `{"kind":"cooked_disc","media":"cd"}` or the same
view with `"dvd"`. These are decoder products. The compound CD product
supplies both logical sectors and tracks in one reply. Existing encoders
continue to request `logical_sectors` or `cd_tracks` independently.
The signature requires random access. The host requests both `lossless` and
`original_extent`. Exact input contract, product including media, broker
facts and runtime eligibility precede per-input preferences and strict pins.

```json
{"op":"decode_cooked_disc","operation":"retromount.cooked-iso/cd","identity":{"id":"retromount.iso","major":1},"media":"cd","name":"Game (Disc 2).iso","original":{"length":4096,"mode":"random_access"}}
```

```json
{"result":"decoded_cooked_disc","disc":{"media":"cd","sector_size":2048,"sector_count":2,"id":"Game (Disc 2).iso","title":"Game","disc_number":2,"backing":{"offer":0,"offset":0,"length":4096,"mode":"random_access"},"track":{"number":1,"sector_format":"mode1_2048","sector_count":2,"index":[1,0]}}}
```

The sole backing is shared by the original, logical sectors and both track
byte views. This fixes the track source offset at zero. A CD has one data
track whose count equals the logical count, with one index pair giving
INDEX 01 at sector zero. DVD uses a null or absent track. The closed schema
has no slots for additional tracks, indexes, pregaps, SBI, subchannels,
companions, native representations, remote exports or generated bytes.
Unknown fields fail deserialization. The host checks the requested media,
2048-byte sectors, positive count, checked multiplication, original offer,
offset, access and full length before accepting the result. The semantic ID
is the input display name, including its extension. Title and name are
bounded by the intake name limit of 8192 bytes. Provenance comes from the
admitted object. The existing intake control ceiling and 64-delimiter
complexity budget apply. The dispatcher rejects callbacks.

A domain rejection has a finite reason, for example
`{"result":"cooked_rejected","reason":"partial_sector"}`. The other reasons
are `empty` and `requires_random_access`. They preserve the invalid-data
and unsupported-access error kinds. The provider never receives a source
locator or reader. Publication checks the used serving generations and
adopts the original handle under the existing broker rules.

### Scoped track-aware CD decoding

The `decoded_cd` semantic product requires `decode_scoped_cd`,
`brokered_reads`, `raw_projection`, `read_validated_raw`, `lossless` and `original_extent` for the
first-party CUE signature. The original extent is the complete CUE object.
Track grants have independent lengths, provenance and access modes. An
encoder consumes normalized `cd_tracks` later. The host chooses one decoder
for the established input contract before starting any of the following requests.

The CUE decoder preserves indexes and declared and file-backed pregaps.
Each track may declare one `PREGAP`, including a zero duration. A second
declaration or an `INDEX` or `PREGAP` directive without arguments fails parsing.
The track contract has no postgap field. During sheet parsing the decoder
rejects every `POSTGAP` directive, including zero, missing or malformed
durations, and reports the sheet name and line number.

Every staged request has `op: optical` and an `action` tagged by `stage`.
Success uses `result: optical` and an `outcome` tagged by `stage`.
The ordinary correlated frames, callback ceiling and management lane apply.

| Stage | Host authority and reply |
| --- | --- |
| `parse` | The host supplies the qualified operation, input identity, original offer, naming hint, exact native leaf and intake projection requirement. Dependency zero permits a forward scan of at most 1 MiB of metadata. `parsed` echoes the original extent, file count, sibling-discovery requirement, title, disc number and the creating request ID. The ID names parsed state until `release_export`. |
| `reference` | The host requests FILE ordinal `file` on that disc. The reply names a relative reference and a positive track count. The host resolves it using the original object and opens its actual random-access grant. |
| `track` | The request supplies the FILE ordinal, track ordinal and resolved source offer. The reply binds the same disc and ordinals to an encoded source offset, format, sector count, ordered local indexes and both pregaps. The host checks the range against that specific source. |
| `siblings` | The host pages exact native leaf names from the referrer's namespace. The decoder checks consecutive offsets and reports a single optional zero-based selection on the last page. The host uses the original enumerated leaf to obtain content. |
| `verify_sbi` | The selected sibling, its actual offer, byte offset and window length identify the scan. Each successful reply confirms the same disc, sibling and exclusive end. The host adopts the complete selected grant after all windows succeed. |

A scan callback names dependency zero and the next unread offset within
the offered window. A positive short reply advances by its actual length.
A successful scan requires full coverage and a stable upstream. Rejection
carries a diagnostic and an `unsupported` flag. Parsing errors and unsupported
formats preserve their decoding error classes. The caller retains the
established identity and selected operation in its error.

A raw projection uses `open_projection` on the selected generation. It
carries the operation, one random-access encoded track offer, and
`projection: {mode, pregap, playable}` in sectors. Its reply
`projection_opened` echoes the geometry, binds dependency zero and gives
the exact logical length. The host assigns the lease its creating request
ID. Subsequent `read` and `release_lease` frames use the existing correlated
binary reader protocol. Each lease owns its private upstream reader.
Unopened projections retain their generation and immutable upstream
dependency and require no provider export slot.

### CHD decoding and positioned inspection

The optical `inspect_chd` action carries the selected qualified operation,
exact input identity, random-access original offer and native leaf name.
The first-party signature maps `retromount.chd@1` to `decoded_chd` at
semantic major 1. It requires `decode_chd`, `chd_projection` and
`brokered_reads`, and guarantees `original_extent` and `lossless`.
Media comes from inspection. Recognition, access eligibility, preference
and strict pin resolution use the same intake path as the other decoders.

During inspection, dependency zero permits positioned reads over the
complete original grant. Each callback must request a positive count within
the transfer ceiling and original bounds. The host reserves the transitive
upstream before dispatch, checks stability around the exchange, and remembers
a failed callback even if the provider subsequently reports success. The
sequential scan rules above govern CUE text and SBI metadata.

The `chd` outcome contains a temporary `disc` export equal to its creating
request ID, the complete `original` slice, `unit`, `logical_bytes` and
tagged `media`. A DVD has 2048-byte sectors. A CD has 2448-byte internal
frames and at most 99 ordered tracks. Each track carries its number, format,
encoded sector count, file and declared pregaps, and optional normal or raw
subchannel format. The host derives indexes, lengths, source offsets and
four-frame-aligned internal offsets. It binds the actual admitted original
only after validating the media and full, unshifted offer-zero extent.
CD uses the same scoped sibling pages and bounded SBI verification as CUE.

A published projection opens with `open_chd_projection`, the selected
operation, one original offer and one tagged geometry. DVD specifies a
sector count. Track specifies first internal frame, sector count and format.
Subchannel specifies first internal frame and sector count. The
`chd_projection_opened` reply must echo the geometry, dependency zero and
exact derived length. Open has no callbacks. First read initializes the
lease's private image and hunk cache, with each subsequent fetch using
the current read's correlated callback. The host checks backing stability
even for a cache hit. The ordinary reader, cancel and release frames and
generation retirement rules apply. The complete original and SBI can be
published independently of these leases.

### CHD logical CD sectors

H4a requires `read_validated_raw` in both the CUE and CHD decoder signatures
and serving advertisements. CHD also requires `chd_raw_logical`.
An older descriptor can be inventoried. A strict pin fails if its decoder
lacks the required capabilities. Older hosts with a closed runtime-operation
vocabulary use their matching bundles. The legacy CUE parse field remains
readable. The host applies intake requirements after canonical adoption.

Preparation checks the map, track extents, pregaps, indexes, auxiliary
bindings and efficient access. It issues no raw data reads. The former
`verify_raw` exchange and its scan state have been retired. A CHD raw
logical read needs one visit to its decoder plus its actual upstream
dependencies. CUE binds the encoded BIN slice. CHD binds the original
compressed object directly and declares the projection
`raw_logical` with the **first playable frame**, playable `sectors` and
`mode` of `mode1` or `mode2`. Its sole dependency is the original CHD.
The reply echoes the entire geometry and the checked length
`sectors * 2048`. Each reader verifies the playable extent against the
image metadata and validates sync, mode, subheaders and Form 1 semantics
on reads. A cooked track needs only a checked slice of its `track` view.
Resource creation, cancellation, callback correlation and release use the
existing protocol.

Both raw readers return the complete requested range (clamped to EOF).
If any touched sector fails interpretation, they can return a correlated
`reply` carrying `{"result":"raw_sector_error","sector":7,"reason":"invalid sync pattern"}`.
The entire JSON body is limited to 256 bytes. The host accepts this reply
only on a raw logical lease, for a sector inside the requested range and
with a nonempty printable ASCII reason. Invalid callbacks take precedence
over any terminal reply. No partial result is published on a sector error.
A subsequent read of an independent valid sector can succeed.
