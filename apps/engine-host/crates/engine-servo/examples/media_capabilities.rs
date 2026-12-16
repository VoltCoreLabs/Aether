//! Probe WAV metadata only, without playback or external resources.
use servo::{RenderingContext, SoftwareRenderingContext, WebViewBuilder};
use std::rc::Rc;
use std::thread;
use std::time::{Duration, Instant};

const SAMPLE_RATE: u32 = 8_000;
const DATA_BYTES: u32 = (SAMPLE_RATE / 10) * 2;

const PAGE: &str = r#"<!doctype html>
<meta charset="utf-8">
<title>Aether local WAV probe</title>
<body><script>
const audio = document.createElement('audio');
if (typeof audio.canPlayType !== 'function') {
    document.title = 'wav|no-api|none|none|n/a';
} else {
    const canPlay = audio.canPlayType('audio/wav') || 'none';
    function report(stage, detail) {
        const state = audio.paused ? 'paused' : 'playing';
        document.title = ['wav', stage, canPlay, detail, state].join('|');
    }
    audio.muted = true;
    audio.preload = 'metadata';
    audio.addEventListener('loadedmetadata', () => {
        report('metadata', Math.round(audio.duration * 1000));
    }, { once: true });
    audio.addEventListener('error', () => {
        report('error', audio.error?.code ?? 0);
    }, { once: true });
    document.body.appendChild(audio);
    report('pending', 'none');
    audio.src = '__SILENT_WAV__';
    audio.load();
}
</script></body>"#;

fn silence() -> Vec<u8> {
    let mut wav = Vec::with_capacity(44 + DATA_BYTES as usize);
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36 + DATA_BYTES).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes()); // PCM format chunk size
    wav.extend_from_slice(&1u16.to_le_bytes()); // PCM
    wav.extend_from_slice(&1u16.to_le_bytes()); // mono
    wav.extend_from_slice(&SAMPLE_RATE.to_le_bytes());
    wav.extend_from_slice(&(SAMPLE_RATE * 2).to_le_bytes()); // byte rate
    wav.extend_from_slice(&2u16.to_le_bytes()); // block alignment
    wav.extend_from_slice(&16u16.to_le_bytes()); // sample bits
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&DATA_BYTES.to_le_bytes());
    wav.resize(44 + DATA_BYTES as usize, 0);
    wav
}

fn data_url(mime: &str, data: &[u8]) -> String {
    let encoded = url::form_urlencoded::byte_serialize(data)
        .collect::<String>()
        .replace('+', "%20");
    format!("data:{mime},{encoded}")
}

fn main() {
    rustls::crypto::aws_lc_rs::default_provider()
        .install_default()
        .expect("TLS provider");
    let servo = servo::ServoBuilder::default().build();
    let surface = Rc::new(SoftwareRenderingContext::new((160u32, 90u32).into()).unwrap());
    surface.make_current().unwrap();
    let html = PAGE.replace("__SILENT_WAV__", &data_url("audio/wav", &silence()));
    let url = data_url("text/html;charset=utf-8", html.as_bytes());
    let view = WebViewBuilder::new(&servo, surface)
        .url(url.parse().unwrap())
        .build();
    view.show();

    let mut pending = None;
    let deadline = Instant::now() + Duration::from_secs(8);
    let result = loop {
        servo.spin_event_loop();
        if let Some(title) = view.page_title()
            && let Some(status) = title.strip_prefix("wav|")
        {
            let mut fields = status.split('|');
            let [stage, capability, detail, playback] =
                std::array::from_fn(|_| fields.next().expect("probe fields"));
            assert!(fields.next().is_none());
            assert!(matches!(capability, "none" | "maybe" | "probably"));
            if stage == "no-api" {
                break "WAV: HTMLMediaElement API unavailable".to_owned();
            }
            assert_eq!(playback, "paused", "the probe must not play audio");
            match stage {
                "metadata" => {
                    let duration: u32 = detail.parse().expect("WAV duration in milliseconds");
                    assert!((99..=101).contains(&duration), "unexpected WAV duration");
                    break format!("WAV canPlayType={capability}; metadata={duration} ms; paused");
                }
                "error" => {
                    let code: u16 = detail.parse().expect("HTMLMediaElement error code");
                    break format!("WAV canPlayType={capability}; media error={code}; paused");
                }
                "pending" => pending = Some(capability.to_owned()),
                _ => panic!("unexpected WAV probe stage: {stage}"),
            }
        }
        if Instant::now() >= deadline {
            let capability = pending.expect("WAV probe page did not initialize");
            break format!(
                "WAV canPlayType={capability}; metadata not observed before timeout; paused"
            );
        }
        thread::sleep(Duration::from_millis(10));
    };

    drop(view);
    servo.spin_event_loop();
    println!("{result}");
}

#[test]
fn silent_fixture_has_a_valid_pcm_header_and_length() {
    let wav = silence();
    assert_eq!(wav.len(), 1644);
    assert_eq!(&wav[..4], b"RIFF");
    assert_eq!(&wav[4..8], &1636u32.to_le_bytes());
    assert_eq!(&wav[8..16], b"WAVEfmt ");
    assert_eq!(&wav[20..22], &1u16.to_le_bytes());
    assert_eq!(&wav[22..24], &1u16.to_le_bytes());
    assert_eq!(&wav[24..28], &8_000u32.to_le_bytes());
    assert_eq!(&wav[34..36], &16u16.to_le_bytes());
    assert_eq!(&wav[36..40], b"data");
    assert_eq!(&wav[40..44], &1600u32.to_le_bytes());
    assert!(wav[44..].iter().all(|&byte| byte == 0));
}
