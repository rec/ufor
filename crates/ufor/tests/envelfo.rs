//! Preparation foundations for the shared generator-definition contract.
use serde_json::{Value, json};
use ufor::codec::{self, Format};
use ufor::envelfo::lfo_block::{self, Anchor, Motion};
use ufor::envelfo::{Body, ExponentialApproach, Generator, quantize_value};
use ufor::envelfo::{PreparationLimits, preparation_records};
use ufor::number::Rational;
use ufor::quantity::exact;

fn cases() -> Value {
    serde_json::from_str(include_str!(
        "../../../conformance/envelfo-definitions.json"
    ))
    .unwrap()
}

#[test]
fn patch_signal_order_uses_first_dependency_appearance_for_ready_nodes() {
    let definition = r#"{
        "kind":"patch",
        "envelfos":{
            "first":{"kind":"latch","input":"clock"},
            "second":{"kind":"latch","input":"independent"},
            "independent":{"kind":"lfo","rate":1},
            "clock":{"kind":"lfo","rate":1}
        },
        "outputs":{"first":"first","second":"second"}
    }"#;
    let generator =
        codec::parse_generator(definition, Format::Json, PreparationLimits::default()).unwrap();
    let Body::Patch(patch) = generator.body() else {
        panic!("expected a Patch");
    };
    assert_eq!(
        patch
            .signal_order()
            .iter()
            .map(|name| name.as_str())
            .collect::<Vec<_>>(),
        ["clock", "independent", "first", "second"]
    );
}

#[test]
fn fast_lfo_wraps_exactly_at_large_frame_coordinates() {
    let generator = codec::parse_generator(
        r#"{"kind":"lfo","shape":"square","rate":"144001/3","duty_cycle":"1/3"}"#,
        Format::Json,
        PreparationLimits::default(),
    )
    .unwrap();
    let Body::Lfo(definition) = generator.body() else {
        panic!("expected LFO");
    };
    let start = (1_i64 << 53) + 37;
    let anchor = Anchor {
        at: 0.into(),
        coordinate: 0.into(),
        age: 0.into(),
        rate: Rational::new(144_001, 3).unwrap(),
    };
    let frames = lfo_block::sample(definition, anchor, start, 48_000, 48_000, 1).unwrap();
    for (offset, actual) in frames.into_iter().enumerate() {
        let phase = (start + offset as i64).rem_euclid(144_000);
        assert_eq!(actual, [if phase < 48_000 { 1.0 } else { -1.0 }, 1.0]);
    }
}

#[test]
fn transport_shape_wraps_large_products_before_evaluating_duty() {
    let generator = codec::parse_generator(
        r#"{"kind":"lfo","shape":"square","rate":1,"duty_cycle":"1/3","phase":"1/8"}"#,
        Format::Json,
        PreparationLimits::default(),
    )
    .unwrap();
    let Body::Lfo(lfo) = generator.body() else {
        panic!("expected LFO");
    };
    for frame in -32..=32 {
        let position = Rational::new(frame, 48_000).unwrap();
        let phase = (6_000 + i128::from(frame) * i128::from(i64::MAX)).rem_euclid(48_000);
        let expected = if phase < 16_000 { 1.0 } else { -1.0 };
        assert_eq!(
            lfo_block::shape_at_position(lfo, position, i64::MAX.into()).unwrap(),
            expected
        );
    }
}

#[test]
fn paused_lfo_holds_activation_and_reverse_lfo_advances_it() {
    let definition = codec::parse_generator(
        r#"{"kind":"lfo","shape":"triangle","rate":"1","delay":"1/4 s","fade_in":"1/2 s"}"#,
        Format::Json,
        PreparationLimits::default(),
    )
    .unwrap();
    let anchor = Anchor {
        at: 0.into(),
        coordinate: Rational::new(1, 4).unwrap(),
        age: Rational::new(1, 2).unwrap(),
        rate: 1.into(),
    };
    let pause =
        lfo_block::sample_exact(&definition, anchor, Motion::Paused, 0, 4, 4, None).unwrap();
    assert_eq!(pause, [[0.0, 0.5]; 4]);
    let reverse =
        lfo_block::sample_exact(&definition, anchor, Motion::Reverse, 0, 4, 4, None).unwrap();
    assert_eq!(reverse, [[0.0, 0.5], [-1.0, 1.0], [0.0, 1.0], [1.0, 1.0]]);
}

#[test]
fn transport_lfo_follows_song_phase_and_accumulates_only_stopped_voice_time() {
    let data: Value =
        serde_json::from_str(include_str!("../../../conformance/tempo-map.json")).unwrap();
    let data = &data["transport_lfo"];
    let limits = PreparationLimits::default();
    let tempo = codec::parse_tempo_map(&data["map"].to_string(), Format::Json, limits).unwrap();
    let definition =
        codec::parse_generator(&data["definition"].to_string(), Format::Json, limits).unwrap();
    let mut raw = data["definition"].clone();
    raw["shape"] = Value::from("parabolic");
    raw["phase"] = Value::from("7/8");
    let parabolic = codec::parse_generator(&raw.to_string(), Format::Json, limits).unwrap();
    let rate = data["sample_rate"].as_i64().unwrap();
    for voice in data["voices"].as_array().unwrap() {
        let first = voice["onset_frame"].as_i64().unwrap();
        let onset = Rational::new(first, rate).unwrap();
        let expected: Vec<_> = voice["values"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| [v.as_f64().unwrap(), 1.0])
            .collect();
        let whole = lfo_block::sample_transport_exact(
            &definition,
            onset,
            first,
            expected.len(),
            rate,
            &tempo,
        )
        .unwrap();
        assert_eq!(whole, expected);
        let shaped = lfo_block::sample_transport_exact(
            &parabolic,
            onset,
            first,
            expected.len(),
            rate,
            &tempo,
        )
        .unwrap();
        let shaped_expected: Vec<_> = expected
            .iter()
            .map(|&[value, weight]| [value * (2.0 - value.abs()), weight])
            .collect();
        assert_eq!(shaped, shaped_expected);
        let chunk =
            lfo_block::sample_transport_exact(&definition, onset, first + 3, 4, rate, &tempo)
                .unwrap();
        assert_eq!(chunk, whole[3..7]);
        assert!(
            lfo_block::sample_transport_exact(&definition, onset, first - 1, 1, rate, &tempo)
                .is_err()
        );
    }
    let mut raw = data["definition"].clone();
    raw["shape"] = Value::from("square");
    raw["center"] = Value::from(0.5);
    raw["depth"] = Value::from(0.5);
    let pulse = codec::parse_generator(&raw.to_string(), Format::Json, limits).unwrap();
    let whole = lfo_block::sample_transport_exact(&pulse, 0.into(), 0, 10, rate, &tempo).unwrap();
    let expected = [1.0, 1.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
    assert_eq!(whole, expected.map(|v| [v, 1.0]));
    let chunk = lfo_block::sample_transport_exact(&pulse, 0.into(), 4, 5, rate, &tempo).unwrap();
    assert_eq!(chunk, whole[4..9]);

    let anchor = Anchor {
        at: 0.into(),
        coordinate: 0.into(),
        age: 0.into(),
        rate: 1.into(),
    };
    assert!(
        lfo_block::sample_exact(
            &definition,
            anchor,
            Motion::Forward,
            0,
            1,
            rate,
            Some(&tempo)
        )
        .is_err()
    );
    let Body::Lfo(body) = definition.body() else {
        panic!("expected LFO");
    };
    assert!(lfo_block::sample(body, anchor, 0, 1, rate, 1).is_err());

    let mut raw = data["definition"].clone();
    raw.as_object_mut().unwrap().remove("stopped_rate_hz");
    let legacy = codec::parse_generator(&raw.to_string(), Format::Json, limits).unwrap();
    let stored = codec::generator_text(&legacy, Format::Json).unwrap();
    assert!(!stored.contains("stopped_rate_hz"));
    let stopped =
        lfo_block::sample_exact(&legacy, anchor, Motion::Forward, 0, 3, rate, Some(&tempo))
            .unwrap();
    assert_eq!(stopped, [[0.0, 1.0]; 3]);
}

#[test]
fn parabolic_lfo_block_preserves_phase_across_cycle_wrap() {
    let generator = codec::parse_generator(
        r#"{"kind":"lfo","shape":"parabolic","rate":1,"duty_cycle":0,"phase":"1/8"}"#,
        Format::Json,
        PreparationLimits::default(),
    )
    .unwrap();
    let Body::Lfo(lfo) = generator.body() else {
        panic!("expected LFO");
    };
    let anchor = Anchor {
        at: 0.into(),
        coordinate: Rational::new(1, 8).unwrap(),
        age: 0.into(),
        rate: 1.into(),
    };
    let values = lfo_block::sample(lfo, anchor, 0, 10, 8, 1).unwrap();
    let expected = [0.75, 1.0, 0.75, 0.0, -0.75, -1.0, -0.75, 0.0, 0.75, 1.0];
    assert_eq!(values, expected.map(|value| [value, 1.0]));
}

#[test]
fn exact_generator_quantities_share_the_python_contract() {
    for case in cases()["quantities"].as_array().unwrap() {
        let result = match case["input"].as_str() {
            Some(text) => exact(text, case["unit"].as_str().unwrap()),
            None => {
                assert_eq!(case["rejected"], true);
                continue;
            }
        };
        if case["rejected"] == true {
            assert!(result.is_err(), "{}", case["id"]);
        } else {
            assert_eq!(
                result.unwrap().to_string(),
                case["expected"].as_str().unwrap(),
                "{}",
                case["id"]
            );
        }
    }
}

#[test]
fn declarations_and_references_share_one_configurable_budget() {
    for case in cases()["budgets"].as_array().unwrap() {
        let count = usize::try_from(case["records"].as_u64().unwrap()).unwrap();
        assert_eq!(
            preparation_records(&case["input"], PreparationLimits::new(count).unwrap()).unwrap(),
            count,
            "{}",
            case["id"]
        );
        assert!(
            preparation_records(&case["input"], PreparationLimits::new(count - 1).unwrap())
                .is_err(),
            "{}",
            case["id"]
        );
    }
    let value = json!({"kind":"envelope", "segments": vec![json!({"duration":null}); 10000]});
    assert!(preparation_records(&value, PreparationLimits::default()).is_err());
    assert_eq!(
        preparation_records(&value, PreparationLimits::new(10001).unwrap()).unwrap(),
        10001
    );
    assert!(preparation_records(&json!({}), PreparationLimits::new(0).unwrap()).is_err());
}

#[test]
fn quantity_text_budget_has_the_same_boundary() {
    for case in cases()["quantity_text_limits"].as_array().unwrap() {
        let length = usize::try_from(case["length"].as_u64().unwrap()).unwrap();
        let text = format!("1{}", " ".repeat(length - 1));
        assert_eq!(
            exact(&text, "seconds").is_ok(),
            case["accepted"].as_bool().unwrap()
        );
    }
}

fn same(actual: &Value, expected: &Value) {
    match expected {
        Value::Object(values) => {
            for (key, value) in values {
                same(&actual[key], value);
            }
        }
        Value::Array(values) => {
            let a = actual.as_array().unwrap();
            assert_eq!(a.len(), values.len());
            for (a, e) in a.iter().zip(values) {
                same(a, e);
            }
        }
        Value::Number(v) => {
            let a = actual.as_f64().unwrap();
            let e = v.as_f64().unwrap();
            assert!(
                (a - e).abs() <= 1e-12_f64.max(e.abs() * 1e-12),
                "{a} != {e}"
            );
        }
        _ => assert_eq!(actual, expected),
    }
}

#[test]
fn shared_generator_definitions_and_roundtrips() {
    for case in cases()["definitions"].as_array().unwrap() {
        let text = serde_json::to_string(&case["input"]).unwrap();
        let result = codec::parse_generator(&text, Format::Json, PreparationLimits::default());
        if case["rejected"] == true {
            assert!(result.is_err(), "{}", case["id"]);
            continue;
        }
        let value = result.unwrap_or_else(|e| panic!("{}: {e}", case["id"]));
        if let Some(expected) = case.get("expected") {
            same(&serde_json::to_value(&value).unwrap(), expected);
        }
        if let Some(expected) = case.get("ranges") {
            let Body::Patch(patch) = value.body() else {
                panic!("expected Patch")
            };
            let ranges: std::collections::BTreeMap<_, _> = patch
                .signal_ranges()
                .iter()
                .map(|(n, r)| (n.as_str(), r))
                .collect();
            same(&serde_json::to_value(ranges).unwrap(), expected);
        }
        if let Some(selections) = case["dependencies"].as_array() {
            let Body::Patch(patch) = value.body() else {
                panic!("expected Patch")
            };
            for selection in selections {
                let outputs: Vec<ufor::identifier::Identifier> =
                    serde_json::from_value(selection["outputs"].clone()).unwrap();
                let result = patch.generator_dependencies(&outputs.iter().collect::<Vec<_>>());
                if selection["rejected"] == true {
                    assert!(
                        result
                            .unwrap_err()
                            .to_string()
                            .contains("unknown patch output")
                    );
                } else {
                    assert_eq!(json!(result.unwrap()), selection["expected"]);
                }
            }
        }
        if let Some(expected) = case.get("event_endpoints") {
            let Body::Patch(patch) = value.body() else {
                panic!("expected Patch")
            };
            let outputs: std::collections::BTreeMap<_, _> = patch
                .event_outputs()
                .iter()
                .map(|(n, _)| (n.as_str(), patch.event_output_source(n.as_str()).unwrap()))
                .collect();
            let connections: Vec<_> = patch
                .events()
                .iter()
                .map(ufor::envelfo::PatchEventConnection::source_endpoint)
                .collect();
            assert_eq!(json!(outputs), expected["outputs"]);
            assert_eq!(json!(connections), expected["connections"]);
            assert!(patch.event_output_source("missing").is_err());
        }
        for format in [Format::Json, Format::Toml] {
            let text = codec::generator_text(&value, format)
                .unwrap_or_else(|e| panic!("{} write: {e}", case["id"]));
            assert_eq!(
                codec::parse_generator(&text, format, PreparationLimits::default())
                    .unwrap_or_else(|e| panic!("{} read: {e}", case["id"])),
                value,
                "{}",
                case["id"]
            );
        }
    }
}

#[test]
fn shared_quantizers_and_captured_approaches() {
    for case in cases()["quantizers"].as_array().unwrap() {
        let value = quantize_value(
            case["value"].as_f64().unwrap(),
            case["step"].as_f64().unwrap(),
            case["origin"].as_f64().unwrap(),
        )
        .unwrap();
        same(&json!(value), &case["expected"]);
    }
    for case in cases()["approaches"].as_array().unwrap() {
        let approach: ExponentialApproach = serde_json::from_value(case["input"].clone()).unwrap();
        let segments = approach.resolve(case["initial"].as_f64().unwrap()).unwrap();
        same(&serde_json::to_value(&segments).unwrap(), &case["expected"]);
        assert_eq!(
            serde_json::from_str::<ExponentialApproach>(&serde_json::to_string(&approach).unwrap())
                .unwrap(),
            approach
        );
    }
}

#[test]
fn shared_segments_and_approach_failures() {
    for case in cases()["segments"].as_array().unwrap() {
        let result = serde_json::from_value::<ufor::envelfo::Segment>(case["input"].clone());
        if case["rejected"] == true {
            assert!(result.is_err(), "{}", case["id"]);
        } else {
            same(
                &serde_json::to_value(result.unwrap()).unwrap(),
                &case["expected"],
            );
        }
    }
    for case in cases()["approach_errors"].as_array().unwrap() {
        let value: ExponentialApproach = serde_json::from_value(case["input"].clone()).unwrap();
        assert!(
            value.resolve(case["initial"].as_f64().unwrap()).is_err(),
            "{}",
            case["id"]
        );
    }
}

#[test]
fn original_document_order_survives_both_text_adapters() {
    for case in cases()["ordered_documents"].as_array().unwrap() {
        let format = if case["format"] == "json" {
            Format::Json
        } else {
            Format::Toml
        };
        let value = codec::parse_generator(
            case["text"].as_str().unwrap(),
            format,
            PreparationLimits::default(),
        )
        .unwrap();
        for format in [Format::Json, Format::Toml] {
            let text = codec::generator_text(&value, format).unwrap();
            let restored =
                codec::parse_generator(&text, format, PreparationLimits::default()).unwrap();
            let Body::Patch(patch) = restored.body() else {
                panic!("expected Patch")
            };
            assert_eq!(
                patch
                    .outputs()
                    .iter()
                    .map(|(n, _)| n.as_str())
                    .collect::<Vec<_>>(),
                case["outputs"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|v| v.as_str().unwrap())
                    .collect::<Vec<_>>(),
                "{} {format:?}: {text}",
                case["id"]
            );
        }
    }
}

#[test]
fn validation_limits_and_programmatic_reconstruction_are_checked() {
    let value = json!({"kind":"envelope","segments":vec![json!({"duration":0,"to":1});10000]});
    let text = serde_json::to_string(&value).unwrap();
    assert!(serde_json::from_str::<Generator>(&text).is_err());
    let limits = PreparationLimits::new(10001).unwrap();
    let value = codec::parse_generator(&text, Format::Json, limits).unwrap();
    assert!(
        Generator::new(
            value.settings().clone(),
            value.body().clone(),
            PreparationLimits::default()
        )
        .is_err()
    );
    assert_eq!(
        Generator::new(value.settings().clone(), value.body().clone(), limits).unwrap(),
        value
    );
    let negative = ufor::envelfo::Rate::Literal(ufor::number::Rational::new(-1, 1).unwrap());
    assert!(Generator::lfo(negative, ufor::envelfo::Settings::default(), limits).is_err());
    let text = r#"{"kind":"patch","envelfos":{"a":{"kind":"sample_hold"},"b":{"kind":"slew","input":"a","rise":"1e-200/s","fall":2}},"outputs":{"out":"b"}}"#;
    let value = codec::parse_generator(text, Format::Json, PreparationLimits::default()).unwrap();
    let Body::Patch(p) = value.body() else {
        panic!()
    };
    let ufor::envelfo::PatchNode::Signal(n) = &p.envelfos()[1].1 else {
        panic!()
    };
    let ufor::envelfo::SignalOperation::Slew { rise, .. } = n.operation() else {
        panic!()
    };
    assert_eq!(*rise, 1e-200);
}

#[test]
fn shared_text_limits_apply_before_selector_canonicalization() {
    for case in cases()["text_limits"].as_array().unwrap() {
        let mut value = case["input"].clone();
        let path = case["path"].as_array().unwrap();
        let mut target = &mut value;
        for key in &path[..path.len() - 1] {
            target = &mut target[key.as_str().unwrap()];
        }
        target[path.last().unwrap().as_str().unwrap()] =
            Value::String(" ".repeat(usize::try_from(case["length"].as_u64().unwrap()).unwrap()));
        assert_eq!(
            serde_json::from_value::<Generator>(value).is_ok(),
            case["accepted"].as_bool().unwrap(),
            "{}",
            case["id"]
        );
    }
}
