"""Exercise installed CUE decoding, retained raw projection leases and independent removal."""

import hashlib
import json
import os
from pathlib import Path
import re
import signal
import subprocess
from tempfile import TemporaryDirectory
import time
from zipfile import ZIP_DEFLATED, ZIP_STORED, ZipFile

from basic_provider_gate import check_mount
from cue_bin_gate import collection
from frozen_host_gate import require
from logical_iso_gate import optical_collection
from stage_dev import PROVIDERS, stage
from zip_container_gate import must_fail_read


BUNDLE = "retromount-cue-decoder-provider"
OP = "retromount.cue-decoder/cd"
CLEAN = "unmounted native resources leases=0 exports=0 slots=0 bytes=0 generations=0"


def run(work):
    prefix = work / "prefix"
    stage(prefix, timeout=600)
    host = prefix / "bin/retromount"
    env = {"HOME": str(work), "XDG_DATA_HOME": str(work / "user"), "PATH": os.defpath,
           "RUST_LOG": "retromount::engine::mount=debug"}
    (loose, archive), expected = collection(work)
    compressed = work / "compressed.zip"
    with ZipFile(archive) as source, ZipFile(compressed, "w") as writer:
        for info in source.infolist():
            method = ZIP_DEFLATED if info.filename.endswith((".cue", ".sbi")) else ZIP_STORED
            writer.writestr(info.filename, source.read(info), method)

    def inspect(path, layout, *options, reject=None, timeout=60):
        proc = subprocess.run([host, "inspect", path, "--presentation", layout, "--json", *options],
                              capture_output=True, env=env, cwd=work, text=True, timeout=timeout)
        if reject:
            require(proc.returncode and not proc.stdout and all(word in proc.stderr for word in reject), proc.stderr)
            print("rejected", path.name, *reject, flush=True)
            return None
        require(proc.returncode == 0, proc.stderr)
        return json.loads(proc.stdout)

    def bindings(trace):
        for obj in trace["objects"]:
            if obj["object"]["name"].lower().endswith(".cue"):
                rec = obj["recognition"]["identified"]
                require(rec["identity"] == {"id": "retromount.cue", "major": 1}, str(rec))
                decoder = obj["decoder_binding"]["native"]
                require(decoder["operation"]["id"] == OP and decoder["generation"] > 0, str(decoder))
                print("recognized", rec["evidence"], OP, decoder["generation"], flush=True)
        print("rendered", {p: b["operation"]["id"] for p, b in trace["native_bindings"].items()}, flush=True)

    bundle = prefix / PROVIDERS / "cue-decoder"
    control = work / "control"
    outputs = optical_collection(control)
    basic = work / "Game.nes"
    basic.write_bytes(b"ROM")
    for state, reason, options in (
        ("removed", "MissingImplementation", []),
        ("disabled", "NoEligibleImplementation", ["--disable-provider", "retromount.cue-decoder"]),
        ("pinned", "UnsatisfiedPin", ["--pin-decoder", "cue@1=example.missing/cd"]),
    ):
        if state == "removed":
            bundle.rename(work / "removed")
        if state == "disabled":
            (work / "removed").rename(bundle)
        for layout in ("duckstation", "opl"):
            inspect(control / "Game.cue", layout, *options, reject=["decoder for retromount.cue@1", reason])
        for path, layout, operation in [(basic, "flat", "retromount.intake/decode-file-rom"),
                                        (control / "Test Game.chd", "opl", "retromount.chd-decoder/disc"),
                                        (loose / "Album (Disc 2).iso", "opl", "retromount.cooked-iso/dvd")]:
            obj, = inspect(path, layout, *options)["objects"]
            require(operation in json.dumps(obj["decoder_binding"]), str(obj))

    def verify_mount(path, layout, oracle, providers, visit=None):
        children_seen = []
        def probe(root, children):
            children_seen.extend(children)
            for name, data in oracle.items():
                digest = hashlib.sha256((root / name).read_bytes()).hexdigest()
                require(digest == hashlib.sha256(data).hexdigest(), name)
                print(path.name, name, len(data), digest, flush=True)
            if visit:
                visit(root, children)
        log = check_mount(host, work, env, path, ["--presentation", layout], oracle,
                          retained=providers, inspect_children=probe)
        require(CLEAN in log, log)
        matched = re.search(r"mount decoder retromount\.cue-decoder/cd generation=(\d+) pid=(\d+)", log)
        require(matched and int(matched[1]) > 0, log)
        require((int(matched[2]) in children_seen) == (BUNDLE in providers), log)
        require(all(not Path(f"/proc/{pid}").exists() for pid in children_seen), str(children_seen))
        print(matched[0], "retained", children_seen, CLEAN, flush=True)

    for path in (loose, archive, compressed):
        bindings(inspect(path, "duckstation"))
        verify_mount(path, "duckstation", expected, [] if path == loose else ["retromount-zip-provider"])
    inspect(loose, "opl", reject=[OP, "required lossless 2048-byte ISO projection"])

    # A new FILE starts its own sector range even if it resolves to the same BIN.
    repeated = work / "repeat.cue"
    repeated.write_text('FILE "repeat.bin" BINARY\n TRACK 01 MODE1/2048\n INDEX 01 00:00:01\n'
                        'FILE "./repeat.bin" BINARY\n TRACK 02 MODE1/2048\n INDEX 01 00:00:00\n')
    shared = b"A" * 2048 + b"B" * 2048
    backing = work / "repeat.bin"
    backing.write_bytes(shared)
    trace = inspect(repeated, "duckstation")
    disc = trace["objects"][0]["decoded"][0]["Disc"]
    require(disc["consumed_sources"] == [str(backing)], str(disc))
    tracks = disc["cd_disc"]["tracks"]
    require([(t["source_offset"], t["sector_count"]) for t in tracks] == [(2048, 1), (0, 2)], str(tracks))
    stem = "repeat (Disc 1)"
    base = f"PS1/repeat/{stem}"
    sheet = "".join(f'FILE "{stem} (Track {n:02}).bin" BINARY\n  TRACK {n:02} MODE1/2048\n'
                    '    INDEX 01 00:00:00\n' for n in (1, 2))
    verify_mount(repeated, "duckstation", {base + ".cue": sheet.encode(),
                 base + " (Track 01).bin": shared[2048:], base + " (Track 02).bin": shared}, [])

    def killed(root, children):
        with (root / "CD/Game.iso").open("rb", buffering=0) as f:
            pid, = [p for p in children if Path(f"/proc/{p}/exe").resolve().name == BUNDLE]
            os.kill(pid, signal.SIGKILL)
            must_fail_read(f)
            require((root / "DVD/Test Game.iso").read_bytes() == outputs["DVD/Test Game.iso"], "unrelated ISO")
    zipped = work / "raw.zip"
    with ZipFile(zipped, "w", ZIP_STORED) as writer:
        for path in control.iterdir():
            writer.write(path, path.name)
    for source in (control, zipped):
        bindings(inspect(source, "opl"))
        verify_mount(source, "opl", outputs, [BUNDLE, "retromount-chd-decoder-provider"], killed)

    def truncated(root, _children):
        with (root / "CD/Game.iso").open("rb", buffering=0) as f:
            zipped.write_bytes(b"replaced archive")
            must_fail_read(f)
    verify_mount(zipped, "opl", outputs, [BUNDLE, "retromount-chd-decoder-provider"], truncated)

    malformed = work / "rejections"
    malformed.mkdir()
    cue = malformed / "Game.cue"
    track = malformed / "track.bin"
    cue.write_text("FILE track.bin BINARY\nTRACK 01 MODE1/2048\nINDEX 01 00:00:00\n")
    inspect(cue, "opl", reject=[OP, "track.bin"])
    track.write_bytes(b"partial")
    inspect(cue, "opl", reject=[OP, "multiple of"])
    track.write_bytes(bytes(2048))
    sbi = malformed / "Game.sbi"
    sbi.write_bytes(b"bad!")
    inspect(cue, "duckstation", reject=[OP, "invalid header"])
    (malformed / "GAME.SBI").write_bytes(b"SBI\0")
    inspect(cue, "duckstation", reject=[OP, "multiple matching SBI"])
    bad_zip = work / "bad.zip"
    with ZipFile(bad_zip, "w", ZIP_DEFLATED) as writer:
        writer.write(cue, cue.name)
        writer.write(track, track.name)
    inspect(bad_zip, "opl", reject=[OP, "efficient random access"])

    # A 50-minute raw disc. Stream the fixture and check preparation through the normal entry point.
    perf = work / "performance"
    perf.mkdir()
    sector = (control / "Game.bin").read_bytes()[:2352]
    sectors = 225000
    (perf / "Game.cue").write_bytes((control / "Game.cue").read_bytes())
    with (perf / "Game.bin").open("wb") as stream:
        for start in range(0, sectors, 256):
            stream.write(sector * min(256, sectors - start))
    started = time.monotonic()
    trace = inspect(perf / "Game.cue", "opl", timeout=300)
    elapsed = time.monotonic() - started
    disc = trace["objects"][0]["decoded"][0]["Disc"]
    require(disc["logical_disc"]["sector_count"] == sectors, str(disc))
    print(f"prepared logical geometry for {sectors} sectors ({sectors*2352} encoded bytes) in {elapsed:.2f}s", flush=True)


if __name__ == "__main__":
    with TemporaryDirectory(prefix="retromount-h3-", dir="/tmp") as directory:
        run(Path(directory))
