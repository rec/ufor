use serde_json::{Value, json};
use std::collections::BTreeMap;
use ufor::{
    codec::{Format, parse_score, parse_value, score_text},
    envelfo::PreparationLimits,
    identifier::Identifier,
    interface::{OutputSelection, PartScore},
    light_animation::{
        ControlCurve,
        operation::{Composition, Operation, Seconds, cue_weights},
    },
    light_math::{byte_frame, compose_frame, wire_frame},
    lights::{Layout, Wiring},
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
    let half = Rational::new(1, 2).unwrap();
    let overrides = BTreeMap::from([(Identifier::new("amount".into()).unwrap(), 1.5)]);
    assert!(matches!(
        brightness.body().operation_at(half, &overrides).unwrap(),
        Operation::Composition(Composition::Gain { amount: 0.75, .. })
    ));
}

#[test]
fn shared_operation_vectors_compose_logical_frames() {
    let cases: Value =
        serde_json::from_str(include_str!("../../../conformance/lights/operations.json")).unwrap();
    let mut document = fixture(BRIGHTNESS);
    document["parameters"] = json!([]);
    document["outputs"][0]["stream"]["layout"]["lights"]
        .as_array_mut()
        .unwrap()
        .truncate(2);
    for case in cases["cases"].as_array().unwrap() {
        document["outputs"][0]["stream"]["components"] = case["components"].clone();
        let parts: Vec<_> = case["frames"].as_array().unwrap().iter().map(|frame| {
            json!({"name":frame["name"],"score":{"path":format!("{}.toml", frame["name"].as_str().unwrap())}})
        }).collect();
        document["body"] = json!({"operation":case["operation"],"parts":parts});
        let Score::Animation(score) = parse(&document).unwrap() else {
            panic!("expected animation");
        };
        let frames = case["frames"]
            .as_array()
            .unwrap()
            .iter()
            .map(|frame| {
                (
                    selection(frame["name"].as_str().unwrap()),
                    serde_json::from_value(frame["values"].clone()).unwrap(),
                )
            })
            .collect();
        let at: Seconds =
            serde_json::from_value(case.get("at").cloned().unwrap_or(json!(0))).unwrap();
        let expected: Vec<Vec<f64>> = serde_json::from_value(case["expected"].clone()).unwrap();
        assert_eq!(
            compose_frame(
                &score.body().operation,
                &score.output().stream,
                &frames,
                at.0
            )
            .unwrap(),
            expected,
            "{}",
            case["name"]
        );
    }
}

#[test]
fn cue_frames_use_local_time_and_require_only_active_sources() {
    let operation: Operation = serde_json::from_value(json!({"effect":"cues","cues":[
        {"source":selection("a"),"start":"1/2","duration":1},
        {"source":selection("b"),"start":1,"duration":1}
    ]}))
    .unwrap();
    let Operation::Composition(Composition::Cues { cues, easing }) = &operation else {
        panic!("expected cues");
    };
    let Score::Animation(score) = parse(&fixture(BRIGHTNESS)).unwrap() else {
        panic!("expected animation");
    };
    let output = &score.output().stream;
    let mut frames = BTreeMap::new();
    assert_eq!(
        compose_frame(&operation, output, &frames, 0.into()).unwrap(),
        vec![vec![0.0; 3]; 12]
    );
    let at = Rational::new(5, 4).unwrap();
    assert_eq!(
        cue_weights(cues, *easing, at).unwrap(),
        vec![
            (&selection("a"), Rational::new(3, 4).unwrap(), 0.5),
            (&selection("b"), Rational::new(1, 4).unwrap(), 0.5),
        ]
    );
    frames.insert(selection("a"), vec![vec![1.0; 3]; 12]);
    assert!(compose_frame(&operation, output, &frames, at).is_err());
    frames.insert(selection("b"), vec![vec![2.0; 3]; 12]);
    assert_eq!(
        compose_frame(&operation, output, &frames, at).unwrap(),
        vec![vec![1.5; 3]; 12]
    );
    assert!(cue_weights(cues, *easing, 2.into()).unwrap().is_empty());
}

#[test]
fn placement_preserves_source_order_and_byte_quantization_rounds_even() {
    let operation: Operation = serde_json::from_value(json!({"effect":"place","placements":[
        {"source":selection("a"),"lights":["light_3","light_0"]}
    ]}))
    .unwrap();
    let Score::Animation(score) = parse(&fixture(BRIGHTNESS)).unwrap() else {
        panic!("expected animation");
    };
    let frames = BTreeMap::from([(
        selection("a"),
        vec![vec![0.5 / 255.0, 1.5 / 255.0, -1.0], vec![0.5, 2.0, 0.25]],
    )]);
    let result = compose_frame(&operation, &score.output().stream, &frames, 0.into()).unwrap();
    assert_eq!(&result[3], &frames[&selection("a")][0]);
    assert_eq!(&result[0], &frames[&selection("a")][1]);
    assert_eq!(&result[1], &[0.0; 3]);
    let quantized = byte_frame(&result).unwrap();
    assert_eq!(&quantized[3], &[0, 2, 0]);
    assert_eq!(&quantized[0], &[128, 255, 64]);
    assert!(byte_frame(&[vec![f64::NAN]]).is_err());
}

#[test]
fn shared_wiring_vector_reorders_the_frame_without_changing_layout() {
    let case: Value =
        serde_json::from_str(include_str!("../../../conformance/lights/layouts.json")).unwrap();
    let layout: Layout = serde_json::from_value(case["matrix"].clone()).unwrap();
    let logical: Vec<Vec<f64>> = serde_json::from_value(case["logical_frame"].clone()).unwrap();
    let physical: Vec<Vec<f64>> = serde_json::from_value(case["physical_frame"].clone()).unwrap();
    let indexes: Vec<usize> = serde_json::from_value(case["serpentine_indexes"].clone()).unwrap();
    let mut wiring = Wiring {
        order: indexes
            .iter()
            .map(|&index| layout.lights[index].name.clone())
            .collect(),
    };
    assert_eq!(wiring.indexes(&layout).unwrap(), indexes);
    assert_eq!(wire_frame(&logical, &layout, &wiring).unwrap(), physical);
    wiring.order[0] = wiring.order[1].clone();
    assert!(wire_frame(&logical, &layout, &wiring).is_err());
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
        "kind":"lfo","scope":"part","clock":"seconds","rate":"1 Hz","reset":"free",
        "shape":"square","center":0.5,"depth":0.5,"delay":"1 s","fade_in":"1 s"
    });
    let Score::Animation(animation) = parse(&document).unwrap() else {
        panic!("expected animation");
    };
    assert!(matches!(
        animation.body().controls[0].curve,
        ControlCurve::Lfo(_)
    ));
    let curve = &animation.body().controls[0].curve;
    let before_delay = curve.value_at(Rational::new(1, 4).unwrap()).unwrap();
    assert_eq!((before_delay.value(), before_delay.weight()), (1.0, 0.0));
    let fading = curve.value_at(Rational::new(3, 2).unwrap()).unwrap();
    assert_eq!((fading.value(), fading.weight()), (0.0, 0.5));
    document["body"]["controls"][0]["curve"]["reset"] = json!("trigger");
    assert_error(&document, "requires seconds, part scope, free reset");
}

fn selection(part: &str) -> OutputSelection {
    OutputSelection {
        part: Identifier::new(part.into()).unwrap(),
        output: Identifier::new("light".into()).unwrap(),
    }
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
