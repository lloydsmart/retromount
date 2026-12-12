"""Phase 7E4. Run on Linux with /dev/fuse. Stdout is the JSON Lines evidence log."""

import argparse
import json
import os
import shutil
import signal
import subprocess
import sys
import time
import zipapp
from contextlib import contextmanager
from hashlib import sha256
from pathlib import Path
from tempfile import TemporaryDirectory, TemporaryFile

from stage_dev import PROVIDERS, ROOT, build_binary, stage
from verify_distribution import MANIFEST

FIXTURES = ROOT / "tests/fixtures/e4"
REP = "fixture.e4.two-sides"
DOCUMENT = "fixture.e4.listening-room"
RUST = "fixture.e4.rust"
PYTHON = "fixture.e4.python"
# Discovery sees the Rust bundle first. The default provider-ID tie-break favours Python.
BUNDLES = {RUST: "first-encoder", PYTHON: "second-encoder"}
OPERATIONS = {RUST: RUST + "/wrap-set", PYTHON: PYTHON + "/partition"}
DEFINITION = Path("representations/two-sides.json")
PRESENTATION = Path("presentations/listening-room.yaml")


def require(condition, message):
    if not condition:
        raise RuntimeError(message)


def record(event, **evidence):
    print(json.dumps({"event": event, **evidence}, sort_keys=True), flush=True)


def digest(path):
    result = sha256()
    with path.open("rb") as stream:
        while block := stream.read(1024 * 1024):
            result.update(block)
    return result.hexdigest()


def installed_prefix(path):
    """Use an already verified distribution. Never build or mutate this prefix."""
    prefix = Path(path).resolve()
    require(not prefix.is_relative_to(ROOT), "install the distribution outside the checkout")
    files = json.loads((prefix / MANIFEST).read_text())["files"]
    require("bin/retromount" in files, "distribution manifest lacks host")
    for name, entry in files.items():
        require(digest(prefix / name) == entry["sha256"], f"installed file changed: {name}")
    return prefix


def alive_group(pid):
    try:
        os.killpg(pid, 0)
    except ProcessLookupError:
        return False
    return True


def mount_type(mountpoint):
    # The gates create literal, space-free paths under /tmp. Avoid holding a
    # reference to the mount during unmount by reading the kernel mount table.
    for line in Path("/proc/self/mountinfo").read_text().splitlines():
        if line.split()[4] == str(mountpoint):
            return line.split(" - ")[1].split()[0]
    return None


@contextmanager
def host_process(command, cwd, env):
    # A file avoids pipe backpressure during mount readiness and teardown.
    with TemporaryFile(mode="w+") as stdout, TemporaryFile(mode="w+") as stderr:
        proc = subprocess.Popen(command, cwd=cwd, env=env, stdin=subprocess.DEVNULL,
                                stdout=stdout, stderr=stderr, start_new_session=True)
        try:
            yield proc, stdout, stderr
            require(proc.returncode is not None and not alive_group(proc.pid),
                    f"host or child survived command: process group {proc.pid}")
        finally:
            try:
                os.killpg(proc.pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
            proc.wait(timeout=5)


def contents(stream):
    stream.seek(0)
    return stream.read()


def install_bundle(work, provider_root, target, provider):
    bundle = work / provider  # Publish the complete bundle with a single rename.
    bundle.mkdir()
    if provider == RUST:
        crate = ROOT / "crates/fixture-provider"
        descriptor = json.loads((crate / "provider.json").read_text())
        metadata = descriptor["provider"]
        metadata["id"] = RUST
        for operation in metadata["operations"]:
            local_id = operation["id"].split("/")[1]
            operation["id"] = f"{RUST}/{local_id}"
            if operation["id"] == OPERATIONS[RUST]:
                signature = operation["signature"]
                signature["output"]["contract"]["id"] = REP
                (bundle / "fixture-set-signature").write_text(json.dumps(signature))
        (bundle / "fixture-id").write_text(RUST)
        (bundle / "fixture-case").write_text("serve-log")
        executable = build_binary("retromount-fixture-provider", timeout=600)
        shutil.copy2(executable, bundle / descriptor["executable"])
    else:
        source = FIXTURES / "python"
        descriptor = json.loads((source / "provider.json").read_text())
        interpreter = shutil.which("python3", path=os.defpath)
        require(interpreter, "the Python provider requires an installed system python3")
        zipapp.create_archive(source, bundle / descriptor["executable"], interpreter=interpreter,
                              filter=lambda path: str(path) in ("__main__.py", "provider.json"))
    descriptor["target"] = target
    (bundle / "provider.json").write_text(json.dumps(descriptor))
    bundle.rename(provider_root / BUNDLES[provider])


class Gate:
    def __init__(self, work, prefix=None):
        self.work = work
        if prefix is None:
            prefix = work / "stage"
            stage(prefix, timeout=600)
        self.host = prefix / "bin/retromount"
        stat = self.host.stat()
        self.identity = stat.st_dev, stat.st_ino, stat.st_mtime_ns
        self.frozen = digest(self.host)
        self.checkpoint("freeze")
        self.catalogue = work / "catalog"
        self.providers = work / "providers"
        self.mountpoint = work / "mnt"
        for directory in (self.catalogue, self.providers, self.mountpoint, work / "home"):
            directory.mkdir()
        self.env = {"HOME": str(work / "home"), "XDG_DATA_HOME": str(work / "home/data"),
                    "XDG_CONFIG_HOME": str(work / "home/config"), "PATH": os.defpath, "LC_ALL": "C"}
        for bundle in ("basic-files", "filesystem", "intake"):
            shutil.copytree(prefix / PROVIDERS / bundle, self.providers / bundle)
        self.standard = prefix / "share/retromount/catalog"
        self.roots = ["--explicit-roots-only", "--catalogue-root", self.standard,
                      "--catalogue-root", self.catalogue, "--provider-root", self.providers]
        self.source = work / "source.dat"
        self.source.write_bytes(bytes((i * 37 + (i >> 7)) % 256 for i in range(16387)))
        self.source_digest = digest(self.source)
        self.installed = []
        self.cursors = {}
        self.expected_mount = None
        self.unmount = shutil.which("fusermount3") or shutil.which("fusermount")
        require(self.unmount, "the gate requires fusermount3 or fusermount")
        record("isolation", host=str(self.host), roots=list(map(str, self.roots)),
               source_sha256=self.source_digest)

    def checkpoint(self, label):
        actual = digest(self.host)
        stat = self.host.stat()
        require(actual == self.frozen and (stat.st_dev, stat.st_ino, stat.st_mtime_ns) == self.identity,
                f"host changed at {label}: {actual}, expected {self.frozen}")
        record("digest", checkpoint=label, sha256=actual)

    def command(self, *args, error=None):
        with host_process([self.host, *args, *self.roots], self.work, self.env) as (proc, out, err):
            proc.wait(timeout=20)
            result, diagnostic = contents(out), contents(err)
            if error:
                require(proc.returncode > 0 and not result and all(s in diagnostic for s in error),
                        f"{args}: expected {error}, got {proc.returncode}, {result}, {diagnostic}")
                record("rejection", host_pid=proc.pid, diagnostic=diagnostic.strip(), stdout=result)
                return None
            require(proc.returncode == 0, f"{args}: {diagnostic}\n{result}")
            return json.loads(result)

    def new_lines(self, provider, filename):
        path = self.providers / BUNDLES[provider] / filename
        lines = path.read_text().splitlines() if path.exists() else []
        cursor = self.cursors.get(path, 0)
        self.cursors[path] = len(lines)
        return lines[cursor:]

    def processes(self, scenario, served=(), rendered=None, rollback=False):
        """Correlate actual wire activity with direct-child lifetimes for just this command."""
        observed = {}
        for provider in self.installed:
            launches = [line.split() for line in self.new_lines(provider, "launches")]
            for _, pid in launches:
                require(not Path("/proc", pid).exists(), f"{scenario}: provider PID {pid} still exists")
            served_count = sum(mode == "--serve" for mode, _ in launches)
            require(served_count == int(provider in served), f"{scenario}: unexpected serving PIDs {launches}")
            if served_count:
                require([mode for mode, _ in launches] == ["--probe", "--serve"],
                        f"{scenario}: expected one probe and serving handshake: {launches}")
            events = self.new_lines(provider, "events")
            operations = [line.split()[0].removeprefix("rendered:")
                          for line in events if line.startswith("rendered:")]
            expected = [OPERATIONS[provider]] if rendered == provider else []
            require(operations == expected, f"{scenario}: expected {expected}, saw {operations}")
            observed[provider] = {"reaped": launches, "rendered": operations}
            if rollback and provider == rendered:
                export, = [line.split()[1] for line in events if line.startswith("export ")]
                render, = [line for line in events if line.startswith("rendered:")]
                require(events.index(f"export {export}") < events.index(render)
                        < events.index(f"released-export {export}"), f"rollback event order: {events}")
                observed[provider]["rollback_events"] = events
        record("processes", scenario=scenario, providers=observed)
        self.checkpoint(scenario)

    def inventory(self):
        inventory = self.command("providers", "inventory", "--include-test")
        for roots, expected in [(inventory["roots"], {self.providers}),
                                (inventory["catalogue"]["roots"], {self.standard, self.catalogue})]:
            require({Path(r["path"]) for r in roots} == expected
                    and all(r["explicit"] and r["status"] == "searched" for r in roots),
                    f"unexpected discovery roots: {roots}")
        require(not inventory["catalogue"]["diagnostics"], f"invalid catalogue: {inventory['catalogue']['diagnostics']}")
        entries = inventory["entries"]
        require({entry["descriptor"]["provider"]["id"] for entry in entries} == set(self.installed) | {"retromount.basic", "retromount.filesystem", "retromount.intake"}
                and all(e["status"] == "eligible" and not e["operation_errors"] for e in entries),
                f"unexpected provider inventory: {entries}")
        return inventory

    def definition(self, inventory, domain, field, key, relative):
        records = [record for record in inventory["catalogue"][domain]
                   if any(v["definition"][field]["id"] == key for v in record["variants"])]
        entry, = records
        variant, = entry["variants"]
        require(entry["status"] == "available" and variant["origins"] == [str(self.catalogue / relative)]
                and variant["definition"][field] == {"id": key, "major": 1}, f"unexpected {domain}: {entry}")
        return variant["definition"]

    def install_data(self):
        inventory = self.inventory()
        self.target = inventory["target"]
        for relative in [DEFINITION, PRESENTATION]:
            destination = self.catalogue / relative
            destination.parent.mkdir()
            shutil.copyfile(FIXTURES / relative, destination)
            self.checkpoint(f"install {relative}")
        inventory = self.inventory()
        definition = self.definition(inventory, "representations", "contract", REP, DEFINITION)
        require(definition == json.loads((FIXTURES / DEFINITION).read_text()), "wrong representation in inventory")
        document = self.definition(inventory, "presentations", "document", DOCUMENT, PRESENTATION)
        record("catalogue", definition=definition, document=document["document"], executable_entries=inventory["entries"])
        self.command(*self.prepare("inspect"), "--json", error=[REP + "@1", "MissingImplementation"])
        require(set(self.providers.iterdir()) == {self.providers / "basic-files", self.providers / "filesystem", self.providers / "intake"}, "provider root changed during data-only preparation")
        self.processes("data only")

    def install(self, provider):
        if provider == RUST:
            # Development staging includes definitions for the fixture's other
            # operations. An installed product deliberately omits these.
            for name in ("inputs/synthetic-format.json", "representations/wrapped-bytes.json",
                         "representations/primary-list.json"):
                if not (self.standard / name).exists():
                    destination = self.catalogue / name
                    destination.parent.mkdir(exist_ok=True)
                    shutil.copyfile(ROOT / "crates/fixture-provider/catalog" / name, destination)
                    self.checkpoint("install " + name)
        install_bundle(self.work, self.providers, self.target, provider)
        self.installed.append(provider)
        self.checkpoint("install " + provider)
        self.definition(self.inventory(), "representations", "contract", REP, DEFINITION)
        self.processes("inventory " + provider)
        verified = self.command("providers", "verify", "--include-test")["verified"]
        bindings = [b for entry in verified for b in entry["bindings"] if b["operation"]["id"] in OPERATIONS.values()]
        require({b["provider_id"] for b in bindings} == set(self.installed)
                and all(b["protocol"] == 2 and b["generation"] > 0 for b in bindings), f"bad negotiation: {verified}")
        record("bindings", verified=[{k: b[k] for k in ("provider_id", "pid", "protocol", "generation")}
                                     | {"operation": b["operation"]["id"]} for b in bindings])
        self.processes("verify " + provider, served=self.installed)

    def prepare(self, command, *policy, document=DOCUMENT):
        args = [command, self.source]
        if command == "mount":
            args.append(self.mountpoint)
        args.extend(["--presentation", document + "@1"])
        for provider in self.installed:
            args.extend(["--enable-provider", provider])
        return [*args, *policy]

    def inspect(self, label, selected, *policy, error=None):
        trace = self.command(*self.prepare("inspect", *policy), "--json", error=error)
        if trace is not None:
            outer = trace["native_bindings"]["Library/Lists/Listen.m3u"]
            require(outer["operation"]["id"] == "retromount.basic/m3u", f"wrong outer playlist: {outer}")
            record("outer playlist", operation=outer["operation"]["id"], generation=outer["generation"])
        self.processes(label, served=[selected] if selected else [], rendered=selected)

    def mounted(self):
        return mount_type(self.mountpoint)

    @contextmanager
    def mount_process(self, command):
        try:
            with host_process(command, self.work, self.env) as process:
                yield process
        finally:
            # The host has been reaped, so it cannot race this emergency detach.
            if self.mounted():
                subprocess.run([self.unmount, "-uz", self.mountpoint], check=True, timeout=10)

    def mount(self, label, selected, *policy, fault=False):
        document = "fixture.e4.rollback" if fault else DOCUMENT
        command = [self.host, *self.prepare("mount", *policy, document=document), *self.roots]
        with self.mount_process(command) as (proc, out, err):
            deadline = time.monotonic() + 15
            while not (filesystem := self.mounted()) and proc.poll() is None:
                require(time.monotonic() < deadline, f"{label}: mount readiness timed out")
                time.sleep(0.02)
            if fault:
                require(not filesystem and proc.returncode is not None and proc.returncode > 0,
                        f"{label}: invalid set mounted or command succeeded")
                diagnostic = contents(err)
                require("input partition gap, overlap or ordering error" in diagnostic and not contents(out),
                        f"{label}: unexpected malformed-result diagnostic: {diagnostic}")
                record("atomic rejection", diagnostic=diagnostic.strip())
            else:
                if not filesystem or filesystem.split(".")[0] != "fuse":
                    raise RuntimeError(f"{label}: expected live FUSE mount, got {filesystem}: {contents(err)}")
                check = subprocess.run([sys.executable, "-I", FIXTURES / "read_mount.py", self.mountpoint,
                                        self.source, self.source_digest], cwd=self.work, env=self.env, text=True,
                                       stdout=subprocess.PIPE, timeout=15, check=True)
                result = json.loads(check.stdout)
                if self.expected_mount is None:
                    self.expected_mount = result
                require(result == self.expected_mount, f"{label}: implementations produced different outputs")
                record("mount", scenario=label, filesystem=filesystem, **result)
                subprocess.run([self.unmount, "-u", self.mountpoint], check=True, timeout=10)
                require(proc.wait(timeout=10) == 0, f"{label}: unmounted host failed: {contents(err)}")
            require(not self.mounted() and not list(self.mountpoint.iterdir()), f"{label}: namespace still published")
        record("unmounted", scenario=label, host_reaped=proc.pid, mountpoint_empty=True)
        self.processes(label, served=[selected], rendered=selected, rollback=fault)

    def run(self):
        self.install_data()
        self.install(RUST)
        self.inspect("first prepare", RUST)
        self.mount("first mount", RUST)
        self.install(PYTHON)
        prefer_rust = ("--prefer-provider", f"{REP}@1={RUST}")
        pin_python = ("--pin-operation", f"{REP}@1={OPERATIONS[PYTHON]}")
        self.inspect("two providers default", PYTHON)
        self.mount("repeat default", PYTHON)
        self.mount("prefer rust", RUST, *prefer_rust)
        self.mount("pin python over preferred rust", PYTHON, *prefer_rust, *pin_python)
        missing = PYTHON + "/unavailable"
        self.inspect("unavailable pin", None, "--pin-operation", f"{REP}@1={missing}",
                     error=["UnsatisfiedPin", REP + "@1", missing])
        rollback = Path("presentations/rollback.yaml")
        shutil.copyfile(FIXTURES / rollback, self.catalogue / rollback)
        self.checkpoint(f"install {rollback}")
        case = self.providers / BUNDLES[RUST] / "fixture-case"
        case.write_text("serve-reversed-slices")
        self.checkpoint("enable reversed-slices fault")
        self.mount("reversed partition", RUST, *prefer_rust, fault=True)
        case.write_text("serve-log")
        self.checkpoint("restore valid renderer")
        self.mount("recovery", RUST, *prefer_rust)
        self.checkpoint("complete")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--installed-prefix", type=installed_prefix,
                        help="use a verified, relocated distribution instead of staging")
    args = parser.parse_args()
    require(sys.platform == "linux", "the frozen-host gate requires Linux FUSE")
    signal.signal(signal.SIGTERM, lambda signum, _: sys.exit(128 + signum))
    with open("/dev/fuse", "rb", buffering=0):
        pass
    with TemporaryDirectory(prefix="retromount-e4-", dir="/tmp") as directory:
        workdir = Path(directory).resolve()
        require(not workdir.is_relative_to(ROOT), "the staged installation must be outside the checkout")
        Gate(workdir, args.installed_prefix).run()
