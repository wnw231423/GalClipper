use galclipper::{Language, search};

const LINES: &str = "a.ks\t*intro\t8\t美羽\t\t「おはよう」\tMiu\tGood morning\t美羽\t早上好\t美羽\t早安\n\
                     b.ks\t*other\t1\t美羽\t\t「おはよう」\tMiu\tGood morning\t美羽\t早上好\t美羽\t早安\n\
                     a.ks\t*intro\t9\t梓\t\t「おはよう」\tAzusa\tMorning\t梓\t早上好\t梓\t早安";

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
