"""Test-only, single-lane complete-set provider for the native v2 wire protocol."""

import json
import os
from pathlib import Path
import struct
import sys
from zipfile import ZipFile

BOOT = struct.Struct(">I")
HEADER = struct.Struct(">BQQII")
LIMITS = {"control_bytes": 32768, "in_flight": 1}
STDIN = sys.stdin.buffer
STDOUT = sys.stdout.buffer
BUNDLE = Path(sys.argv[0]).resolve().parent


def log(filename, line):
    with (BUNDLE / filename).open("a", encoding="ascii") as stream:
        print(line, file=stream)


def encoded(value):
    return json.dumps(value, separators=(",", ":")).encode()


def send_boot(value):
    data = encoded(value)
    STDOUT.write(BOOT.pack(len(data)) + data)
    STDOUT.flush()


def receive(count):
    data = STDIN.read(count)
    if len(data) != count:
        raise EOFError("truncated provider frame")
    return data


def render(artifact, operation):
    reservation = artifact["reservation"]
    product = operation["signature"]["output"]
    if (artifact["operation"] != operation["id"] or artifact["view"] != {"kind": "bytes"}
            or reservation["contract"] != product["contract"] or reservation["shape"] != "atomic_set"
            or artifact["references"]):
        raise ValueError("unsupported render request")
    extent, = artifact["extents"]
    length = extent["offer"]["length"]
    if (extent["role"] != {"kind": "content"} or not 0 <= length < 2**64
            or extent["offer"]["mode"] not in ("replay", "random_access")):
        raise ValueError("expected an offset-readable content extent")

    stem = reservation["stem"]
    names = [f"{stem}-a.bin", f"{stem}-b.bin"]
    keys = ["front", "back"]
    cuts = [0, length // 2, length]
    primary = {
        "key": "playlist", "name": reservation["primary"], "role": reservation["primary_role"],
        "references": keys, "backing": {"kind": "inline", "bytes": list(("\n".join(names) + "\n").encode())},
    }
    slices = [
        {"key": key, "role": "slice", "name": name, "references": [],
         "backing": {"kind": "slice", "offer": 0, "offset": start, "length": stop - start}}
        for key, name, start, stop in zip(keys, names, cuts, cuts[1:])
    ]
    # Storage order differs from the primary's declared playback order.
    return {"result": "rendered", "members": [primary, *reversed(slices)]}


def serve(advertisement):
    size, = BOOT.unpack(receive(BOOT.size))
    if not 0 < size <= 65536:
        raise ValueError("invalid hello size")
    hello = json.loads(receive(size))
    generation = hello["generation"]
    if hello["type"] != "hello" or hello["protocol"] != 2 or not 0 < generation < 2**64:
        raise ValueError("incompatible hello")
    limits = {key: min(value, hello["limits"][key]) for key, value in LIMITS.items()}
    send_boot({"type": "ready", "generation": generation, "protocol": 2,
               "limits": limits, "advertisement": advertisement})
    operation, = advertisement["provider"]["operations"]
    last = 0
    while header := STDIN.read(HEADER.size):
        kind, gen, request, child, size = HEADER.unpack(header)
        if gen != generation or child:
            raise ValueError("invalid generation or callback")
        if kind == 8 and not size and 0 < request <= last:
            continue  # A cancellation raced an already settled render.
        if kind != 1 or request != last + 1 or not 0 < size <= limits["control_bytes"]:
            raise ValueError("invalid request header")
        last = request
        call = json.loads(receive(size))
        try:
            if call["op"] != "render":
                raise ValueError("only complete_set was advertised")
            body = encoded(render(call["artifact"], operation))
            if len(body) > limits["control_bytes"]:
                raise ValueError("reply exceeds negotiated frame size")
            log("events", f"rendered:{operation['id']} {request}")
            reply = 2
        except (KeyError, TypeError, ValueError):
            reply, body = 3, b""
        STDOUT.write(HEADER.pack(reply, generation, request, 0, len(body)) + body)
        STDOUT.flush()


if __name__ == "__main__":
    mode, = sys.argv[1:]
    log("launches", f"{mode} {os.getpid()}")
    with ZipFile(sys.argv[0]) as executable:
        provider = json.loads(executable.read("provider.json"))["provider"]
    offer = {"runtime_operations": ["complete_set"], "provider": provider, "limits": LIMITS}
    if mode == "--probe":
        send_boot({"type": "advertisement", "advertisement": offer})
    elif mode == "--serve":
        serve(offer)
    else:
        raise ValueError("expected --probe or --serve")
