use serde_json::{Value, json};
use ufor::{
    codec::{Format, captured_phrase_text, parse_captured_phrase},
    envelfo::PreparationLimits,
};

const GAP: &str = include_str!("../../../conformance/arpeggiator/gap.json");
const WIND: &str = include_str!("../../../conformance/arpeggiator/wind-breath.json");
const SAMPLE: &str = include_str!("../../../conformance/arpeggiator/marked-sample.json");
const CHORD: &str = include_str!("../../../conformance/arpeggiator/held-chord.json");

#[test]
fn shared_captures_preserve_note_identity_gaps_and_expression() {
    let limits = PreparationLimits::default();
    for fixture in [CHORD, WIND, GAP, SAMPLE] {
        let phrase = parse_captured_phrase(fixture, Format::Json, limits).unwrap();
        for format in [Format::Json, Format::Toml] {
            let text = captured_phrase_text(&phrase, format).unwrap();
            assert_eq!(
                parse_captured_phrase(&text, format, limits).unwrap(),
                phrase
            );
        }
    }
    let winding = parse_captured_phrase(WIND, Format::Json, limits).unwrap();
    assert_eq!(winding.notes()[0].expression_events, [2, 3, 4]);
    assert_eq!(winding.notes()[0].following_events, [6]);
    let breath = winding.notes()[1]
        .entry_state
        .iter()
        .find(|(name, _)| name.as_str() == "breath")
        .unwrap();
    assert_eq!(breath.1.source_event, Some(6));
    let gap = parse_captured_phrase(GAP, Format::Json, limits).unwrap();
    assert_eq!(gap.prefix_events(), [0]);
    assert_eq!(gap.notes()[0].following_events, [3]);
    let samples = parse_captured_phrase(SAMPLE, Format::Json, limits).unwrap();
    let regions: Vec<_> = samples
        .notes()
        .iter()
        .map(|note| {
            let region = note.region.as_ref().unwrap();
            (note.selection_key, region.start_frame(), region.end_frame())
        })
        .collect();
    assert_eq!(
        regions,
        [
            (Some(60), 0, 16_000),
            (Some(62), 16_000, 32_000),
            (Some(64), 32_000, 48_000)
        ]
    );
}

#[test]
fn captured_notes_reject_invalid_ledger_references_and_boundaries() {
    let original: Value = serde_json::from_str(GAP).unwrap();
    let mut invalid = original.clone();
    invalid["notes"][0]["expression_events"] = json!([7]);
    assert_error(&invalid, "outside the phrase ledger");
    invalid = original.clone();
    invalid["notes"][1]["entry_state"]["breath"]["source_event"] = json!(6);
    assert_error(&invalid, "cannot observe a future event");
    invalid = original.clone();
    invalid["notes"][0]["following_events"] = json!([4]);
    assert_error(&invalid, "following event is outside");
    invalid = original;
    invalid["notes"][0]["release_event"] = json!(3);
    assert_error(&invalid, "must match its note boundary");
    assert!(
        parse_captured_phrase(GAP, Format::Json, PreparationLimits::new(1).unwrap())
            .unwrap_err()
            .to_string()
            .contains("captured phrase records")
    );
}

fn assert_error(document: &Value, expected: &str) {
    let error = parse_captured_phrase(
        &document.to_string(),
        Format::Json,
        PreparationLimits::default(),
    )
    .unwrap_err();
    assert!(error.to_string().contains(expected), "{error}");
}
