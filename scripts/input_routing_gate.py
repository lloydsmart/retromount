"""Install input contracts and independent operations after freezing a staged Linux host."""

import copy
import json
import os
from pathlib import Path
import shutil
import subprocess
from tempfile import TemporaryDirectory

from basic_provider_gate import check_mount
from frozen_host_gate import digest, record, require
from intake_gate import advertise, install_fixture
from optical_parity_gate import sector
from stage_dev import PROVIDERS, stage

DISC = {"id": "audit.cooked", "major": 1}
ARCHIVE = {"id": "audit.container", "major": 1}
PEER = "audit.peer"
RECOGNIZER = "audit.recognizer"


def write(path, value):
    path.write_text(json.dumps(value), encoding="utf-8")


def run(work):
    prefix = work / "prefix"
    stage(prefix, timeout=600)
    host = prefix / "bin/retromount"
    frozen = digest(host)
    record("before installation", sha256=frozen)
    providers = prefix / PROVIDERS
    catalogue = work / "catalogue"
    shutil.copytree(prefix / "share/retromount/catalog", catalogue)
    roots = ["--explicit-roots-only", "--provider-root", providers, "--catalogue-root", catalogue]
    enabled = ["--enable-provider", RECOGNIZER, "--enable-provider", PEER]
    env = {"HOME": str(work), "PATH": os.defpath, "RUST_LOG": "retromount=info"}

    def command(*args, failure=()):
        proc = subprocess.run([host, *args], cwd=work, env=env, capture_output=True,
                              text=True, timeout=30)
        if failure:
            require(proc.returncode and not proc.stdout and all(s in proc.stderr for s in failure),
                    f"{args}: expected {failure}, got {proc.stderr}")
            record("rejection", required=failure)
        else:
            require(proc.returncode == 0, proc.stderr)
        return proc

    def inspect(path, layout, *args, failure=()):
        result = command("inspect", path, "--json", "--presentation", layout,
                         *roots, *enabled, *args, failure=failure)
        if not failure:
            return json.loads(result.stdout)

    def operation(bundle, name, local_id):
        ops = json.loads((providers / bundle / "provider.json").read_bytes())["provider"]["operations"]
        op = next(op for op in ops if op["id"].endswith("/" + name))
        op["id"] = f"{PEER}/{local_id}"
        return op

    definition = catalogue / "inputs/audit.json"
    optical = dict(schema_version=1, contract=DISC, name="Independent disc", default_product=None)
    write(definition, optical)
    container = dict(schema_version=1, contract=ARCHIVE, name="Independent archive", extension="h5arc")
    write(catalogue / "containers/audit.json", container)
    for path in (catalogue / "intake-profiles").glob("*.json"):
        profile = json.loads(path.read_bytes())
        profile["formats"].append(DISC)
        write(path, profile)

    recognize = operation("intake", "identify-file", "recognize")
    recognize["signature"]["output"]["view"]["format"] = DISC
    identifier = install_fixture(prefix, RECOGNIZER, [recognize])
    (identifier / "fixture-case").write_text("serve-log")
    standard = operation("cooked-iso", "cd", "standard-cd")
    cooked = operation("cooked-iso", "cd", "new-cd")
    basic = operation("intake", "decode-file-bytes", "bytes")
    scoped = operation("cue-decoder", "cd", "tracks")
    for op in [cooked, basic, scoped]:
        op["signature"]["input"]["format"] = DISC
    archive = operation("zip", "namespace", "members")
    archive["signature"]["input"]["contract"] = ARCHIVE
    operations = [standard, cooked, basic, archive]
    peer = install_fixture(prefix, PEER, operations)
    (peer / "fixture-case").write_text("serve-log")
    write(peer / "fixture-container-signature", archive["signature"])

    control = work / "control.iso"
    control.write_bytes(bytes(2048))
    disc = work / "Game.h5disc"
    data = b"H1INPUT!" + bytes(range(255)) * 8
    disc.write_bytes(data)
    library = work / "library"
    library.mkdir()
    selected = library / "input.H5ARC"
    payload = b"Example test payload"
    selected.write_bytes(payload)
    cd = ["--media", "cd"]
    disc_pin = ["--pin-decoder", f"{DISC['id']}={cooked['id']}"]
    arc_pin = ["--pin-container", archive["id"]]

    for path, identity, decoder in [(control, "iso", standard), (disc, DISC["id"], cooked)]:
        result = inspect(path, "opl", *cd, "--pin-decoder", f"{identity}={decoder['id']}")
        obj, = result["objects"]
        require(obj["decoder_binding"]["native"]["operation"]["id"] == decoder["id"]
                and list(result["native_bindings"]) == ["CD/Independent.iso"], str(obj))
        record("decoder", source=path.name, identity=obj["recognition"]["identified"]["identity"],
               operation=decoder["id"])
    result = inspect(selected, "flat", *arc_pin)
    member, = result["objects"]
    require(result["source_binding"]["operation"]["id"] == archive["id"]
            and member["object"]["origin"]["ContainerEntry"]["contract"] == ARCHIVE
            and list(result["native_bindings"]) == ["sample.txt"], str(member))
    record("container", operation=archive["id"], member=member["object"]["source"])
    # Only a selected file expands. The same file inside a directory stays an object.
    require(list(inspect(library, "flat")["native_bindings"]) == [selected.name], "directory expanded")

    for path, layout, pins, policy, expected, retained in [
        (disc, "opl", [*cd, *disc_pin], {"decoder_pins": {DISC["id"]: cooked["id"]}},
         {"CD/Independent.iso": data}, []),
        (selected, "flat", arc_pin, {"container_pin": archive["id"]},
         {"sample.txt": payload}, ["retromount-fixture-provider"]),
    ]:
        options = ["--presentation", layout, *roots, *enabled, *pins]
        tree = command("phase3-preview", path, *options).stdout
        report = command("inspect", path, *options).stdout
        require(report.split("Output VFS:\n")[1] == tree, report)
        config = work / "view.yaml"
        write(config, [dict(name="independent", presentation=layout, source=str(path), mount="mnt",
                            media="cd", provider_roots=[str(providers)], catalogue_roots=[str(catalogue)],
                            explicit_roots_only=True, provider_policy=dict(
                                enabled={PEER: True, RECOGNIZER: True}, **policy))])
        log = command("--config", config).stderr
        logged = [line.split("  VFS ", 1)[1] for line in log.splitlines() if "  VFS " in line]
        require(logged == tree.splitlines(), log)
        check_mount(host, work, env, path, options, expected, retained=retained,
                    empty_directories=["DVD"] if layout == "opl" else [])

    # A media-less request checks the pin against static signatures without probing the decoder.
    for restricted in (False, True):
        write(definition, dict(optical, optical_product="cooked_disc") if restricted else optical)
        launches = (peer / "launches").read_bytes()
        for context in ([], ["--input-format", DISC["id"]]):
            for pin in ([], disc_pin):
                if context:
                    inspect(disc, "flat", *context, *pin, failure=["requires explicit media"])
                else:
                    obj, = inspect(disc, "flat", *pin)["objects"]
                    require(obj["admission"] == "requires_media", str(obj))
            for wrong in (basic["id"], f"{PEER}/missing"):
                inspect(disc, "flat", *context, "--pin-decoder", f"{DISC['id']}={wrong}",
                        failure=["UnsatisfiedPin"])
        require((peer / "launches").read_bytes() == launches, "missing media launched the decoder")
        for context in ([], ["--input-format", DISC["id"]]):
            trace = inspect(disc, "opl", *context, *cd, *disc_pin)
            require(list(trace["native_bindings"]) == ["CD/Independent.iso"], "compatible CD pin")
            inspect(disc, "opl", *context, "--media", "dvd", *disc_pin, failure=["UnsatisfiedPin"])
    write(definition, optical)

    # An unrestricted definition may offer both cooked and track decoding. A
    # strict pin can rule out the track operation without probing its provider.
    advertise(peer, [*operations, scoped])
    launches = (peer / "launches").read_bytes()
    obj, = inspect(disc, "flat", *disc_pin)["objects"]
    require(obj["admission"] == "requires_media", str(obj))
    inspect(disc, "flat", "--pin-decoder", f"{DISC['id']}={basic['id']}", failure=["UnsatisfiedPin"])
    require((peer / "launches").read_bytes() == launches, "probed a pin-excluded optical operation")
    advertise(peer, operations)

    inspect(selected, "flat", "--pin-container", "retromount.zip/namespace", failure=["UnsatisfiedPin"])
    inspect(disc, "opl", *cd, "--disable-provider", PEER, failure=["NoEligibleImplementation"])
    inspect(selected, "flat", "--disable-provider", PEER, failure=["NoEligibleImplementation"])

    for field in ["semantic_major", "input major"]:
        incompatible = copy.deepcopy(operations)
        for op in incompatible:
            sig = op["signature"]
            if field == "semantic_major":
                sig["semantic_major"] = 2
            elif op["role"] == "container":
                sig["input"]["contract"]["major"] = 2
            else:
                sig["input"]["format"]["major"] = 2
        advertise(peer, incompatible)
        reason = "semantic" if field == "semantic_major" else "ContractMajor"
        inspect(disc, "opl", *cd, *disc_pin, failure=["UnsatisfiedPin", reason])
        inspect(selected, "flat", *arc_pin, failure=["UnsatisfiedPin", reason])

    advertise(peer, [basic])
    inspect(disc, "opl", *cd, failure=["MissingImplementation", DISC["id"]])
    inspect(selected, "flat", failure=["MissingImplementation", ARCHIVE["id"]])
    advertise(peer, operations)
    (peer / "fixture-case").write_text("serve-reply-cooked")
    write(peer / "cooked-reply", {"result": "decoded_original", "product": "bytes", "id": "bad",
                                 "backing": {"offer": 0, "offset": 0, "length": len(data), "mode": "random_access"}})
    inspect(disc, "opl", *cd, *disc_pin, failure=[cooked["id"], DISC["id"]])
    (peer / "fixture-case").write_text("serve-log")

    # Older definitions may explicitly admit a basic alternative for general intake.
    write(definition, dict(optical, alternate_products=["bytes"]))
    (identifier / "fixture-case").write_text("serve-file")
    write(identifier / "fixture-observation", dict(identity=DISC, product="bytes", strength="structural",
                                                  observation="explicit byte alternative"))
    result = inspect(disc, "flat")
    require(result["objects"][0]["decoder_binding"]["native"]["operation"]["id"] == basic["id"], "byte alternative")
    inspect(disc, "opl", failure=["cannot satisfy the required logical disc view", DISC["id"]])
    (identifier / "fixture-case").write_text("serve-log")

    # This identity now explicitly requires tracks. Preserve its SBI and reject its ISO projection.
    write(definition, dict(optical, optical_product="decoded_cd"))
    advertise(peer, [*operations, scoped])
    track = sector(0, "MODE1_RAW") + sector(1, "MODE1_RAW")
    sbi = b"SBI\0\x00\x02\x00\x01abcdefghij"
    (work / "track.bin").write_bytes(track)
    (work / "Game.sbi").write_bytes(sbi)
    inspect(disc, "opl", *cd, *disc_pin, failure=["UnsatisfiedPin"])
    inspect(disc, "opl", failure=[scoped["id"], "ISO cannot preserve SBI"])
    trace = inspect(disc, "duckstation")
    require(trace["objects"][0]["decoder_binding"]["native"]["operation"]["id"] == scoped["id"]
            and any(path.endswith(".cue") for path in trace["native_bindings"]), "missing track set")

    stem = "Independent (Disc 1)"
    base = "PS1/Independent/" + stem
    sheet = (f'FILE "{stem} (Track 01).bin" BINARY\n'
             '  TRACK 01 MODE1/2352\n    INDEX 01 00:00:00\n').encode()
    check_mount(host, work, env, disc, ["--presentation", "duckstation", *roots, *enabled],
                {base + ".cue": sheet, base + " (Track 01).bin": track, base + ".sbi": sbi})

    # A hash in the native archive name is display provenance. Only the member
    # supplies the logical ROM path, including when a companion is consumed.
    nested = library / "library#ps2-pack.h5arc"
    members = {
        "Root.rom": b"root",
        "discs/Game.cue": b'FILE "../tracks/track.bin" BINARY\n TRACK 01 MODE1/2048\n INDEX 01 00:00:00\n',
        "snes/Level#1.rom": b"nested",
        "tracks/track.bin": bytes(2048),
    }
    rows = []
    with nested.open("wb") as stream:
        for index, (name, content) in enumerate(members.items()):
            rows.append(dict(id=index, decoded=name, key=name, length=len(content),
                             mode="random_access", dependency=0,
                             backing=dict(kind="slice", offset=stream.tell())))
            stream.write(content)
    write(peer / "fixture-members", rows)
    (peer / "fixture-case").write_text("serve-members")
    trace = inspect(nested, "flat", *arc_pin)
    games = [item["Game"] for item in trace["normalized"]]
    require({g["title"]: g["platform"] for g in games} ==
            {"Root": "Unknown", "Level#1": "Snes", "Game": "Unknown"}, str(games))
    disc_game = next(g for g in games if g["title"] == "Game")
    objects = {obj["object"]["name"]: obj["object"] for obj in trace["objects"]}
    require(disc_game["consumed_sources"] == [objects["tracks/track.bin"]["source"]], str(disc_game))
    for name, obj in objects.items():
        require(obj["origin"]["ContainerEntry"] ==
                dict(contract=ARCHIVE, archive_path=str(nested), entry_name=name)
                and obj["source"] == f"{ARCHIVE['id']}@1:{nested}#{name}", str(obj))
    (peer / "fixture-case").write_text("serve-log")

    duplicate = catalogue / "containers/another.json"
    write(duplicate, container)
    require(list(inspect(selected, "flat")["native_bindings"]) == ["sample.txt"], "equivalent definition")
    write(duplicate, dict(container, extension="other"))
    inspect(selected, "flat", failure=["Conflict", ARCHIVE["id"]])
    write(duplicate, dict(container, contract={"id": "audit.another", "major": 1}, extension="H5ARC"))
    inspect(selected, "flat", failure=["ambiguous container extension", "audit.another@1, audit.container@1"])

    final = digest(host)
    require(final == frozen, "host changed during registration gate")
    record("after installation and live reads", sha256=final)


if __name__ == "__main__":
    with TemporaryDirectory(prefix="retromount-h52-gate-") as directory:
        run(Path(directory))
