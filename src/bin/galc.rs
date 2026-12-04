use galclipper::dracuriot::{
    OPT_BILINGUAL, OPT_PLAY_LANGUAGE, OPT_SUB_LANGUAGE, PlaybackLanguage,
};
use galclipper::recorder::{MAX_FPS, MIN_FPS};
use galclipper::workflow;
use galclipper::{
    AdapterStatus, AppConfig, DisplayTarget, GameOptionValues, Language, NoopObserver,
    PlaybackMode, PlaybackOptions, PlaybackOutcome, RecorderOptions, RecordingHint,
    RuntimeTuning, SearchMode, SegmentRecorder, TransitionConfig, TransitionKind,
    default_registry, parse_selection, resolve_ffmpeg, search_with_mode, select_items,
};
use std::env;
use std::io::{self, BufRead, IsTerminal, Write};
use std::path::PathBuf;
use std::process::ExitCode;

const HELP: &str = "\
galc games
galc config [show|path|init [--force]] [--config <路径>]
galc index <脚本目录> [-a|--adapter <适配器ID>]
galc search [<角色名>] <关键词或正则> [-l <语言>] [--game-opt <key=value>] [--play-lang auto|ja|en|zh-CN|zh-TW] [--bilingual|--no-bilingual] [--sub-lang ja|en|zh-CN|zh-TW] [-E|--regex|--no-regex] [-s|--select <编号>] [--auto] [--size <尺寸>|--fullscreen] [-r|--record <输出目录> [--fps <15-60>] [--post-wait <毫秒>]] [-t|--transition crossfade|fade|wipe|none] [--transition-ms <毫秒>] [--no-play] [--config <路径>] [-g|--game <游戏路径>] [-a|--adapter <适配器ID>]
默认搜索日语原文。角色名可用原名或所选语言的显示名（支持多人同时说话，如搜“梓”也能命中“美羽・梓”）；省略角色名或传入 \"*\"/\"\" 可搜索全部角色。含空格的关键词请加引号。
支持的游戏语言与专属运行时选项由各游戏适配器自主注册（可通过 galc games 查看），通用核心不写死特定游戏特性：
  - 可传入 --game-opt <key=value>（可重复）设置目标游戏注册的任意专属选项（如 --game-opt play_language=zh-CN --game-opt bilingual=true）；
  - 常用快捷参数：--play-lang <语言>、--bilingual / --no-bilingual、--sub-lang <语言>（需目标游戏支持对应选项）。
传入 -E|--regex 可将关键词按正则表达式在当前所选语言内匹配（不会跨语言匹配，例如 -l ja 只搜日语原文）；加 --no-regex 可覆盖配置中的 regex=true。
在交互终端下会列出编号并提示多选（如 1,3,5、1-3、all），选中后启动游戏依次播出。
传入 --auto 可启动即自动连续播放（游戏内也可点击 AUTO 按钮切换）；默认使用 crossfade 400ms 平滑转场。
传入 --size <尺寸>（如 1080p、720p、1920x1080、fullscreen）或 --fullscreen 可指定窗口/无边框全屏尺寸（1080p 屏幕下 1080p 自动无边框全屏）。
传入 -r|--record <输出目录> 会自动连续播放每句台词，并在指定目录按顺序单独导出 001.mp4、002.mp4... 与 manifest.json（默认优先使用软件内置 deps/ffmpeg/ffmpeg.exe）。
可用 galc config init 生成默认配置文件，GUI 与 CLI 共用配置项。";

enum ConfigAction {
    Show,
    Path,
    Init { force: bool },
}

struct ConfigCommandOptions {
    action: ConfigAction,
    config_path: Option<PathBuf>,
}

struct IndexOptions {
    source_dir: PathBuf,
    adapter: Option<String>,
}

struct SearchOptions {
    speaker: String,
    keyword: String,
    cli_language: Option<Language>,
    game_option_overrides: GameOptionValues,
    search_mode: SearchMode,
    select: Option<String>,
    auto: bool,
    display: DisplayTarget,
    record_dir: Option<PathBuf>,
    fps: u32,
    post_wait_ms: u32,
    transition: TransitionConfig,
    no_play: bool,
    game: Option<PathBuf>,
    adapter: Option<String>,
    config: AppConfig,
    runtime: RuntimeTuning,
}

fn non_empty_env(name: &str) -> Option<String> {
    env::var_os(name)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string_lossy().into_owned())
}

fn non_empty_str(value: &str) -> Option<String> {
    let trimmed = value.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

fn take_flag_value<'a>(
    args: &'a [String],
    index: &mut usize,
    flag: &str,
) -> Result<&'a str, String> {
    *index += 1;
    args.get(*index)
        .map(String::as_str)
        .ok_or_else(|| format!("参数 {flag} 缺少值"))
}

fn parse_index_args(args: &[String]) -> Result<IndexOptions, Box<dyn std::error::Error>> {
    let mut adapter = None;
    let mut positionals = Vec::new();
    let mut i = 0;

    while i < args.len() {
        let arg = args[i].as_str();
        if let Some(val) = arg.strip_prefix("--adapter=") {
            adapter = Some(val.to_owned());
        } else {
            match arg {
                "-a" | "--adapter" => {
                    adapter = Some(take_flag_value(args, &mut i, arg)?.to_owned());
                }
                other if other.starts_with('-') && other != "-" => {
                    return Err(format!("未知参数：{other}\n{HELP}").into());
                }
                positional => positionals.push(positional),
            }
        }
        i += 1;
    }

    let [dir] = positionals.as_slice() else {
        return Err(HELP.into());
    };
    Ok(IndexOptions {
        source_dir: PathBuf::from(dir),
        adapter,
    })
}

fn parse_duration_ms(val: &str) -> Result<u32, String> {
    val.trim()
        .parse::<u32>()
        .map_err(|_| format!("无效的转场耗时：{val}，请输入 0-{} 的整数毫秒", TransitionConfig::MAX_DURATION_MS))
}

fn parse_fps(val: &str) -> Result<u32, String> {
    let fps = val
        .trim()
        .parse::<u32>()
        .map_err(|_| format!("无效的帧率：{val}，请输入 {MIN_FPS}-{MAX_FPS} 的整数"))?;
    if !(MIN_FPS..=MAX_FPS).contains(&fps) {
        return Err(format!("帧率超出范围：{fps}，允许 {MIN_FPS}-{MAX_FPS}"));
    }
    Ok(fps)
}

fn parse_post_wait_ms(val: &str) -> Result<u32, String> {
    let ms = val
        .trim()
        .parse::<u32>()
        .map_err(|_| {
            format!(
                "无效的句尾留白时长：{val}，请输入 0-{} 的整数毫秒",
                RecordingHint::MAX_POST_LINE_WAIT_MS
            )
        })?;
    if ms > RecordingHint::MAX_POST_LINE_WAIT_MS {
        return Err(format!(
            "句尾留白时长不能超过 {} 毫秒",
            RecordingHint::MAX_POST_LINE_WAIT_MS
        ));
    }
    Ok(ms)
}

fn parse_config_args(args: &[String]) -> Result<ConfigCommandOptions, Box<dyn std::error::Error>> {
    let mut subcommand: Option<&str> = None;
    let mut force = false;
    let mut config_path = None;
    let mut i = 0;

    while i < args.len() {
        let arg = args[i].as_str();
        if let Some(val) = arg.strip_prefix("--config=") {
            config_path = Some(PathBuf::from(val));
        } else {
            match arg {
                "--config" => {
                    config_path = Some(PathBuf::from(take_flag_value(args, &mut i, arg)?));
                }
                "--force" => force = true,
                other if other.starts_with('-') => {
                    return Err(format!("未知参数：{other}\n{HELP}").into());
                }
                positional if subcommand.is_none() => subcommand = Some(positional),
                other => return Err(format!("config 子命令有多余参数：{other}\n{HELP}").into()),
            }
        }
        i += 1;
    }

    let action = match subcommand.unwrap_or("show") {
        "show" if !force => ConfigAction::Show,
        "path" if !force => ConfigAction::Path,
        "init" => ConfigAction::Init { force },
        "show" | "path" => return Err("--force 仅适用于 galc config init".into()),
        other => {
            return Err(format!("未知 config 子命令：{other}（可选 show、path、init）").into());
        }
    };

    Ok(ConfigCommandOptions {
        action,
        config_path,
    })
}

fn parse_game_opt_kv(raw: &str) -> Result<(String, String), String> {
    let Some((k, v)) = raw.split_once('=') else {
        return Err(format!("--game-opt 参数格式无效：{raw}（应为 key=value）"));
    };
    let key = k.trim();
    if key.is_empty() {
        return Err(format!("--game-opt 键名不能为空：{raw}"));
    }
    Ok((key.to_owned(), v.trim().to_owned()))
}

fn parse_search_args(args: &[String]) -> Result<SearchOptions, Box<dyn std::error::Error>> {
    let mut cli_language = None;
    let mut cli_play_lang: Option<PlaybackLanguage> = None;
    let mut cli_bilingual = false;
    let mut cli_no_bilingual = false;
    let mut cli_sub_lang: Option<Language> = None;
    let mut cli_game_opts = GameOptionValues::new();
    let mut cli_regex = false;
    let mut cli_no_regex = false;
    let mut select = None;
    let mut cli_auto = false;
    let mut cli_size = None;
    let mut cli_fullscreen = false;
    let mut record_dir = None;
    let mut cli_fps = None;
    let mut cli_post_wait_ms = None;
    let mut cli_transition_kind = None;
    let mut cli_transition_ms = None;
    let mut no_play = false;
    let mut cli_config = None;
    let mut cli_game = None;
    let mut cli_adapter = None;
    let mut positionals = Vec::new();
    let mut i = 0;

    while i < args.len() {
        let arg = args[i].as_str();
        if let Some(val) = arg.strip_prefix("--language=") {
            cli_language = Some(val.parse()?);
        } else if let Some(val) = arg.strip_prefix("--play-lang=") {
            cli_play_lang = Some(val.parse()?);
        } else if let Some(val) = arg.strip_prefix("--sub-lang=") {
            cli_sub_lang = Some(val.parse()?);
        } else if let Some(val) = arg.strip_prefix("--game-opt=") {
            let (k, v) = parse_game_opt_kv(val)?;
            cli_game_opts.insert(k, v);
        } else if let Some(val) = arg.strip_prefix("--select=") {
            select = Some(val.to_owned());
        } else if let Some(val) = arg.strip_prefix("--size=") {
            cli_size = Some(val.parse::<DisplayTarget>()?);
        } else if let Some(val) = arg.strip_prefix("--record=") {
            record_dir = Some(PathBuf::from(val));
        } else if let Some(val) = arg.strip_prefix("--fps=") {
            cli_fps = Some(parse_fps(val)?);
        } else if let Some(val) = arg.strip_prefix("--post-wait=") {
            cli_post_wait_ms = Some(parse_post_wait_ms(val)?);
        } else if let Some(val) = arg.strip_prefix("--transition=") {
            cli_transition_kind = Some(val.parse::<TransitionKind>()?);
        } else if let Some(val) = arg
            .strip_prefix("--transition-ms=")
            .or_else(|| arg.strip_prefix("--transition-duration="))
        {
            cli_transition_ms = Some(parse_duration_ms(val)?);
        } else if let Some(val) = arg.strip_prefix("--config=") {
            cli_config = Some(PathBuf::from(val));
        } else if let Some(val) = arg.strip_prefix("--game=") {
            cli_game = Some(PathBuf::from(val));
        } else if let Some(val) = arg.strip_prefix("--adapter=") {
            cli_adapter = Some(val.to_owned());
        } else {
            match arg {
                "-l" | "--language" => {
                    cli_language = Some(take_flag_value(args, &mut i, arg)?.parse()?);
                }
                "--play-lang" => {
                    cli_play_lang = Some(take_flag_value(args, &mut i, arg)?.parse()?);
                }
                "--bilingual" => cli_bilingual = true,
                "--no-bilingual" => cli_no_bilingual = true,
                "--sub-lang" => {
                    cli_sub_lang = Some(take_flag_value(args, &mut i, arg)?.parse()?);
                }
                "--game-opt" => {
                    let (k, v) = parse_game_opt_kv(take_flag_value(args, &mut i, arg)?)?;
                    cli_game_opts.insert(k, v);
                }
                "-E" | "--regex" => cli_regex = true,
                "--no-regex" => cli_no_regex = true,
                "-s" | "--select" => {
                    select = Some(take_flag_value(args, &mut i, arg)?.to_owned());
                }
                "--auto" => cli_auto = true,
                "--size" => {
                    cli_size = Some(take_flag_value(args, &mut i, arg)?.parse()?);
                }
                "--fullscreen" => cli_fullscreen = true,
                "-r" | "--record" => {
                    record_dir = Some(PathBuf::from(take_flag_value(args, &mut i, arg)?));
                }
                "--fps" => {
                    cli_fps = Some(parse_fps(take_flag_value(args, &mut i, arg)?)?);
                }
                "--post-wait" => {
                    cli_post_wait_ms = Some(parse_post_wait_ms(take_flag_value(args, &mut i, arg)?)?);
                }
                "-t" | "--transition" => {
                    cli_transition_kind = Some(take_flag_value(args, &mut i, arg)?.parse()?);
                }
                "--transition-ms" | "--transition-duration" => {
                    cli_transition_ms = Some(parse_duration_ms(take_flag_value(args, &mut i, arg)?)?);
                }
                "--no-play" => no_play = true,
                "--config" => {
                    cli_config = Some(PathBuf::from(take_flag_value(args, &mut i, arg)?));
                }
                "-g" | "--game" => {
                    cli_game = Some(PathBuf::from(take_flag_value(args, &mut i, arg)?));
                }
                "-a" | "--adapter" => {
                    cli_adapter = Some(take_flag_value(args, &mut i, arg)?.to_owned());
                }
                other if other.starts_with('-') && other != "-" => {
                    return Err(format!("未知参数：{other}\n{HELP}").into());
                }
                positional => positionals.push(positional),
            }
        }
        i += 1;
    }

    if cli_regex && cli_no_regex {
        return Err("--regex 不能与 --no-regex 同时使用".into());
    }
    if cli_bilingual && cli_no_bilingual {
        return Err("--bilingual 不能与 --no-bilingual 同时使用".into());
    }
    if cli_no_bilingual && cli_sub_lang.is_some() {
        return Err("--no-bilingual 不能与 --sub-lang 同时使用".into());
    }
    if cli_fullscreen && cli_size.is_some() {
        return Err("--fullscreen 不能与 --size 同时使用".into());
    }
    if no_play && select.is_some() {
        return Err("--no-play 不能与 --select 同时使用".into());
    }
    if no_play && cli_auto {
        return Err("--no-play 不能与 --auto 同时使用".into());
    }
    if no_play
        && (cli_play_lang.is_some()
            || cli_bilingual
            || cli_no_bilingual
            || cli_sub_lang.is_some()
            || !cli_game_opts.is_empty())
    {
        return Err("--no-play 不能与播放或游戏运行时选项参数同时使用".into());
    }
    if no_play && (cli_size.is_some() || cli_fullscreen) {
        return Err("--no-play 不能与窗口尺寸参数同时使用".into());
    }
    if no_play && (record_dir.is_some() || cli_fps.is_some() || cli_post_wait_ms.is_some()) {
        return Err("--no-play 不能与录制参数同时使用".into());
    }
    if no_play && (cli_transition_kind.is_some() || cli_transition_ms.is_some()) {
        return Err("--no-play 不能与转场参数同时使用".into());
    }
    if record_dir.is_none() && (cli_fps.is_some() || cli_post_wait_ms.is_some()) {
        return Err("--fps 和 --post-wait 仅在指定 --record 时有效".into());
    }

    let (speaker, keyword) = match positionals.as_slice() {
        [keyword] => ("", *keyword),
        [speaker, keyword] => {
            let normalized = if speaker.trim() == "*" { "" } else { *speaker };
            (normalized, *keyword)
        }
        _ => return Err(HELP.into()),
    };

    let config_path = match cli_config {
        Some(path) => path,
        None => workflow::config_path()?,
    };
    let config = AppConfig::load_or_default(&config_path)?;

    let cli_display = if cli_fullscreen {
        Some(DisplayTarget::BorderlessFullscreen)
    } else {
        cli_size
    };
    let (display, transition, fps, post_wait_ms) = if record_dir.is_some() {
        let trans = match (cli_transition_kind, cli_transition_ms) {
            (None, None) => config.recording_transition(),
            (kind, ms) => TransitionConfig::new(kind.unwrap_or(config.recording.transition), ms)?,
        };
        (
            cli_display.unwrap_or(config.recording.display),
            trans,
            cli_fps.unwrap_or(config.recording.fps),
            cli_post_wait_ms.unwrap_or(config.recording.post_line_wait_ms),
        )
    } else {
        let trans = match (cli_transition_kind, cli_transition_ms) {
            (None, None) => config.playback_transition(),
            (kind, ms) => TransitionConfig::new(kind.unwrap_or(config.playback.transition), ms)?,
        };
        (
            cli_display.unwrap_or(config.playback.display),
            trans,
            config.recording.fps,
            config.recording.post_line_wait_ms,
        )
    };

    let game = cli_game
        .or_else(|| non_empty_env("GALC_GAME_DIR").map(PathBuf::from))
        .or_else(|| non_empty_str(&config.general.game_path).map(PathBuf::from));
    let adapter = cli_adapter
        .or_else(|| non_empty_env("GALC_ADAPTER"))
        .or_else(|| non_empty_str(&config.general.adapter));
    let runtime = config.runtime_tuning();

    let search_mode = if cli_regex {
        SearchMode::Regex
    } else if cli_no_regex {
        SearchMode::Literal
    } else if config.general.regex {
        SearchMode::Regex
    } else {
        SearchMode::Literal
    };

    let mut game_option_overrides = cli_game_opts;
    if let Some(play_lang) = cli_play_lang {
        game_option_overrides.insert(OPT_PLAY_LANGUAGE.to_owned(), play_lang.as_str().to_owned());
    }
    if cli_bilingual {
        game_option_overrides.insert(OPT_BILINGUAL.to_owned(), "true".to_owned());
    } else if cli_no_bilingual {
        game_option_overrides.insert(OPT_BILINGUAL.to_owned(), "false".to_owned());
    } else if cli_sub_lang.is_some() {
        game_option_overrides.insert(OPT_BILINGUAL.to_owned(), "true".to_owned());
    }
    if let Some(sub_lang) = cli_sub_lang {
        game_option_overrides.insert(OPT_SUB_LANGUAGE.to_owned(), sub_lang.as_str().to_owned());
    }

    Ok(SearchOptions {
        speaker: (*speaker).to_owned(),
        keyword: (*keyword).to_owned(),
        cli_language,
        game_option_overrides,
        search_mode,
        select,
        auto: cli_auto || config.playback.auto,
        display,
        record_dir,
        fps,
        post_wait_ms,
        transition,
        no_play,
        game,
        adapter,
        config,
        runtime,
    })
}

fn prompt_selection(total: usize) -> Result<Vec<usize>, Box<dyn std::error::Error>> {
    let mut stdin = io::stdin().lock();
    let mut stderr = io::stderr();
    loop {
        write!(
            stderr,
            "共找到 {total} 条台词。请输入要播出的编号（可多选，如 1,3,5 / 1-3 / all，直接回车退出）: "
        )?;
        stderr.flush()?;
        let mut line = String::new();
        if stdin.read_line(&mut line)? == 0 {
            return Ok(Vec::new());
        }
        match parse_selection(&line, total) {
            Ok(indices) => return Ok(indices),
            Err(err) => writeln!(stderr, "{err}")?,
        }
    }
}

fn run_config(opts: ConfigCommandOptions) -> Result<(), Box<dyn std::error::Error>> {
    let path = match opts.config_path {
        Some(p) => p,
        None => workflow::config_path()?,
    };
    match opts.action {
        ConfigAction::Path => {
            println!("{}", path.display());
        }
        ConfigAction::Init { force } => {
            if path.exists() && !force {
                return Err(format!(
                    "配置文件已存在：{}（如需覆盖请加 --force）",
                    path.display()
                )
                .into());
            }
            AppConfig::default().save(&path)?;
            println!("已写入默认配置：{}", path.display());
        }
        ConfigAction::Show => {
            let exists = path.is_file();
            let config = AppConfig::load_or_default(&path)?;
            let status = if exists {
                "已存在"
            } else {
                "未创建，当前使用默认值；可运行 galc config init 生成"
            };
            let resolved_ff = resolve_ffmpeg(&config.recording.ffmpeg_path);
            println!("# 配置文件：{}（{status}）", path.display());
            println!(
                "# 实际使用的 ffmpeg：{}（{}）",
                resolved_ff.path.display(),
                resolved_ff.source.label()
            );
            print!("{}", config.to_toml_string());
        }
    }
    Ok(())
}

fn run_games() -> Result<(), Box<dyn std::error::Error>> {
    let registry = default_registry();
    let mut stdout = io::BufWriter::new(io::stdout().lock());
    for adapter in registry.list() {
        let d = adapter.descriptor();
        let caps = adapter.capabilities();
        let status = match caps.status {
            AdapterStatus::Ready => "就绪".to_owned(),
            AdapterStatus::Planned { .. } => "TODO".to_owned(),
        };
        let langs: Vec<_> = caps.supported_languages.iter().map(Language::as_str).collect();
        let opts: Vec<_> = adapter.runtime_options().iter().map(|o| o.key).collect();
        let opts_hint = if opts.is_empty() {
            "无专属选项".to_owned()
        } else {
            format!("选项: {}", opts.join(", "))
        };
        let aliases = if d.aliases.is_empty() {
            String::new()
        } else {
            format!(" [别名: {}]", d.aliases.join(", "))
        };
        writeln!(
            stdout,
            "{}\t{}\t({})\t[{}]\t语言: {}\t{}{}",
            d.id,
            d.display_name,
            d.engine,
            status,
            langs.join(","),
            opts_hint,
            aliases
        )?;
    }
    stdout.flush()?;
    Ok(())
}

fn run_index(opts: IndexOptions) -> Result<(), Box<dyn std::error::Error>> {
    let registry = default_registry();
    let adapter = registry.resolve(opts.adapter.as_deref(), None)?;
    if let AdapterStatus::Planned { note } = adapter.capabilities().status {
        return Err(format!("[{}] 暂未接入：{note}", adapter.descriptor().display_name).into());
    }
    let output = workflow::catalog_path_for(adapter)?;
    let summary = workflow::index_game(adapter, &opts.source_dir, &output)?;
    eprintln!(
        "[{}] 已索引 {} 个脚本，{} 个角色发言位置。",
        adapter.descriptor().display_name,
        summary.scripts,
        summary.lines
    );
    Ok(())
}

fn run_search(opts: SearchOptions) -> Result<(), Box<dyn std::error::Error>> {
    if opts.keyword.trim().is_empty() {
        return Err("关键词不能为空".into());
    }
    let registry = default_registry();
    let adapter = registry.resolve(opts.adapter.as_deref(), opts.game.as_deref())?;
    let caps = adapter.capabilities();
    if let AdapterStatus::Planned { note } = caps.status {
        return Err(format!("[{}] 暂未接入：{note}", adapter.descriptor().display_name).into());
    }

    let language = match opts.cli_language {
        Some(lang) => {
            if !caps.supported_languages.contains(&lang) {
                let supported: Vec<_> = caps.supported_languages.iter().map(Language::as_str).collect();
                return Err(format!(
                    "[{}] 不支持搜索语言 {}（支持：{}）",
                    adapter.descriptor().display_name,
                    lang,
                    supported.join(", ")
                )
                .into());
            }
            lang
        }
        None => {
            if caps.supported_languages.contains(&opts.config.general.language) {
                opts.config.general.language
            } else {
                caps.supported_languages[0]
            }
        }
    };

    let mut game_options = opts.config.game_options_for(adapter);
    for (k, v) in &opts.game_option_overrides {
        game_options.insert(k.clone(), v.clone());
    }
    adapter.validate_runtime_options(&game_options)?;

    let path = workflow::catalog_path_for(adapter)?;
    let catalog = workflow::load_catalog(&path)?;
    let hits = search_with_mode(
        &catalog,
        &opts.speaker,
        &opts.keyword,
        language,
        opts.search_mode,
    )?;
    if hits.is_empty() {
        if opts.select.is_some() {
            return Err("没有匹配的台词，无法播出".into());
        }
        return Ok(());
    }

    let interactive = opts.select.is_none()
        && !opts.no_play
        && io::stdin().is_terminal()
        && io::stdout().is_terminal();
    let numbered = interactive || opts.select.is_some();

    let mut stdout = io::BufWriter::new(io::stdout().lock());
    if numbered {
        let width = hits.len().to_string().len();
        for (i, hit) in hits.iter().enumerate() {
            writeln!(
                stdout,
                "{:>width$}. [{}]: {}  ({})",
                i + 1,
                hit.speaker,
                hit.text,
                adapter.format_position(&hit.position),
            )?;
        }
    } else {
        for hit in &hits {
            writeln!(stdout, "[{}]: {}", hit.speaker, hit.text)?;
        }
    }
    stdout.flush()?;

    let indices = match opts.select.as_deref() {
        Some(spec) => parse_selection(spec, hits.len())?,
        None if interactive => prompt_selection(hits.len())?,
        None => return Ok(()),
    };
    if indices.is_empty() {
        return Ok(());
    }

    let items = select_items(&hits, &indices)?;
    let trans_hint = if opts.transition.kind == TransitionKind::None || opts.transition.duration_ms == 0 {
        "none".to_owned()
    } else {
        format!("{} {}ms", opts.transition.kind, opts.transition.duration_ms)
    };

    let game_summary_hint = adapter
        .format_runtime_summary(&game_options, language)
        .map(|s| format!("{s}，"))
        .unwrap_or_default();
    if let Some(output_dir) = opts.record_dir {
        eprintln!(
            "准备在 [{}] 自动播放并逐句录制 {} 条台词至 {}（{game_summary_hint}{}fps，尺寸：{}，句尾留白 {}ms，转场：{trans_hint}）...",
            adapter.descriptor().display_name,
            items.len(),
            output_dir.display(),
            opts.fps,
            opts.display,
            opts.post_wait_ms
        );
        let mut rec_opts = RecorderOptions::from_config(output_dir.clone(), &opts.config);
        rec_opts.fps = opts.fps;
        rec_opts.post_line_wait_ms = opts.post_wait_ms;
        rec_opts.display = opts.display;
        let mut recorder = SegmentRecorder::new(items.clone(), rec_opts)?;
        let outcome = workflow::play_items(
            adapter,
            opts.game.as_deref(),
            items,
            PlaybackOptions {
                mode: PlaybackMode::Automated,
                transition: opts.transition,
                display: opts.display,
                fallback_language: language,
                game_options,
                recording: Some(RecordingHint {
                    post_line_wait_ms: opts.post_wait_ms,
                }),
                runtime: opts.runtime,
            },
            &mut recorder,
        )?;
        if outcome == PlaybackOutcome::WindowClosed {
            return Err("游戏窗口提前关闭，录制未完成".into());
        }
        let clips = recorder.finalize()?;
        eprintln!(
            "已完成 {} 条独立台词视频导出至 {}（清单：{}）：",
            clips.len(),
            output_dir.display(),
            output_dir.join("manifest.json").display()
        );
        for clip in &clips {
            eprintln!(
                "  {}  ({:.2}s)  [{}]: {}",
                clip.file,
                clip.duration_ms as f64 / 1000.0,
                clip.speaker,
                clip.text
            );
        }
    } else {
        let mode = if opts.auto {
            PlaybackMode::Automated
        } else {
            PlaybackMode::Interactive
        };
        let mode_hint = if opts.auto {
            "自动连续播放（游戏内可点击 AUTO 切换）"
        } else {
            "游戏内点击推进，开启 AUTO 可自动连续播放"
        };
        eprintln!(
            "准备按所选顺序在 [{}] 播出 {} 条台词（{mode_hint}，{game_summary_hint}尺寸：{}，转场：{trans_hint}）...",
            adapter.descriptor().display_name,
            items.len(),
            opts.display
        );
        let mut observer = NoopObserver;
        workflow::play_items(
            adapter,
            opts.game.as_deref(),
            items,
            PlaybackOptions {
                mode,
                transition: opts.transition,
                display: opts.display,
                fallback_language: language,
                game_options,
                recording: None,
                runtime: opts.runtime,
            },
            &mut observer,
        )?;
    }
    Ok(())
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = env::args().skip(1).collect();
    let arg_strs: Vec<&str> = args.iter().map(String::as_str).collect();
    match arg_strs.as_slice() {
        ["-h" | "--help"]
        | ["search", "-h" | "--help"]
        | ["index", "-h" | "--help"]
        | ["config", "-h" | "--help"] => {
            println!("{HELP}");
            Ok(())
        }
        ["games"] => run_games(),
        ["config", ..] => run_config(parse_config_args(&args[1..])?),
        ["index", ..] => run_index(parse_index_args(&args[1..])?),
        ["search", ..] => run_search(parse_search_args(&args[1..])?),
        _ => Err(HELP.into()),
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e)
            if e.downcast_ref::<io::Error>()
                .is_some_and(|e| e.kind() == io::ErrorKind::BrokenPipe) =>
        {
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("galc: {e}");
            ExitCode::FAILURE
        }
    }
}
