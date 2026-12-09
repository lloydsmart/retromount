"""Compare both installed DuckStation primaries to the original compressed objects."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import signal
import struct
import subprocess
from tempfile import TemporaryDirectory
from zipfile import ZipFile, ZIP_DEFLATED, ZIP_STORED
import zlib

from basic_provider_gate import check_mount
from frozen_host_gate import require
from stage_dev import PROVIDERS, ROOT, stage

PROVIDER = "retromount.native-chd"
GAME = "PS1/Album"


def compressed_chd(number, protected):
    """A one-hunk v4 CD. Four frames share audio and have distinct raw subchannels."""
    audio = b"".join(hashlib.sha256(bytes((number, i))).digest() for i in range(74))[:2352]
    raw = b"".join(audio + (bytes(range(n, n + 96)) if protected else bytes(96)) for n in range(4))
    compressor = zlib.compressobj(wbits=-15)
    packed = compressor.compress(raw) + compressor.flush()
    subtype = "RW_RAW" if protected else "NONE"
    metadata = (f"TRACK:1 TYPE:AUDIO SUBTYPE:{subtype} FRAMES:4 PREGAP:0 "
                "PGTYPE:AUDIO PGSUB:NONE POSTGAP:0\0").encode()
    offset = 108 + 16 + 16  # header, map entry, map terminator
    raw_sha1 = hashlib.sha1(raw).digest()
    sha1 = hashlib.sha1(raw_sha1 + b"CHT2" + hashlib.sha1(metadata).digest()).digest()
    header = struct.pack(">8sIIIIIQQI", b"MComprHD", 108, 4, 0, 1, 1, len(raw),
                         offset + len(packed), len(raw)) + sha1 + bytes(20) + raw_sha1
    entry = struct.pack(">QIHBB", offset, zlib.crc32(raw), len(packed), 0, 1)
    return (header + entry + b"EndOfListCookie\0" + packed
            + struct.pack(">4sIQ", b"CHT2", (1 << 24) | len(metadata), 0) + metadata)


def collection(work):
    media = work / "media"
    media.mkdir()
    archive = work / "media.zip"
    sbi = b"SBI\0\x00\x02\x00\x01" + bytes(range(10))
    expected = {}
    references = []
    with ZipFile(archive, "w") as container:
        for number in (10, 2):
            stem = f"Album (Disc {number})"
            name = stem + ".chd"
            reference = f"{stem}/{name}"
            references.insert(0, reference)
            chd = compressed_chd(number, number == 2)
            (media / name).write_bytes(chd)
            container.writestr(name, chd, ZIP_STORED)
            expected[f"{GAME}/{reference}"] = chd
            if number == 2:
                name = stem + ".sbi"
                (media / name).write_bytes(sbi)
                container.writestr(name, sbi, ZIP_DEFLATED)
                expected[f"{GAME}/{stem}/{name}"] = sbi
    expected[f"{GAME}/Album.m3u"] = ("\n".join(references) + "\n").encode()
    return (media, archive), expected


def verify_mount(host, work, env, source, expected):
    def traverse(root):
        playlist = root / GAME / "Album.m3u"
        for relative in playlist.read_text().splitlines():
            require((playlist.parent / relative).read_bytes() == expected[f"{GAME}/{relative}"], relative)

    def expired(_signal, _frame):
        raise TimeoutError(f"mounted checks timed out for {source}")

    previous = signal.signal(signal.SIGALRM, expired)
    try:
        signal.alarm(60)
        check_mount(host, work, env, source, ["--presentation", "duckstation"], expected, traverse,
                    retained=("retromount-zip-provider",) if source.suffix == ".zip" else ())
    finally:
        signal.alarm(0)
        signal.signal(signal.SIGALRM, previous)


def run(work, reference):
    prefix = reference.resolve() if reference else work / "prefix"
    if not reference:
        stage(prefix, timeout=600)
    host = prefix / "bin/retromount"
    env = {"HOME": str(work), "XDG_DATA_HOME": str(work / "user"), "PATH": os.defpath}
    sources, expected = collection(work)
    bundle = prefix / PROVIDERS / "native-chd"
    basic = work / "file.dat"
    basic.write_bytes(b"ordinary bytes")
    other = work / "other"
    other.mkdir()
    for number in (2, 10):
        (other / f"Other (Disc {number}).iso").write_bytes(bytes(2048))

    plugin_dir = work / "ipc-v1"
    plugin_dir.mkdir()
    plugin = plugin_dir / "inline"
    shutil.copyfile(ROOT / "plugins/fixtures/test-inline-encoder.sh", plugin)
    plugin.chmod(0o755)
    legacy = work / "encoded-chd.yaml"
    legacy.write_text("""version: 1
name: historical-chd
layout: {type: flat}
files:
- select: {type: single_disc_games}
  naming: {type: literal, value: Result.chd}
  artifact: {content_type: disc, format: chd}
""")

    def inspect(source, layout, options):
        return subprocess.run([host, "inspect", source, "--presentation", layout, "--json", *options],
                              cwd=work, env=env, capture_output=True, text=True, timeout=30)

    # Force the two distinct per-disc sets to request the same directory.
    # The default conflict policy rejects this at allocation on both hosts.
    collision = work / "collision.yaml"
    document = prefix / "share/retromount/catalog/presentations/duckstation.yaml"
    collision.write_text(document.read_text().replace("{display_stem}", "Same"))
    collision_trace = inspect(sources[0], collision, [])
    require(collision_trace.returncode > 0 and not collision_trace.stdout
            and r'conflicting allocated name \"Same\"' in collision_trace.stderr, collision_trace.stderr)

    for state in (["reference"] if reference else ["removed", "disabled", "restored"]):
        if state == "removed":
            bundle.rename(work / "removed-bundle")
        elif state == "disabled":
            (work / "removed-bundle").rename(bundle)
        options = ["--disable-provider", PROVIDER] if state == "disabled" else []
        for source, layout, ops in [
            (basic, "flat", {"retromount.basic/source-bytes"}),
            (other / "Other (Disc 2).iso", "opl", {"retromount.logical-iso/iso"}),
            (other, "duckstation", {"retromount.cue-bin/set", "retromount.basic/m3u"}),
        ]:
            trace = inspect(source, layout, options)
            require(trace.returncode == 0, trace.stderr)
            require({b["operation"]["id"] for b in json.loads(trace.stdout)["native_bindings"].values()} == ops,
                    f"{state} {source} expected {ops}")
        if state == "removed":
            options = [*options, "--plugin-dir", plugin_dir]
            trace = inspect(other / "Other (Disc 2).iso", legacy, [*options, "--platform", "ps1", "--media", "cd"])
            require(trace.returncode == 0, trace.stderr)
            child, = json.loads(trace.stdout)["output_vfs"]["children"]
            require(bytes(child["File"]["backing"]["Inline"]) == b"PLUGIN", str(child))
            print("explicit IPC v1 encoded-chd fixture returned PLUGIN", flush=True)
        for source in sources:
            trace = inspect(source, "duckstation", options)
            if state in ("removed", "disabled"):
                reason = "MissingImplementation" if state == "removed" else "NoEligibleImplementation"
                require(trace.returncode > 0 and not trace.stdout and reason in trace.stderr
                        and PROVIDER + "@1" in trace.stderr, trace.stderr)
                print(state, source.name, PROVIDER, reason, flush=True)
                continue
            require(trace.returncode == 0, trace.stderr)
            report = json.loads(trace.stdout)
            bindings = {p: b["operation"]["id"] for p, b in report["native_bindings"].items()}
            require(all(b["protocol"] == 2 and b["generation"] > 0 for b in report["native_bindings"].values()),
                    str(bindings))
            wanted = {f"{GAME}/Album.m3u": "retromount.basic/m3u"}
            if not reference:
                wanted.update({p: PROVIDER + "/set" for p in expected if p.endswith(".chd")})
            require(bindings == wanted, str(bindings))
            access = {o["object"]["name"]: o["object"]["content"]["mode"] for o in report["objects"]}
            require(access == {"Album (Disc 10).chd": "RandomAccess", "Album (Disc 2).chd": "RandomAccess",
                               "Album (Disc 2).sbi": "Replay" if source == sources[1] else "RandomAccess"}, str(access))
            print(state, source.name, bindings, access, flush=True)
            if not reference:
                translated = inspect(source, ROOT / "presentations/duckstation.yaml",
                                     ["--platform", "ps1", "--media", "cd"])
                require(translated.returncode == 0, translated.stderr)
                legacy_bindings = json.loads(translated.stdout)["native_bindings"]
                require({p: b["operation"]["id"] for p, b in legacy_bindings.items()} == wanted,
                        str(legacy_bindings))
            verify_mount(host, work, env, source, expected)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--reference-prefix", type=Path, help="compare a staged F3 reference host")
    with TemporaryDirectory(prefix="retromount-f4-", dir="/tmp") as directory:
        run(Path(directory), parser.parse_args().reference_prefix)
