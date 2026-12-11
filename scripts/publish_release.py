"""Resume only a matching draft; publish the byte-verified set for an existing tag."""
import argparse
import hashlib
import json
import os
import subprocess
import tempfile
from pathlib import Path

from release_integrity import BUNDLES, EVIDENCE, artifacts, digest, exact, require

REPO = "lloydsmart/retromount"
API = "repos/" + REPO


def api(path, *args):
    return json.loads(subprocess.check_output(["gh", "api", API + "/" + path, *args]))


def pages(path):
    return [item for page in api(path, "--paginate", "--slurp") for item in page]


def tag_check(tag, oid, commit):
    obj = api("git/ref/tags/" + tag)["object"]
    require(obj["type"] == "tag" and obj["sha"] == oid, "Authorised tag has changed")
    target = api("git/tags/" + oid)["object"]
    require(target["type"] == "commit" and target["sha"] == commit, "Tag target differs")


def remote_assets(release_id, directory, names):
    seen = set()
    for asset in pages(f"releases/{release_id}/assets"):
        name = asset["name"]
        require(name in names and name not in seen and asset["state"] == "uploaded", "Unexpected draft asset")
        expected = digest(directory / name)
        require(asset["size"] == (directory / name).stat().st_size and asset["digest"] == "sha256:" + expected,
                f"Conflicting draft asset: {name}")
        with tempfile.TemporaryFile() as data:
            subprocess.run(["gh", "api", f"{API}/releases/assets/{asset['id']}", "-H",
                            "Accept: application/octet-stream"], stdout=data, check=True)
            data.seek(0)
            require(hashlib.file_digest(data, "sha256").hexdigest() == expected, f"Downloaded asset differs: {name}")
        seen.add(name)
    return seen


def release_notes(version, oid, commit, run_id):
    tag = "v" + version
    _, _, source, sbom = artifacts(version)
    readme = f"https://github.com/{REPO}/blob/{commit}/README.md"
    download = f"https://github.com/{REPO}/releases/download/{tag}"
    return (
        f"Signed release {tag}.\n\n"
        f"[Authenticate the signed `SHA256SUMS` manifest]({readme}#authenticate-a-linux-release) "
        "using `SHA256SUMS.sigstore.json`, then check each download against the manifest.\n\n"
        f"Download the [corresponding source archive `{source}`]({download}/{source}), "
        "verify its checksum and extract it. "
        f"[Rebuild the binaries from the matching source]({readme}#obtain-and-rebuild-the-corresponding-source) "
        "with the included packaging script and pinned Rust toolchain.\n\n"
        f"[Verify the SBOM (`{sbom}`) and build provenance]({readme}#verify-the-sbom-and-build-provenance) "
        "with the release attestation bundles.\n\n"
        f"<!-- retromount {oid} {commit} run {run_id} -->"
    )


def publish(directory, version, oid, commit, run_id):
    names = {*artifacts(version), "SHA256SUMS", EVIDENCE, *BUNDLES}
    exact(directory, names)
    tag = "v" + version
    body = release_notes(version, oid, commit, run_id)
    tag_check(tag, oid, commit)
    matches = [r for r in pages("releases") if r["tag_name"] == tag]
    require(len(matches) <= 1, "Ambiguous releases for tag")
    if matches:
        release = matches[0]
    else:
        subprocess.run(["gh", "release", "create", tag, "--repo", REPO, "--draft", "--verify-tag",
                        "--target", commit, "--title", tag, "--notes", body], check=True)
        release, = [r for r in pages("releases") if r["tag_name"] == tag]
    release_id = release["id"]

    def check_draft():
        item = api(f"releases/{release_id}")
        require(item["draft"] and item["tag_name"] == tag and item["target_commitish"] == commit
                and item["body"] == body, "Existing release is published or belongs to a different transaction")

    check_draft()
    attached = remote_assets(release_id, directory, names)
    for name in sorted(names - attached):
        subprocess.run(["gh", "release", "upload", tag, str(directory / name), "--repo", REPO], check=True)
    check_draft()
    require(remote_assets(release_id, directory, names) == names, "Incomplete remote asset set")
    tag_check(tag, oid, commit)
    result = api(f"releases/{release_id}", "--method", "PATCH", "-F", "draft=false")
    require(not result["draft"] and result["immutable"] and result["tag_name"] == tag,
            "Published release did not report the expected immutable state")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("directory", type=Path)
    for field in ("version", "oid", "commit"):
        parser.add_argument(field)
    publish(**vars(parser.parse_args()), run_id=os.environ["GITHUB_RUN_ID"])
