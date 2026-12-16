"""Sample busy time reported by Linux DRM for a local Servo resize example."""

import argparse
from collections import defaultdict
from dataclasses import dataclass
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import time


@dataclass(frozen=True)
class DrmSample:
    client: tuple[str, str, str]
    engines_ns: dict[str, int]


def parse_fdinfo(text: str) -> DrmSample | None:
    fields = {
        key: value.strip()
        for line in text.splitlines()
        for key, delimiter, value in [line.partition(":")]
        if delimiter and key.startswith("drm-")
    }
    driver = fields.get("drm-driver", "")
    client = fields.get("drm-client-id", "")
    if not driver or not client.isdecimal():
        return None

    engines = {}
    for key, value in fields.items():
        name = key.removeprefix("drm-engine-")
        if name == key or name.startswith("capacity-"):
            continue
        if match := re.fullmatch(r"([0-9]+)\s+ns", value):
            engines[name] = int(match[1])
    if not engines:
        return None
    return DrmSample((driver, fields.get("drm-pdev", ""), client), engines)


class EngineUsage:
    def __init__(self) -> None:
        self.samples: dict[tuple[tuple[str, str, str], str], tuple[int, int]] = {}

    def observe(self, sample: DrmSample) -> None:
        for engine, value in sample.engines_ns.items():
            key = (sample.client, engine)
            first, maximum = self.samples.get(key, (value, value))
            # The kernel allows values to fall temporarily before catching up.
            self.samples[key] = (first, max(maximum, value))

    def delta_ns(self) -> dict[str, int]:
        totals: dict[str, int] = defaultdict(int)
        for (_, engine), (first, maximum) in self.samples.items():
            totals[engine] += maximum - first
        return dict(totals)


def read_samples(pid: int):
    try:
        for path in Path(f"/proc/{pid}/fdinfo").iterdir():
            try:
                sample = parse_fdinfo(path.read_text(errors="replace"))
            except OSError:
                continue  # Descriptors can close during enumeration.
            if sample:
                yield sample
    except OSError:
        return  # Exit or restrictive procfs is normal for an optional counter.


def run(binary: Path, cycles: int, mode: str) -> None:
    env = dict(os.environ, AETHER_GPU="1" if mode == "gpu" else "0")
    usage = EngineUsage()
    start = time.monotonic()
    sample_rounds = 0
    with tempfile.TemporaryFile(mode="w+t", encoding="utf-8", errors="replace") as log:
        proc = subprocess.Popen(
            [binary, "--cycles", str(cycles)],
            env=env,
            stdout=log,
            stderr=subprocess.STDOUT,
        )
        try:
            while proc.poll() is None:
                if time.monotonic() - start > 20:
                    raise RuntimeError(f"{mode}: Servo resize exceeded 20 seconds")
                samples = list(read_samples(proc.pid))
                sample_rounds += bool(samples)
                for sample in samples:
                    usage.observe(sample)
                time.sleep(0.025)
        finally:
            if proc.poll() is None:
                proc.kill()
            proc.wait()

        log.seek(0)
        lines = log.read().splitlines()

    frame_count = sum(line.startswith("cycle=") for line in lines)
    if proc.returncode != 0 or frame_count != 3 * cycles or "shutdown complete" not in lines:
        raise RuntimeError(f"{mode}: resize failed (exit {proc.returncode}, frames {frame_count})")
    renderer = next((line for line in lines if line.startswith("Aether GPU renderer: ")), None)
    if mode == "gpu" and not renderer:
        raise RuntimeError("gpu: no hardware renderer was reported; a fallback is not a GPU sample")

    print(f"{mode}: {frame_count} frames, clean exit, {sample_rounds} fdinfo samples")
    if renderer:
        print(renderer)
    deltas = usage.delta_ns()
    if sample_rounds < 2 or not deltas:
        print("  no usable per-client DRM engine time; not measured")
    else:
        for engine, ns in sorted(deltas.items()):
            print(f"  {engine}: {ns / 1e6:.3f} ms of observed busy time")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, required=True, help="locally built Servo resize example")
    parser.add_argument("--cycles", type=int, default=30)
    args = parser.parse_args()
    if sys.platform != "linux":
        parser.error("Linux is required to read DRM fdinfo")
    if not 1 <= args.cycles <= 60:
        parser.error("--cycles must be between 1 and 60")
    binary = args.binary.resolve()
    if not binary.is_file() or not os.access(binary, os.X_OK):
        parser.error("provide a locally built executable resize example")
    for mode in ("software", "gpu"):
        run(binary, args.cycles, mode)


if __name__ == "__main__":
    main()
