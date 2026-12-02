use galclipper::{Language, SearchMode, search, search_with_mode};

const LINES: &str = "a.ks\t*intro\t8\t美羽\t\t「おはよう」\tMiu\tGood morning\t美羽\t早上好\t美羽\t早安\n\
                     b.ks\t*other\t1\t美羽\t\t「おはよう」\tMiu\tGood morning\t美羽\t早上好\t美羽\t早安\n\
                     a.ks\t*intro\t9\t梓\t\t「おはよう」\tAzusa\tMorning\t梓\t早上好\t梓\t早安\n\
                     c.ks\t*gap\t2\t美羽\t\t「おやすみ.*」\tMiu\tGood night\t美羽\t\t美羽\t晚安";

#[test]
fn preserves_distinct_locations_and_defaults_to_japanese() {
    let hits = search(LINES, "美羽", "はよ", Language::default()).unwrap();
    assert_eq!(hits.len(), 2);
    assert_eq!(hits[0].position.text_index.get(), 8);
    assert_ne!(hits[0].position, hits[1].position);
    assert_eq!((hits[0].speaker, hits[0].text), ("美羽", "「おはよう」"));
}

#[test]
fn selects_the_matching_translation_and_its_display_name() {
    for name in ["美羽", "Miu"] {
        let english = search(LINES, name, "morning", Language::English).unwrap();
        assert_eq!(english.len(), 2);
        assert_eq!(english[0].speaker, "Miu");
    }
    assert_eq!(
        search(LINES, "美羽", "早上", "zh-Hans".parse().unwrap())
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        search(LINES, "美羽", "早安", "zh-TW".parse().unwrap())
            .unwrap()
            .len(),
        2
    );
    assert!(
        search(LINES, "美羽", "早上好", Language::Japanese)
            .unwrap()
            .is_empty()
    );
    assert!("fr".parse::<Language>().is_err());
    assert!(search("incomplete", "美羽", "x", Language::Japanese).is_err());
}

#[test]
fn regex_search_matches_within_selected_language_without_crossing_languages() {
    // Regex alternation & anchors work within the chosen language.
    let ja_hits = search_with_mode(
        LINES,
        "美羽",
        r"^「お(はよ|やす)う?.*」$",
        Language::Japanese,
        SearchMode::Regex,
    )
    .unwrap();
    assert_eq!(ja_hits.len(), 3);

    // Inline case-insensitive regex works in English.
    let en_hits = search_with_mode(
        LINES,
        "Miu",
        r"(?i)^good\s+(morning|night)$",
        Language::English,
        SearchMode::Regex,
    )
    .unwrap();
    assert_eq!(en_hits.len(), 3);

    // Strictly single-language: regex in Japanese must NOT match English/Chinese columns,
    // and regex in SimplifiedChinese must NOT match Japanese or empty translation cells.
    assert!(
        search_with_mode(LINES, "美羽", "morning|早上好", Language::Japanese, SearchMode::Regex)
            .unwrap()
            .is_empty()
    );
    assert!(
        search_with_mode(
            LINES,
            "美羽",
            "おはよう|Morning",
            Language::SimplifiedChinese,
            SearchMode::Regex
        )
        .unwrap()
        .is_empty()
    );
    // `.*` must not match the row whose SimplifiedChinese column is empty (c.ks *gap #2).
    let cn_all = search_with_mode(LINES, "美羽", ".*", Language::SimplifiedChinese, SearchMode::Regex)
        .unwrap();
    assert_eq!(cn_all.len(), 2);

    // Literal mode treats regex metacharacters as plain text.
    let literal_meta =
        search_with_mode(LINES, "美羽", ".*", Language::Japanese, SearchMode::Literal).unwrap();
    assert_eq!(literal_meta.len(), 1);
    assert_eq!(literal_meta[0].position.storage, "c.ks");

    // Invalid regex reports an explicit error.
    let err = search_with_mode(
        LINES,
        "美羽",
        "[unclosed",
        Language::Japanese,
        SearchMode::Regex,
    )
    .unwrap_err();
    assert!(err.contains("无效的正则表达式"));
}
