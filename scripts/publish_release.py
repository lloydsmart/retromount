"""Resume only a matching draft; publish the byte-verified set for an existing tag."""
import argparse
import hashlib
import json
import os
import subprocess
import tempfile
from pathlib import Path
from urllib.parse import quote

from release_integrity import BUNDLES, EVIDENCE, artifacts, digest, exact, require

REPO = "lloydsmart/retromount"
API = "repos/" + REPO


def api(path, *args):
    return json.loads(subprocess.check_output(["gh", "api", API + "/" + path, *args]))


def pages(path):
    result = api(path, "--paginate", "--slurp")
    require(isinstance(result, list) and result and all(isinstance(page, list) for page in result)
            and all(isinstance(item, dict) for page in result for item in page),
            f"Invalid paginated response for {path}")
    return [item for page in result for item in page]


def numeric_id(item):
    value = item.get("id") if isinstance(item, dict) else None
    require(type(value) is int and value > 0, "Missing or invalid GitHub ID")
    return value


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
            subprocess.run(["gh", "api", f"{API}/releases/assets/{numeric_id(asset)}", "-H",
                            "Accept: application/octet-stream"], stdout=data, check=True)
            data.seek(0)
            require(hashlib.file_digest(data, "sha256").hexdigest() == expected, f"Downloaded asset differs: {name}")
        seen.add(name)
    return seen


def upload(release_id, path):
    # Keep the write bound to the verified draft, without resolving the tag again.
    url = f"https://uploads.github.com/{API}/releases/{release_id}/assets?name={quote(path.name)}"
    asset = json.loads(subprocess.check_output(["gh", "api", url, "--method", "POST", "-H",
                                               "Content-Type: application/octet-stream", "--input", str(path)]))
    numeric_id(asset)
    require(asset["name"] == path.name and asset["state"] == "uploaded", "Unexpected upload response")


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
    releases = pages("releases")
    require(all(isinstance(r.get("tag_name"), str) and r["tag_name"] for r in releases), "Invalid release list")
    matches = [r for r in releases if r["tag_name"] == tag]
    require(len(matches) <= 1, "Ambiguous releases for tag")
    if matches:
        release = matches[0]
    else:
        # Recheck immediately before creation. Never retry a POST with an uncertain outcome.
        tag_check(tag, oid, commit)
        release = api("releases", "--method", "POST", "-f", "tag_name=" + tag,
                      "-f", "target_commitish=" + commit, "-f", "name=" + tag,
                      "-f", "body=" + body, "-F", "draft=true")
    release_id = numeric_id(release)

    def check_draft(item):
        require(numeric_id(item) == release_id and item.get("draft") is True and item.get("tag_name") == tag
                and item.get("target_commitish") == commit and item.get("body") == body,
                "Existing release is published or belongs to a different transaction")

    check_draft(release)
    check_draft(api(f"releases/{release_id}"))
    attached = remote_assets(release_id, directory, names)
    for name in sorted(names - attached):
        upload(release_id, directory / name)
    require(remote_assets(release_id, directory, names) == names, "Incomplete remote asset set")
    check_draft(api(f"releases/{release_id}"))
    tag_check(tag, oid, commit)
    result = api(f"releases/{release_id}", "--method", "PATCH", "-F", "draft=false")
    require(numeric_id(result) == release_id and result["draft"] is False and result["immutable"] is True
            and result["tag_name"] == tag,
            "Published release did not report the expected immutable state")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("directory", type=Path)
    for field in ("version", "oid", "commit"):
        parser.add_argument(field)
    publish(**vars(parser.parse_args()), run_id=os.environ["GITHUB_RUN_ID"])
