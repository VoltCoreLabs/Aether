"""Synthetic input only: no Cargo build or product launch."""
import importlib.util
import json
from pathlib import Path
import tempfile
import unittest
from unittest import mock

spec = importlib.util.spec_from_file_location(
    "local_ae02_bundle", Path(__file__).with_name("build-local-ae02-bundle.py"),
)
bundle = importlib.util.module_from_spec(spec)
spec.loader.exec_module(bundle)

SOURCE = ("a" * 40, "b" * 40)


class LocalBundleTest(unittest.TestCase):
    def setUp(self):
        scratch = tempfile.TemporaryDirectory(prefix="aether-bundle-fixture-")
        self.addCleanup(scratch.cleanup)
        self.root = Path(scratch.name).resolve()
        self.engine = self.root / "apps/engine-host"
        self.target = self.engine / "target/local-ae02"
        self.manifest = self.file(self.engine / "Cargo.toml")
        self.host = self.file(self.target / "debug/aether-engine-host")

    def file(self, path, contents=b"synthesized byte fixture; not an executable"):
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(contents)
        return path

    def record(self, **fields):
        record = dict(
            reason="compiler-artifact", target={"name": "aether-engine-host", "kind": ["bin"]},
            manifest_path=str(self.manifest), executable=str(self.host),
            profile={"test": False}, features=["split-v2"],
        )
        return dict(record, **fields)

    def select(self, *records, success=True):
        output = "\n".join(map(json.dumps, (*records, {"reason": "build-finished", "success": success})))
        return bundle.cargo_product(
            output, self.manifest, self.target, "aether-engine-host", "", "split-v2",
        )

    def test_requires_unique_successful_exact_feature_artifact(self):
        self.assertEqual(self.select(self.record()), self.host)
        values = (
            (self.record(features=[]),),
            (self.record(manifest_path=str(self.root / "Cargo.toml")),),
            (self.record(executable=str(self.engine / "target/debug/aether-engine-host")),),
            (self.record(profile={"test": True}),),
            (self.record(), self.record()),
        )
        for records in values:
            with self.subTest(records=records), self.assertRaises(ValueError):
                self.select(*records)
        with self.assertRaises(ValueError):
            self.select(self.record(), success=False)

    def test_desktop_build_accepts_package_manifest_not_virtual_workspace_manifest(self):
        package = self.file(self.root / "apps/desktop/Cargo.toml")
        virtual = self.file(self.root / "Cargo.toml")
        target = self.root / "target/local-ae02"
        executable = self.file(target / "debug/aether")

        def read_cargo(command, cwd):
            self.assertEqual(command[:3], ["cargo", "build", "--locked"])
            if cwd == self.root:
                self.assertIn("aether", command)
                record = self.record(
                    target={"name": "aether", "kind": ["bin"]}, features=["native-ui"],
                    manifest_path=str(manifest), executable=str(executable),
                )
            else:
                self.assertEqual(cwd, self.engine)
                record = self.record()
            return "\n".join(map(json.dumps, (record, {"reason": "build-finished", "success": True})))

        with (
            mock.patch.object(bundle, "checkout", return_value=SOURCE),
            mock.patch.object(bundle, "run", side_effect=read_cargo),
        ):
            manifest = package
            stage = bundle.build_bundle(self.root, "Linux")
            receipt = json.loads((stage / "bundle.json").read_text(encoding="utf-8"))
            self.assertEqual(set(receipt["files"]), {"aether", "aether-engine-host"})
            for manifest in (virtual, self.engine / "Cargo.toml"):
                with self.subTest(manifest=manifest), self.assertRaisesRegex(ValueError, "exact aether manifest"):
                    bundle.build_bundle(self.root, "Linux")

    def test_linux_and_windows_stage_only_the_matching_pair(self):
        default_host = self.file(self.engine / "target/debug/aether-engine-host", b"old AE01")
        default_host_win = self.file(default_host.with_suffix(".exe"), b"old Windows AE01")

        def cargo(workspace, target, name, suffix, feature, *, manifest):
            expected_manifest = "apps/desktop/Cargo.toml" if name == "aether" else "apps/engine-host/Cargo.toml"
            self.assertEqual(manifest, self.root / expected_manifest)
            expected_target = self.root / "target/local-ae02" if name == "aether" else self.target
            self.assertEqual(target, expected_target)
            self.assertEqual(workspace, self.root if name == "aether" else self.engine)
            self.assertEqual(feature, "native-ui" if name == "aether" else "split-v2")
            return self.file(target / "debug" / (name + suffix), (name + suffix).encode())

        def windows_engine(command, cwd):
            self.assertEqual(cwd, self.root)
            self.assertEqual(command[0], "pwsh")
            self.assertEqual(command[-2:], [str(self.root / "scripts/dev/build-windows-engine.ps1"), "-LocalAe02"])
            self.file(self.target / "debug/aether-engine-host.exe", b"Windows feature host")
            for name in ("libEGL.dll", "libGLESv2.dll"):
                self.file(self.target / "debug" / name, name.encode())

        with (
            mock.patch.object(bundle, "checkout", return_value=SOURCE),
            mock.patch.object(bundle, "cargo_build", side_effect=cargo) as cargo_calls,
            mock.patch.object(bundle, "run", side_effect=windows_engine) as native_calls,
        ):
            for system, expected in (
                ("Linux", {"aether", "aether-engine-host"}),
                ("Windows", {"aether.exe", "aether-engine-host.exe", "libEGL.dll", "libGLESv2.dll"}),
            ):
                stage = bundle.build_bundle(self.root, system)
                self.assertEqual(stage.parent, self.root / "target/local-ae02-bundles")
                manifest = json.loads((stage / "bundle.json").read_text(encoding="utf-8"))
                self.assertEqual((manifest["commit"], manifest["tree"]), SOURCE)
                self.assertEqual((manifest["profile"], manifest["platform"]), ("debug", system))
                self.assertEqual(set(manifest["files"]), expected)
                self.assertEqual({p.name for p in stage.iterdir()}, expected | {"bundle.json"})
                for name in expected:
                    self.assertEqual(manifest["files"][name], bundle.fingerprint(stage / name))
            self.assertEqual(cargo_calls.call_count, 3)
            self.assertEqual(native_calls.call_count, 1)
        self.assertEqual(default_host.read_bytes(), b"old AE01")
        self.assertEqual(default_host_win.read_bytes(), b"old Windows AE01")

    def test_mismatch_or_changed_checkout_never_publishes_a_receipt(self):
        artifact = self.file(self.root / "target/local-ae02/debug/aether")
        products = {artifact: bundle.fingerprint(artifact)}
        artifact.write_bytes(b"bad copy input")
        with mock.patch.object(bundle, "checkout", return_value=SOURCE), self.assertRaisesRegex(
            ValueError, "changed",
        ):
            bundle.stage(self.root, "Linux", SOURCE, products)
        products[artifact] = bundle.fingerprint(artifact)
        with mock.patch.object(bundle, "checkout", return_value=("c" * 40, SOURCE[1])), self.assertRaisesRegex(
            ValueError, "checkout",
        ):
            bundle.stage(self.root, "Linux", SOURCE, products)
        self.assertEqual(list((self.root / "target/local-ae02-bundles").glob("*/bundle.json")), [])

    def test_redirected_engine_profile_cannot_overwrite_the_default_host(self):
        default = self.engine / "target/debug"
        stock_host = self.file(default / "aether-engine-host", b"stock AE01")
        feature_host = self.target / "debug/aether-engine-host"
        resolve = Path.resolve

        def resolve_redirected(path, *args, **kwargs):
            return stock_host if path == feature_host else resolve(path, *args, **kwargs)

        with mock.patch.object(bundle, "checkout", return_value=SOURCE), mock.patch.object(
            Path, "resolve", autospec=True, side_effect=resolve_redirected,
        ), mock.patch.object(bundle, "cargo_build") as builder:
            with self.assertRaisesRegex(ValueError, "must not be redirected"):
                bundle.build_bundle(self.root, "Linux")
            builder.assert_not_called()
        self.assertEqual(stock_host.read_bytes(), b"stock AE01")

    def test_checkout_rejects_dirty_source_before_running_any_builder(self):
        with mock.patch.object(bundle, "run", return_value="?? injected-source.rs\n") as calls:
            with self.assertRaisesRegex(ValueError, "clean checkout"):
                bundle.build_bundle(self.root, "Linux")
        self.assertEqual(calls.call_count, 1)
        self.assertEqual(calls.call_args.args[0], ["git", "status", "--porcelain=v1", "-unormal"])


if __name__ == "__main__":
    unittest.main()
