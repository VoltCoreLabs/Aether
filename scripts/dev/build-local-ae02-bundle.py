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


def stage(root, system, source, products):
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
        receipt = {
            "format": "aether-local-ae02-dev-v1",
            "platform": system,
            "profile": "debug",
            "commit": source[0],
            "tree": source[1],
            "host_feature": "split-v2",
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
