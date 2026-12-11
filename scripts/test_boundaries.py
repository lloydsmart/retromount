import json
import subprocess
import tomllib
import unittest
from pathlib import Path
from tempfile import TemporaryDirectory

from check_boundaries import HOST, PROTOCOL, PROVIDERS, ROOT, production_tree, violations


FIXTURE = "retromount-fixture-provider"


class BoundaryTests(unittest.TestCase):
    def setUp(self):
        self.protocol_dir = Path("/work tree/crates/retromount-protocol")
        self.policy = {"host": {"serde"}, "protocol": {"serde"}, "provider": {"serde_json"},
                       "migration": {"zip": {"zip", "codec"}}}

    def check(self, *lines):
        return violations("\n".join(lines), self.policy, self.protocol_dir)

    def test_protocol_and_format_subtrees(self):
        self.assertEqual(self.check(
            f"0|{HOST} v1 (/work tree)", f"1|{PROTOCOL} v1 ({self.protocol_dir})",
            "2|serde v1", "1|zip v9", "2|codec v1 (proc-macro)",
        ), [])

    def test_cutover_scopes_zip_codec_to_the_independent_container(self):
        self.policy.update(migration={}, zip={"zip", "codec"})
        zip_provider = "retromount-zip-provider"
        self.assertEqual(self.check(f"0|{zip_provider} v1", "1|zip v9", "2|codec v1"), [])
        for root in [HOST, PROTOCOL, FIXTURE]:
            self.assertEqual(len(self.check(f"0|{root} v1", "1|zip v9", "2|codec v1")), 2)
        self.assertTrue(self.check(f"0|{zip_provider} v1", "1|codec v1"))
        vendor = self.protocol_dir.parent / "zip-provider/vendor/zip-9.9.0"
        edge = f"1|zip v9.9.0 ({vendor})"
        self.assertFalse(self.check(f"0|{zip_provider} v1", edge, "2|codec v1"))
        self.assertTrue(self.check(f"0|{HOST} v1", edge))
        self.assertTrue(self.check(f"0|{zip_provider} v1", "1|zip v9.9.0 (/elsewhere)"))
        self.assertTrue(self.check(f"0|{zip_provider} v1", edge, "2|codec v1 (/elsewhere)"))
        self.assertTrue(self.check(f"0|{HOST} v1", "1|serde v1", "2|codec v1"))

    def test_chd_codec_edge_is_exclusive(self):
        self.policy.update(migration={}, chd={"chd", "codec"})
        root = "retromount-chd-decoder-provider"
        self.assertFalse(self.check(f"0|{root} v1", "1|chd v1", "2|codec v1"))
        for other in [HOST, PROTOCOL, *(p for p in PROVIDERS if p != root)]:
            self.assertEqual(len(self.check(f"0|{other} v1", "1|chd v1", "2|codec v1")), 2)
        self.assertTrue(self.check(f"0|{root} v1", "1|codec v1"))

    def test_sector_and_sidecar_helper_is_exclusive_to_the_two_optical_decoders(self):
        self.policy.update(migration={})
        helper = "retromount-optical-sidecar"
        edge = f"1|{helper} v1 ({self.protocol_dir.parent / 'optical-sidecar'})"
        for member in (HOST, PROTOCOL, *PROVIDERS):
            allowed = member in ("retromount-cue-decoder-provider", "retromount-chd-decoder-provider")
            self.assertEqual(not self.check(f"0|{member} v1", edge), allowed, member)
        self.assertTrue(self.check(f"0|{helper} v1", "1|serde v1"))

    def test_negotiation_dependencies_remain_independent(self):
        inventory = tomllib.loads((Path(__file__).resolve().parent / "dependency-inventory.toml").read_text())
        self.policy["protocol"] = set(inventory["protocol"].split())
        self.assertEqual(self.check(f"0|{PROTOCOL} v1", "1|semver v1", "1|serde_json v1"), [])
        self.assertTrue(self.check(f"0|{PROTOCOL} v1", "1|windows-sys v1"))
        self.assertTrue(self.check(f"0|{HOST} v1", "1|zip v9", f"1|{FIXTURE} v1 (/fixture)"))

    def test_inventory_covers_every_workspace_member(self):
        metadata = json.loads(subprocess.check_output([
            "cargo", "metadata", "--locked", "--no-deps", "--format-version", "1",
        ], cwd=ROOT))
        members = {p["name"] for p in metadata["packages"] if p["id"] in metadata["workspace_members"]}
        self.assertEqual(members, {HOST, PROTOCOL, "retromount-optical-sidecar", *PROVIDERS})

    def test_exception_only_under_own_root(self):
        errors = self.check(f"0|{HOST} v1", "1|zip v9", "2|codec v1", "2|new-codec v1",
                            "1|serde v1", "2|codec v1")
        self.assertEqual(errors, ["retromount -> serde -> codec: codec v1",
                                  "retromount -> zip -> new-codec: new-codec v1"])

    def test_remove_exception_at_cutover(self):
        self.assertEqual(self.check(f"0|{HOST} v1", "1|serde v1"),
                         ["Remove unused host migration exception: zip"])

    def test_host_protocol_and_providers_cannot_import_implementations(self):
        members = [HOST, PROTOCOL, *PROVIDERS]
        edges = [(root, other) for root in members for other in members if other not in (root, PROTOCOL)]
        edges.extend((root, codec) for root in PROVIDERS for codec in ("chd", "zip"))
        for root, forbidden in edges:
            with self.subTest(root=root, forbidden=forbidden):
                source = " (/other)" if forbidden in members else ""
                tree = [f"0|{root} v1", f"1|{forbidden} v1{source}"]
                if root == HOST:
                    tree.append("1|zip v9")
                errors = self.check(*tree)
                self.assertEqual(len(errors), 1)
                self.assertIn(f"{root} -> {forbidden}", errors[0])

    def test_path_replacement_cannot_impersonate_reviewed_crate(self):
        for name in ("serde", PROTOCOL):
            errors = self.check(f"0|{HOST} v1", "1|zip v9", f"1|{name} v1 (/elsewhere)")
            self.assertEqual(len(errors), 1)
            self.assertIn("/elsewhere", errors[0])

    def test_cargo_edge_and_feature_selection(self):
        # The dev-only feature on helper must not leak into the production tree.
        # The host feature activates a Windows-only transitive build dependency.
        with TemporaryDirectory() as directory:
            root = Path(directory)
            for name, dependencies in [
                (HOST, """
[features]
test-windows = ["dep:builder"]
[target.'cfg(windows)'.build-dependencies]
builder = { path = "../builder", optional = true }
[dependencies]
helper = { path = "../helper" }
[dev-dependencies]
helper = { path = "../helper", features = ["dev-extra"] }
"""),
                ("builder", f'[build-dependencies]\n{FIXTURE} = {{ path = "../{FIXTURE}" }}'),
                (FIXTURE, ""),
                ("helper", ('[features]\ndev-extra = ["dep:dev-codec"]\n'
                           '[dependencies]\ndev-codec = { path = "../dev-codec", optional = true }')),
                ("dev-codec", ""),
            ]:
                crate = root / name
                (crate / "src").mkdir(parents=True)
                (crate / "src/lib.rs").touch()
                (crate / "Cargo.toml").write_text(
                    f'[package]\nname = "{name}"\nversion = "1.0.0"\nedition = "2021"\n'
                    + dependencies
                )
            subprocess.run(["cargo", "generate-lockfile", "--offline"], cwd=root / HOST, check=True)
            tree = production_tree(root / HOST, HOST)
            self.assertNotIn("dev-codec", tree)
            errors = violations(tree, self.policy, self.protocol_dir)
            self.assertTrue(any(f"{HOST} -> builder -> {FIXTURE}" in error for error in errors))


if __name__ == "__main__":
    unittest.main()
