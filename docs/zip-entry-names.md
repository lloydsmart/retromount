# ZIP entry names

Retromount identifies ZIP members by archive scope and exact decoded name.
Inspection displays provenance as `zip:<archive>#<entry-name>`. CP437 and UTF-8 names use
the same read paths. Matching is case-sensitive and does not apply Unicode
normalisation.

## Ambiguity policy

Distinct raw names can decode to the same Unicode name. Retromount rejects
these collisions with `io::ErrorKind::InvalidData` and an error identifying
the ambiguous name. Rename the conflicting members before loading the archive.

Enumeration rejects duplicate decoded file names before returning source
objects. Direct reads and source-reference resolution require one exact decoded
match. Each independent open verifies the archive identity. A missing
decoded name returns `NotFound`.

We deliberately do not prefer UTF-8 members or use archive order to break ties.
Those choices would allow two enumerated members to share one source identity
while opening only one payload. Raw-byte lookup alone also cannot establish decoded-name uniqueness.
The ZIP library recognises valid UTF-8 bytes even when the UTF-8 flag is clear,
so unflagged UTF-8 members participate in this check as well.

The namespace indexes the decoded file names once per admission. It preserves
the exact decoded name for opening the member. Relative lookup resolves dot
and parent components within the archive. Names that reach the same lookup
location are ambiguous and fail admission. A member
open scans central-directory names to verify uniqueness. Compressed reads use
the selected index in that open archive and replay the stream to the requested
offset. Stored reads use a checked byte window on the open file.

The ZIP library determines how duplicate identical raw-name records are
exposed. Retromount checks all decoded names exposed by the library.
The local broker checks backing identity on future opens and reads.
[Local source stability](architecture/adr-015-host-brokered-content.md#stability-of-live-reads)

## Regression coverage

`tests/zip_cp437_integration.rs` constructs ZIP headers independently of
`ZipWriter`, with explicit raw filename bytes, encoding flags and Stored or
Deflate methods. It covers:

- CP437 enumeration, source identities, content opening, direct readers and
  source-reference opening/resolution, with ASCII and UTF-8 controls.
- Repeated, out-of-order reads and reads after EOF for replay on compressed members.
- CUE-relative BIN lookup inside a CP437 directory, live BIN/logical reads,
  and matching, validation and byte-exact reading of an SBI sidecar.
- Duplicate decoded names in either member order and both compression modes.
- Valid unflagged UTF-8 names, both alone and colliding with CP437 names.
- Rejection of changed compressed archives on read and decoded collisions on reopen, plus missing-name,
  case-sensitive and Unicode-normalisation controls.

CUE and SBI entries are tested with both compression methods. BIN entries are
stored because the disc decoder requires efficient random access; compressed
BIN rejection remains covered by the existing integration suite.
