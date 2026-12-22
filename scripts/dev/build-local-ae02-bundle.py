"""Build a matching debug Desktop + AE02 host bundle from one clean checkout.

This developer tool stages files only. It does not launch them, switch the
desktop default, or produce a signed distribution. Windows and Linux only.
"""
import argparse
import hashlib
import json
from pathlib import Path
import platform
import re
import shutil
import stat
import subprocess
import tempfile


def run(command, cwd):
    return subprocess.run(
        command, cwd=cwd, check=True, stdout=subprocess.PIPE, encoding="utf-8",
    ).stdout


def checkout(root):
    if run(["git", "status", "--porcelain=v1", "-unormal"], root):
        raise ValueError("the local AE02 bundle requires a clean checkout")
    ids = run(["git", "rev-parse", "HEAD", "HEAD^{tree}"], root).splitlines()
    if len(ids) != 2 or not all(re.fullmatch(r"[0-9a-f]{40}", value) for value in ids):
        raise ValueError("could not identify the local checkout and tree")
    return tuple(ids)


def fingerprint(path):
    info = path.lstat()
    if (
        not stat.S_ISREG(info.st_mode) or info.st_size == 0
        or getattr(info, "st_file_attributes", 0) & stat.FILE_ATTRIBUTE_REPARSE_POINT
        or path.resolve(strict=True) != path
    ):
        raise ValueError(f"expected a regular nonempty build file: {path.name}")
    with path.open("rb") as source:
        digest = hashlib.sha256()
        for block in iter(lambda: source.read(1024 * 1024), b""):
            digest.update(block)
        if source.tell() != info.st_size:
            raise ValueError(f"build file changed while hashing: {path.name}")
    return {"sha256": digest.hexdigest(), "bytes": info.st_size}


def cargo_product(output, manifest, target, name, suffix, feature):
    finished = []
    products = []
    for line in output.splitlines():
        item = json.loads(line)
        if item["reason"] == "build-finished":
            finished.append(item.get("success"))
        elif (
            item["reason"] == "compiler-artifact" and item["target"]["name"] == name
            and item["target"]["kind"] == ["bin"] and item["profile"]["test"] is False
        ):
            products.append(item)
    if len(finished) != 1 or finished[0] is not True or len(products) != 1:
        raise ValueError(f"Cargo did not report one successful {name} build")
    artifact = products[0]
    expected = target / "debug" / (name + suffix)
    if (
        feature not in artifact["features"]
        or Path(artifact["manifest_path"]) != manifest
        or Path(artifact["executable"]) != expected
    ):
        raise ValueError(f"Cargo did not report the exact {name} manifest, feature and debug executable")
    return expected


def cargo_build(workspace, target, name, suffix, feature, *, manifest):
    output = run([
        "cargo", "build", "--locked", "--target-dir", str(target),
        "-p", name, "--bin", name, "--features", feature,
        "--message-format=json-render-diagnostics",
    ], workspace)
    return cargo_product(output, manifest, target, name, suffix, feature)


def bundle_identity(system, source):
    return {
        "format": "aether-local-ae02-dev-v1",
        "platform": system,
        "profile": "debug",
        "commit": source[0],
        "tree": source[1],
        "host_feature": "split-v2",
    }


def stage(root, system, source, products, *, parent=None):
    if parent is None:
        parent = root / "target/local-ae02-bundles"
    if parent.resolve() != parent:
        raise ValueError("local AE02 staging directory must not be redirected")
    parent.mkdir(parents=True, exist_ok=True)
    destination = Path(tempfile.mkdtemp(prefix=f"{source[0][:12]}-{system.lower()}-", dir=parent))
    pending = destination / "bundle.json.pending"
    try:
        for path, receipt in products.items():
            copy = destination / path.name
            if fingerprint(path) != receipt:
                raise ValueError(f"build file changed before staging: {path.name}")
            shutil.copy2(path, copy)
            if fingerprint(copy) != receipt:
                raise ValueError(f"build file changed during staging: {path.name}")
        if checkout(root) != source:
            raise ValueError("local checkout changed during the AE02 bundle build")
        receipt = bundle_identity(system, source) | {
            "files": {path.name: info for path, info in products.items()},
        }
        with pending.open("x", encoding="utf-8", newline="\n") as file:
            json.dump(receipt, file, indent=2, sort_keys=True)
            file.write("\n")
        pending.rename(destination / "bundle.json")
    except BaseException:
        # No complete receipt on failure. Remove only files from our own fresh directory.
        for file in (pending, *(destination / path.name for path in products)):
            try:
                file.unlink(missing_ok=True)
            except OSError:
                pass
        try:
            destination.rmdir()
        except OSError:
            pass
        raise
    return destination


def hosted_bundle_files(runner, directory, system, source, receipt_sha256):
    """Read only a fresh private CI stage and its independently pinned receipt."""
    if system not in {"Linux", "Windows"}:
        raise ValueError("unexpected hosted bundle platform")
    if (
        directory.resolve(strict=True) != directory
        or directory.parent.parent != runner
        or not directory.parent.name.startswith("aether-stock-preview-bundle-")
        or not directory.name.startswith(f"{source[0][:12]}-{system.lower()}-")
    ):
        raise ValueError("expected an owned hosted AE02 stage")

    names = {"aether", "aether-engine-host"}
    if system == "Windows":
        names = {"aether.exe", "aether-engine-host.exe", "libEGL.dll", "libGLESv2.dll"}
    receipt = directory / "bundle.json"
    if {entry.name for entry in directory.iterdir()} != names | {receipt.name}:
        raise ValueError("unexpected hosted bundle files")
    info = receipt.lstat()
    if (
        receipt.resolve(strict=True) != receipt or not stat.S_ISREG(info.st_mode)
        or getattr(info, "st_file_attributes", 0) & stat.FILE_ATTRIBUTE_REPARSE_POINT
    ):
        raise ValueError("hosted bundle receipt must be a regular file")
    with receipt.open("rb") as file:
        raw = file.read(4097)
    if len(raw) > 4096 or hashlib.sha256(raw).hexdigest() != receipt_sha256:
        raise ValueError("unexpected hosted bundle receipt digest")
    def unique_fields(pairs):
        fields = dict(pairs)
        if len(fields) != len(pairs):
            raise ValueError("duplicate hosted bundle receipt field")
        return fields

    try:
        manifest = json.loads(raw, object_pairs_hook=unique_fields)
    except (ValueError, RecursionError):
        raise ValueError("invalid hosted bundle receipt") from None
    if not isinstance(manifest, dict):
        raise ValueError("invalid hosted bundle receipt")
    files = manifest.pop("files", None)
    if manifest != bundle_identity(system, source):
        raise ValueError("hosted bundle identity does not match the checkout")
    if not isinstance(files, dict) or set(files) != names:
        raise ValueError("unexpected hosted bundle files")
    for record in files.values():
        if (
            not isinstance(record, dict) or set(record) != {"sha256", "bytes"}
            or not isinstance(record["sha256"], str)
            or not re.fullmatch(r"[0-9a-f]{64}", record["sha256"])
            or type(record["bytes"]) is not int or record["bytes"] <= 0
        ):
            raise ValueError("invalid hosted bundle file receipt")
    return {directory / name: record for name, record in files.items()}


def verify_bundled_file(path, expected, cargo_digest=None):
    if (
        (cargo_digest is not None and expected["sha256"] != cargo_digest)
        or fingerprint(path) != expected
    ):
        raise ValueError("hosted bundle file digest differs from its owned product")
    return expected["sha256"]


def build_bundle(root, system):
    if system not in {"Linux", "Windows"}:
        raise ValueError("the local AE02 bundle supports Windows and Linux only")
    source = checkout(root)
    engine = root / "apps/engine-host"
    desktop_target = root / "target/local-ae02"
    engine_target = engine / "target/local-ae02"
    windows = system == "Windows"
    suffix = ".exe" if windows else ""
    if any(path.resolve() != path for path in (
        desktop_target / "debug" / ("aether" + suffix),
        engine_target / "debug" / ("aether-engine-host" + suffix),
    )):
        raise ValueError("local AE02 build outputs must not be redirected")
    desktop = cargo_build(
        root, desktop_target, "aether", suffix, "native-ui",
        manifest=root / "apps/desktop/Cargo.toml",
    )
    products = {desktop: fingerprint(desktop)}
    if windows:
        run([
            "pwsh", "-NoLogo", "-NoProfile", "-NonInteractive", "-File",
            str(root / "scripts/dev/build-windows-engine.ps1"), "-LocalAe02",
        ], root)
        runtime = ("aether-engine-host.exe", "libEGL.dll", "libGLESv2.dll")
        for name in runtime:
            path = engine_target / "debug" / name
            products[path] = fingerprint(path)
    else:
        host = cargo_build(
            engine, engine_target, "aether-engine-host", suffix, "split-v2",
            manifest=engine / "Cargo.toml",
        )
        products[host] = fingerprint(host)
    return stage(root, system, source, products)


def main():
    argparse.ArgumentParser(description=__doc__).parse_args()
    root = Path(__file__).resolve().parents[2]
    try:
        destination = build_bundle(root, platform.system())
    except subprocess.CalledProcessError:
        raise SystemExit("A local AE02 build command failed; no bundle was published.") from None
    except (OSError, ValueError) as error:
        raise SystemExit(f"Local AE02 bundle not staged: {error}") from None
    print(f"Local AE02 debug bundle: {destination}")


if __name__ == "__main__":
    main()
