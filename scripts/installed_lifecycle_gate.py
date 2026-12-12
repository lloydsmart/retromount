"""Exercise a relocated Linux distribution on real FUSE. Emit monotonic JSON Lines evidence."""

import argparse
import errno
import os
import re
import select
import shutil
import signal
import subprocess
import sys
import time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from tempfile import TemporaryDirectory
from zipfile import ZIP_DEFLATED, ZIP_STORED, ZipFile

from basic_provider_gate import log_text
from frozen_host_gate import (
    digest,
    host_process,
    installed_prefix,
    mount_type,
    record,
    require,
)
from stage_dev import PROVIDERS

ZERO = "unmounted native resources leases=0 exports=0 slots=0 bytes=0 generations=0"
REPLAY = bytes(range(251)) * 560
STORED = REPLAY[::-1]


def expect_eio(operation):
    try:
        operation()
    except OSError as error:
        require(error.errno == errno.EIO, str(error))
    else:
        raise AssertionError("expected dependent access to fail with EIO")


def compare(stream, data, offset, count):
    actual = os.pread(stream.fileno(), count, offset)
    require(actual == data[offset:offset + count], f"{stream.name}: mismatch at {offset}")
    return len(actual)


def children(pid):
    result = set()
    for path in Path(f"/proc/{pid}/task").glob("*/children"):
        try:
            result.update(map(int, path.read_text().split()))
        except FileNotFoundError:
            pass  # A preparation worker exited during enumeration.
    return result


def exited(fd):
    return bool(select.select([fd], [], [], 0)[0])


def observe_exit(proc, provider, pid, mount, helper, err, event):
    """Independently sample detach, helper exit, child exit/reap, counters and host exit."""
    start = time.monotonic()
    event("unmount", provider_already_exited=exited(provider))
    unmount = subprocess.Popen([helper, "-u", mount])
    seen = set()
    deadline = start + 10
    try:
        while True:
            # Take a complete sample after waitpid to avoid missing the final log write.
            finished = proc.poll() is not None and unmount.poll() is not None
            for name, check in (
                ("helper_exit", lambda: unmount.poll() is not None),
                ("detached", lambda: not mount_type(mount)),
                ("provider_exit", lambda: exited(provider)),
                ("provider_reaped", lambda: not Path(f"/proc/{pid}").exists()),
                ("settled", lambda: ZERO in log_text(err)),
                ("host_exit", lambda: proc.poll() is not None),
            ):
                if name not in seen and check():
                    seen.add(name)
                    if name == "helper_exit":
                        deadline = time.monotonic() + 10
                    event(name, elapsed_ms=(time.monotonic() - start) * 1000)
            if "helper_exit" in seen:
                require(unmount.returncode == 0, f"unmount returned {unmount.returncode}")
                if finished:
                    break
            require(time.monotonic() < deadline, f"teardown timeout, observed {seen}")
            time.sleep(.0005)
    finally:
        if unmount.poll() is None:
            unmount.kill()
            unmount.wait()
    require(proc.returncode == 0 and len(seen) == 6, f"exit {proc.returncode}, observed {seen}")
    require(not list(mount.iterdir()), "mountpoint not empty after unmount")


def exercise(mount, proc, pid, provider, scenario, event):
    replay, stored = mount / "Replay.nes", mount / "Stored.nes"
    require(set(mount.iterdir()) == {replay, stored}, "unexpected mounted files")
    with replay.open("rb", buffering=0) as last, stored.open("rb", buffering=0) as local:
        with replay.open("rb", buffering=0) as first:
            require(first.read() == REPLAY and local.read() == STORED, "full file mismatch")
            event("full_match", replay=len(REPLAY), stored=len(STORED))
            with ThreadPoolExecutor(max_workers=2) as pool:
                a = pool.submit(compare, first, REPLAY, 4093, 4111)
                b = pool.submit(compare, last, REPLAY, 4103, 4127)
                event("overlap", first=a.result(), last=b.result())
        event("first_closed")
        if scenario == "idle":
            time.sleep(2.25)
        for offset in (4093, 65531, len(REPLAY) - 5, len(REPLAY)):
            event("survivor", offset=offset, matched=compare(last, REPLAY, offset, 37))
        require(not exited(provider) and children(proc.pid) == {pid}, "lost retained ZIP generation")
        if scenario == "kill":
            signal.pidfd_send_signal(provider, signal.SIGKILL)
            event("kill")
        elif scenario in ("cancel", "hang", "drain"):
            # Hold a real read over the application deadline. Resume only the late-settlement case.
            signal.pidfd_send_signal(provider, signal.SIGSTOP)
            event("stopped")
            expect_eio(lambda: os.pread(last.fileno(), 71, 23))
            event("caller_eio")
            if scenario == "drain":
                # Close and unmount while the cancelled worker still owns the lease.
                require(not exited(provider), "missed pending cancellation")
                last.close()
                event("last_closed")
                return
            if scenario == "cancel":
                signal.pidfd_send_signal(provider, signal.SIGCONT)
                event("resumed")
                with replay.open("rb", buffering=0) as other:
                    compare(other, REPLAY, 7999, 39)
                event("after_settlement", matched=compare(last, REPLAY, 9011, 117))
        if scenario in ("kill", "hang"):
            require(select.select([provider], [], [], 3)[0], "failed provider survived")
            event("failed_provider_exit")
            expect_eio(lambda: os.pread(last.fileno(), 71, 9))
            expect_eio(lambda: replay.open("rb").close())
            require(not children(proc.pid), "unexpected replacement or unreaped child")
            event("isolated", stored=compare(local, STORED, 0, len(STORED)))
        else:
            require(not exited(provider), "provider lost while last reader held")
    event("last_closed")
    if scenario not in ("kill", "hang"):
        # The published path still owns the export even with no descriptors.
        with replay.open("rb", buffering=0) as reopened:
            event("reopen", matched=compare(reopened, REPLAY, 65533, 113))
        require(not exited(provider) and children(proc.pid) == {pid}, "generation replaced")


def interrupt_preparation(proc, mount, executable, event):
    deadline = time.monotonic() + 15
    # Wait until the archive is enumerated and intake has started. No FUSE publication yet.
    while proc.poll() is None and time.monotonic() < deadline:
        require(not mount_type(mount), "published before preparation fault")
        running = {}
        for pid in children(proc.pid):
            directory = Path(f"/proc/{pid}")
            try:
                if b"--serve" in (directory / "cmdline").read_bytes().split(b"\0"):
                    running[(directory / "exe").resolve(strict=True)] = pid
            except (FileNotFoundError, ProcessLookupError):
                continue
        if executable in running and any(p.name == "retromount-intake-provider" for p in running):
            pid = running[executable]
            target = os.pidfd_open(pid)
            try:
                require(pid in children(proc.pid), "preparation provider no longer owned")
                signal.pidfd_send_signal(target, signal.SIGKILL)
            finally:
                os.close(target)
            event("preparation_kill", pid=pid)
            return
        time.sleep(.001)
    raise AssertionError("missed serving process during preparation")


def cycle(prefix, work, archive, helper, scenario, number):
    home = work / f"home-{number}"
    home.mkdir()
    env = {"HOME": str(home), "PATH": os.defpath, "XDG_DATA_HOME": str(home / "data"),
           "XDG_CACHE_HOME": str(home / "cache"), "XDG_CONFIG_HOME": str(home / "config"),
           "RUST_LOG": "retromount::engine::mount=debug,retromount::mount::fuse_fs=warn"}
    mount = work / "mnt"
    host = prefix / "bin/retromount"
    providers = prefix / PROVIDERS
    executable = providers / "zip/retromount-zip-provider"
    cmd = [host, "mount", archive, mount, "--presentation", "flat", "--explicit-roots-only",
           "--catalogue-root", prefix / "share/retromount/catalog", "--provider-root", providers]

    def event(name, **extra):
        record(name, ns=time.monotonic_ns(), cycle=number, scenario=scenario, **extra)

    event("start", command=list(map(str, cmd)), env=env)
    try:
        with host_process(cmd, work, env) as (proc, out, err):
            event("host", pid=proc.pid)
            try:
                if scenario == "prepare":
                    interrupt_preparation(proc, mount, executable, event)
                    require(proc.wait(timeout=10) > 0 and not log_text(out) and "Error:" in log_text(err)
                            and not mount_type(mount) and not list(mount.iterdir()), "partial publication")
                    event("rejected", exit=proc.returncode)
                else:
                    deadline = time.monotonic() + 15
                    while not mount_type(mount) or len(children(proc.pid)) != 1:
                        require(proc.poll() is None and time.monotonic() < deadline, "mount failed")
                        time.sleep(.002)
                    require(mount_type(mount).startswith("fuse"), "expected FUSE mount")
                    pid, = children(proc.pid)
                    require(Path(f"/proc/{pid}/exe").resolve() == executable, "unexpected retained child")
                    binding = re.search(r"mount source retromount\.zip/namespace generation=(\d+) pid=(\d+)",
                                        log_text(err))
                    require(binding and int(binding[2]) == pid, "ZIP generation mismatch")
                    event("ready", pid=pid, generation=int(binding[1]), device=mount.stat().st_dev)
                    fd = os.pidfd_open(pid)
                    try:
                        exercise(mount, proc, pid, fd, scenario, event)
                        if scenario in ("cancel", "hang", "drain"):
                            require("native operation cancelled or expired" in log_text(err),
                                    "read failed without a cancellation diagnostic")
                        observe_exit(proc, fd, pid, mount, helper, err, event)
                    finally:
                        os.close(fd)
            finally:
                event("diagnostics", stderr=log_text(err), exit=proc.poll())
    finally:
        if mount_type(mount):
            subprocess.run([helper, "-uz", mount], timeout=10, check=True)
    event("complete", sha256=digest(host))


def run(prefix, rounds):
    helper = shutil.which("fusermount3") or shutil.which("fusermount")
    require(helper and sys.platform == "linux" and rounds > 0, "positive rounds and Linux FUSE required")
    with open("/dev/fuse", "rb", buffering=0):
        pass
    host = prefix / "bin/retromount"
    frozen = digest(host)
    with TemporaryDirectory(prefix="retromount-i2-", dir="/tmp") as name:
        work = Path(name)
        (work / "mnt").mkdir()
        archive = work / "mixed.zip"
        with ZipFile(archive, "w") as writer:
            writer.writestr("Replay.nes", REPLAY, ZIP_DEFLATED)
            writer.writestr("Stored.nes", STORED, ZIP_STORED)
        scenarios = ["normal"] * rounds + ["idle", "prepare", "recovery", "kill", "recovery",
                                           "cancel", "hang", "drain", "recovery"]
        for number, scenario in enumerate(scenarios):
            cycle(prefix, work, archive, helper, scenario, number)
            require(digest(host) == frozen, "installed host changed")
    installed_prefix(prefix)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("prefix", type=installed_prefix)
    parser.add_argument("--rounds", type=int, default=20)
    args = parser.parse_args()
    signal.signal(signal.SIGTERM, lambda signum, _: sys.exit(128 + signum))
    run(args.prefix, args.rounds)
