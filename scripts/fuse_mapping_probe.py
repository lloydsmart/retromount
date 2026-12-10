"""Isolated read-only mmap probe used by the H4 Linux gate."""
import errno
import hashlib
import mmap
import os
import resource
import signal
import sys


def run(path, mode, digest, negotiated, decoder=None):
    resource.setrlimit(resource.RLIMIT_CORE, (0, 0))
    flag = {"private": mmap.MAP_PRIVATE, "shared": mmap.MAP_SHARED}[mode]
    with open(path, "rb", buffering=0) as f:
        try:
            view = mmap.mmap(f.fileno(), 0, flags=flag, prot=mmap.PROT_READ)
        except OSError as err:
            if negotiated == "false" and err.errno == errno.ENODEV:
                print(f"unsupported MAP_{mode.upper()} ENODEV")
                sys.exit(77)
            raise
        with view:
            if decoder is None:
                if hashlib.sha256(view).hexdigest() != digest:
                    raise ValueError("mapped bytes differ")
                print(f"MAP_{mode.upper()} matched {len(view)} bytes")
                return
            # Only the first byte is deliberately touched before failure. Kernel
            # fault-around or read-ahead may also populate other mapped pages.
            first = view[0]
            os.kill(int(decoder), signal.SIGKILL)
            print("decoder killed", flush=True)
            resident = view[0]
            print("resident byte", resident, flush=True)
            if resident != first:
                raise ValueError("changed resident byte")
            print("accessing last byte", flush=True)
            print("distant byte", view[-1], flush=True)


if __name__ == "__main__":
    run(*sys.argv[1:])
