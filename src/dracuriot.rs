use crate::Language;
use emote_psb::psb::read::PsbFile;
use serde::Deserialize;
use std::collections::BTreeSet;
use std::error::Error;
use std::fs;
use std::io::{BufWriter, Cursor, Write};
use std::path::Path;

#[derive(Deserialize)]
struct Script {
    name: String,
    #[serde(default)]
    languages: Vec<String>,
    scenes: Vec<Segment>,
}

#[derive(Deserialize)]
struct Segment {
    label: String,
    #[serde(default)]
    texts: Vec<Line>,
}

// PSB sequences may also contain voice cues, lengths and rendering state.
// The line's trailing state is skipped by the PSB sequence deserializer.
#[derive(Deserialize)]
struct Line(Option<String>, Vec<Option<Translation>>);

#[derive(Deserialize)]
struct Translation {
    name: Option<String>,
    text: String,
    _length: serde::de::IgnoredAny,
    #[serde(default)]
    _spoken: Option<serde::de::IgnoredAny>,
    // The engine also supplies a plain form when the written text has ruby.
    #[serde(default)]
    search_text: Option<String>,
}

fn write_script(path: &Path, out: &mut impl Write) -> Result<usize, Box<dyn Error>> {
    let mut psb = PsbFile::open(Cursor::new(fs::read(path)?))?;
    let script: Script = psb.deserialize_root()?;
    let mut slots = vec![Language::Japanese as usize];
    for code in &script.languages {
        slots.push(match code.as_str() {
            "en" => Language::English,
            "cn" => Language::SimplifiedChinese,
            "tw" => Language::TraditionalChinese,
            other => return Err(format!("未知的剧本语言 {other}").into()),
        } as usize);
    }
    let mut count = 0;
    for segment in script.scenes {
        for (i, Line(speaker, translations)) in segment.texts.into_iter().enumerate() {
            let speaker = speaker.as_deref().unwrap_or_default();
            if translations.len() > slots.len() {
                return Err(format!("台词语言数超出声明，{} #{}", segment.label, i + 1).into());
            }
            let mut pairs = [("", ""); 4];
            for (&slot, translation) in slots.iter().zip(&translations) {
                if let Some(translation) = translation {
                    pairs[slot] = (
                        translation.name.as_deref().unwrap_or(""),
                        translation
                            .search_text
                            .as_deref()
                            .unwrap_or(&translation.text),
                    );
                }
            }
            if speaker.is_empty() && pairs.iter().all(|(name, _)| name.is_empty()) {
                continue;
            }
            write!(
                out,
                "{}\t{}\t{}\t{}",
                script.name,
                segment.label,
                i + 1,
                speaker
            )?;
            for (name, text) in pairs {
                let printable = text
                    .replace("\\n", " ")
                    .replace("\r\n", " ")
                    .replace(['\n', '\r', '\t'], " ");
                write!(out, "\t{name}\t{printable}")?;
            }
            writeln!(out)?;
            count += 1;
        }
    }
    Ok(count)
}

/// Builds the offline catalogue from the effective, installed SCN resources.
pub fn build_index(dir: &Path, output: &Path) -> Result<(usize, usize), Box<dyn Error>> {
    let mut files = Vec::new();
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        if path.is_file()
            && path
                .extension()
                .is_some_and(|s| s.eq_ignore_ascii_case("scn"))
        {
            files.push(path);
        }
    }
    files.sort();
    let names: BTreeSet<_> = files
        .iter()
        .map(|p| p.file_name().unwrap().to_string_lossy().to_lowercase())
        .collect();
    // Installed x_ scripts replace the corresponding base chapters. Other x_
    // scripts are additional chapters and have independent positions.
    files.retain(|p| {
        !names.contains(&format!(
            "x_{}",
            p.file_name().unwrap().to_string_lossy().to_lowercase()
        ))
    });
    if files.is_empty() {
        return Err("目录中没有 .scn 剧情文件".into());
    }
    if let Some(parent) = output.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent)?;
    }
    let temporary = output.with_extension(format!("{}.tmp", std::process::id()));
    let mut writer = BufWriter::new(fs::File::create_new(&temporary)?);
    let result = (|| {
        let mut count = 0;
        for path in &files {
            count +=
                write_script(path, &mut writer).map_err(|e| format!("{}: {e}", path.display()))?;
        }
        if count == 0 {
            return Err("场景文件中没有角色台词".into());
        }
        writer.flush()?;
        drop(writer);
        fs::rename(&temporary, output)?;
        Ok((files.len(), count))
    })();
    if result.is_err() {
        let _ = fs::remove_file(temporary);
    }
    result
}
