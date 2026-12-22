//! Metadata-only observer for the owned AE01 page-key test child, never a paint fence.
use std::sync::atomic::{AtomicU8, Ordering};

const ARMED: u8 = 0x80;
const FINISHED: u8 = 0x40;
const REQUEST: u8 = 1;
const SCRIPT: u8 = 2;
const PAINT: u8 = 4;
const EXIT: u8 = 8;
const ALL_HOPS: u8 = REQUEST | SCRIPT | PAINT;

#[derive(Default)]
struct Phases(AtomicU8);
static PHASES: Phases = Phases(AtomicU8::new(0));

fn bit(target: &str) -> Option<u8> {
    // Exact trace targets in the locked Servo 0.9 constellation/paint crates.
    Some(match target {
        "constellation<embedder@RequestScreenshotReadiness" => REQUEST,
        "constellation<script@RespondToScreenshotReadinessRequest" => SCRIPT,
        "paint<constellation@ScreenshotReadinessResponse" => PAINT,
        "paint<constellation@PipelineExited" => EXIT,
        _ => return None,
    })
}

impl log::Log for Phases {
    fn enabled(&self, meta: &log::Metadata<'_>) -> bool {
        meta.level() == log::Level::Trace && bit(meta.target()).is_some()
    }

    fn log(&self, record: &log::Record<'_>) {
        // Never access record.args(), source locations, URLs, IDs or image bytes.
        if record.level() == log::Level::Trace
            && let Some(flag) = bit(record.target())
        {
            let _ = self
                .0
                .try_update(Ordering::Relaxed, Ordering::Relaxed, |state| {
                    (state & ARMED != 0).then_some(state | flag)
                });
        }
    }

    fn flush(&self) {}
}

pub struct Probe {
    positive_control: bool,
    installed: bool,
}

impl Probe {
    pub fn from_test_args(page_key_arg: &str) -> Option<Self> {
        let mut args = std::env::args_os().skip(1);
        for expected in ["--stream", "--history-availability", page_key_arg] {
            if args.next()?.as_os_str() != expected {
                return None;
            }
        }
        let positive_control = match args.next()?.to_str()? {
            "--observe-ae01-overlap" => false,
            "--observe-ae01-stable" => true,
            _ => return None,
        };
        if args.next().is_some() {
            return None;
        }
        let installed =
            log::STATIC_MAX_LEVEL >= log::LevelFilter::Trace && log::set_logger(&PHASES).is_ok();
        if installed {
            log::set_max_level(log::LevelFilter::Trace);
        }
        Some(Self {
            positive_control,
            installed,
        })
    }

    pub fn arm(&self) {
        // Exactly one resize per owned child. Never pool messages across screenshots.
        let _ = PHASES
            .0
            .compare_exchange(0, ARMED, Ordering::Relaxed, Ordering::Relaxed);
    }

    pub fn finish(&self, painted: bool) {
        let bits = PHASES.0.swap(FINISHED, Ordering::Relaxed);
        if bits & ARMED == 0 {
            return;
        }
        let calibrated =
            self.positive_control && painted && self.installed && bits & ALL_HOPS == ALL_HOPS;
        let mode = if self.positive_control {
            "stable"
        } else {
            "overlap"
        };
        eprintln!(
            "AE01 resize phase sample: mode={mode} observer_installed={} painted={painted} \
             request_seen={} script_response_seen={} paint_response_seen={} pipeline_exit_seen={} stable_calibrated={calibrated}",
            self.installed,
            bits & REQUEST != 0,
            bits & SCRIPT != 0,
            bits & PAINT != 0,
            bits & EXIT != 0,
        );
        // Missing records do not change the original functional outcome. Interpret the
        // overlap sample only with a calibrated positive control from the same binary.
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use log::Log;
    use std::fmt;
    struct NeverFormat;
    impl fmt::Display for NeverFormat {
        fn fmt(&self, _: &mut fmt::Formatter<'_>) -> fmt::Result {
            panic!("formatted record arguments")
        }
    }

    #[test]
    fn sample_is_bounded_to_one_capture_and_only_allowlisted_trace_metadata() {
        let state = Phases::default();
        let log = |target, level| {
            state.log(
                &log::Record::builder()
                    .level(level)
                    .target(target)
                    .args(format_args!("{}", NeverFormat))
                    .build(),
            )
        };
        let request = "constellation<embedder@RequestScreenshotReadiness";
        log(request, log::Level::Trace);
        assert_eq!(state.0.load(Ordering::Relaxed), 0);
        state.0.store(ARMED, Ordering::Relaxed);
        log(request, log::Level::Debug);
        log(
            "constellation<embedder@RequestScreenshotReadinessOther",
            log::Level::Trace,
        );
        assert_eq!(state.0.load(Ordering::Relaxed), ARMED);
        for target in [
            request,
            "constellation<script@RespondToScreenshotReadinessRequest",
            "paint<constellation@ScreenshotReadinessResponse",
            "paint<constellation@PipelineExited",
            request,
        ] {
            log(target, log::Level::Trace);
        }
        assert_eq!(
            state.0.swap(FINISHED, Ordering::Relaxed),
            ARMED | ALL_HOPS | EXIT
        );
        log(request, log::Level::Trace);
        assert_eq!(state.0.load(Ordering::Relaxed), FINISHED);
    }
}
