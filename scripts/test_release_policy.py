"""Release-policy controls using only disposable repositories, keys and draft fixtures."""
import contextlib
import importlib.util
import shutil
import tarfile
import json
import os
import subprocess
import tempfile
import unittest
import uuid
from pathlib import Path
from unittest.mock import patch

from distribution_sbom import sbom_serial
import publish_release as publication
from release_integrity import (BUNDLES, DEFINITIONS, EVIDENCE, TOOL_INPUTS, artifacts, checksums, committed_inputs,
                               digest, exact, inventory, validate, workspace_digest)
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
                    args = dict(tag=ref, event_sha=commit, pushed_oid=oid, checked_commit=commit, main="main",
                                key=ring, fingerprint=trusted)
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

    def test_draft_refuses_partial_conflicting_or_published_assets(self):
        for name in BUNDLES | {EVIDENCE}:
            (self.dist / name).write_text("fixture")
        run, oid, commit = "42", "a" * 40, "b" * 40
        tag = "v" + self.version
        body = publication.release_notes(self.version, oid, commit, run)
        marker = f"<!-- retromount {oid} {commit} run {run} -->"
        self.assertTrue(body.endswith(marker))
        for fragment in (self.names[2], self.names[3], "SHA256SUMS.sigstore.json",
                         "#obtain-and-rebuild-the-corresponding-source", "#verify-the-sbom-and-build-provenance"):
            self.assertIn(fragment, body)
        item = {"id": 1, "tag_name": tag, "target_commitish": commit, "draft": True,
                "body": body}
        with (patch.object(publication, "tag_check"), patch.object(publication, "pages", return_value=[item]),
              patch.object(publication, "api", return_value=item) as api,
              patch.object(publication.subprocess, "run") as upload,
              patch.object(publication, "remote_assets", side_effect=[set(), set()])):
            with self.assertRaisesRegex(ValueError, "Incomplete"):
                publication.publish(self.dist, self.version, oid, commit, run)
            self.assertEqual(upload.call_count, 9)
            self.assertFalse(any("PATCH" in c.args for c in api.call_args_list))
            for updates in ({"draft": False}, {"body": body.replace(self.names[2], "wrong-source.tar.gz")},
                            {"body": f"Signed release {tag}.\n\n{marker}"}, {"body": body.replace("run 42", "run 43")}):
                api.return_value = {**item, **updates}
                with self.assertRaisesRegex(ValueError, "different transaction"):
                    publication.publish(self.dist, self.version, oid, commit, run)
            self.assertEqual(upload.call_count, 9)
            self.assertFalse(any("PATCH" in c.args for c in api.call_args_list))
        asset = {"name": "SHA256SUMS", "state": "uploaded", "size": self.sums.stat().st_size,
                 "digest": "sha256:" + "0" * 64}
        with patch.object(publication, "pages", return_value=[asset]), self.assertRaisesRegex(ValueError, "Conflicting"):
            publication.remote_assets(1, self.dist, {"SHA256SUMS"})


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
