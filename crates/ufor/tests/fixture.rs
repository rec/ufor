use serde_json::{Value, json};
use ufor::{
    codec::{Format, parse_score, score_text},
    envelfo::PreparationLimits,
    fixture::{ByteOrder, CueValue, FixturePatch, StopBehavior, Synchronization, patch_fixtures},
    identifier::Identifier,
    score::Score,
};

const SHOW: &str = include_str!("../../../conformance/fixture.json");

#[test]
fn fixture_score_round_trips_cues_profile_and_raw_frames() {
    let limits = PreparationLimits::default();
    let score = parse_score(SHOW, Format::Json, limits).unwrap();
    let Score::Fixture(fixture) = &score else {
        panic!("expected a fixture score");
    };
    let body = fixture.body();
    assert_eq!(fixture.timebase().rate().integer_hz(), Some(20));
    assert_eq!(body.cues()[0].value, CueValue::Number(-0.5));
    assert_eq!(body.cues()[2].tick, 5);
    assert!(matches!(&body.cues()[2].value, CueValue::Choice(name) if name.as_str() == "dots"));
    assert_eq!(body.profile().channels[0].byte_order, ByteOrder::FineCoarse);
    assert_eq!(body.profile().stop, StopBehavior::Fade { duration: 2 });
    let capture = body.raw_dmx().unwrap();
    assert_eq!(capture.synchronization, Synchronization::ArtnetSync);
    assert_eq!(capture.measured_skew_ticks, Some(1));
    assert_eq!(capture.frames[0].slots, [0, 255]);
    assert_eq!(capture.frames[0].sequence, Some(255));
    for format in [Format::Json, Format::Toml] {
        let written = score_text(&score, format).unwrap();
        assert_eq!(parse_score(&written, format, limits).unwrap(), score);
    }
}

#[test]
fn fixture_validation_rejects_bad_encodings_conflicting_cues_and_captures() {
    let limits = PreparationLimits::default();
    let original: Value = serde_json::from_str(SHOW).unwrap();
    let mut show = original.clone();
    show["body"]["profile"]["channels"][1]["values"] = json!({"open": 0});
    assert_error(&show, "discrete encoding requires all choices");

    show = original.clone();
    show["body"]["profile"]["channels"][0]["maximum"] = json!("2 rad");
    assert_error(&show, "numeric encoding must match");

    show = original.clone();
    show["body"]["compositors"] = json!([]);
    assert_error(&show, "competing fixture writers");

    show = original.clone();
    show["body"]["cues"][2]["tick"] = json!("1/2 tick");
    assert_error(&show, "exact integer tick");

    show = original.clone();
    show["body"]["raw_dmx"]["synchronization"] = json!("none");
    assert_error(&show, "no measured skew");

    show = original;
    show["body"]["raw_dmx"]["frames"][0]["slots"] = json!([256]);
    assert!(parse_score(&show.to_string(), Format::Json, limits).is_err());
    let limits = PreparationLimits::new(4).unwrap();
    assert!(
        parse_score(SHOW, Format::Json, limits)
            .unwrap_err()
            .to_string()
            .contains("fixture score records")
    );
}

#[test]
fn fixture_repatch_uses_wire_universes_and_checks_full_footprints() {
    let Score::Fixture(score) =
        parse_score(SHOW, Format::Json, PreparationLimits::default()).unwrap()
    else {
        panic!("expected a fixture score");
    };
    let mut patches = [
        FixturePatch {
            fixture: Identifier::new("left".into()).unwrap(),
            universe: 1,
            universe_offset: -1,
            start_slot: 510,
        },
        FixturePatch {
            fixture: Identifier::new("right".into()).unwrap(),
            universe: 2,
            universe_offset: -1,
            start_slot: 510,
        },
    ];
    let result = patch_fixtures(score.body(), &patches).unwrap();
    assert_eq!(result[&patches[0].fixture].wire_universe().unwrap(), 0);
    assert_eq!(result[&patches[1].fixture].wire_universe().unwrap(), 1);
    patches[1].universe_offset = -2;
    assert!(
        patch_fixtures(score.body(), &patches)
            .unwrap_err()
            .to_string()
            .contains("overlap")
    );
    patches[1].universe_offset = -1;
    patches[1].start_slot = 511;
    assert!(
        patch_fixtures(score.body(), &patches)
            .unwrap_err()
            .to_string()
            .contains("exceeds")
    );
    assert!(
        patch_fixtures(score.body(), &patches[..1])
            .unwrap_err()
            .to_string()
            .contains("requires one physical patch")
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
