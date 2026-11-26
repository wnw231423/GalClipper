pub mod dracuriot;

/// Identifies a line for the DRACU-RIOT! scene player in any language.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Position {
    pub storage: String,
    pub label: String,
    /// One-based index within this label's text array.
    pub text_index: std::num::NonZeroU32,
}

#[derive(Debug, Clone, Copy, Default)]
pub enum Language {
    #[default]
    Japanese,
    English,
    SimplifiedChinese,
    TraditionalChinese,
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

/// The engine adapter emits one tab-separated row per position. The last
/// eight fields are four (display name, visible text) pairs in language order.
pub struct SearchHit<'a> {
    pub position: Position,
    pub speaker: &'a str,
    pub text: &'a str,
}

pub fn search<'a>(
    catalog: &'a str,
    speaker: &str,
    keyword: &str,
    language: Language,
) -> Result<Vec<SearchHit<'a>>, String> {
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
        let display = columns[offset];
        let text = columns[offset + 1];
        if (speaker.eq_ignore_ascii_case(canonical) || speaker.eq_ignore_ascii_case(display))
            && !text.is_empty()
            && text.contains(keyword)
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
