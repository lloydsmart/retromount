# ADR-016: Keep serving providers alive for the mount

## Status

Accepted

## Context

[Protocol v1](plugins.md) starts a process per request and exchanges JSON until
exit. A decoder serving repeated random reads needs persistent state. It can
also need an upstream read while the host is waiting for that decoder. A
synchronous request loop or a pool saturated by root reads can strand both
sides.

## Decision

Use one persistent serving process per selected provider per mount, or per
shorter preview, inspect or preparation session. Related roles share that
instance. A mount adopts serving sessions on which published content depends.
Discovery may use a bounded one-shot probe. A live serving handshake verifies
identity, compatible protocol, required operations and limits before use.
Bind operations, exports, requests and leases to a session generation. Route
late replies to their original operation for settlement and reject handles
from retired generations.

Use persistent framed stdin/stdout with structured control messages and bounded
raw binary transfers. Correlate requests, replies, cancellations and child
callbacks in both directions. Reserve stdout for protocol traffic and drain
stderr with a bound. Transport dispatch must continue reading, writing and
routing replies while application operations run or wait. Providers receive
upstream content only through the host broker.

### Admission and nested progress

Each open has an independent lease. Initially serialize mutable operations on
one lease and permit at most one outstanding child callback per operation.
Different leases may run concurrently. Register a bounded, acyclic content
dependency graph before serving reads. Reject callbacks outside the granted
dependencies, permitted depth or remaining deadline.

Release shared registry, transport-writer and process-wide codec locks before
issuing an upstream callback. The callback may re-enter a different role in
the same serving process while the original operation waits.

Admit a root only if its permitted chain can complete at every hop. Reserve
execution slots at the participating endpoints, in-flight request and byte
capacity, buffers for replies and dispatch capacity for the allowed dependency
depth. Retain the reservation while the parent waits. Bind child work to its
parent's reservation and return capacity as the underlying work settles. If the
chain cannot be admitted, queue the root within a bound or reject it before it
occupies capacity needed by an admitted operation.

For example, under saturated VFS reads, a decoder handling a read can request
bytes from a remote ZIP source. The host routes the callback, accepts the
source reply and delivers it to the decoder using the admitted chain's
capacity. Unrelated waiting root reads cannot consume that capacity. A
separate callback worker pool alone gives no guarantee about full buffers,
reply delivery or an occupied upstream endpoint.

### Shutdown and failure

Set deadlines on probes, negotiation and operations. Propagate cancellation
down the chain. Give the caller exactly one terminal outcome when cancellation
and completion race. The caller can receive cancellation while the provider
is still working. Keep the operation, its buffers and reservations accounted
for and its mutable reader lease unavailable for reuse until the work settles
or its provider generation is retired.

If a late success reports an open or export after the caller has received
cancellation, close the new lease or release the export and its dependencies.
Complete cleanup without delivering a second outcome. If the provider remains
unresponsive beyond a bounded cancellation grace period, terminate and reap
it, retire its generation and reclaim its outstanding resources.

On session shutdown stop admitting new work, drain or cancel within a deadline,
close leases, release exports and grants, and reap every child. Bound process
count, frames, aggregate in-flight bytes and requests, leases, dependency
depth and diagnostic output.

A provider lost during required preparation aborts publication and releases
provisional resources. Loss after publication invalidates that generation and
its dependent reads. Unrelated files and host-owned materialized bytes remain
available. An explicit remount establishes a new binding. Replaying a request
on a new process could otherwise change the bytes behind an existing inode.

## Consequences

Retire plugin protocol v1 by the end of Phase 7. Revisit retirement only if a
concrete external compatibility obligation is identified. Presentation YAML
versioning is independent. Framing fields, numeric limits, scheduling
implementation and IPC library selection remain open to measurement against
the [synthetic reader gate](../roadmap/phase7-runtime-extensibility.md#7d-persistent-runtime-and-protocol-v2).
