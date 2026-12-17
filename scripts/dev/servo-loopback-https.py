"""Run two fresh Servo processes against one owned, ephemeral HTTPS endpoint."""
import argparse
import hashlib
import json
import os
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tests"))

from fixtures.local_https import local_https

REJECTED = "Servo HTTPS: rejected untrusted fixture certificate"
TRUSTED = "Servo HTTPS: fixture trust rendered CSS"
CHILD_TIMEOUT = 25


def sha256(path: Path) -> str:
    with path.open("rb") as file:
        return hashlib.file_digest(file, "sha256").hexdigest()


def verified_angle(binary: Path, records: Path) -> Path:
    angle_package = "registry+https://github.com/rust-lang/crates.io-index#mozangle@0.7.1"
    with records.open(encoding="utf-8-sig") as file:
        build = [json.loads(line) for line in file if line.startswith("{")]
    success = [record["success"] for record in build if record.get("reason") == "build-finished"]
    executables = [
        Path(record["executable"]).resolve()
        for record in build
        if record.get("reason") == "compiler-artifact" and record.get("executable")
        and record.get("target", {}).get("name") == "loopback_https"
        and record.get("target", {}).get("kind") == ["example"]
    ]
    outputs = [
        Path(record["out_dir"]).resolve()
        for record in build
        if record.get("reason") == "build-script-executed"
        and record.get("package_id") == angle_package
    ]
    profile = binary.parent.parent
    if success != [True] or executables != [binary] or len(outputs) != 1:
        raise RuntimeError("expected this example and one locked ANGLE output from Cargo")
    if not outputs[0].is_relative_to(profile):
        raise RuntimeError("ANGLE output did not come from the example's build profile")
    for dll in ("libEGL.dll", "libGLESv2.dll"):
        built, staged = outputs[0] / dll, profile / dll
        if built.stat().st_size == 0 or sha256(built) != sha256(staged):
            raise RuntimeError(f"staged {dll} does not match the example's ANGLE build")
        # No unverified binary-directory copy may shadow the checked pair.
        neighbor = binary.parent / dll
        if neighbor.exists() and sha256(neighbor) != sha256(staged):
            raise RuntimeError(f"neighbor {dll} would shadow the verified ANGLE pair")
        print(f"Servo HTTPS {dll} sha256={sha256(staged)}")
    return profile


def run(binary: Path, windows_cargo_records: Path | None) -> None:
    env = {
        key: value
        for key, value in os.environ.items()
        if not key.lower().endswith("_proxy") and key.lower() != "host_file"
    }
    env["NO_PROXY"] = "127.0.0.1"
    if sys.platform == "win32":
        # The existing native host CI stages matching ANGLE DLLs in the
        # profile directory, one level above the Cargo examples directory.
        if windows_cargo_records is None:
            raise RuntimeError("Windows requires --windows-cargo-records to verify its ANGLE pair")
        angle = verified_angle(binary, windows_cargo_records)
        env["PATH"] = str(angle) + os.pathsep + env.get("PATH", "")

    with local_https() as fixture:
        fixture_dir = fixture.ca_pem.parent
        if fixture.host != "127.0.0.1" or not 0 < fixture.port < 65536:
            raise RuntimeError("fixture did not supply its own IPv4 loopback endpoint")
        for path, expected in ((None, REJECTED), (fixture.ca_pem, TRUSTED)):
            argv = [str(binary), str(fixture.port)]
            if path is not None:
                argv.append(str(path))
            result = subprocess.run(
                argv, cwd=fixture_dir, env=env, stdin=subprocess.DEVNULL,
                capture_output=True, encoding="utf-8", errors="replace",
                timeout=CHILD_TIMEOUT, check=False,
            )
            observed = [line for line in result.stdout.splitlines() if line in {REJECTED, TRUSTED}]
            if result.returncode or observed != [expected]:
                if result.stderr:
                    print(result.stderr[-2000:], file=sys.stderr, end="")
                raise RuntimeError(f"expected {expected!r}, child exit={result.returncode}")
            print(expected)
    if fixture_dir.exists():
        raise RuntimeError("local HTTPS fixture left its CA directory behind")
    print("Servo HTTPS: fixture closed and CA directory removed")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", required=True, type=Path)
    parser.add_argument("--windows-cargo-records", type=Path)
    args = parser.parse_args()
    binary = args.binary.resolve()
    if binary.name not in {"loopback_https", "loopback_https.exe"} or not binary.is_file():
        parser.error("--binary must be the built loopback_https example")
    try:
        run(binary, args.windows_cargo_records)
    except (OSError, RuntimeError, subprocess.TimeoutExpired) as error:
        parser.exit(1, f"Servo loopback HTTPS: {error}\n")


if __name__ == "__main__":
    main()
