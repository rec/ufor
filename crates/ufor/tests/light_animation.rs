use serde_json::{Value, json};
use std::collections::BTreeMap;
use ufor::{
    audio_features::AudioFeatures,
    codec::{Format, parse_score, parse_value, score_text},
    envelfo::{PreparationLimits, ScoreReference},
    error::Error,
    identifier::Identifier,
    interface::{OutputSelection, ParameterValue, PartScore},
    light_animation::{
        ControlCurve,
        operation::{Composition, Operation, Seconds, cue_weights},
    },
    light_math::{byte_frame, compose_frame, wire_frame},
    lights::{Layout, matrix, rings, serpentine, strip},
    number::Rational,
    score::Score,
    time::TickRange,
};

const BRIGHTNESS: &str = include_str!("../../../conformance/lights/brightness.toml");
const MAIN: &str = include_str!("../../../conformance/lights/main.toml");
const MIRROR: &str = include_str!("../../../conformance/lights/mirror.toml");
const RIPPLES: &str = include_str!("../../../conformance/lights/ripples.toml");
const AURORA: &str = include_str!("../../../conformance/lights/aurora.toml");
const LIMBS: &str = include_str!("../../../conformance/lights/limbs.toml");

#[test]
fn shared_animation_scores_round_trip_with_typed_effects_and_controls() {
    let limits = PreparationLimits::default();
    for fixture in [BRIGHTNESS, MAIN, MIRROR, RIPPLES, AURORA, LIMBS] {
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
fn mirrored_cues_resolve_native_extents_pre_roll_and_public_parameters() {
    let scores = animation_fixtures();
    let Score::Animation(brightness) = &scores["brightness.toml"] else {
        panic!("expected animation")
    };
    let resolve = |_: &str, reference: &ScoreReference| resolve_fixture(&scores, reference);
    let prepared = brightness
        .resolve_streams("brightness.toml", PreparationLimits::default(), resolve)
        .unwrap();
    let light = &brightness.output().name;
    assert_eq!(prepared.extent(&[], light).unwrap(), (0, Some(200)));
    let windows = prepared
        .evaluation_windows(TickRange::new(90, 100).unwrap())
        .unwrap();
    for (path, start, end) in [
        ("root", 90, 100),
        ("root/main", 0, 100),
        ("root/main/aurora", 0, 20),
        ("root/main/limbs/ripples", 0, 100),
        ("root/main/limbs/mirror/ripples", 0, 100),
    ] {
        assert_eq!(
            windows[&(path.into(), light.clone())],
            TickRange::new(start, end).unwrap()
        );
    }
    assert!(
        prepared
            .evaluation_windows(TickRange::new(199, 201).unwrap())
            .is_err()
    );
    let Score::Animation(main) = &scores["main.toml"] else {
        panic!("expected animation")
    };
    let prepared_cues = main
        .resolve_streams("main.toml", PreparationLimits::default(), resolve)
        .unwrap();
    let late = prepared_cues
        .evaluation_windows(TickRange::new(130, 140).unwrap())
        .unwrap();
    assert!(!late.keys().any(|(path, _)| path.starts_with("root/limbs")));

    let name = Identifier::new("brightness".into()).unwrap();
    let contract = prepared.parameter_contract(&[], &name).unwrap();
    assert_eq!(
        (contract.minimum, contract.maximum, contract.default),
        (0.0, 2.0, 1.0)
    );
    let configured = prepared
        .configure_parameters(&BTreeMap::from([(
            name.clone(),
            ParameterValue::Number(2.0),
        )]))
        .unwrap();
    assert_eq!(configured["root"][&name], 2.0);
    assert!(matches!(
        brightness.resolve_streams(
            "brightness.toml",
            PreparationLimits::new(6).unwrap(),
            resolve
        ),
        Err(Error::Limit("resolved animation parts"))
    ));
}

#[test]
fn animation_and_arrangement_share_resolved_forwarding_and_parameter_inheritance() {
    let scores = animation_fixtures();
    let mut document = fixture(BRIGHTNESS);
    document["parameters"] = json!([{
        "name":"level", "binding":{"name":"main","parameter":"brightness"}, "maximum":1.75
    }]);
    document["body"] = json!({
        "operation":{"effect":"reverse", "source":selection("main")},
        "parts":[{"name":"main", "score":{"path":"brightness.toml"},"parameters":{"brightness":1.25}}]
    });
    let Score::Animation(animation) = parse(&document).unwrap() else {
        panic!("expected animation")
    };
    let resolve = |_: &str, reference: &ScoreReference| resolve_fixture(&scores, reference);
    let prepared = animation
        .resolve_streams("parent.toml", PreparationLimits::default(), resolve)
        .unwrap();
    let level = Identifier::new("level".into()).unwrap();
    let brightness = Identifier::new("brightness".into()).unwrap();
    let contract = prepared.parameter_contract(&[], &level).unwrap();
    assert_eq!((contract.maximum, contract.default), (1.75, 1.25));
    let configured = prepared
        .configure_parameters(&BTreeMap::from([(level, ParameterValue::Number(1.5))]))
        .unwrap();
    assert_eq!(configured["root/main"][&brightness], 1.5);

    document["kind"] = json!("arrangement");
    document["outputs"][0]["binding"] = json!(selection("main"));
    document["body"]
        .as_object_mut()
        .unwrap()
        .remove("operation");
    document["body"]["timebase"] = json!("frames");
    document["body"]["media_types"] = json!(["light"]);
    let Score::Arrangement(arrangement) = parse(&document).unwrap() else {
        panic!("expected arrangement")
    };
    let prepared = arrangement
        .resolve_streams("parent.toml", PreparationLimits::default(), resolve)
        .unwrap();
    let window = TickRange::new(90, 100).unwrap();
    let windows = prepared.evaluation_windows(window, None).unwrap();
    assert_eq!(
        windows[&("root/main".into(), animation.output().name.clone())],
        window
    );
    assert_eq!(
        windows[&(
            "root/main/main/aurora".into(),
            animation.output().name.clone()
        )],
        TickRange::new(0, 20).unwrap()
    );
    assert!(prepared.performance_trace(window, None).unwrap().is_empty());
}

#[test]
fn resolution_checks_light_rates_layouts_and_finite_cue_sources() {
    let Score::Animation(mirror) = parse(&fixture(MIRROR)).unwrap() else {
        panic!("expected animation")
    };
    let mut child = fixture(RIPPLES);
    child["timebases"][0]["rate"] = json!({"numerator":40,"denominator":2});
    let equivalent = parse(&child).unwrap();
    assert!(
        mirror
            .resolve_streams("mirror", PreparationLimits::default(), |_, _| Ok((
                "ripples",
                &equivalent
            )))
            .is_ok()
    );
    child["timebases"][0]["rate"] = json!({"numerator":40,"denominator":1});
    let wrong_rate = parse(&child).unwrap();
    let error = mirror
        .resolve_streams("mirror", PreparationLimits::default(), |_, _| {
            Ok(("ripples", &wrong_rate))
        })
        .err()
        .unwrap();
    assert!(error.to_string().contains("share the logical update rate"));
    child["timebases"][0]["rate"] = json!({"numerator":20,"denominator":1});
    child["outputs"][0]["stream"]["layout"]["lights"][0]["position"] = json!([42.0]);
    let wrong_layout = parse(&child).unwrap();
    let error = mirror
        .resolve_streams("mirror", PreparationLimits::default(), |_, _| {
            Ok(("ripples", &wrong_layout))
        })
        .err()
        .unwrap();
    assert!(error.to_string().contains("light layouts must match"));

    let mut document = fixture(BRIGHTNESS);
    document["parameters"] = json!([]);
    document["body"] = json!({
        "operation":{"effect":"cues", "cues":[{"source":selection("main"), "start":0, "duration":11}]},
        "parts":[{"name":"main", "score":{"path":"main.toml"}}]
    });
    let Score::Animation(root) = parse(&document).unwrap() else {
        panic!("expected animation")
    };
    let scores = animation_fixtures();
    let error = root
        .resolve_streams(
            "outer.toml",
            PreparationLimits::default(),
            |_, reference| resolve_fixture(&scores, reference),
        )
        .err()
        .unwrap();
    assert!(
        error
            .to_string()
            .contains("cue duration exceeds its source extent")
    );
    let cycle = root
        .resolve_streams("outer.toml", PreparationLimits::default(), |_, _| {
            Ok(("outer.toml", &scores["main.toml"]))
        })
        .err()
        .unwrap();
    assert!(cycle.to_string().contains("score reference cycle"));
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
    let expected: Layout = serde_json::from_value(case["matrix"].clone()).unwrap();
    let layout = matrix(3, 2, "matrix").unwrap();
    assert_eq!(layout, expected);
    let logical: Vec<Vec<f64>> = serde_json::from_value(case["logical_frame"].clone()).unwrap();
    let physical: Vec<Vec<f64>> = serde_json::from_value(case["physical_frame"].clone()).unwrap();
    let indexes: Vec<usize> = serde_json::from_value(case["serpentine_indexes"].clone()).unwrap();
    let mut wiring = serpentine(3, 2).unwrap();
    assert_eq!(wiring.indexes(&layout).unwrap(), indexes);
    assert_eq!(wire_frame(&logical, &layout, &wiring).unwrap(), physical);
    wiring.order[0] = wiring.order[1].clone();
    assert!(wire_frame(&logical, &layout, &wiring).is_err());
}

#[test]
fn ring_geometry_matches_shared_coordinates_and_regions() {
    let layout = rings(&[4, 8], &[1.0, 2.0], "rings").unwrap();
    let mut expected: Layout =
        serde_json::from_str(include_str!("../../../conformance/lights/rings.json")).unwrap();
    for (actual, expected) in layout.lights.iter().zip(&mut expected.lights) {
        for (actual, expected) in actual.position.iter().zip(&mut expected.position) {
            assert!((*actual - *expected).abs() <= 1e-15);
            *expected = *actual;
        }
    }
    assert_eq!(layout, expected);
    layout.validate().unwrap();
}

#[test]
fn strip_layout_orders_lights_and_rejects_invalid_geometry_sizes() {
    let layout = strip(2, "edge").unwrap();
    assert_eq!(layout.name.as_str(), "edge");
    assert_eq!(layout.lights[0].name.as_str(), "light_0");
    assert_eq!(layout.lights[1].name.as_str(), "light_1");
    assert_eq!(layout.lights[0].position, [0.0]);
    assert_eq!(layout.lights[1].position, [1.0]);
    assert!(strip(0, "edge").is_err());
    assert!(matrix(usize::MAX, 2, "matrix").is_err());
    assert!(serpentine(0, 2).is_err());
    assert!(rings(&[1], &[f64::NAN], "rings").is_err());
}

#[test]
fn audio_observations_require_normalized_fields_and_ordered_spectrum() {
    let value = json!({
        "level": 0.25, "bass": 0.5, "mid": 0, "treble": 1,
        "onset": 0, "beat": 1, "spectrum": [0, 1, 0.5]
    });
    let mut observation: AudioFeatures = serde_json::from_value(value.clone()).unwrap();
    assert_eq!(observation.spectrum, [0.0, 1.0, 0.5]);
    assert_eq!(
        serde_json::to_string(&observation)
            .and_then(|s| serde_json::from_str::<AudioFeatures>(&s))
            .unwrap(),
        observation
    );
    observation.level = f64::NAN;
    assert!(observation.validate().is_err());
    for (field, invalid) in [
        ("beat", json!(1.1)),
        ("spectrum", json!([])),
        ("spectrum", json!([-0.1])),
    ] {
        let mut record = value.clone();
        record[field] = invalid;
        assert!(serde_json::from_value::<AudioFeatures>(record).is_err());
    }
    let mut missing = value;
    missing.as_object_mut().unwrap().remove("onset");
    assert!(serde_json::from_value::<AudioFeatures>(missing).is_err());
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

fn animation_fixtures() -> BTreeMap<&'static str, Score> {
    [
        ("brightness.toml", BRIGHTNESS),
        ("main.toml", MAIN),
        ("mirror.toml", MIRROR),
        ("ripples.toml", RIPPLES),
        ("aurora.toml", AURORA),
        ("limbs.toml", LIMBS),
    ]
    .into_iter()
    .map(|(name, text)| (name, parse(&fixture(text)).unwrap()))
    .collect()
}

fn resolve_fixture<'a>(
    scores: &'a BTreeMap<&'static str, Score>,
    reference: &ScoreReference,
) -> Result<(&'a str, &'a Score), Error> {
    scores
        .get_key_value(reference.path().unwrap())
        .map(|(&identity, score)| (identity, score))
        .ok_or_else(|| Error::Invalid(format!("missing {}", reference.key())))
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
