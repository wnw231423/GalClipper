use galclipper::{Language, search};
use std::env;
use std::io::{self, Write};
use std::path::PathBuf;
use std::process::ExitCode;

const HELP: &str = "galc search <角色名> <关键词> [-l ja|en|zh-CN|zh-TW]\ngalc index <离线 SCN 目录>\n默认搜索日语原文。角色名可用原名或所选语言的显示名，含空格的关键词请加引号。";

fn catalog_path() -> Result<PathBuf, &'static str> {
    if let Some(path) = env::var_os("GALC_CATALOG") {
        return Ok(path.into());
    }
    env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .map(|p| p.join("GalClipper").join("1340140").join("dialogue.tsv"))
        .ok_or("找不到 LOCALAPPDATA，请设置 GALC_CATALOG 指定离线索引路径")
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = env::args().skip(1).collect();
    let args: Vec<_> = args.iter().map(String::as_str).collect();
    let (speaker, keyword, language) = match args.as_slice() {
        ["-h" | "--help"] | ["search", "-h" | "--help"] => {
            println!("{HELP}");
            return Ok(());
        }
        ["index", dir] => {
            let (scripts, lines) =
                galclipper::dracuriot::build_index(std::path::Path::new(dir), &catalog_path()?)?;
            eprintln!("已索引 {scripts} 个脚本，{lines} 个角色发言位置。");
            return Ok(());
        }
        ["search", name, word] => (*name, *word, Language::default()),
        ["search", name, word, "-l" | "--language", lang] => (*name, *word, lang.parse()?),
        _ => return Err(HELP.into()),
    };
    if speaker.trim().is_empty() || keyword.trim().is_empty() {
        return Err("角色名和关键词不能为空".into());
    }
    let path = catalog_path()?;
    let catalog = std::fs::read_to_string(&path).map_err(|e| {
        format!(
            "读取 {} 失败：{e}。请先用 galc index <离线 SCN 目录> 建立索引。",
            path.display()
        )
    })?;
    let mut stdout = io::BufWriter::new(io::stdout().lock());
    for hit in search(&catalog, speaker, keyword, language)? {
        writeln!(stdout, "[{}]: {}", hit.speaker, hit.text)?;
    }
    stdout.flush()?;
    Ok(())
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
