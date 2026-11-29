use serde_json::{Value, json};
use ufor::{
    broadcast::AiredAction,
    codec::{Format, parse_score, score_text},
    envelfo::PreparationLimits,
    identifier::Identifier,
    score::Score,
};

const SHOW: &str = include_str!("../../../conformance/broadcast.json");

#[test]
fn broadcast_preserves_live_decisions_and_propagates_provisional_sections() {
    let limits = PreparationLimits::default();
    let score = parse_score(SHOW, Format::Json, limits).unwrap();
    let Score::Broadcast(broadcast) = &score else {
        panic!("expected broadcast");
    };
    let body = broadcast.body();
    let names: Vec<_> = body
        .provisional_sections()
        .iter()
        .map(Identifier::as_str)
        .collect();
    assert_eq!(names, ["closing", "relay", "guest"]);
    assert_eq!(body.sources()[2].relay_buffer, Some(4));
    assert_eq!(body.sections()[3].start.earliest, Some(60));
    let events = &body.aired().unwrap().events;
    assert_eq!(events[1].action, AiredAction::Replacement);
    assert_eq!(
        events[1].source_instance.as_ref().unwrap().as_str(),
        "bed-one"
    );
    assert_eq!(events[2].action, AiredAction::Submitted);
    assert_eq!(events[3].action, AiredAction::Delivered);
    for format in [Format::Json, Format::Toml] {
        assert_eq!(
            parse_score(&score_text(&score, format).unwrap(), format, limits).unwrap(),
            score
        );
    }
}

#[test]
fn broadcast_rejects_invalid_source_and_timeline_constraints() {
    let original: Value = serde_json::from_str(SHOW).unwrap();
    let mut show = original.clone();
    show["body"]["sections"][3]["start"] = json!({"kind":"after","section":"closing"});
    assert_error(&show, "after start cycle");
    show = original.clone();
    show["body"]["sections"][0]["start"]["section"] = json!("missing");
    assert_error(&show, "after start references an unknown section");
    show = original.clone();
    show["body"]["sections"][1]["start"]["earliest"] = json!(2);
    assert_error(&show, "only cue starts");
    show = original.clone();
    show["body"]["sections"][3]["start"]["deadline"] = json!(59);
    assert_error(&show, "must not precede earliest");
    show = original.clone();
    show["body"]["sections"][3]["unavailable"]["source"] = json!("missing");
    assert_error(&show, "section references an unknown source");
    show = original.clone();
    show["body"]["sources"][2]["relay_buffer"] = json!(0);
    assert_error(&show, "required positive buffer");
    show = original;
    show["body"]["aired"]["events"][3]["ordinal"] = json!(1);
    assert_error(&show, "ordered unique ordinals");
    let limits = PreparationLimits::new(1).unwrap();
    assert!(
        parse_score(SHOW, Format::Json, limits)
            .unwrap_err()
            .to_string()
            .contains("broadcast score records")
    );
}

fn assert_error(show: &Value, expected: &str) {
    let error = parse_score(
        &show.to_string(),
        Format::Json,
        PreparationLimits::default(),
    )
    .unwrap_err();
    assert!(error.to_string().contains(expected), "{error}");
}
