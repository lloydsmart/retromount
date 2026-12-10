"""Exercise H1 through an isolated native install and real Linux FUSE mounts."""

import json
import os
from pathlib import Path
import shutil
import subprocess
from tempfile import TemporaryDirectory
from zipfile import ZIP_DEFLATED, ZIP_STORED, ZipFile

from basic_provider_gate import check_mount
from frozen_host_gate import require
from stage_dev import PROVIDERS, stage


def install_fixture(prefix, provider, operations):
    source = prefix / PROVIDERS / "inline-fixture"
    bundle = prefix / PROVIDERS / provider
    bundle.mkdir()
    descriptor = json.loads((source / "provider.json").read_bytes())
    binary = descriptor["executable"]
    shutil.copy2(source / binary, bundle / binary)
    for op in operations:
        op["id"] = provider + "/" + op["id"].split("/")[1]
    descriptor["provider"].update(id=provider, operations=operations)
    for name, data in (("provider.json", json.dumps(descriptor)),
                       ("fixture-intake-operations", json.dumps(operations)),
                       ("fixture-case", "serve-file"), ("fixture-id", provider)):
        (bundle / name).write_text(data)
    observation(bundle, "file", "bytes")
    return bundle


def observation(bundle, identity, product):
    (bundle / "fixture-observation").write_text(json.dumps({
        "identity": {"id": "retromount." + identity, "major": 1}, "product": product,
        "strength": "hint", "observation": "staged recognition fixture",
    }))


def advertise(bundle, operations):
    path = bundle / "provider.json"
    descriptor = json.loads(path.read_bytes())
    descriptor["provider"]["operations"] = operations
    path.write_text(json.dumps(descriptor))
    (bundle / "fixture-intake-operations").write_text(json.dumps(operations))


def run(work):
    prefix = work / "prefix"
    stage(prefix, timeout=600)
    host = prefix / "bin/retromount"
    env = {"HOME": str(work), "XDG_DATA_HOME": str(work / "user"), "PATH": os.defpath,
           "RUST_LOG": "retromount::engine::mount=debug"}
    loose = work / "library"
    loose.mkdir()
    cases = {
        "Game.NES": ("file", "rom", bytes(n % 251 for n in range(8201))),
        "Raw.odd": ("file", "bytes", b"H1INPUT!sample"),
        "Manual.MD": ("text", "text", b"# Markdown\n"),
        "裸.NFO": ("text", "text", b"notes\n"),
        "Bare": ("bytes", "bytes", b"no extension"),
        "Empty.dat": ("file", "bytes", b""),
    }
    archive = work / "library.zip"
    expected = {}
    with ZipFile(archive, "w") as writer:
        for i, (name, (_, _, data)) in enumerate(cases.items()):
            (loose / name).write_bytes(data)
            writer.writestr(name, data, ZIP_DEFLATED if i % 2 else ZIP_STORED)
            expected["Bare.bin" if name == "Bare" else name] = data

    def inspect(path, *options):
        return subprocess.run([host, "inspect", path, "--presentation", "flat", "--json", *options],
                              cwd=work, env=env, capture_output=True, text=True, timeout=30)

    def rejected(path, reason, *options):
        result = inspect(path, *options)
        require(result.returncode > 0 and not result.stdout and reason in result.stderr, result.stderr)
        print(result.stderr.strip(), flush=True)

    # Isolate operations using independently negotiated fixture advertisements.
    # Retain standard coverage on the other five identities when CHD is removed.
    bundle = prefix / PROVIDERS / "intake"
    ops = json.loads((bundle / "provider.json").read_bytes())["provider"]["operations"]
    removed = work / "removed"
    bundle.rename(removed)
    raw = loose / "Raw.odd"
    rejected(raw, "incomplete standard recognition")
    recognizers = [op for op in ops if op["role"] == "identification"]
    decoders = [op for op in ops if op["role"] == "decoder"]
    generic = install_fixture(prefix, "fixture.recognition", [op for op in recognizers if not op["id"].endswith("-chd")])
    args = ["--enable-provider", "fixture.recognition", "--enable-provider", "fixture.special",
            "--enable-provider", "fixture.decoding"]
    chd = work / "invalid.chd"
    chd.write_bytes(b"broken")
    rejected(chd, 'retromount.chd', *args)
    special = install_fixture(prefix, "fixture.special", [op for op in recognizers if op["id"].endswith("-chd")])
    rejected(chd, "Disabled", *args, "--disable-provider", "fixture.special")
    rejected(raw, "MissingImplementation", *args)
    decoder = install_fixture(prefix, "fixture.decoding", decoders)
    rejected(raw, "NoEligibleImplementation", *args, "--disable-provider", "fixture.decoding")
    result = inspect(raw, *args)
    require(result.returncode == 0, result.stderr)
    binding = json.loads(result.stdout)["objects"][0]["decoder_binding"]["native"]
    require(binding["operation"]["id"] == "fixture.decoding/decode-file-bytes", str(binding))
    for name, (identity, product, _) in cases.items():
        if name in ("Empty.dat", "裸.NFO"):
            continue  # These map to an operation already exercised.
        observation(generic, identity, product)
        target = f"fixture.decoding/decode-{identity}-{product}"
        advertise(decoder, [op for op in decoders if op["id"] != target])
        rejected(loose / name, f"decoder for retromount.{identity}@1", *args)
        advertise(decoder, decoders)
        result = inspect(loose / name, *args)
        require(result.returncode == 0, result.stderr)
        obj, = json.loads(result.stdout)["objects"]
        require(obj["decoder_binding"]["native"]["operation"]["id"] == target, str(obj))
        print("restored", target, flush=True)

    ordinary = [op for op in recognizers if not op["id"].endswith("-chd")]
    for op in ordinary:
        advertise(generic, [remaining for remaining in ordinary if remaining != op])
        rejected(raw, op["signature"]["output"]["view"]["format"]["id"], *args)
    advertise(generic, ordinary)
    for fixture in (generic, special, decoder):
        fixture.rename(work / fixture.name)
    removed.rename(bundle)
    rejected(chd, "retromount.chd-decoder/disc")
    rejected(loose / "Manual.MD", "conflicts with", "--input-format", "bytes")

    for path in (loose, archive):
        result = inspect(path)
        require(result.returncode == 0, result.stderr)
        trace = json.loads(result.stdout)
        generations = set()
        print("source", trace["source_binding"]["operation"]["id"], flush=True)
        for obj in trace["objects"]:
            name = obj["object"]["name"]
            identity, product, _ = cases[name]
            recognition = obj["recognition"]
            established = recognition["identified"]
            binding = obj["decoder_binding"]["native"]
            operation = binding["operation"]["id"]
            expected_op = f"retromount.intake/decode-{identity}-{product}"
            require(established["identity"] == {"id": f"retromount.{identity}", "major": 1}
                    and obj["admission"] == "admitted" and operation == expected_op, str(obj))
            evidence = established["evidence"]
            require(any(e["source"] == f"retromount.intake/identify-{identity}" for e in evidence), str(evidence))
            require(len(recognition["bindings"]) == 6, str(recognition))
            generations.update(b["generation"] for b in [*recognition["bindings"], binding])
            target = "Bare.bin" if name == "Bare" else name
            encoder = trace["native_bindings"][target]["operation"]["id"]
            require(encoder == "retromount.basic/source-" + product, encoder)
            print(json.dumps(dict(source=name, identity=established["identity"], evidence=evidence,
                                  recognizers=[b["operation"]["id"] for b in recognition["bindings"]],
                                  decoder=operation, encoder=encoder,
                                  generation=binding["generation"], path=target), ensure_ascii=False), flush=True)
        require(len(generations) == 1, str(generations))
        retained = ("retromount-zip-provider",) if path == archive else ()
        log = check_mount(host, work, env, path, ["--presentation", "flat"], expected, retained=retained)
        cleanup = "unmounted native resources leases=0 exports=0 slots=0 bytes=0 generations=0"
        require(cleanup in log, log)
        print(path.name, "providers retained during mount", list(retained), cleanup, flush=True)


if __name__ == "__main__":
    with TemporaryDirectory(prefix="retromount-h1-", dir="/tmp") as directory:
        run(Path(directory))
