pub mod wasapi_loopback;
pub mod win32_window;

use crate::adapter::{DisplayTarget, PlaybackEvent, PlaybackItem, PlaybackObserver};
use crate::catalog::Position;
use crate::config::{AppConfig, EncodingConfig};
use std::env;
use std::error::Error;
use std::fmt::Write as _;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use wasapi_loopback::{BYTES_PER_FRAME, SAMPLE_RATE, WasapiLoopbackCapture};

static REC_COUNTER: AtomicU64 = AtomicU64::new(0);

pub const DEFAULT_FPS: u32 = 30;
pub const MIN_FPS: u32 = 15;
pub const MAX_FPS: u32 = 60;

/// Configuration for [`SegmentRecorder`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecorderOptions {
    pub output_dir: PathBuf,
    pub fps: u32,
    pub post_line_wait_ms: u32,
    pub display: DisplayTarget,
    pub capture_cursor: bool,
    pub ffmpeg_path: String,
    pub encoding: EncodingConfig,
    pub window_find_timeout_secs: u64,
    pub first_frame_timeout_secs: u64,
    pub ffmpeg_stats_period_ms: u32,
}

impl RecorderOptions {
    pub fn new(output_dir: PathBuf) -> Self {
        Self::from_config(output_dir, &AppConfig::default())
    }

    pub fn from_config(output_dir: PathBuf, config: &AppConfig) -> Self {
        Self {
            output_dir,
            fps: config.recording.fps,
            post_line_wait_ms: config.recording.post_line_wait_ms,
            display: config.recording.display,
            capture_cursor: config.recording.capture_cursor,
            ffmpeg_path: config.recording.ffmpeg_path.clone(),
            encoding: config.encoding.clone(),
            window_find_timeout_secs: config.runtime.window_find_timeout_secs,
            first_frame_timeout_secs: config.runtime.first_frame_timeout_secs,
            ffmpeg_stats_period_ms: config.runtime.ffmpeg_stats_period_ms,
        }
    }
}

/// Returns an FFmpeg `-vf` scale/pad expression only when `display` asks for a specific size
/// that differs from the actual captured client dimensions.
pub fn compute_export_scale_filter(
    display: DisplayTarget,
    captured_size: Option<(u32, u32)>,
) -> Option<String> {
    let DisplayTarget::Size { width, height } = display else {
        return None;
    };
    if captured_size == Some((width, height)) {
        return None;
    }
    Some(format!(
        "scale={width}:{height}:flags=lanczos:force_original_aspect_ratio=decrease,\
         pad={width}:{height}:(ow-iw)/2:(oh-ih)/2"
    ))
}

/// Metadata for one recorded dialogue clip written to `manifest.json`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClipRecord {
    pub index: usize,
    pub file: String,
    pub speaker: String,
    pub text: String,
    pub position: Position,
    pub start_ms: u64,
    pub end_ms: u64,
    pub duration_ms: u64,
}

/// Formats the zero-padded sequential MP4 filename for 0-based `index` out of `total` clips.
pub fn clip_filename(index: usize, total: usize) -> String {
    let width = total.max(1).to_string().len().max(3);
    format!("{:0width$}.mp4", index + 1)
}

fn push_json_escaped(out: &mut String, value: &str) {
    out.push('"');
    for ch in value.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c < '\u{20}' => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

/// Formats clip metadata as a clean UTF-8 JSON document.
pub fn format_manifest_json(clips: &[ClipRecord]) -> String {
    let mut out = String::from("{\n  \"clips\": [\n");
    for (i, clip) in clips.iter().enumerate() {
        out.push_str("    {\n");
        let _ = writeln!(out, "      \"index\": {},", clip.index + 1);
        out.push_str("      \"file\": ");
        push_json_escaped(&mut out, &clip.file);
        out.push_str(",\n      \"speaker\": ");
        push_json_escaped(&mut out, &clip.speaker);
        out.push_str(",\n      \"text\": ");
        push_json_escaped(&mut out, &clip.text);
        out.push_str(",\n      \"storage\": ");
        push_json_escaped(&mut out, &clip.position.storage);
        out.push_str(",\n      \"label\": ");
        push_json_escaped(&mut out, &clip.position.label);
        let _ = writeln!(
            out,
            ",\n      \"text_index\": {},",
            clip.position.text_index
        );
        let _ = writeln!(out, "      \"start_ms\": {},", clip.start_ms);
        let _ = writeln!(out, "      \"end_ms\": {},", clip.end_ms);
        let _ = writeln!(out, "      \"duration_ms\": {}", clip.duration_ms);
        out.push_str(if i + 1 < clips.len() {
            "    },\n"
        } else {
            "    }\n"
        });
    }
    out.push_str("  ]\n}\n");
    out
}

fn ensure_ffmpeg_available(ffmpeg_path: &Path) -> Result<(), Box<dyn Error>> {
    let out = Command::new(ffmpeg_path)
        .arg("-version")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|e| {
            format!(
                "未找到 ffmpeg（{}）：{e}。可将独立的 ffmpeg.exe 放到 deps/ffmpeg/ffmpeg.exe 或运行 python tools/bundle_release.py --sync-deps",
                ffmpeg_path.display()
            )
        })?;
    if !out.success() {
        return Err(format!(
            "{} -version 执行失败，请检查 ffmpeg 是否完整",
            ffmpeg_path.display()
        )
        .into());
    }
    Ok(())
}

fn format_seconds(ms: u64) -> String {
    format!("{:.3}", (ms as f64) / 1000.0)
}

struct ActiveCapture {
    ffmpeg: Child,
    progress_thread: Option<JoinHandle<()>>,
    audio: Option<WasapiLoopbackCapture>,
    session_t0: Instant,
    captured_size: Option<(u32, u32)>,
    video_path: PathBuf,
    audio_path: PathBuf,
    capture_log_path: PathBuf,
}

impl ActiveCapture {
    fn shutdown_processes(&mut self) {
        if let Ok(None) = self.ffmpeg.try_wait() {
            if let Some(mut stdin) = self.ffmpeg.stdin.take() {
                let _ = stdin.write_all(b"q\n");
                let _ = stdin.flush();
            }
            let deadline = Instant::now() + Duration::from_secs(10);
            loop {
                match self.ffmpeg.try_wait() {
                    Ok(Some(_)) => break,
                    Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(50)),
                    _ => {
                        let _ = self.ffmpeg.kill();
                        let _ = self.ffmpeg.wait();
                        break;
                    }
                }
            }
        }
        if let Some(handle) = self.progress_thread.take() {
            let _ = handle.join();
        }
        if let Some(audio) = self.audio.take() {
            let _ = audio.stop();
        }
    }
}

impl Drop for ActiveCapture {
    fn drop(&mut self) {
        self.shutdown_processes();
    }
}

/// Records an automated playback session and slices each dialogue line into an individual MP4 file.
pub struct SegmentRecorder {
    items: Vec<PlaybackItem>,
    options: RecorderOptions,
    work_dir: PathBuf,
    capture: Option<ActiveCapture>,
    anchor: Option<(u64, u64)>,
    fallback_starts: Vec<Option<u64>>,
    ready_starts: Vec<Option<u64>>,
    ends: Vec<Option<u64>>,
    aborted: bool,
    keep_work_dir: bool,
}

impl SegmentRecorder {
    pub fn new(
        items: Vec<PlaybackItem>,
        mut options: RecorderOptions,
    ) -> Result<Self, Box<dyn Error>> {
        if items.is_empty() {
            return Err("没有需要录制的台词位置".into());
        }
        let resolved_ffmpeg = crate::deps::resolve_ffmpeg(&options.ffmpeg_path);
        ensure_ffmpeg_available(&resolved_ffmpeg.path)?;
        options.ffmpeg_path = resolved_ffmpeg.path.to_string_lossy().into_owned();
        fs::create_dir_all(&options.output_dir)?;

        let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_millis();
        let seq = REC_COUNTER.fetch_add(1, Ordering::Relaxed);
        let work_dir = env::temp_dir().join("galclipper").join(format!(
            "rec-{stamp}-{}-{seq}",
            std::process::id()
        ));
        fs::create_dir_all(&work_dir)?;

        let count = items.len();
        Ok(Self {
            items,
            options,
            work_dir,
            capture: None,
            anchor: None,
            fallback_starts: vec![None; count],
            ready_starts: vec![None; count],
            ends: vec![None; count],
            aborted: false,
            keep_work_dir: false,
        })
    }

    fn resolve_timestamp_ms(&self, game_tick_ms: Option<u64>) -> u64 {
        let Some(cap) = self.capture.as_ref() else {
            return 0;
        };
        if let (Some((anchor_session_ms, anchor_game_tick)), Some(tick)) =
            (self.anchor, game_tick_ms)
            && tick >= anchor_game_tick
        {
            return anchor_session_ms.saturating_add(tick - anchor_game_tick);
        }
        cap.session_t0.elapsed().as_millis() as u64
    }

    fn start_capture(&mut self, pid: u32) -> Result<(), Box<dyn Error>> {
        if self.capture.is_some() {
            return Ok(());
        }
        let window_timeout = Duration::from_secs(self.options.window_find_timeout_secs);
        let hwnd = win32_window::find_window_for_pid(pid, window_timeout)?;
        let captured_size = win32_window::compute_client_crop(hwnd)
            .ok()
            .map(|c| (c.width, c.height));

        let video_path = self.work_dir.join("session_video.mkv");
        let audio_path = self.work_dir.join("session_audio.pcm");
        let capture_log_path = self.work_dir.join("ffmpeg-capture.log");

        let audio = WasapiLoopbackCapture::start(pid, &audio_path)?;

        let cursor_flag = u8::from(self.options.capture_cursor);
        let filter = format!(
            "gfxcapture=hwnd={hwnd}:capture_cursor={cursor_flag}:capture_border=0:display_border=0:\
             max_framerate={}:width=-2:height=-2,hwdownload,format=bgra,fps={}",
            self.options.fps, self.options.fps
        );
        let stats_period = format_seconds(u64::from(self.options.ffmpeg_stats_period_ms));
        let capture_crf = self.options.encoding.capture_crf.to_string();
        let capture_gop = self.options.encoding.capture_gop.to_string();

        let mut ffmpeg = Command::new(&self.options.ffmpeg_path)
            .args([
                "-hide_banner",
                "-loglevel",
                "warning",
                "-nostats",
                "-stats_period",
                &stats_period,
                "-progress",
                "pipe:1",
                "-y",
                "-filter_complex",
                &filter,
                "-c:v",
                "libx264",
                "-preset",
                &self.options.encoding.capture_preset,
                "-tune",
                "zerolatency",
                "-crf",
                &capture_crf,
                "-g",
                &capture_gop,
                "-pix_fmt",
                "yuv420p",
            ])
            .arg(&video_path)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(File::create(&capture_log_path)?)
            .spawn()
            .map_err(|e| format!("启动 ffmpeg 画面采集失败：{e}"))?;

        let stdout = ffmpeg.stdout.take().ok_or("无法读取 ffmpeg 进度输出")?;
        let (first_frame_tx, first_frame_rx) = mpsc::channel::<Result<u64, String>>();
        let progress_thread = thread::spawn(move || {
            let reader = BufReader::new(stdout);
            let mut signaled = false;
            let mut latest_frame = 0u64;
            let mut latest_out_time_us = None;
            for line in reader.lines() {
                match line {
                    Ok(line) => {
                        if !signaled {
                            if let Some(val) = line.strip_prefix("frame=") {
                                latest_frame = val.trim().parse::<u64>().unwrap_or(0);
                            } else if let Some(val) = line.strip_prefix("out_time_us=") {
                                if let Ok(us) = val.trim().parse::<u64>() {
                                    latest_out_time_us = Some(us);
                                }
                            } else if line.starts_with("progress=") && latest_frame >= 1 {
                                signaled = true;
                                let _ = first_frame_tx.send(Ok(latest_out_time_us.unwrap_or(0)));
                            }
                        }
                    }
                    Err(err) => {
                        if !signaled {
                            let _ = first_frame_tx.send(Err(format!("读取 ffmpeg 输出失败：{err}")));
                        }
                        break;
                    }
                }
            }
            if !signaled {
                let _ = first_frame_tx.send(Err("ffmpeg 在采集到首帧前提前退出".into()));
            }
        });

        let first_frame_timeout = Duration::from_secs(self.options.first_frame_timeout_secs);
        let initial_out_time_us = match first_frame_rx.recv_timeout(first_frame_timeout) {
            Ok(Ok(us)) => us,
            Ok(Err(msg)) => {
                let _ = ffmpeg.kill();
                let _ = ffmpeg.wait();
                let _ = progress_thread.join();
                let _ = audio.stop();
                let log = fs::read_to_string(&capture_log_path).unwrap_or_default();
                self.keep_work_dir = true;
                return Err(format!("{msg}\n{log}").into());
            }
            Err(_) => {
                let _ = ffmpeg.kill();
                let _ = ffmpeg.wait();
                let _ = progress_thread.join();
                let _ = audio.stop();
                let log = fs::read_to_string(&capture_log_path).unwrap_or_default();
                self.keep_work_dir = true;
                return Err(format!("等待 ffmpeg 首帧采集超时\n{log}").into());
            }
        };

        let video_elapsed = Duration::from_micros(initial_out_time_us);
        let session_t0 = Instant::now()
            .checked_sub(video_elapsed)
            .unwrap_or_else(Instant::now);
        audio.begin_recording(session_t0);

        self.capture = Some(ActiveCapture {
            ffmpeg,
            progress_thread: Some(progress_thread),
            audio: Some(audio),
            session_t0,
            captured_size,
            video_path,
            audio_path,
            capture_log_path,
        });
        Ok(())
    }

    fn slice_clip(
        options: &RecorderOptions,
        video_path: &Path,
        audio_path: &Path,
        output_path: &Path,
        start_ms: u64,
        duration_ms: u64,
        scale_filter: Option<&str>,
        log_path: &Path,
    ) -> Result<(), Box<dyn Error>> {
        let temp_out = output_path.with_extension("tmp.mp4");
        let _ = fs::remove_file(&temp_out);

        let start_sec = format_seconds(start_ms);
        let dur_sec = format_seconds(duration_ms);
        let export_crf = options.encoding.export_crf.to_string();
        let audio_bitrate = format!("{}k", options.encoding.audio_bitrate_kbps);

        let mut cmd = Command::new(&options.ffmpeg_path);
        cmd.args(["-hide_banner", "-loglevel", "warning", "-y", "-ss", &start_sec, "-i"])
            .arg(video_path)
            .args([
                "-ss",
                &start_sec,
                "-f",
                "s16le",
                "-ar",
                &SAMPLE_RATE.to_string(),
                "-ac",
                "2",
                "-i",
            ])
            .arg(audio_path)
            .args(["-t", &dur_sec, "-map", "0:v:0", "-map", "1:a:0"]);
        if let Some(vf) = scale_filter {
            cmd.args(["-vf", vf]);
        }
        let status = cmd
            .args([
                "-c:v",
                "libx264",
                "-preset",
                &options.encoding.export_preset,
                "-crf",
                &export_crf,
                "-pix_fmt",
                "yuv420p",
                "-c:a",
                "aac",
                "-b:a",
                &audio_bitrate,
                "-ar",
                &SAMPLE_RATE.to_string(),
                "-ac",
                "2",
                "-movflags",
                "+faststart",
            ])
            .arg(&temp_out)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(File::create(log_path)?)
            .status()?;

        if !status.success() {
            let log = fs::read_to_string(log_path).unwrap_or_default();
            let _ = fs::remove_file(&temp_out);
            return Err(format!("ffmpeg 切片导出 {} 失败（{status}）：\n{log}", output_path.display()).into());
        }
        let meta = fs::metadata(&temp_out)?;
        if meta.len() == 0 {
            let _ = fs::remove_file(&temp_out);
            return Err(format!("ffmpeg 导出了空视频文件：{}", output_path.display()).into());
        }
        fs::rename(&temp_out, output_path)?;
        Ok(())
    }

    /// Finalizes live capture, slices each recorded dialogue line into its own MP4, and writes `manifest.json`.
    pub fn finalize(mut self) -> Result<Vec<ClipRecord>, Box<dyn Error>> {
        self.keep_work_dir = true;
        let mut capture = self
            .capture
            .take()
            .ok_or("未初始化录制会话，无法导出视频")?;

        if let Some(mut stdin) = capture.ffmpeg.stdin.take() {
            let _ = stdin.write_all(b"q\n");
            let _ = stdin.flush();
        }
        let deadline = Instant::now() + Duration::from_secs(10);
        let ffmpeg_status = loop {
            match capture.ffmpeg.try_wait()? {
                Some(status) => break Some(status),
                None if Instant::now() < deadline => thread::sleep(Duration::from_millis(50)),
                None => {
                    let _ = capture.ffmpeg.kill();
                    let _ = capture.ffmpeg.wait();
                    break None;
                }
            }
        };
        if let Some(handle) = capture.progress_thread.take() {
            let _ = handle.join();
        }
        let frames_written = if let Some(audio) = capture.audio.take() {
            audio.stop()?
        } else {
            0
        };

        if self.aborted {
            return Err("游戏窗口提前关闭，录制未完成".into());
        }
        if !capture.video_path.is_file() || fs::metadata(&capture.video_path)?.len() == 0 {
            let log = fs::read_to_string(&capture.capture_log_path).unwrap_or_default();
            return Err(format!("临时录屏文件无效（{ffmpeg_status:?}）\n{log}").into());
        }
        if !capture.audio_path.is_file()
            || frames_written == 0
            || fs::metadata(&capture.audio_path)?.len() < BYTES_PER_FRAME as u64
        {
            return Err("临时进程音频文件为空，未能捕获游戏声音".into());
        }

        let total = self.items.len();
        let scale_filter =
            compute_export_scale_filter(self.options.display, capture.captured_size);
        let mut clips = Vec::with_capacity(total);
        for (i, item) in self.items.iter().enumerate() {
            let start_ms = self.ready_starts[i]
                .or(self.fallback_starts[i])
                .ok_or_else(|| format!("缺少第 {} 条台词的开始时间戳", i + 1))?;
            let end_ms = self.ends[i]
                .ok_or_else(|| format!("缺少第 {} 条台词的结束时间戳", i + 1))?;
            if end_ms <= start_ms {
                return Err(format!(
                    "第 {} 条台词时间区间无效：start={start_ms}ms, end={end_ms}ms",
                    i + 1
                )
                .into());
            }
            let duration_ms = end_ms - start_ms;
            let file = clip_filename(i, total);
            let output_path = self.options.output_dir.join(&file);
            let log_path = self.work_dir.join(format!("slice-{i}.log"));
            Self::slice_clip(
                &self.options,
                &capture.video_path,
                &capture.audio_path,
                &output_path,
                start_ms,
                duration_ms,
                scale_filter.as_deref(),
                &log_path,
            )?;
            clips.push(ClipRecord {
                index: i,
                file,
                speaker: item.speaker.clone(),
                text: item.text.clone(),
                position: item.position.clone(),
                start_ms,
                end_ms,
                duration_ms,
            });
        }

        let manifest_path = self.options.output_dir.join("manifest.json");
        let manifest_tmp = self.options.output_dir.join("manifest.json.tmp");
        fs::write(&manifest_tmp, format_manifest_json(&clips))?;
        fs::rename(&manifest_tmp, &manifest_path)?;

        self.keep_work_dir = false;
        let _ = fs::remove_dir_all(&self.work_dir);
        Ok(clips)
    }
}

impl PlaybackObserver for SegmentRecorder {
    fn on_event(&mut self, event: &PlaybackEvent) -> Result<(), Box<dyn Error>> {
        match event {
            PlaybackEvent::WindowReady { pid, .. } => {
                let pid = (*pid).ok_or("无法获取游戏进程 PID，不能启动录制")?;
                self.start_capture(pid)?;
            }
            PlaybackEvent::RecorderSynced { game_tick_ms } => {
                if let Some(cap) = self.capture.as_ref() {
                    self.anchor = Some((cap.session_t0.elapsed().as_millis() as u64, *game_tick_ms));
                }
            }
            PlaybackEvent::LineStarted {
                index,
                game_tick_ms,
                ..
            } => {
                let ts = self.resolve_timestamp_ms(*game_tick_ms);
                if let Some(slot) = self.fallback_starts.get_mut(*index) {
                    *slot = Some(ts);
                }
            }
            PlaybackEvent::LineReady {
                index,
                game_tick_ms,
            } => {
                let ts = self.resolve_timestamp_ms(*game_tick_ms);
                if let Some(slot) = self.ready_starts.get_mut(*index) {
                    *slot = Some(ts);
                }
            }
            PlaybackEvent::LineFinished {
                index,
                game_tick_ms,
            } => {
                let ts = self.resolve_timestamp_ms(*game_tick_ms);
                if let Some(slot) = self.ends.get_mut(*index) {
                    *slot = Some(ts);
                }
            }
            PlaybackEvent::WindowClosed => {
                self.aborted = true;
            }
            PlaybackEvent::SessionStarted { .. } | PlaybackEvent::Completed => {}
        }
        Ok(())
    }
}

impl Drop for SegmentRecorder {
    fn drop(&mut self) {
        self.capture.take();
        if !self.keep_work_dir {
            let _ = fs::remove_dir_all(&self.work_dir);
        }
    }
}
