use crate::adapter::IndexSummary;
use crate::catalog::{CatalogEntry, CatalogWriter, Language, Position};
use emote_psb::psb::read::PsbFile;
use serde::Deserialize;
use std::collections::BTreeSet;
use std::error::Error;
use std::fs;
use std::io::Cursor;
use std::num::NonZeroU32;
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

fn write_script(path: &Path, writer: &mut CatalogWriter) -> Result<usize, Box<dyn Error>> {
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
            let canonical_speaker = speaker.as_deref().unwrap_or_default();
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
            if canonical_speaker.is_empty() && pairs.iter().all(|(name, _)| name.is_empty()) {
                continue;
            }
            let text_index =
                NonZeroU32::new((i + 1) as u32).ok_or("台词索引溢出")?;
            writer.write_entry(&CatalogEntry {
                position: Position {
                    storage: script.name.clone(),
                    label: segment.label.clone(),
                    text_index,
                },
                canonical_speaker,
                translations: pairs,
            })?;
            count += 1;
        }
    }
    Ok(count)
}

/// Indexes all effective `.scn` files in `dir` into `writer`.
pub fn index_scn_directory(
    dir: &Path,
    writer: &mut CatalogWriter,
) -> Result<IndexSummary, Box<dyn Error>> {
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

    let mut lines = 0;
    for path in &files {
        lines +=
            write_script(path, writer).map_err(|e| format!("{}: {e}", path.display()))?;
    }
    Ok(IndexSummary {
        scripts: files.len(),
        lines,
    })
}
