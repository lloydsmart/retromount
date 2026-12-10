"""Check installed cooked ISO decoding, independent removal, and post-exit FUSE reads."""

import json
import os
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory
from zipfile import ZIP_DEFLATED, ZIP_STORED, ZipFile

from basic_provider_gate import check_mount
from frozen_host_gate import require
from logical_iso_gate import optical_collection
from stage_dev import PROVIDERS, stage


def run(work):
    prefix = work / "prefix"
    stage(prefix, timeout=600)
    host = prefix / "bin/retromount"
    env = {"HOME": str(work), "XDG_DATA_HOME": str(work / "user"), "PATH": os.defpath,
           "RUST_LOG": "retromount::engine::mount=debug"}
    bundle = prefix / PROVIDERS / "cooked-iso"
    loose = work / "Game.iso"
    data = bytes((i * 29 + 7) % 251 for i in range(8192))
    loose.write_bytes(data)
    archive = work / "stored.zip"
    compressed = work / "deflated.zip"
    for path, method in ((archive, ZIP_STORED), (compressed, ZIP_DEFLATED)):
        with ZipFile(path, "w", method) as writer:
            writer.writestr("discs/Game.iso", data)

    def inspect(path, layout, *args, failure=None):
        proc = subprocess.run([host, "inspect", path, "--json", "--presentation", layout, *args],
                              cwd=work, env=env, capture_output=True, text=True, timeout=30)
        if failure:
            require(proc.returncode and not proc.stdout and all(s in proc.stderr for s in failure), proc.stderr)
            print("rejected", path.name, *failure, flush=True)
            return None
        require(proc.returncode == 0, proc.stderr)
        return json.loads(proc.stdout)

    def recognized(obj):
        observation = obj["recognition"]["identified"]
        require(observation["identity"] == {"id": "retromount.iso", "major": 1} and
                any(e["source"] == "retromount.intake/identify-iso" and e["strength"] == "hint"
                    for e in observation["evidence"]), str(observation))
        return observation

    controls = work / "controls"
    optical_collection(controls)
    basic = work / "basic.nes"
    basic.write_bytes(b"ROM")
    for state, reason, options in (
        ("removed", "MissingImplementation", []),
        ("disabled", "NoEligibleImplementation", ["--disable-provider", "retromount.cooked-iso"]),
        ("pinned", "UnsatisfiedPin", ["--pin-decoder", "iso@1=example.missing/decode"]),
    ):
        if state == "removed":
            bundle.rename(work / "removed")
        if state == "disabled":
            (work / "removed").rename(bundle)
        if state == "pinned":
            inspect(loose, "flat", *options, failure=["UnsatisfiedPin"])
        else:
            obj, = inspect(loose, "flat", *options)["objects"]
            recognized(obj)
            require(obj["admission"] == "requires_media", str(obj))
        for layout in ["opl", "duckstation"]:
            inspect(loose, layout, *options, failure=["decoder for retromount.iso@1", reason])
        require(inspect(basic, "flat", *options)["objects"][0]["decoder_binding"]["native"]["operation"]["id"]
                == "retromount.intake/decode-file-rom", state)
        trace = inspect(controls, "opl", *options)
        decoders = {o["decoder_binding"]["native"]["operation"]["id"] for o in trace["objects"] if o.get("decoder_binding")}
        require(decoders == {"retromount.chd-decoder/disc", "retromount.cue-decoder/cd", "retromount.intake/decode-file-rom"}, str(decoders))

    for path, length, message in [("Empty.iso", 0, "must not be empty"), ("Partial.iso", 2049, "whole 2048-byte sectors")]:
        image = work / path
        image.write_bytes(bytes(length))
        for layout, op in (("opl", "dvd"), ("duckstation", "cd")):
            inspect(image, layout, failure=["retromount.iso", "retromount.cooked-iso/" + op, message])
    for layout in ("opl", "duckstation"):
        inspect(compressed, layout, failure=["retromount.iso", "efficient random access"])

    track = "Game (Disc 1) (Track 01).bin"
    cue = f'FILE "{track}" BINARY\n  TRACK 01 MODE1/2048\n    INDEX 01 00:00:00\n'.encode()
    for path in (loose, archive):
        for media, layout, encoder, primary, expected in (
            ("dvd", "opl", "retromount.logical-iso/iso", "DVD/Game.iso", {"DVD/Game.iso": data}),
            ("cd", "duckstation", "retromount.cue-bin/set", "PS1/Game/Game (Disc 1).cue",
             {"PS1/Game/Game (Disc 1).cue": cue, f"PS1/Game/{track}": data}),
        ):
            trace = inspect(path, layout, "--media", media)
            obj, = trace["objects"]
            observation = recognized(obj)
            decoder = obj["decoder_binding"]["native"]
            rendering = trace["native_bindings"][primary]
            require(decoder["operation"]["id"] == "retromount.cooked-iso/" + media and
                    rendering["operation"]["id"] == encoder, str((decoder, rendering)))
            require(all(b["generation"] > 0 and b["protocol"] == 2 for b in (decoder, rendering)), str(trace))
            print(json.dumps(dict(source=path.name, evidence=observation, decoder=decoder["operation"]["id"],
                                  decoder_generation=decoder["generation"], encoder=encoder,
                                  encoder_generation=rendering["generation"])), flush=True)
            log = check_mount(host, work, env, path, ["--presentation", layout, "--media", media], expected,
                              empty_directories=("CD",) if media == "dvd" else ())
            cleanup = "unmounted native resources leases=0 exports=0 slots=0 bytes=0 generations=0"
            require(cleanup in log, log)
            print(cleanup, flush=True)


if __name__ == "__main__":
    with TemporaryDirectory(prefix="retromount-h2-", dir="/tmp") as directory:
        run(Path(directory))
