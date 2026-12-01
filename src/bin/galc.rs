use galclipper::workflow;
use galclipper::{
    Language, NoopObserver, PlaybackMode, TransitionConfig, TransitionKind, default_registry,
    parse_selection, search, select_items,
};
use std::env;
use std::io::{self, BufRead, IsTerminal, Write};
use std::path::PathBuf;
use std::process::ExitCode;

const HELP: &str = "\
galc games
galc index <脚本目录> [-a|--adapter <适配器ID>]
galc search <角色名> <关键词> [-l ja|en|zh-CN|zh-TW] [-s|--select <编号>] [--auto] [-t|--transition crossfade|fade|wipe|none] [--transition-ms <毫秒>] [--no-play] [-g|--game <游戏路径>] [-a|--adapter <适配器ID>]
默认搜索日语原文。角色名可用原名或所选语言的显示名，含空格的关键词请加引号。
在交互终端下会列出编号并提示多选（如 1,3,5、1-3、all），选中后启动游戏依次播出。
传入 --auto 可启动即自动连续播放（游戏内也可点击 AUTO 按钮切换）；默认使用 crossfade 400ms 平滑转场。";

struct IndexOptions {
    source_dir: PathBuf,
    adapter: Option<String>,
}

struct SearchOptions {
    speaker: String,
    keyword: String,
    language: Language,
    select: Option<String>,
    auto: bool,
    transition: TransitionConfig,
    no_play: bool,
    game: Option<PathBuf>,
    adapter: Option<String>,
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

fn parse_search_args(args: &[String]) -> Result<SearchOptions, Box<dyn std::error::Error>> {
    let mut language = Language::default();
    let mut select = None;
    let mut auto = false;
    let mut transition_kind = TransitionKind::default();
    let mut transition_ms = None;
    let mut transition_set = false;
    let mut transition_ms_set = false;
    let mut no_play = false;
    let mut game = None;
    let mut adapter = None;
    let mut positionals = Vec::new();
    let mut i = 0;

    while i < args.len() {
        let arg = args[i].as_str();
        if let Some(val) = arg.strip_prefix("--language=") {
            language = val.parse()?;
        } else if let Some(val) = arg.strip_prefix("--select=") {
            select = Some(val.to_owned());
        } else if let Some(val) = arg.strip_prefix("--transition=") {
            transition_kind = val.parse()?;
            transition_set = true;
        } else if let Some(val) = arg
            .strip_prefix("--transition-ms=")
            .or_else(|| arg.strip_prefix("--transition-duration="))
        {
            transition_ms = Some(parse_duration_ms(val)?);
            transition_ms_set = true;
        } else if let Some(val) = arg.strip_prefix("--game=") {
            game = Some(PathBuf::from(val));
        } else if let Some(val) = arg.strip_prefix("--adapter=") {
            adapter = Some(val.to_owned());
        } else {
            match arg {
                "-l" | "--language" => {
                    language = take_flag_value(args, &mut i, arg)?.parse()?;
                }
                "-s" | "--select" => {
                    select = Some(take_flag_value(args, &mut i, arg)?.to_owned());
                }
                "--auto" => auto = true,
                "-t" | "--transition" => {
                    transition_kind = take_flag_value(args, &mut i, arg)?.parse()?;
                    transition_set = true;
                }
                "--transition-ms" | "--transition-duration" => {
                    transition_ms = Some(parse_duration_ms(take_flag_value(args, &mut i, arg)?)?);
                    transition_ms_set = true;
                }
                "--no-play" => no_play = true,
                "-g" | "--game" => {
                    game = Some(PathBuf::from(take_flag_value(args, &mut i, arg)?));
                }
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

    if no_play && select.is_some() {
        return Err("--no-play 不能与 --select 同时使用".into());
    }
    if no_play && auto {
        return Err("--no-play 不能与 --auto 同时使用".into());
    }
    if no_play && (transition_set || transition_ms_set) {
        return Err("--no-play 不能与转场参数同时使用".into());
    }
    let transition = TransitionConfig::new(transition_kind, transition_ms)?;
    let [speaker, keyword] = positionals.as_slice() else {
        return Err(HELP.into());
    };
    Ok(SearchOptions {
        speaker: (*speaker).to_owned(),
        keyword: (*keyword).to_owned(),
        language,
        select,
        auto,
        transition,
        no_play,
        game,
        adapter,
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

fn run_games() -> Result<(), Box<dyn std::error::Error>> {
    let registry = default_registry();
    let mut stdout = io::BufWriter::new(io::stdout().lock());
    for adapter in registry.list() {
        let d = adapter.descriptor();
        let aliases = if d.aliases.is_empty() {
            String::new()
        } else {
            format!(" [别名: {}]", d.aliases.join(", "))
        };
        writeln!(
            stdout,
            "{}\t{}\t({}){}",
            d.id, d.display_name, d.engine, aliases
        )?;
    }
    stdout.flush()?;
    Ok(())
}

fn run_index(opts: IndexOptions) -> Result<(), Box<dyn std::error::Error>> {
    let registry = default_registry();
    let adapter = registry.resolve(opts.adapter.as_deref(), None)?;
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
    if opts.speaker.trim().is_empty() || opts.keyword.trim().is_empty() {
        return Err("角色名和关键词不能为空".into());
    }
    let registry = default_registry();
    let adapter = registry.resolve(opts.adapter.as_deref(), opts.game.as_deref())?;
    let path = workflow::catalog_path_for(adapter)?;
    let catalog = workflow::load_catalog(&path)?;
    let hits = search(&catalog, &opts.speaker, &opts.keyword, opts.language)?;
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
    let trans_hint = if opts.transition.kind == TransitionKind::None || opts.transition.duration_ms == 0 {
        "none".to_owned()
    } else {
        format!("{} {}ms", opts.transition.kind, opts.transition.duration_ms)
    };
    eprintln!(
        "准备按所选顺序在 [{}] 播出 {} 条台词（{mode_hint}，转场：{trans_hint}）...",
        adapter.descriptor().display_name,
        items.len()
    );
    let mut observer = NoopObserver;
    workflow::play_items(
        adapter,
        opts.game.as_deref(),
        items,
        mode,
        opts.transition,
        &mut observer,
    )?;
    Ok(())
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = env::args().skip(1).collect();
    let arg_strs: Vec<&str> = args.iter().map(String::as_str).collect();
    match arg_strs.as_slice() {
        ["-h" | "--help"] | ["search", "-h" | "--help"] | ["index", "-h" | "--help"] => {
            println!("{HELP}");
            Ok(())
        }
        ["games"] => run_games(),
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
