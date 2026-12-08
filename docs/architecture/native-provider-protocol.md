# Native provider discovery, negotiation and brokered reads

Retromount's `providers inventory` command reads installed metadata.
`providers verify` additionally probes each eligible executable, negotiates
its operations on one live serving process, and retires that process
before checking the next bundle. Both commands produce JSON.
Verification exits unsuccessfully for root errors, rejected or incompatible
bundles, and execution or negotiation failures. Disabled bundles remain visible.

```sh
retromount providers inventory
retromount providers verify --system-prefix /opt/retromount
retromount providers verify --explicit-roots-only --provider-root /opt/dev/providers --include-test
```

## Roots and trust

| Source | Provider root |
| --- | --- |
| Installation | `<prefix>/lib/retromount/providers`. The default prefix is the parent of the installed host's binary directory. `--system-prefix DIR` selects a prefix explicitly. |
| Per user | `$XDG_DATA_HOME/retromount/providers` with an absolute data home. The fallback is `$HOME/.local/share/retromount/providers` on Unix or `%LOCALAPPDATA%\retromount\providers` on Windows, with an absolute base. |
| Additional installation | Each explicit `--provider-root DIR` names a directory of bundles. Relative arguments resolve against the caller's working directory. |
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

## Descriptor schema 1

The descriptor is a UTF-8 JSON object of at most 65,536 bytes. Unknown fields
and missing required fields are errors. The
[synthetic bundle](../../crates/fixture-provider/provider.json) is a complete
example with two distinct roles.

| Field | Type and meaning |
| --- | --- |
| `schema_version` | Integer `1`. |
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
| `signature` | One object with `contract`, `input` and `output`. Each is a versioned reference of the form `{"id":"fixture.bytes","major":1}`. IDs are namespaced and majors are positive unsigned 16-bit integers. Selection matches the entire signature, including exact contract majors. |
| `definitions` | Optional unordered array of unique versioned references used by that operation. Defaults to empty. Catalogue resolution is a later phase. |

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
`provider` object from schema 1, including all its operations.

```text
{"type":"advertisement","advertisement":{"provider":PROVIDER,"limits":{"control_bytes":32768,"in_flight":4}}}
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
{"type":"ready","generation":42,"protocol":2,"limits":{"control_bytes":32768,"in_flight":4},"advertisement":{"provider":PROVIDER,"limits":{"control_bytes":32768,"in_flight":4}}}
```

`control_bytes` is a positive unsigned 32-bit payload ceiling and `in_flight`
is a positive unsigned 16-bit request ceiling for subsequent operations. The
fixed bootstrap limit applies while these values are being negotiated.
The live identity, release, protocol range, qualified operations, roles,
signatures and definitions must agree with both descriptor and probe. The
serving limits must agree with the probe and the accepted minima. JSON object
order, operation order, definition order and whitespace carry no meaning.
A session freezes this validated set of operations.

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
format implementations still run through their existing paths.

## Operational framing

A provider supporting this profile adds `"brokered_reads":true` to its probe
and ready **advertisement** objects. Both advertisements must agree. An absent
field defaults to false and permits D1 verification. The bootstrap length and
hello remain unchanged. A D1 implementation with strict advertisement parsing
can reject the new field. A D2 host starts operational traffic only after
validating ready and selecting a qualified operation with its exact signature.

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
