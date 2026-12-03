use regex::Regex;
use std::error::Error;
use std::fmt;
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Identifies a dialogue line position within a game's script resources.
#[derive(Debug, Clone, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct Position {
    pub storage: String,
    pub label: String,
    /// One-based index within this label's text array.
    pub text_index: std::num::NonZeroU32,
}

impl fmt::Display for Position {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.label.is_empty() {
            write!(f, "{} #{}", self.storage, self.text_index)
        } else {
            write!(f, "{} {} #{}", self.storage, self.label, self.text_index)
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Language {
    #[default]
    Japanese,
    English,
    SimplifiedChinese,
    TraditionalChinese,
}

impl Language {
    /// Returns the canonical CLI / config identifier for this language.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Japanese => "ja",
            Self::English => "en",
            Self::SimplifiedChinese => "zh-CN",
            Self::TraditionalChinese => "zh-TW",
        }
    }
}

impl fmt::Display for Language {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl std::str::FromStr for Language {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value.to_ascii_lowercase().replace('_', "-").as_str() {
            "ja" | "jp" | "ja-jp" | "japanese" => Ok(Self::Japanese),
            "en" | "en-us" | "english" => Ok(Self::English),
            "zh-cn" | "zh-hans" | "schinese" => Ok(Self::SimplifiedChinese),
            "zh-tw" | "zh-hant" | "tchinese" => Ok(Self::TraditionalChinese),
            _ => Err(format!("未知语言 {value}，可选 ja、en、zh-CN、zh-TW")),
        }
    }
}

/// One dialogue entry emitted by a `GameAdapter` during indexing.
#[derive(Debug, Clone)]
pub struct CatalogEntry<'a> {
    pub position: Position,
    pub canonical_speaker: &'a str,
    /// Four `(display_name, text)` pairs ordered by `Language` (`ja`, `en`, `zh-CN`, `zh-TW`).
    pub translations: [(&'a str, &'a str); 4],
}

fn sanitize_tsv_field(value: &str) -> String {
    value
        .replace("\\n", " ")
        .replace("\r\n", " ")
        .replace(['\n', '\r', '\t'], " ")
}

/// Atomically writes the 12-column TSV dialogue catalog expected by [`search`].
pub struct CatalogWriter {
    output: PathBuf,
    temporary: PathBuf,
    writer: Option<BufWriter<File>>,
    count: usize,
    finished: bool,
}

impl CatalogWriter {
    pub fn create(output: &Path) -> Result<Self, Box<dyn Error>> {
        if let Some(parent) = output.parent().filter(|p| !p.as_os_str().is_empty()) {
            fs::create_dir_all(parent)?;
        }
        let seq = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let temporary = output.with_extension(format!("{}-{seq}.tmp", std::process::id()));
        let file = File::create_new(&temporary)?;
        Ok(Self {
            output: output.to_path_buf(),
            temporary,
            writer: Some(BufWriter::new(file)),
            count: 0,
            finished: false,
        })
    }

    pub fn write_entry(&mut self, entry: &CatalogEntry<'_>) -> Result<(), Box<dyn Error>> {
        if entry.position.storage.is_empty() {
            return Err("台词位置缺少脚本名 (storage)".into());
        }
        let writer = self.writer.as_mut().ok_or("CatalogWriter 已关闭")?;
        write!(
            writer,
            "{}\t{}\t{}\t{}",
            sanitize_tsv_field(&entry.position.storage),
            sanitize_tsv_field(&entry.position.label),
            entry.position.text_index,
            sanitize_tsv_field(entry.canonical_speaker),
        )?;
        for (name, text) in entry.translations {
            write!(
                writer,
                "\t{}\t{}",
                sanitize_tsv_field(name),
                sanitize_tsv_field(text),
            )?;
        }
        writeln!(writer)?;
        self.count += 1;
        Ok(())
    }

    pub fn count(&self) -> usize {
        self.count
    }

    pub fn finish(mut self) -> Result<usize, Box<dyn Error>> {
        let mut writer = self.writer.take().ok_or("CatalogWriter 已关闭")?;
        writer.flush()?;
        drop(writer);
        fs::rename(&self.temporary, &self.output)?;
        self.finished = true;
        Ok(self.count)
    }
}

impl Drop for CatalogWriter {
    fn drop(&mut self) {
        if !self.finished {
            drop(self.writer.take());
            let _ = fs::remove_file(&self.temporary);
        }
    }
}

/// The engine adapter emits one tab-separated row per position. The last
/// eight fields are four (display name, visible text) pairs in language order.
#[derive(Debug, Clone)]
pub struct SearchHit<'a> {
    pub position: Position,
    pub speaker: &'a str,
    pub text: &'a str,
}

/// Text matching mode used when searching dialogue entries within one language column.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize,
)]
pub enum SearchMode {
    #[default]
    Literal,
    Regex,
}

const MULTI_SPEAKER_SEPARATORS: [char; 10] = ['・', '·', '＆', '&', '、', ',', '／', '/', '＋', '+'];

fn split_ascii_and_parts<'a>(segment: &'a str, out: &mut Vec<&'a str>) {
    let mut rest = segment.trim();
    if let Some(prefix) = rest.get(..4)
        && prefix.eq_ignore_ascii_case("and ")
    {
        rest = rest[4..].trim();
    }
    let mut start = 0usize;
    for (idx, _) in rest.char_indices() {
        if idx < start {
            continue;
        }
        if let Some(window) = rest.get(idx..idx + 5)
            && window.eq_ignore_ascii_case(" and ")
        {
            let part = rest[start..idx].trim();
            if !part.is_empty() {
                out.push(part);
            }
            start = idx + 5;
        }
    }
    let tail = rest[start..].trim();
    if !tail.is_empty() {
        out.push(tail);
    }
}

fn speaker_field_matches(query: &str, field: &str) -> bool {
    let trimmed = field.trim();
    if trimmed.is_empty() {
        return false;
    }
    if query.eq_ignore_ascii_case(trimmed) {
        return true;
    }
    let mut parts = Vec::new();
    for segment in trimmed.split(MULTI_SPEAKER_SEPARATORS) {
        split_ascii_and_parts(segment, &mut parts);
    }
    parts.into_iter().any(|part| query.eq_ignore_ascii_case(part))
}

/// Checks whether a speaker query matches a catalog row, supporting empty queries (all speakers)
/// as well as combined multi-speaker attributions such as `"美羽・梓"` or `"Miu and Azusa"`.
pub fn speaker_matches(query: &str, canonical: &str, ja_display: &str, lang_display: &str) -> bool {
    let query = query.trim();
    if query.is_empty() {
        return true;
    }
    speaker_field_matches(query, canonical)
        || speaker_field_matches(query, ja_display)
        || speaker_field_matches(query, lang_display)
}

/// Searches dialogue entries strictly within `language` using literal substring matching.
pub fn search<'a>(
    catalog: &'a str,
    speaker: &str,
    keyword: &str,
    language: Language,
) -> Result<Vec<SearchHit<'a>>, String> {
    search_with_mode(catalog, speaker, keyword, language, SearchMode::Literal)
}

/// Searches dialogue entries strictly within `language` using either literal or regex matching.
/// Matching never crosses into other language columns.
pub fn search_with_mode<'a>(
    catalog: &'a str,
    speaker: &str,
    pattern: &str,
    language: Language,
    mode: SearchMode,
) -> Result<Vec<SearchHit<'a>>, String> {
    let compiled_regex = match mode {
        SearchMode::Literal => None,
        SearchMode::Regex => Some(
            Regex::new(pattern)
                .map_err(|e| format!("无效的正则表达式 {pattern}：{e}"))?,
        ),
    };

    let mut hits = Vec::new();
    let offset = 4 + 2 * language as usize;
    for (i, row) in catalog.lines().enumerate() {
        let invalid = || format!("无效的台词索引，第 {} 行", i + 1);
        let mut fields = row.split('\t');
        let mut columns = [""; 12];
        for field in &mut columns {
            *field = fields.next().ok_or_else(invalid)?;
        }
        if fields.next().is_some() || columns[0].is_empty() {
            return Err(invalid());
        }
        let text_index = columns[2].parse().map_err(|_| invalid())?;
        let canonical = columns[3];
        let ja_display = columns[4];
        let display = columns[offset];
        let text = columns[offset + 1];
        let matched = match &compiled_regex {
            Some(re) => re.is_match(text),
            None => text.contains(pattern),
        };
        if speaker_matches(speaker, canonical, ja_display, display) && !text.is_empty() && matched
        {
            hits.push(SearchHit {
                position: Position {
                    storage: columns[0].into(),
                    label: columns[1].into(),
                    text_index,
                },
                speaker: if display.is_empty() {
                    canonical
                } else {
                    display
                },
                text,
            });
        }
    }
    Ok(hits)
}
