"""Summarize one desktop stream's opt-in GPUI next-frame callback diagnostics."""
from __future__ import annotations

from collections import Counter
from dataclasses import dataclass
import re


RECEIVED = re.compile(
    rb"WebContent received ([0-9]{1,4})x([0-9]{1,4}) frame \(([0-9]{1,8}) bytes\)"
    rb" seq=([1-9][0-9]{0,19})"
)
CALLBACK = re.compile(
    rb"WebContent presented seq=([1-9][0-9]{0,19})"
    rb" stage=gpui_next_frame receive_to_callback_us=([0-9]{1,39})"
)
SKIPPED = re.compile(rb"WebContent skipped seq=([1-9][0-9]{0,19}) reason=(closed|hidden|retired|superseded)")
PREFIXES = (b"WebContent received", b"WebContent presented", b"WebContent skipped")
MAX_SEQUENCE = (1 << 64) - 1


class TraceError(ValueError):
    """The log cannot be interpreted as one structured stream."""


@dataclass(frozen=True)
class FrameSummary:
    received: int
    callbacks: int
    skipped: int
    unresolved: int
    skips: tuple[tuple[str, int], ...]
    p50_us: int | None
    p95_us: int | None
    p99_us: int | None

    def format(self):
        def sample(value):
            return "n/a" if value is None else str(value)

        reasons = ",".join(f"{reason}:{count}" for reason, count in self.skips) or "none"
        return (
            f"GPUI next-frame callbacks: received={self.received} callbacks={self.callbacks} "
            f"skipped={self.skipped} skip_reasons={reasons} unresolved={self.unresolved}; "
            f"receive_to_callback p50_us={sample(self.p50_us)} p95_us={sample(self.p95_us)}"
            f" p99_us={sample(self.p99_us)}"
        )


def _nearest_rank(samples, percent):
    return samples[(len(samples) * percent + 99) // 100 - 1] if samples else None


def summarize(stderr: bytes) -> FrameSummary:
    """Parse one bounded smoke stderr buffer without repeating any raw log line."""
    last_received = 0
    pending = None
    skips = Counter()
    callbacks = []

    for line_number, line in enumerate(stderr.splitlines(), start=1):
        if not line.startswith(PREFIXES):
            continue
        if match := RECEIVED.fullmatch(line):
            width, height, size, sequence = map(int, match.groups())
            if not (1 <= width <= 4096 and 1 <= height <= 4096
                    and size == width * height * 4 and sequence <= MAX_SEQUENCE):
                raise TraceError(f"malformed frame receipt at line {line_number}")
            if sequence <= last_received:
                raise TraceError(f"duplicate frame receipt at line {line_number}")
            if sequence != last_received + 1:
                raise TraceError(f"frame receipt sequence gap at line {line_number}")
            if pending is not None:
                raise TraceError(f"prior frame unresolved at line {line_number}")
            pending = last_received = sequence
            continue

        callback = CALLBACK.fullmatch(line)
        skipped = SKIPPED.fullmatch(line)
        match = callback or skipped
        if not match:
            raise TraceError(f"malformed frame trace at line {line_number}")
        sequence = int(match[1])
        if sequence > MAX_SEQUENCE:
            raise TraceError(f"malformed frame disposition at line {line_number}")
        if sequence > last_received:
            raise TraceError(f"frame disposition without receipt at line {line_number}")
        if sequence != pending:
            raise TraceError(f"duplicate frame disposition at line {line_number}")

        if callback:
            callbacks.append(int(callback[2]))
        else:
            skips[skipped[2].decode("ascii")] += 1
        pending = None

    if not last_received:
        raise TraceError("no structured frame markers")
    callbacks.sort()
    return FrameSummary(
        received=last_received, callbacks=len(callbacks), skipped=sum(skips.values()),
        unresolved=int(pending is not None), skips=tuple(sorted(skips.items())),
        p50_us=_nearest_rank(callbacks, 50), p95_us=_nearest_rank(callbacks, 95),
        p99_us=_nearest_rank(callbacks, 99),
    )
