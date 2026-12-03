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

const MULTI_SPEAKER_LINES: &str = "\
m1.ks\t*s1\t1\t美羽・梓\t\t「いっしょに！」\tMiu and Azusa\tTogether!\t美羽・梓\t「一起！」\t美羽・梓\t「一起！」\n\
m2.ks\t*s1\t2\tエリナ\t美羽・エリナ\t「えっ！？」\tMiu and Elina\tEh!?\t美羽・艾莉娜\t「哎！？」\t美羽・艾莉娜\t「哎！？」\n\
m3.ks\t*s1\t3\t佑斗・莉音・美羽・梓\t\t「おおおーっ！」\tYuuto, Rio, Miu, and Azusa\tOhhh!\t佑斗・莉音・美羽・梓\t「哦哦哦！」\t佑斗・莉音・美羽・梓\t「哦哦哦！」\n\
m4.ks\t*s1\t4\t隊員Ｃ\t兵馬・萌香・隊員Ｃ\t「了解！」\tHyoma, Moeka, and Team Member C\tRoger!\t兵马・萌香・队员Ｃ\t「明白！」\t兵馬・萌香・隊員Ｃ\t「明白！」\n\
m5.ks\t*s1\t5\t警官Ａ（梓）\t警官Ａ\t「止まれ！」\tPoliceman A\tHalt!\t警察Ａ\t「站住！」\t警察Ａ\t「站住！」";

#[test]
fn matches_multi_speaker_lines_by_any_participant_without_false_positives() {
    // Searching a single participant hits lines where multiple characters speak together.
    let miu_ja = search(MULTI_SPEAKER_LINES, "美羽", "！", Language::Japanese).unwrap();
    assert_eq!(miu_ja.len(), 3);
    let azusa_ja = search(MULTI_SPEAKER_LINES, "梓", "！", Language::Japanese).unwrap();
    assert_eq!(azusa_ja.len(), 2);
    // `警官Ａ（梓）` must not be misattributed to `梓` alone.
    assert!(azusa_ja.iter().all(|h| h.position.storage != "m5.ks"));

    // Searching combined speaker string still works.
    let duo_ja = search(MULTI_SPEAKER_LINES, "美羽・梓", "いっしょ", Language::Japanese).unwrap();
    assert_eq!(duo_ja.len(), 1);

    // Works across English comma + "and" formatting as well as localized names.
    let en_azusa = search(MULTI_SPEAKER_LINES, "Azusa", "!", Language::English).unwrap();
    assert_eq!(en_azusa.len(), 2);
    let en_nicola_like =
        search(MULTI_SPEAKER_LINES, "Team Member C", "Roger", Language::English).unwrap();
    assert_eq!(en_nicola_like.len(), 1);
    let cn_elina = search(MULTI_SPEAKER_LINES, "艾莉娜", "哎", Language::SimplifiedChinese).unwrap();
    assert_eq!(cn_elina.len(), 1);
}

#[test]
fn empty_speaker_searches_all_speakers_strictly_within_selected_language() {
    // Empty/whitespace speaker searches across all speakers in literal mode.
    let all_ja = search(LINES, "", "おは", Language::Japanese).unwrap();
    assert_eq!(all_ja.len(), 3);
    assert_eq!(all_ja[2].speaker, "梓");

    let all_ws = search(LINES, "   ", "おは", Language::Japanese).unwrap();
    assert_eq!(all_ws.len(), 3);

    // Empty speaker also works with regex and stays strictly within the chosen language.
    let cn_regex =
        search_with_mode(MULTI_SPEAKER_LINES, "", "一起|明白", Language::SimplifiedChinese, SearchMode::Regex)
            .unwrap();
    assert_eq!(cn_regex.len(), 2);
    assert!(
        search_with_mode(MULTI_SPEAKER_LINES, "", "Together|Roger", Language::SimplifiedChinese, SearchMode::Regex)
            .unwrap()
            .is_empty()
    );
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
