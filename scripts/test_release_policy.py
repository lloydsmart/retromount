"""Release-policy controls using only disposable repositories, keys and draft fixtures."""
import contextlib
import importlib.util
import json
import os
import re
import shutil
import subprocess
import tarfile
import tempfile
import unittest
import uuid
from pathlib import Path
from unittest.mock import call, patch

import publish_release as publication
from distribution_sbom import sbom_serial
from release_integrity import (
    BUNDLES,
    DEFINITIONS,
    EVIDENCE,
    TOOL_INPUTS,
    artifacts,
    checksums,
    committed_inputs,
    digest,
    exact,
    inventory,
    validate,
    workspace_digest,
)
from verify_distribution import MANIFEST

ROOT = Path(__file__).resolve().parents[1]
spec = importlib.util.spec_from_file_location("authorize", ROOT / "scripts/release-policy/authorize.py")
auth = importlib.util.module_from_spec(spec)
spec.loader.exec_module(auth)


def command(*args):
    return subprocess.check_output(args, text=True, stderr=subprocess.PIPE).strip()


class SbomSerial(unittest.TestCase):
    def test_content_identity(self):
        initial = {"version": 1, "metadata": {"name": "example", "version": "1"}}
        serial = sbom_serial(initial)
        parsed = uuid.UUID(serial)
        self.assertEqual(parsed.version, 5)
        self.assertEqual(parsed.urn, serial)
        self.assertEqual(sbom_serial({"metadata": {"version": "1", "name": "example"},
                                      "serialNumber": "old", "version": 1}), serial)
        initial["metadata"]["version"] = "2"
        self.assertNotEqual(sbom_serial(initial), serial)


class TagPolicy(unittest.TestCase):
    def test_signed_policy(self):
        with tempfile.TemporaryDirectory() as temp, contextlib.chdir(temp):
            home = Path(temp) / "gnupg"
            home.mkdir(mode=0o700)
            with patch.dict(os.environ, GNUPGHOME=str(home), GIT_CONFIG_GLOBAL="/dev/null", GIT_CONFIG_NOSYSTEM="1"):
                def key(uid):
                    command("gpg", "--batch", "--pinentry-mode", "loopback", "--passphrase", "",
                            "--quick-generate-key", uid, "ed25519", "sign", "1d")
                    return next(line.split(":")[9] for line in command("gpg", "--with-colons", "--list-keys",
                                                                      uid).splitlines() if line.startswith("fpr:"))

                trusted = key("Disposable authorised signer <test1@example.invalid>")
                other = key("Disposable other signer <test2@example.invalid>")
                ring = Path(temp) / "public.asc"
                ring.write_text(command("gpg", "--armor", "--export", trusted, other))
                command("git", "init", "-b", "main")
                command("git", "config", "user.name", "Fixture")
                command("git", "config", "user.email", "fixture@example.invalid")
                Path("Cargo.toml").write_text('[package]\nversion="1.2.3"\n')
                command("git", "add", "Cargo.toml")
                command("git", "commit", "-m", "version")
                commit = command("git", "rev-parse", "HEAD")
                tag = "v1.2.3"

                def check(ref, **overrides):
                    oid = command("git", "rev-parse", ref)
                    args = {"tag": ref, "event_sha": commit, "pushed_oid": oid, "checked_commit": commit, "main": "main",
                            "key": ring, "fingerprint": trusted}
                    return auth.authorize(**{**args, **overrides})

                command("git", "tag", "-u", trusted, "-m", "fixture", tag)
                oid, peeled = check(tag)
                with self.assertRaises(subprocess.CalledProcessError):
                    check(tag, key=auth.KEY, fingerprint=auth.PRIMARY)
                self.assertNotEqual(oid, peeled)
                self.assertEqual(check(tag, event_sha=oid, pushed_oid=peeled), (oid, peeled))
                for field in ("event_sha", "pushed_oid", "checked_commit"):
                    with self.subTest(field=field), self.assertRaises(ValueError):
                        check(tag, **{field: "0" * 40})
                self.assertEqual(committed_inputs(commit), {"Cargo.toml": ("100644", digest(Path("Cargo.toml")))})
                signed = command("git", "cat-file", "tag", oid) + "\n"
                altered = subprocess.check_output(["git", "hash-object", "-t", "tag", "-w", "--stdin"],
                                                  input=signed.replace("\nfixture\n", "\nchanged\n").encode()).strip()
                command("git", "update-ref", "refs/tags/" + tag, altered.decode())
                with self.assertRaises(subprocess.CalledProcessError):
                    check(tag)
                command("git", "tag", "-u", trusted, "-m", "fixture", "v3.0.0")
                with self.assertRaisesRegex(ValueError, "versions"):
                    check("v3.0.0")
                for argv in ([], ["-am", "unsigned"], ["-u", other, "-m", "signed by other"]):
                    command("git", "tag", "-d", tag)
                    command("git", "tag", *argv, tag)
                    with self.subTest(tag=argv), self.assertRaises((ValueError, subprocess.CalledProcessError)):
                        check(tag)
                command("git", "checkout", "-b", "side")
                command("git", "commit", "--allow-empty", "-m", "outside main")
                command("git", "tag", "-f", "-u", trusted, "-m", "fixture", tag)
                commit = command("git", "rev-parse", "HEAD")
                with self.assertRaises(subprocess.CalledProcessError):
                    check(tag)


class AssetPolicy(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.dist = Path(tmp.name)
        self.version = "1.2.3-rc.1"
        self.names = artifacts(self.version)
        for name in self.names:
            (self.dist / name).write_bytes(name.encode())
        self.sums = self.dist / "SHA256SUMS"
        self.text = "".join(f"{digest(self.dist / n)}  {n}\n" for n in sorted(self.names))
        self.sums.write_text(self.text)

    def validate(self):
        exact(self.dist, (*self.names, "SHA256SUMS"))
        return checksums(self.dist, self.version)

    def test_missing_unexpected_symlink(self):
        path = self.dist / self.names[0]
        path.rename(self.dist / "extra")
        with self.assertRaises(ValueError):
            self.validate()
        path.symlink_to(self.dist / "extra")
        with self.assertRaises(ValueError):
            self.validate()
        path.unlink()
        (self.dist / "extra").unlink()
        with self.assertRaises(ValueError):
            self.validate()

    def test_binary_sbom_manifest_mutations(self):
        self.validate()
        for name in self.names:
            path = self.dist / name
            original = path.read_bytes()
            path.write_bytes(b"modified")
            with self.subTest(name=name), self.assertRaises(ValueError):
                self.validate()
            path.write_bytes(original)
        line = self.text.splitlines(keepends=True)[0]
        for changed in (self.text + line, self.text[len(line):], self.text.replace("  ", "  ../"),
                        self.text.replace("  ", " "), self.text.upper()):
            self.sums.write_text(changed)
            with self.subTest(line=changed[:80]), self.assertRaises(ValueError):
                self.validate()
        with self.assertRaises(ValueError):
            artifacts("../1.2.3")

    def test_bound_build_hashes(self):
        recorded = self.validate()
        (self.dist / EVIDENCE).write_text(json.dumps({"artifacts_sha256": recorded}))
        (self.dist / self.names[0]).write_text("tampered")
        self.sums.write_text(self.text.replace(recorded[self.names[0]], digest(self.dist / self.names[0])))
        with self.assertRaisesRegex(ValueError, "compared build"):
            validate(self.dist, self.version, "0" * 40, False)

    def test_upload_uses_verified_id_and_regular_file(self):
        path = self.dist / "asset+build"
        path.write_text("fixture")
        asset = {"id": 29, "name": path.name, "state": "uploaded"}
        with patch.object(publication.subprocess, "check_output", return_value=json.dumps(asset)) as gh:
            publication.upload(17, path)
            gh.assert_called_once_with(["gh", "api",
                                        f"https://uploads.github.com/{publication.API}/releases/17/assets?name=asset%2Bbuild",
                                        "--method", "POST", "-H", "Content-Type: application/octet-stream",
                                        "--input", str(path)])
            gh.return_value = json.dumps({**asset, "name": "other"})
            with self.assertRaisesRegex(ValueError, "upload response"):
                publication.upload(17, path)

    def test_remote_inventory_digest_and_download(self):
        asset = {"id": 29, "name": self.sums.name, "state": "uploaded", "size": self.sums.stat().st_size,
                 "digest": "sha256:" + digest(self.sums)}
        names = {self.sums.name}
        with (patch.object(publication, "pages") as pages, patch.object(publication.subprocess, "run") as download):
            for updates in ({"name": "extra"}, {"state": "starter"}, {"size": 0}, {"digest": "sha256:" + "0" * 64}):
                pages.return_value = [{**asset, **updates}]
                with self.subTest(updates=updates), self.assertRaises(ValueError):
                    publication.remote_assets(17, self.dist, names)
            download.assert_not_called()
            pages.return_value = [asset]
            with self.assertRaisesRegex(ValueError, "Downloaded asset differs"):
                publication.remote_assets(17, self.dist, names)
            download.side_effect = lambda args, stdout, check: stdout.write(self.sums.read_bytes())
            self.assertEqual(publication.remote_assets(17, self.dist, names), names)
            pages.return_value = [asset, asset]
            with self.assertRaisesRegex(ValueError, "Unexpected"):
                publication.remote_assets(17, self.dist, names)

    def test_malformed_pagination_is_not_an_empty_inventory(self):
        with patch.object(publication, "api") as api:
            for reply in (None, {}, [], [{}], [[None]]):
                api.return_value = reply
                with self.subTest(reply=reply), self.assertRaises(ValueError):
                    publication.pages("releases")
            api.return_value = [[]]
            self.assertEqual(publication.pages("releases"), [])


class DraftPolicy(unittest.TestCase):
    def setUp(self):
        self.dist = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.version, self.oid, self.commit, self.run_id = "1.2.3-rc.1", "a" * 40, "b" * 40, "42"
        self.tag = "v" + self.version
        self.body = publication.release_notes(self.version, self.oid, self.commit, self.run_id)
        self.item = {"id": 17, "tag_name": self.tag, "target_commitish": self.commit,
                     "draft": True, "body": self.body}
        self.published = {**self.item, "draft": False, "immutable": True}
        self.names = {*artifacts(self.version), "SHA256SUMS", EVIDENCE, *BUNDLES}
        for name in self.names:
            (self.dist / name).write_text(name)
        self.tags = self.enterContext(patch.object(publication, "tag_check"))
        self.pages = self.enterContext(patch.object(publication, "pages", return_value=[]))
        self.api = self.enterContext(patch.object(publication, "api"))
        self.assets = self.enterContext(patch.object(publication, "remote_assets", side_effect=[set(), self.names]))
        self.upload = self.enterContext(patch.object(publication, "upload"))

    def publish(self):
        publication.publish(self.dist, self.version, self.oid, self.commit, self.run_id)

    def test_create_uses_response_id_even_if_list_stays_empty(self):
        self.api.side_effect = [self.item, self.item, self.item, self.published]
        self.publish()
        self.pages.assert_called_once_with("releases")
        self.assertEqual(self.tags.call_args_list, [call(self.tag, self.oid, self.commit)] * 3)
        self.assertEqual(self.api.call_args_list, [
            call("releases", "--method", "POST", "-f", "tag_name=" + self.tag,
                 "-f", "target_commitish=" + self.commit, "-f", "name=" + self.tag,
                 "-f", "body=" + self.body, "-F", "draft=true"),
            call("releases/17"), call("releases/17"),
            call("releases/17", "--method", "PATCH", "-F", "draft=false")])
        self.assertEqual(self.upload.call_args_list, [call(17, self.dist / name) for name in sorted(self.names)])

    def test_resume_empty_or_partial_draft_without_creation(self):
        self.pages.return_value = [self.item]
        for existing in (set(), {"SHA256SUMS", "SHA256SUMS.sigstore.json"}):
            with self.subTest(existing=existing):
                self.api.reset_mock()
                self.upload.reset_mock()
                self.api.side_effect = [self.item, self.item, self.published]
                self.assets.side_effect = [existing, self.names]
                self.publish()
                self.assertEqual(self.api.call_args_list, [call("releases/17"), call("releases/17"),
                                                          call("releases/17", "--method", "PATCH", "-F", "draft=false")])
                self.assertEqual(self.upload.call_args_list,
                                 [call(17, self.dist / name) for name in sorted(self.names - existing)])

    def test_tag_changed_during_discovery(self):
        self.tags.side_effect = [None, ValueError("Tag target differs")]
        with self.assertRaisesRegex(ValueError, "Tag target"):
            self.publish()
        self.api.assert_not_called()
        self.upload.assert_not_called()

    def test_ambiguous_or_published_release(self):
        for listed in ([self.item, self.item], [self.published], [{**self.item, "id": None}], [{"tag_name": None}]):
            with self.subTest(listed=listed), self.assertRaises(ValueError):
                self.pages.return_value = listed
                self.publish()
        self.api.assert_not_called()
        self.upload.assert_not_called()

    def test_uncertain_creation_or_failed_read_never_retries(self):
        for replies in ([ConnectionError()], [self.item, ConnectionError()]):
            self.api.reset_mock()
            self.api.side_effect = replies
            with self.assertRaises(ConnectionError):
                self.publish()
            self.assertEqual(self.api.call_count, len(replies))
            self.assertEqual(sum("POST" in c.args for c in self.api.call_args_list), 1)
        self.assertEqual(self.pages.call_count, 2)
        self.upload.assert_not_called()

    def test_invalid_create_response(self):
        for response in (None, [], {}, *({**self.item, "id": i} for i in (None, "17", True, 1.5, 0, -1))):
            self.api.reset_mock()
            self.api.return_value = response
            with self.subTest(response=response), self.assertRaisesRegex(ValueError, "GitHub ID"):
                self.publish()
            self.api.assert_called_once()
        self.upload.assert_not_called()

    def test_modified_metadata_by_id_prevents_upload(self):
        source, sbom = artifacts(self.version)[2:]
        marker = f"<!-- retromount {self.oid} {self.commit} run {self.run_id} -->"
        self.assertTrue(self.body.endswith(marker))
        for fragment in (source, sbom, "SHA256SUMS.sigstore.json",
                         "#obtain-and-rebuild-the-corresponding-source", "#verify-the-sbom-and-build-provenance"):
            self.assertIn(fragment, self.body)
        for listed in ([], [self.item]):
            self.pages.return_value = listed
            for updates in ({"id": 18}, {"draft": False}, {"draft": "false"}, {"tag_name": "v9.9.9"},
                            {"target_commitish": "c" * 40}, {"body": self.body.replace(source, "wrong-source.tar.gz")},
                            {"body": f"Signed release {self.tag}.\n\n{marker}"},
                            {"body": self.body.replace("run 42", "run 43")}):
                self.api.side_effect = ([] if listed else [self.item]) + [{**self.item, **updates}]
                with self.subTest(resume=bool(listed), updates=updates), self.assertRaisesRegex(ValueError, "transaction"):
                    self.publish()
        self.assets.assert_not_called()
        self.upload.assert_not_called()

    def test_incomplete_assets_or_late_edit_prevent_publication(self):
        self.pages.return_value = [self.item]
        self.api.return_value = self.item
        self.assets.side_effect = [set(), set()]
        with self.assertRaisesRegex(ValueError, "Incomplete"):
            self.publish()
        self.assertEqual(self.upload.call_count, 9)
        self.api.side_effect = [self.item, {**self.item, "body": self.body + " "}]
        self.assets.side_effect = [self.names, self.names]
        with self.assertRaisesRegex(ValueError, "transaction"):
            self.publish()
        self.assertFalse(any("PATCH" in c.args for c in self.api.call_args_list))


class AuditPolicy(unittest.TestCase):
    def setUp(self):
        # Give a temporary copy of the download step a local, hash-pinned test archive.
        self.root = Path(self.enterContext(tempfile.TemporaryDirectory()))
        script = (ROOT / "scripts/release-policy/audit.sh").read_text()
        tool = re.search(r"^tool=(.+)$", script, re.MULTILINE)[1]
        archive = self.root / (tool + ".tgz")
        stub = self.root / "cargo-audit"
        stub.write_text("""#!/usr/bin/env python3
import json, os, sys, tomllib
from pathlib import Path
args = sys.argv[1:]
lock = Path(args[args.index("--file") + 1])
packages = tomllib.loads(lock.read_text())["package"]
zip_pkg, = [p for p in packages if p["name"] == "zip"]
with open(os.environ["TRACE"], "a") as trace:
    print(json.dumps([lock.name, args, zip_pkg]), file=trace)
if lock.name == os.environ.get("INCOMPLETE"):
    print("error: couldn't check if the package is yanked", file=sys.stderr)
print(os.environ["REPORT"])
""")
        stub.chmod(0o755)
        with tarfile.open(archive, "w:gz") as tar:
            tar.add(stub, tool + "/cargo-audit")
        script = re.sub(r"^url=.+$", "url=" + self.root.as_uri(), script, flags=re.MULTILINE)
        self.script = re.sub(r"(?<=echo \")[a-f0-9]{64}", digest(archive), script)

    def audit(self, warnings, incomplete=""):
        trace = self.root / "trace"
        trace.write_text("")
        report = json.dumps({"vulnerabilities": {"found": False}, "warnings": warnings})
        result = subprocess.run(["bash", "-c", self.script], cwd=ROOT, text=True, capture_output=True, check=False,
                                env={**os.environ, "TRACE": str(trace), "REPORT": report, "INCOMPLETE": incomplete})
        first, second = map(json.loads, trace.read_text().splitlines())
        self.assertEqual([first[0], second[0]], ["ancestor.lock", "Cargo.lock"])
        self.assertNotIn("--no-fetch", first[1])
        self.assertIn("--no-fetch", second[1])
        self.assertEqual(first[1][first[1].index("--db") + 1], second[1][second[1].index("--db") + 1])
        self.assertEqual(first[2], {**second[2], "source": "registry+https://github.com/rust-lang/crates.io-index",
                                    "checksum": "07db37dec4a7c468df4723fba4cadb4822d1d0f10dbea367100b6a6881b2a9c9"})
        self.assertNotIn("source", second[2])
        return result

    def test_incomplete_lookup_despite_zero_exit(self):
        for lock in ("ancestor.lock", "Cargo.lock"):
            with self.subTest(lock=lock):
                result = self.audit({}, incomplete=lock)
                self.assertNotEqual(result.returncode, 0)
                self.assertIn("couldn't check", result.stderr)

    def test_only_reviewed_maintenance_warning_passes(self):
        warning = {"kind": "unmaintained", "advisory": {"id": "RUSTSEC-2024-0449"},
                   "package": {"name": "unsafe-libyaml", "version": "0.2.11"}}
        result = self.audit({"unmaintained": [warning]})
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(result.stdout.count("RUSTSEC-2024-0449"), 2)
        self.assertNotEqual(self.audit({"yanked": [{"kind": "yanked"}]}).returncode, 0)


class SourcePolicy(unittest.TestCase):
    def test_full_git_identity_and_authorised_source(self):
        with tempfile.TemporaryDirectory() as tmp, contextlib.chdir(tmp):
            root = Path(tmp)
            source = root / "source"
            source.mkdir()
            dist = root / "dist"
            dist.mkdir()
            version = "1.2.3"
            deb, archive, companion, sbom = artifacts(version)
            with contextlib.chdir(source), patch.dict(os.environ, GIT_CONFIG_GLOBAL="/dev/null", GIT_CONFIG_NOSYSTEM="1"):
                command("git", "init")
                builder = Path("scripts/release-builder")
                builder.mkdir(parents=True)
                for name in (*DEFINITIONS, "snapshot"):
                    shutil.copy(ROOT / builder / name, builder / name)
                Path("Cargo.lock").write_text("version = 4\n")
                command("git", "add", ".")
                command("git", "-c", "user.name=fixture", "-c", "user.email=test@example.invalid", "commit", "-m", "fixture")
                commit = command("git", "rev-parse", "HEAD")
                records = committed_inputs(commit)
                identity = {"kind": "git-commit", "base_commit": commit, "lockfile_sha256": digest(Path("Cargo.lock")),
                            "workspace_sha256": workspace_digest(records)}
                identity_file = root / "SOURCE.json"
                identity_file.write_text(json.dumps(identity))
                top = companion.removesuffix(".tar.gz")
                with tarfile.open(dist / companion, "w:gz") as tar:
                    tar.add(identity_file, top + "/SOURCE.json")
                    for path in records:
                        tar.add(path, top + "/workspace/" + path)
                provenance = {**identity, "archive": companion, "archive_sha256": digest(dist / companion)}
                manifest = {"version": version, "source": provenance, "rustc_verbose": "fixture", "cargo": "fixture"}
                metadata = root / "manifest"
                metadata.write_text(json.dumps(manifest))
                with tarfile.open(dist / archive, "w:xz") as tar:
                    tar.add(metadata, archive.removesuffix(".tar.xz") + "/" + str(MANIFEST))
                (dist / sbom).write_text(json.dumps({"metadata": {"component": {"version": version, "properties": [
                    {"name": "retromount:" + k, "value": v} for k, v in provenance.items()]}}}))
                control = root / "pkg/DEBIAN"
                control.mkdir(parents=True)
                (control / "control").write_text(f"Package: retromount\nVersion: {version}\nArchitecture: amd64\n"
                                                 "Maintainer: Fixture <test@example.invalid>\nDescription: fixture\n")
                command("dpkg-deb", "--build", str(control.parent), str(dist / deb))
                (dist / "SHA256SUMS").write_text("".join(f"{digest(p)}  {p.name}\n" for p in sorted(dist.iterdir())))
                evidence = {"format": 1, "source": provenance, "rustc_verbose": "fixture", "cargo": "fixture",
                            "toolchain_sha256": {n: "f" * 64 for n in TOOL_INPUTS},
                            "builder": {"image_id": "sha256:" + "a" * 64, "snapshot": (builder / "snapshot").read_text().strip(),
                                        "definitions_sha256": {n: digest(builder / n) for n in DEFINITIONS},
                                        "actual_dpkg_inventory_sha256": digest(builder / "packages.tsv")},
                            "artifacts_sha256": checksums(dist, version),
                            "comparison": {n: [v, v] for n, v in inventory(dist).items()}}
                (dist / EVIDENCE).write_text(json.dumps(evidence))
                validate(dist, version, commit, False)
                with self.assertRaisesRegex(ValueError, "hosted build revision"):
                    validate(dist, version, "0" * 40, False)
                with self.assertRaisesRegex(ValueError, "inventory"):
                    validate(dist, "2.0.0", commit, False)
                evidence["comparison"][deb][1] = "0" * 64
                (dist / EVIDENCE).write_text(json.dumps(evidence))
                with self.assertRaisesRegex(ValueError, "Comparison differs"):
                    validate(dist, version, commit, False)


class WorkflowPolicy(unittest.TestCase):
    def test_publication_dependencies(self):
        import yaml
        def jobs(name):
            return yaml.safe_load((ROOT / f".github/workflows/{name}.yml").read_text())["jobs"]
        release = jobs("release")
        self.assertEqual(set(release["authenticate"]["needs"]), {"authorize", "package", "audit"})
        self.assertEqual(set(release["publish"]["needs"]), {"authorize", "authenticate"})
        for job in ("authenticate", "publish"):
            self.assertNotIn("if", release[job])
        package = jobs("package-linux")["package"]
        steps = package["steps"]
        commands = "\n".join(step.get("run", "") for step in steps[:next(i for i, s in enumerate(steps)
                                                                            if "upload-artifact" in s.get("uses", ""))])
        for gate in ("reproduce_distribution.sh", "validate_release_sbom.sh", "test_distribution.sh"):
            self.assertIn(gate, commands)
        self.assertFalse(any(step.get("continue-on-error") or "if" in step for step in steps))
        self.assertNotIn("continue-on-error", package)


if __name__ == "__main__":
    unittest.main(verbosity=2)
