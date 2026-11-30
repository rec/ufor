use serde_json::Value;
use ufor::references::RecordSelector;
use ufor::selector::ScoreSelector;

#[test]
fn shared_selectors_keep_literal_components_and_canonical_order() {
    let cases: Value =
        serde_json::from_str(include_str!("../../../conformance/selectors.json")).unwrap();
    for case in cases["valid"].as_array().unwrap() {
        let selector = case["text"]
            .as_str()
            .unwrap()
            .parse::<ScoreSelector>()
            .unwrap();
        assert_eq!(selector.to_string(), case["canonical"].as_str().unwrap());
        assert_eq!(selector.library(), case["library"].as_str());
        assert_eq!(selector.name(), case["name"].as_str());
        assert_eq!(selector.address(), case["address"].as_str());
        let tags: Vec<String> = serde_json::from_value(case["tags"].clone()).unwrap();
        assert_eq!(selector.tags(), tags);
        assert_eq!(
            selector.to_string().parse::<ScoreSelector>().unwrap(),
            selector
        );
    }
    for case in cases["invalid"].as_array().unwrap() {
        let input = case.as_str().unwrap();
        assert!(input.parse::<ScoreSelector>().is_err(), "{input:?}");
    }
}

#[test]
fn score_selector_matches_every_field_and_both_suffixless_address_candidates() {
    let selector = "library:Pretty score#lake#frogs/bali/frog"
        .parse::<ScoreSelector>()
        .unwrap();
    let tags = ["#frogs".into(), "#lake".into()];
    assert!(selector.matches("library", Some("Pretty score"), &tags, "/bali/frog.py"));
    assert!(selector.matches("library", Some("Pretty score"), &tags, "/bali/frog.toml"));
    assert!(!selector.matches("other", Some("Pretty score"), &tags, "/bali/frog.py"));
    assert!(!selector.matches("library", Some("pretty score"), &tags, "/bali/frog.py"));
    assert!(!selector.matches("library", Some("Pretty score"), &tags[..1], "/bali/frog.py"));
    assert!(!selector.matches("library", Some("Pretty score"), &tags, "/bali/frogs.py"));
    let exact = "/bali/frog.toml".parse::<ScoreSelector>().unwrap();
    assert!(!exact.matches("library", None, &[], "/bali/frog.py"));
}

#[test]
fn record_selectors_preserve_literal_names_and_channel_indices() {
    let cases: Value =
        serde_json::from_str(include_str!("../../../conformance/record-selectors.json")).unwrap();
    for value in cases["valid"].as_array().unwrap() {
        let selector: RecordSelector = serde_json::from_value(value.clone()).unwrap();
        assert_eq!(selector.source(), value["source"].as_str().unwrap());
        assert_eq!(selector.track(), value["track"].as_str().unwrap());
        assert_eq!(selector.channel(), value["channel"].as_u64());
        assert_eq!(&serde_json::to_value(selector).unwrap(), value);
    }
    for value in cases["invalid"].as_array().unwrap() {
        assert!(
            serde_json::from_value::<RecordSelector>(value.clone()).is_err(),
            "{value}"
        );
    }
}
