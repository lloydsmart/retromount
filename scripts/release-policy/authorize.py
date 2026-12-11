"""Verify an annotated OpenPGP release tag against protected-main policy."""
import argparse
import os
import re
import subprocess
import tempfile
import tomllib
from pathlib import Path

PRIMARY = "02EBB31CC0032A86C2C0401A1534542E61DC82D3"
KEY = Path(__file__).with_name("maintainer.asc")


def git(*args, **kwargs):
    return subprocess.check_output(["git", *args], text=True, **kwargs).strip()


def authorize(tag, event_sha, pushed_oid, checked_commit, main, key=KEY, fingerprint=PRIMARY):
    if not re.fullmatch(r"v[0-9]+\.[0-9]+\.[0-9]+(?:-[0-9A-Za-z.-]+)?(?:\+[0-9A-Za-z.-]+)?", tag):
        raise ValueError("Invalid release tag name")
    ref = "refs/tags/" + tag
    oid = git("rev-parse", "--verify", ref)
    if git("cat-file", "-t", oid) != "tag":
        raise ValueError("Annotated tag required")
    commit = git("rev-parse", "--verify", ref + "^{commit}")
    headers = git("cat-file", "tag", oid).split("\n\n", 1)[0].splitlines()
    if headers[:3] != ["object " + commit, "type commit", "tag " + tag]:
        raise ValueError("Tag header differs from pushed tag")
    if event_sha not in {oid, commit} or pushed_oid not in {oid, commit} or checked_commit != commit:
        raise ValueError("Tag event or checked-out source differs")
    git("merge-base", "--is-ancestor", commit, main)
    if tag != "v" + tomllib.loads(git("show", commit + ":Cargo.toml"))["package"]["version"]:
        raise ValueError("Tag and package versions differ")
    with tempfile.TemporaryDirectory() as home:
        env = {**os.environ, "GNUPGHOME": home}
        subprocess.run(["gpg", "--batch", "--import", str(key)], env=env, check=True,
                       stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        result = subprocess.run(["git", "-c", "gpg.format=openpgp", "-c", "gpg.program=gpg",
                                 "verify-tag", "--raw", oid], capture_output=True, text=True, env=env, check=True)
        status = [line.split()[1:] for line in result.stderr.splitlines() if line.startswith("[GNUPG:] ")]
        valid = [fields for fields in status if fields[0] == "VALIDSIG"]
        invalid = {"BADSIG", "ERRSIG", "REVKEYSIG", "EXPKEYSIG", "EXPSIG", "KEYREVOKED", "KEYEXPIRED"}
        if len(valid) != 1 or valid[0][-1] != fingerprint or any(fields[0] in invalid for fields in status):
            raise ValueError("Release signer is invalid or unauthorised")
    return oid, commit


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    for name in ("tag", "event_sha", "pushed_oid", "checked_commit"):
        parser.add_argument(name)
    args = parser.parse_args()
    oid, commit = authorize(**vars(args), main="refs/remotes/origin/main")
    print(f"tag_oid={oid}\ncommit={commit}\nversion={args.tag[1:]}")
