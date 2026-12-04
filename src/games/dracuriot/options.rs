use crate::adapter::{
    GameOptionKind, GameOptionSpec, GameOptionValues, OptionChoice, OptionCondition,
};
use crate::catalog::Language;
use std::fmt;
use std::str::FromStr;

pub const OPT_PLAY_LANGUAGE: &str = "play_language";
pub const OPT_BILINGUAL: &str = "bilingual";
pub const OPT_SUB_LANGUAGE: &str = "sub_language";

const PLAY_LANGUAGE_CHOICES: &[OptionChoice] = &[
    OptionChoice {
        value: "auto",
        label: "跟随搜索/收藏",
    },
    OptionChoice {
        value: "ja",
        label: "ja",
    },
    OptionChoice {
        value: "zh-CN",
        label: "zh-CN",
    },
    OptionChoice {
        value: "zh-TW",
        label: "zh-TW",
    },
    OptionChoice {
        value: "en",
        label: "en",
    },
];

const SUB_LANGUAGE_CHOICES: &[OptionChoice] = &[
    OptionChoice {
        value: "ja",
        label: "ja",
    },
    OptionChoice {
        value: "zh-CN",
        label: "zh-CN",
    },
    OptionChoice {
        value: "zh-TW",
        label: "zh-TW",
    },
    OptionChoice {
        value: "en",
        label: "en",
    },
];

/// Declarative runtime configuration options specific to DRACU-RIOT!.
pub static DRACURIOT_OPTIONS: &[GameOptionSpec] = &[
    GameOptionSpec {
        key: OPT_PLAY_LANGUAGE,
        label: "播放语言",
        description: "游戏内主字幕显示语言；auto 表示跟随搜索或收藏条目本身所用语言",
        kind: GameOptionKind::Choice {
            choices: PLAY_LANGUAGE_CHOICES,
            default: "auto",
        },
        show_in_toolbar: true,
        visible_when: None,
    },
    GameOptionSpec {
        key: OPT_BILINGUAL,
        label: "双语字幕",
        description: "启动游戏时是否同时开启第二语言字幕",
        kind: GameOptionKind::Bool { default: false },
        show_in_toolbar: true,
        visible_when: None,
    },
    GameOptionSpec {
        key: OPT_SUB_LANGUAGE,
        label: "第二字幕",
        description: "双语开启时显示的第二字幕语言（与主字幕相同时自动退化为单语）",
        kind: GameOptionKind::Choice {
            choices: SUB_LANGUAGE_CHOICES,
            default: "ja",
        },
        show_in_toolbar: true,
        visible_when: Some(OptionCondition {
            key: OPT_BILINGUAL,
            equals: "true",
        }),
    },
];

/// Selected primary subtitle language preference during DRACU-RIOT! playback and recording.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum PlaybackLanguage {
    #[default]
    Auto,
    Fixed(Language),
}

impl PlaybackLanguage {
    /// Returns the canonical CLI / config identifier for this playback language setting.
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Fixed(lang) => lang.as_str(),
        }
    }

    /// Resolves the effective primary language, falling back to `fallback` when set to `Auto`.
    pub fn resolve(self, fallback: Language) -> Language {
        match self {
            Self::Auto => fallback,
            Self::Fixed(lang) => lang,
        }
    }
}

impl fmt::Display for PlaybackLanguage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for PlaybackLanguage {
    type Err = String;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        let normalized = value.trim().to_ascii_lowercase();
        match normalized.as_str() {
            "" | "auto" | "follow" | "default" => Ok(Self::Auto),
            _ => value
                .trim()
                .parse::<Language>()
                .map(Self::Fixed)
                .map_err(|_| {
                    format!("未知播放语言 {value}，可选 auto、ja、en、zh-CN、zh-TW")
                }),
        }
    }
}

/// Resolved primary and optional secondary subtitle languages for DRACU-RIOT!.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub struct SubtitleConfig {
    pub primary: Language,
    pub secondary: Option<Language>,
}

impl SubtitleConfig {
    /// Builds a validated [`SubtitleConfig`], suppressing duplicate secondary languages.
    pub fn new(primary: Language, bilingual: bool, sub_language: Language) -> Self {
        let secondary = if bilingual && sub_language != primary {
            Some(sub_language)
        } else {
            None
        };
        Self { primary, secondary }
    }

    /// Formats a concise display label such as `zh-CN` or `zh-CN + ja`.
    pub fn display_summary(self) -> String {
        match self.secondary {
            Some(sec) => format!("{} + {sec}", self.primary),
            None => self.primary.to_string(),
        }
    }
}

/// Resolves DRACU-RIOT!'s effective primary and secondary subtitles from generic `game_options`.
pub fn resolve_subtitle(
    options: &GameOptionValues,
    fallback_language: Language,
) -> SubtitleConfig {
    let play_lang = options
        .get(OPT_PLAY_LANGUAGE)
        .and_then(|v| v.parse::<PlaybackLanguage>().ok())
        .unwrap_or(PlaybackLanguage::Auto);
    let primary = play_lang.resolve(fallback_language);
    let bilingual = options
        .get(OPT_BILINGUAL)
        .is_some_and(|v| v.eq_ignore_ascii_case("true"));
    let sub_language = options
        .get(OPT_SUB_LANGUAGE)
        .and_then(|v| v.parse::<Language>().ok())
        .unwrap_or(Language::Japanese);
    SubtitleConfig::new(primary, bilingual, sub_language)
}
