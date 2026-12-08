# Native provider discovery and session negotiation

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
and uses nonblocking byte-pipe writes. A single monitor per negotiated
process drains diagnostics, checks process exit and owns shutdown. Session
shutdown consumes the owner, joins its monitors and releases all process
permits. Dropping the owner performs the same cleanup. The registry holds no
shared map lock during process I/O or teardown.

The supervisor owns direct children. Provider-created descendants must manage
their own lifetimes. An inherited pipe cannot keep a host reader thread stuck
waiting for EOF. An inherited probe stdout that remains open causes a probe
timeout. Forced shutdown targets the direct PID. OS process creation,
termination and reaping still depend on the operating system and a responsive
installation filesystem.

The existing explicit `--plugin-dir` encoder path uses the v1 exchange. D1
introduces no production reader or encoder bindings. D2 adds request/reply
correlation, bounded binary payloads, broker-granted callbacks, admission,
cancellation and late-reply settlement on the persistent connection.
