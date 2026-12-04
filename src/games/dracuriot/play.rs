use super::options::{self, SubtitleConfig};
use crate::adapter::{
    DisplayTarget, GameOptionValues, PlaybackEvent, PlaybackItem, PlaybackMode, PlaybackObserver,
    PlaybackOutcome, PlaybackPlan, PlaybackSession, RuntimeTuning, TransitionConfig,
};
use crate::catalog::{Language, Position};
use std::env;
use std::error::Error;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

const PLAY_RUNTIME_TJS: &str = include_str!("runtime/play.tjs");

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
    let mut out = String::from(
        "*entry\r\n\
         [eval exp=\"gcInitPlayback()\"]\r\n\
         [syscover visible=false]\r\n\
         [startanchor cond=!kag.startAnchorEnabled]\r\n\
         [clearvar]\r\n\
         [store enabled=true]\r\n\
         [historyopt uiload]\r\n\
         [sysinit]\r\n\
         [initscene msgmode]\r\n\
         [quickmenu fadein]\r\n\
         [sysupdate]\r\n\
         [eval exp=\"gcPrepareWindowForSession()\"]\r\n\
         [wait time=&tf.gcWindowWait cond=\"tf.gcWindowWait > 0\" canskip=false]\r\n\
         [eval exp=\"gcApplyDisplayTarget()\"]\r\n\
         [wait time=&tf.gcDisplayWait cond=\"tf.gcDisplayWait > 0\" canskip=false]\r\n\
         [eval exp=\"gcWaitRecorderReady()\"]\r\n\
         [waittrig name=\"gc_record_go\" cond=\"tf.gcRecordMode\" canskip=false]\r\n",
    );
    for idx in 0..positions.len() {
        let _ = write!(
            out,
            "\r\n*item_{idx}\r\n\
             [eval exp=\"gcPrepareItem({idx})\"]\r\n\
             [wait time=&tf.gcFadeWait cond=\"tf.gcFadeWait > 0\" canskip=false]\r\n\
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

/// Maps a [`Language`] to DRACU-RIOT!'s numeric `LanguageTags` index (`jp=0, en=1, cn=2, tw=3`).
pub fn dracuriot_lang_index(language: Language) -> i32 {
    match language {
        Language::Japanese => 0,
        Language::English => 1,
        Language::SimplifiedChinese => 2,
        Language::TraditionalChinese => 3,
    }
}

/// Encodes default primary and secondary subtitle indices (`-1` disables the second subtitle).
pub fn encode_subtitle_tsv(subtitle: SubtitleConfig) -> String {
    let main_idx = dracuriot_lang_index(subtitle.primary);
    let sub_idx = subtitle
        .secondary
        .filter(|&s| s != subtitle.primary)
        .map(dracuriot_lang_index)
        .unwrap_or(-1);
    format!("{main_idx}\t{sub_idx}\r\n")
}

/// Encodes playlist items with per-item resolved subtitle indices (`main\tsub`) for TJS.
pub fn encode_playlist_items_tsv(
    items: &[PlaybackItem],
    fallback_language: Language,
    game_options: &GameOptionValues,
) -> String {
    let mut out = String::new();
    for item in items {
        let sub = options::resolve_subtitle(game_options, item.language.unwrap_or(fallback_language));
        let main_idx = dracuriot_lang_index(sub.primary);
        let sub_idx = sub
            .secondary
            .filter(|&s| s != sub.primary)
            .map(dracuriot_lang_index)
            .unwrap_or(-1);
        let _ = write!(
            out,
            "{}\t{}\t{}\t{}\t{}\r\n",
            item.position.storage, item.position.label, item.position.text_index, main_idx, sub_idx
        );
    }
    out
}

/// Encodes the transition effect and duration as a single tab-separated row for TJS.
pub fn encode_transition_tsv(transition: TransitionConfig) -> String {
    format!("{}\t{}\r\n", transition.kind.as_str(), transition.duration_ms)
}

/// Encodes target window display mode and resolution as a single tab-separated row for TJS.
pub fn encode_display_tsv(display: DisplayTarget) -> String {
    let (mode, width, height) = display.to_tsv_fields();
    format!("{mode}\t{width}\t{height}\r\n")
}

/// Encodes runtime timing tuning constants as a single tab-separated row for TJS.
pub fn encode_runtime_tsv(runtime: RuntimeTuning) -> String {
    format!(
        "{}\t{}\t{}\r\n",
        runtime.recorder_ready_timeout_ms,
        runtime.heartbeat_interval_ms,
        runtime.window_settle_ms
    )
}

/// Encodes text as UTF-16LE with BOM, as expected by Kirikiri KAG and TJS `Array.load`.
pub fn encode_utf16le_bom(text: &str) -> Vec<u8> {
    std::iter::once(0xFEFFu16)
        .chain(text.encode_utf16())
        .flat_map(u16::to_le_bytes)
        .collect()
}

fn parse_tick_token(rest: &str) -> Option<u64> {
    rest.split_whitespace().find_map(|token| {
        token
            .strip_prefix("tick=")
            .and_then(|v| v.parse::<u64>().ok())
    })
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
    if line == "window-ready" || line.starts_with("window-ready ") {
        let game_tick_ms = line
            .strip_prefix("window-ready")
            .and_then(parse_tick_token);
        return Ok(Some(PlaybackEvent::WindowReady { pid, game_tick_ms }));
    }
    if let Some(rest) = line.strip_prefix("record-ack")
        && let Some(game_tick_ms) = parse_tick_token(rest)
    {
        return Ok(Some(PlaybackEvent::RecorderSynced { game_tick_ms }));
    }
    if let Some(rest) = line.strip_prefix("playing=") {
        let index_str = rest.split_whitespace().next().unwrap_or("");
        let index: usize = index_str
            .parse()
            .map_err(|_| format!("无法解析播放条目索引：{line}"))?;
        let item = items
            .get(index)
            .ok_or_else(|| format!("播放器返回了越界条目索引：{index}"))?;
        let game_tick_ms = parse_tick_token(rest);
        return Ok(Some(PlaybackEvent::LineStarted {
            index,
            position: item.position.clone(),
            game_tick_ms,
        }));
    }
    if let Some(rest) = line.strip_prefix("line-ready=") {
        let index_str = rest.split_whitespace().next().unwrap_or("");
        let index: usize = index_str
            .parse()
            .map_err(|_| format!("无法解析就绪条目索引：{line}"))?;
        if index >= items.len() {
            return Err(format!("播放器返回了越界就绪条目索引：{index}"));
        }
        let game_tick_ms = parse_tick_token(rest);
        return Ok(Some(PlaybackEvent::LineReady {
            index,
            game_tick_ms,
        }));
    }
    if let Some(rest) = line.strip_prefix("finished=") {
        let index_str = rest.split_whitespace().next().unwrap_or("");
        let index: usize = index_str
            .parse()
            .map_err(|_| format!("无法解析结束条目索引：{line}"))?;
        let game_tick_ms = parse_tick_token(rest);
        return Ok(Some(PlaybackEvent::LineFinished {
            index,
            game_tick_ms,
        }));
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

/// Parses `"accountid"` from Steam's `steam_autocloud.vdf`.
pub fn parse_steam_autocloud_account_id(content: &str) -> Option<String> {
    for line in content.lines() {
        let trimmed = line.trim();
        let Some(rest) = trimmed.strip_prefix("\"accountid\"") else {
            continue;
        };
        let rest = rest.trim_start();
        let Some(rest) = rest.strip_prefix('"') else {
            continue;
        };
        let Some(id) = rest.strip_suffix('"') else {
            continue;
        };
        if !id.is_empty() && !id.contains('"') {
            return Some(id.to_owned());
        }
    }
    None
}

fn find_steam_remote_dir(game_dir: &Path) -> Option<PathBuf> {
    let mut userdata_roots = Vec::new();
    for root in [
        r"C:\Program Files (x86)\Steam\userdata",
        r"C:\Program Files\Steam\userdata",
    ] {
        let candidate = PathBuf::from(root);
        if candidate.is_dir() && !userdata_roots.contains(&candidate) {
            userdata_roots.push(candidate);
        }
    }
    if let Some(steam_root) = game_dir.ancestors().nth(3) {
        let candidate = steam_root.join("userdata");
        if candidate.is_dir() && !userdata_roots.contains(&candidate) {
            userdata_roots.push(candidate);
        }
    }

    if let Ok(vdf) = fs::read_to_string(game_dir.join("savedata").join("steam_autocloud.vdf"))
        && let Some(account_id) = parse_steam_autocloud_account_id(&vdf)
    {
        for root in &userdata_roots {
            let remote = root.join(&account_id).join("1340140").join("remote");
            if remote.is_dir() {
                return Some(remote);
            }
        }
    }

    let mut latest: Option<(std::time::SystemTime, PathBuf)> = None;
    for root in userdata_roots {
        let Ok(entries) = fs::read_dir(&root) else {
            continue;
        };
        for entry in entries.flatten() {
            let remote = entry.path().join("1340140").join("remote");
            if !remote.is_dir() {
                continue;
            }
            for probe in ["datasc.ksd", "datasu.ksd"] {
                if let Ok(meta) = fs::metadata(remote.join(probe))
                    && let Ok(modified) = meta.modified()
                    && latest.as_ref().is_none_or(|(best, _)| modified > *best)
                {
                    latest = Some((modified, remote.clone()));
                }
            }
        }
    }
    latest.map(|(_, path)| path)
}

/// Copies a read-only snapshot of user settings and system flags into an isolated `-datapath`.
pub fn seed_isolated_save_data(
    data_dir: &Path,
    steam_remote_dir: Option<&Path>,
    appdata_dir: Option<&Path>,
) {
    for name in ["datasc.ksd", "datasu.ksd"] {
        let copied = steam_remote_dir
            .map(|dir| dir.join(name))
            .filter(|src| src.is_file())
            .is_some_and(|src| fs::copy(src, data_dir.join(name)).is_ok());
        if !copied
            && let Some(src) = appdata_dir.map(|dir| dir.join(name)).filter(|p| p.is_file())
        {
            let _ = fs::copy(src, data_dir.join(name));
        }
    }
    if let Some(dir) = appdata_dir {
        for name in ["dracuriot64.cfu", "dracuriot.cfu"] {
            let src = dir.join(name);
            if src.is_file() {
                let _ = fs::copy(src, data_dir.join(name));
            }
        }
    }
}

fn seed_user_config_into_data_dir(game_dir: &Path, data_dir: &Path) {
    let steam_remote = find_steam_remote_dir(game_dir);
    let appdata_dir = env::var_os("APPDATA")
        .filter(|s| !s.is_empty())
        .map(|p| PathBuf::from(p).join("YuzuSoft").join("dracuriot"));
    seed_isolated_save_data(data_dir, steam_remote.as_deref(), appdata_dir.as_deref());
}

/// Active Kirikiri Z playback session for DRACU-RIOT!.
pub struct KirikiriSession {
    child: Child,
    data_dir: PathBuf,
    marker_path: PathBuf,
    active_path: PathBuf,
    items: Vec<PlaybackItem>,
    startup_timeout: Duration,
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
        seed_user_config_into_data_dir(game_dir, &data_dir);

        let positions: Vec<Position> = plan.items.iter().map(|i| i.position.clone()).collect();
        let script_path = run_dir.join("galclipper-play.tjs");
        fs::write(&script_path, PLAY_RUNTIME_TJS)?;
        fs::write(
            data_dir.join("playlist.ks"),
            encode_utf16le_bom(&generate_playlist_ks(&positions)),
        )?;
        let default_subtitle = options::resolve_subtitle(&plan.game_options, plan.fallback_language);
        fs::write(
            data_dir.join("playlist.tsv"),
            encode_utf16le_bom(&encode_playlist_items_tsv(
                &plan.items,
                plan.fallback_language,
                &plan.game_options,
            )),
        )?;
        fs::write(
            data_dir.join("subtitle.tsv"),
            encode_utf16le_bom(&encode_subtitle_tsv(default_subtitle)),
        )?;
        fs::write(
            data_dir.join("transition.tsv"),
            encode_utf16le_bom(&encode_transition_tsv(plan.transition)),
        )?;
        fs::write(
            data_dir.join("display.tsv"),
            encode_utf16le_bom(&encode_display_tsv(plan.display)),
        )?;
        fs::write(
            data_dir.join("runtime.tsv"),
            encode_utf16le_bom(&encode_runtime_tsv(plan.runtime)),
        )?;
        if plan.mode == PlaybackMode::Automated {
            fs::write(data_dir.join("auto-mode"), b"1")?;
        }
        if let Some(rec) = plan.recording {
            fs::write(
                data_dir.join("record-mode"),
                rec.post_line_wait_ms.to_string(),
            )?;
        }
        let active_path = data_dir.join("active");
        fs::write(&active_path, b"active")?;

        let child = Command::new(&executable)
            .current_dir(game_dir)
            .env("SteamAppId", "1340140")
            .arg("-steam=no")
            .arg(windows_argument("datapath", &data_dir)?)
            .arg(windows_argument("startup", &script_path)?)
            .stdin(Stdio::null())
            .stdout(fs::File::create(run_dir.join("stdout.log"))?)
            .stderr(fs::File::create(run_dir.join("stderr.log"))?)
            .spawn()?;

        let marker_path = data_dir.join("entry.txt");
        Ok(Box::new(Self {
            child,
            data_dir,
            marker_path,
            active_path,
            items: plan.items.clone(),
            startup_timeout: Duration::from_secs(plan.runtime.startup_timeout_secs),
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
                    if matches!(event, PlaybackEvent::WindowReady { .. }) {
                        fs::write(self.data_dir.join("record-go"), b"1")?;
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
        let startup_deadline = Instant::now() + self.startup_timeout;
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

            thread::sleep(Duration::from_millis(20));
        };

        let _ = fs::remove_file(&self.active_path);
        result
    }
}
