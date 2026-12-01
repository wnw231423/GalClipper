use crate::adapter::{
    PlaybackEvent, PlaybackItem, PlaybackMode, PlaybackObserver, PlaybackOutcome, PlaybackPlan,
    PlaybackSession,
};
use crate::catalog::Position;
use std::env;
use std::error::Error;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

const PLAY_RUNTIME_TJS: &str = include_str!("play-runtime.tjs");
const STARTUP_TIMEOUT: Duration = Duration::from_secs(60);

fn find_exe_in_game_dir(dir: &Path) -> Option<PathBuf> {
    if !dir.join("data.xp3").is_file() {
        return None;
    }
    for name in ["dracuriot64.exe", "dracuriot.exe"] {
        let exe = dir.join(name);
        if exe.is_file() {
            return Some(exe);
        }
    }
    None
}

fn validate_explicit_game_path(path: &Path) -> Result<PathBuf, Box<dyn Error>> {
    if path.is_file() {
        let parent = path.parent().ok_or("无效的游戏可执行文件路径")?;
        if !parent.join("data.xp3").is_file() {
            return Err(format!("{} 同级目录缺少 data.xp3", path.display()).into());
        }
        return Ok(std::path::absolute(path)?);
    }
    if path.is_dir() {
        if let Some(exe) = find_exe_in_game_dir(path) {
            return Ok(std::path::absolute(exe)?);
        }
        return Err(format!(
            "目录 {} 中未找到 dracuriot64.exe / dracuriot.exe 和 data.xp3",
            path.display()
        )
        .into());
    }
    Err(format!("找不到指定的游戏路径：{}", path.display()).into())
}

fn parse_library_folders_vdf(content: &str) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    for line in content.lines() {
        let trimmed = line.trim();
        let Some(rest) = trimmed.strip_prefix("\"path\"") else {
            continue;
        };
        let rest = rest.trim_start();
        let Some(rest) = rest.strip_prefix('"') else {
            continue;
        };
        let Some(raw) = rest.strip_suffix('"') else {
            continue;
        };
        if !raw.is_empty() {
            roots.push(PathBuf::from(raw.replace("\\\\", "\\")));
        }
    }
    roots
}

/// Resolves the DRACU-RIOT! executable path from `--game`, `GALC_GAME_DIR`, or Steam libraries.
pub fn resolve_game_executable(explicit: Option<&Path>) -> Result<PathBuf, Box<dyn Error>> {
    if let Some(path) = explicit {
        return validate_explicit_game_path(path);
    }
    if let Some(env_path) = env::var_os("GALC_GAME_DIR").filter(|s| !s.is_empty()) {
        return validate_explicit_game_path(Path::new(&env_path));
    }

    let mut steam_roots = Vec::new();
    let default_vdf = Path::new(r"C:\Program Files (x86)\Steam\steamapps\libraryfolders.vdf");
    if let Ok(vdf) = fs::read_to_string(default_vdf) {
        steam_roots.extend(parse_library_folders_vdf(&vdf));
    }
    for fallback in [
        r"D:\SteamLibrary",
        r"C:\Program Files (x86)\Steam",
        r"C:\SteamLibrary",
        r"E:\SteamLibrary",
    ] {
        let candidate = PathBuf::from(fallback);
        if !steam_roots.contains(&candidate) {
            steam_roots.push(candidate);
        }
    }

    for root in steam_roots {
        let game_dir = root.join("steamapps").join("common").join("Dracu-Riot");
        if let Some(exe) = find_exe_in_game_dir(&game_dir) {
            return Ok(exe);
        }
    }

    Err("未自动找到 DRACU-RIOT! 游戏目录，请使用 --game <游戏目录或exe> 或设置 GALC_GAME_DIR".into())
}

/// Generates a sequential KAG scenario script playing each selected position in order.
pub fn generate_playlist_ks(positions: &[Position]) -> String {
    let mut out = String::from("*entry\r\n[eval exp=\"gcInitPlayback()\"]\r\n");
    for idx in 0..positions.len() {
        let _ = write!(
            out,
            "\r\n*item_{idx}\r\n\
             [eval exp=\"gcPrepareItem({idx})\"]\r\n\
             [syscurrent name=\"start\"]\r\n\
             [initscene msgmode]\r\n\
             [linemode]\r\n\
             [scenestart storage=&tf.start_storage]\r\n\
             [eval exp=\"gcSeekItem({idx})\"]\r\n\
             [syscurrent name=\"game\"]\r\n\
             [eval exp=\"gcRestoreMode()\"]\r\n\
             [sceneplay]\r\n"
        );
    }
    out.push_str("\r\n*done\r\n[eval exp=\"gcFinishPlayback()\"]\r\n[s]\r\n");
    out
}

/// Encodes positions as tab-separated rows for `Array.load` in TJS.
pub fn encode_playlist_tsv(positions: &[Position]) -> String {
    let mut out = String::new();
    for pos in positions {
        let _ = write!(out, "{}\t{}\t{}\r\n", pos.storage, pos.label, pos.text_index);
    }
    out
}

/// Encodes text as UTF-16LE with BOM, as expected by Kirikiri KAG and TJS `Array.load`.
pub fn encode_utf16le_bom(text: &str) -> Vec<u8> {
    std::iter::once(0xFEFFu16)
        .chain(text.encode_utf16())
        .flat_map(u16::to_le_bytes)
        .collect()
}

/// Parses one line emitted by `play-runtime.tjs` into a generic [`PlaybackEvent`].
pub fn parse_runtime_event(
    line: &str,
    pid: Option<u32>,
    items: &[PlaybackItem],
) -> Result<Option<PlaybackEvent>, String> {
    if line == "entered" {
        return Ok(Some(PlaybackEvent::SessionStarted { pid }));
    }
    if let Some(rest) = line.strip_prefix("playing=") {
        let index_str = rest.split_whitespace().next().unwrap_or("");
        let index: usize = index_str
            .parse()
            .map_err(|_| format!("无法解析播放条目索引：{line}"))?;
        let item = items
            .get(index)
            .ok_or_else(|| format!("播放器返回了越界条目索引：{index}"))?;
        return Ok(Some(PlaybackEvent::LineStarted {
            index,
            position: item.position.clone(),
        }));
    }
    if let Some(rest) = line.strip_prefix("finished=") {
        let index: usize = rest
            .trim()
            .parse()
            .map_err(|_| format!("无法解析结束条目索引：{line}"))?;
        return Ok(Some(PlaybackEvent::LineFinished { index }));
    }
    if line == "playback-completed" {
        return Ok(Some(PlaybackEvent::Completed));
    }
    if line == "window-closed" {
        return Ok(Some(PlaybackEvent::WindowClosed));
    }
    if let Some(err) = line.strip_prefix("error=") {
        return Err(err.to_owned());
    }
    Ok(None)
}

fn read_report(path: &Path) -> Result<String, Box<dyn Error>> {
    let bytes = fs::read(path)?;
    if let Some(body) = bytes.strip_prefix(&[0xff, 0xfe]) {
        let (pairs, remainder) = body.as_chunks::<2>();
        if !remainder.is_empty() {
            return Err("UTF-16 报告文件截断".into());
        }
        let words: Vec<_> = pairs.iter().copied().map(u16::from_le_bytes).collect();
        return Ok(String::from_utf16(&words)?);
    }
    Ok(String::from_utf8(bytes)?
        .trim_start_matches('\u{feff}')
        .to_owned())
}

fn windows_argument(name: &str, path: &Path) -> Result<String, Box<dyn Error>> {
    let value = path.to_str().ok_or("路径包含无效 Unicode 字符")?;
    Ok(format!("-{name}={value}"))
}

/// Active Kirikiri Z playback session for DRACU-RIOT!.
pub struct KirikiriSession {
    child: Child,
    marker_path: PathBuf,
    active_path: PathBuf,
    items: Vec<PlaybackItem>,
}

impl KirikiriSession {
    pub fn launch(
        plan: &PlaybackPlan,
        run_dir: &Path,
    ) -> Result<Box<dyn PlaybackSession>, Box<dyn Error>> {
        if plan.items.is_empty() {
            return Err("没有需要播出的台词位置".into());
        }
        let executable = std::path::absolute(&plan.executable)?;
        let game_dir = executable.parent().ok_or("无效的游戏可执行文件路径")?;
        if !executable.is_file() || !game_dir.join("data.xp3").is_file() {
            return Err(format!("无效的游戏路径：{}", executable.display()).into());
        }

        let data_dir = run_dir.join("data");
        fs::create_dir_all(&data_dir)?;

        let positions: Vec<Position> = plan.items.iter().map(|i| i.position.clone()).collect();
        let script_path = run_dir.join("galclipper-play.tjs");
        fs::write(&script_path, PLAY_RUNTIME_TJS)?;
        fs::write(
            data_dir.join("playlist.ks"),
            encode_utf16le_bom(&generate_playlist_ks(&positions)),
        )?;
        fs::write(
            data_dir.join("playlist.tsv"),
            encode_utf16le_bom(&encode_playlist_tsv(&positions)),
        )?;
        if plan.mode == PlaybackMode::Automated {
            fs::write(data_dir.join("auto-mode"), b"1")?;
        }
        let active_path = data_dir.join("active");
        fs::write(&active_path, b"active")?;

        let child = Command::new(&executable)
            .current_dir(game_dir)
            .env("SteamAppId", "1340140")
            .arg(windows_argument("datapath", &data_dir)?)
            .arg(windows_argument("startup", &script_path)?)
            .stdin(Stdio::null())
            .stdout(fs::File::create(run_dir.join("stdout.log"))?)
            .stderr(fs::File::create(run_dir.join("stderr.log"))?)
            .spawn()?;

        Ok(Box::new(Self {
            child,
            marker_path: data_dir.join("entry.txt"),
            active_path,
            items: plan.items.clone(),
        }))
    }

    fn terminate_child(&mut self) {
        if let Ok(None) = self.child.try_wait() {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }

    fn drain_events(
        &mut self,
        processed_lines: &mut usize,
        entered: &mut bool,
        observer: &mut dyn PlaybackObserver,
    ) -> Result<Option<PlaybackOutcome>, Box<dyn Error>> {
        let Ok(report) = read_report(&self.marker_path) else {
            return Ok(None);
        };
        let pid = Some(self.child.id());
        let lines: Vec<&str> = report.lines().collect();
        for &line in lines.iter().skip(*processed_lines) {
            *processed_lines += 1;
            match parse_runtime_event(line, pid, &self.items) {
                Ok(Some(event)) => {
                    if matches!(event, PlaybackEvent::SessionStarted { .. }) {
                        *entered = true;
                    }
                    if let Err(err) = observer.on_event(&event) {
                        self.terminate_child();
                        return Err(err);
                    }
                    match event {
                        PlaybackEvent::Completed => return Ok(Some(PlaybackOutcome::Completed)),
                        PlaybackEvent::WindowClosed => {
                            return Ok(Some(PlaybackOutcome::WindowClosed));
                        }
                        _ => {}
                    }
                }
                Ok(None) => {}
                Err(msg) => {
                    return Err(format!("{msg}\n{report}").into());
                }
            }
        }
        Ok(None)
    }
}

impl PlaybackSession for KirikiriSession {
    fn run(
        mut self: Box<Self>,
        observer: &mut dyn PlaybackObserver,
    ) -> Result<PlaybackOutcome, Box<dyn Error>> {
        let startup_deadline = Instant::now() + STARTUP_TIMEOUT;
        let mut entered = false;
        let mut processed_lines = 0;

        let result = loop {
            match self.drain_events(&mut processed_lines, &mut entered, observer) {
                Ok(Some(outcome)) => break Ok(outcome),
                Ok(None) => {}
                Err(err) => break Err(err),
            }

            if let Some(status) = self.child.try_wait()? {
                if status.success() {
                    if entered {
                        match self.drain_events(&mut processed_lines, &mut entered, observer) {
                            Ok(Some(outcome)) => break Ok(outcome),
                            Ok(None) => {
                                observer.on_event(&PlaybackEvent::WindowClosed)?;
                                break Ok(PlaybackOutcome::WindowClosed);
                            }
                            Err(err) => break Err(err),
                        }
                    }
                } else if status.code() != Some(53) {
                    break Err(format!("游戏进程异常退出：{status}").into());
                }
            }

            if !entered && Instant::now() >= startup_deadline {
                self.terminate_child();
                break Err("游戏启动超时".into());
            }

            thread::sleep(Duration::from_millis(100));
        };

        let _ = fs::remove_file(&self.active_path);
        result
    }
}
