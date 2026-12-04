use galclipper::dracuriot::DracuRiotAdapter;
use galclipper::recorder::{
    wasapi_loopback::WasapiLoopbackCapture,
    win32_window::{compute_client_crop, find_window_for_pid},
};
use galclipper::{
    DisplayTarget, GameOptionValues, Language, PlaybackEvent, PlaybackItem, PlaybackMode,
    PlaybackObserver, PlaybackOptions, PlaybackOutcome, Position, RecordingHint, RuntimeTuning,
    TransitionConfig, TransitionKind, workflow,
};
use std::error::Error;
use std::fs;
use std::num::NonZeroU32;
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

fn unique_temp_dir(prefix: &str) -> PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    std::env::temp_dir().join(format!("{prefix}-{stamp}-{}", std::process::id()))
}

#[test]
#[ignore = "requires local DRACU-RIOT! installation and Windows 10 20348+ / Windows 11"]
fn live_wasapi_loopback_captures_dracuriot_audio() {
    struct AudioCheckObserver {
        pcm_path: PathBuf,
        capture: Option<WasapiLoopbackCapture>,
        hwnd: Option<u64>,
        line_ready_seen: bool,
    }

    impl PlaybackObserver for AudioCheckObserver {
        fn on_event(&mut self, event: &PlaybackEvent) -> Result<(), Box<dyn Error>> {
            match event {
                PlaybackEvent::WindowReady { pid, .. } => {
                    let pid = (*pid).ok_or("missing pid")?;
                    let hwnd = find_window_for_pid(pid, Duration::from_secs(10))?;
                    let crop = compute_client_crop(hwnd)?;
                    println!(
                        "live window ready: hwnd={hwnd} client={}x{}",
                        crop.width, crop.height
                    );
                    assert_eq!(
                        (crop.width, crop.height),
                        (1920, 1080),
                        "expected borderless 1920x1080 client area"
                    );
                    let cap = WasapiLoopbackCapture::start(pid, &self.pcm_path)?;
                    cap.begin_recording(Instant::now());
                    self.hwnd = Some(hwnd);
                    self.capture = Some(cap);
                }
                PlaybackEvent::LineReady { index: 0, .. } => {
                    self.line_ready_seen = true;
                }
                _ => {}
            }
            Ok(())
        }
    }

    let dir = unique_temp_dir("galc-live-audio-test");
    fs::create_dir_all(&dir).unwrap();
    let pcm_path = dir.join("audio.pcm");
    let items = vec![PlaybackItem {
        position: Position {
            storage: "x_★本編－その２（覚醒）.ks".into(),
            label: "*dummy1".into(),
            text_index: NonZeroU32::new(8).unwrap(),
        },
        speaker: "美羽".into(),
        text: "「早上好，佑斗」".into(),
        language: Some(Language::SimplifiedChinese),
    }];

    let mut observer = AudioCheckObserver {
        pcm_path: pcm_path.clone(),
        capture: None,
        hwnd: None,
        line_ready_seen: false,
    };

    let outcome = workflow::play_items(
        &DracuRiotAdapter,
        None,
        items,
        PlaybackOptions {
            mode: PlaybackMode::Automated,
            transition: TransitionConfig::new(TransitionKind::None, Some(0)).unwrap(),
            display: DisplayTarget::Size {
                width: 1920,
                height: 1080,
            },
            fallback_language: Language::SimplifiedChinese,
            game_options: GameOptionValues::new(),
            recording: Some(RecordingHint::default()),
            runtime: RuntimeTuning::default(),
        },
        &mut observer,
    )
    .unwrap();
    assert_eq!(outcome, PlaybackOutcome::Completed);
    assert!(observer.hwnd.is_some());
    assert!(observer.line_ready_seen);

    let frames = observer.capture.take().unwrap().stop().unwrap();
    assert!(frames > 48_000, "expected >1s of audio frames, got {frames}");

    let raw = fs::read(&pcm_path).unwrap();
    let peak = raw
        .chunks_exact(2)
        .map(|c| i16::from_le_bytes([c[0], c[1]]).saturating_abs())
        .max()
        .unwrap_or(0);
    println!(
        "live audio check: hwnd={:?} frames={frames} peak_i16={peak}",
        observer.hwnd
    );
    assert!(peak > 500, "captured audio appears silent (peak={peak})");

    let _ = fs::remove_dir_all(&dir);
}
