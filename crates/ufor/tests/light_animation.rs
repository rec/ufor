use serde_json::{Value, json};
use ufor::{
    codec::{Format, parse_score, parse_value, score_text},
    envelfo::PreparationLimits,
    interface::PartScore,
    light_animation::{
        ControlCurve,
        operation::{Composition, Operation},
    },
    number::Rational,
    score::Score,
};

const BRIGHTNESS: &str = include_str!("../../../conformance/lights/brightness.toml");
const MAIN: &str = include_str!("../../../conformance/lights/main.toml");
const MIRROR: &str = include_str!("../../../conformance/lights/mirror.toml");
const RIPPLES: &str = include_str!("../../../conformance/lights/ripples.toml");

#[test]
fn shared_animation_scores_round_trip_with_typed_effects_and_controls() {
    let limits = PreparationLimits::default();
    for fixture in [
        BRIGHTNESS,
        MAIN,
        MIRROR,
        RIPPLES,
        include_str!("../../../conformance/lights/aurora.toml"),
        include_str!("../../../conformance/lights/limbs.toml"),
    ] {
        let score = parse_score(fixture, Format::Toml, limits).unwrap();
        assert!(matches!(score, Score::Animation(_)));
        for format in [Format::Json, Format::Toml] {
            assert_eq!(
                parse_score(&score_text(&score, format).unwrap(), format, limits).unwrap(),
                score
            );
        }
    }
    let Score::Animation(brightness) = parse_score(BRIGHTNESS, Format::Toml, limits).unwrap()
    else {
        panic!("expected animation");
    };
    let ControlCurve::Envelope(curve) = &brightness.body().controls[0].curve else {
        panic!("expected an envelope control");
    };
    assert_eq!(curve.at(Rational::new(1, 2).unwrap()).unwrap(), 0.5);
    assert_eq!(brightness.parameters()[0].name().as_str(), "brightness");
}

#[test]
fn shared_operation_vectors_decode_with_their_public_component_contracts() {
    let cases: Value =
        serde_json::from_str(include_str!("../../../conformance/lights/operations.json")).unwrap();
    let mut document = fixture(BRIGHTNESS);
    document["parameters"] = json!([]);
    for case in cases["cases"].as_array().unwrap() {
        document["outputs"][0]["stream"]["components"] = case["components"].clone();
        let parts: Vec<_> = case["frames"].as_array().unwrap().iter().map(|frame| {
            json!({"name":frame["name"],"score":{"path":format!("{}.toml", frame["name"].as_str().unwrap())}})
        }).collect();
        document["body"] = json!({"operation":case["operation"],"parts":parts});
        parse(&document).unwrap();
    }
}

#[test]
fn animation_validates_cue_ticks_part_references_and_local_parameter_ranges() {
    let mut document = fixture(MAIN);
    document["body"]["operation"]["cues"][0]["duration"] = json!("1/3 s");
    assert_error(&document, "exact logical ticks");
    document = fixture(MAIN);
    document["body"]["operation"]["cues"][0]["source"]["part"] = json!("absent");
    assert_error(&document, "unknown part");
    document = fixture(RIPPLES);
    document["outputs"][0]["stream"]["components"] = json!(["white"]);
    assert_error(&document, "RGB effects require");

    document = fixture(BRIGHTNESS);
    document["body"]["modulation"]["parameters"][0]["target"]["parameter"] = json!("source");
    document["body"]["modulation"]["routes"][0]["target"]["parameter"] = json!("source");
    document["parameters"][0]["binding"]["parameter"] = json!("source");
    assert_error(&document, "numeric operation field");

    document = fixture(BRIGHTNESS);
    document["body"]["controls"][0]["curve"] = json!({
        "kind":"lfo","scope":"part","clock":"seconds","rate":"1 Hz","reset":"free"
    });
    let Score::Animation(animation) = parse(&document).unwrap() else {
        panic!("expected animation");
    };
    assert!(matches!(
        animation.body().controls[0].curve,
        ControlCurve::Lfo(_)
    ));
    document["body"]["controls"][0]["curve"]["reset"] = json!("trigger");
    assert_error(&document, "requires seconds, part scope, free reset");
}

#[test]
fn inline_light_parts_remain_typed_across_json_and_toml() {
    let mut document = fixture(MIRROR);
    document["body"]["parts"][0]["score"] = fixture(RIPPLES);
    let score = parse(&document).unwrap();
    let Score::Animation(animation) = &score else {
        panic!("expected animation");
    };
    assert!(
        matches!(&animation.body().parts[0].score, PartScore::Inline(score) if matches!(score.as_ref(), Score::Animation(_)))
    );
    let operation = animation.body().operation.configured([]).unwrap();
    assert!(matches!(
        operation,
        Operation::Composition(Composition::Reverse { .. })
    ));
    let text = score_text(&score, Format::Toml).unwrap();
    assert_eq!(
        parse_score(&text, Format::Toml, PreparationLimits::default()).unwrap(),
        score
    );
}

fn fixture(text: &str) -> Value {
    parse_value(text, Format::Toml).unwrap()
}

fn parse(document: &Value) -> Result<Score, ufor::error::Error> {
    parse_score(
        &document.to_string(),
        Format::Json,
        PreparationLimits::default(),
    )
}

fn assert_error(document: &Value, expected: &str) {
    let error = parse(document).unwrap_err();
    assert!(error.to_string().contains(expected), "{error}");
}
