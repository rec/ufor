use serde_json::{Value, json};
use std::collections::BTreeMap;
use ufor::codec::{Format, parse_score, score_text};
use ufor::envelfo::PreparationLimits;
use ufor::events::PerformanceEvent;
use ufor::identifier::Identifier;
use ufor::number::Rational;
use ufor::samples::{
    playback::PlaybackMode,
    source::{GeneratedSource, PreparedSource},
    trace,
};
use ufor::score::Score;
use ufor::voice_start::noise_stream_key;

#[test]
fn stretch_uses_effective_direction_and_exact_beats() {
    let case = case();
    let mut data = case["score"].clone();
    let limits = PreparationLimits::default();
    let mut read = |fields: &Value| {
        let mut file = case["score"]["body"]["slots"][1].clone();
        file.as_object_mut()
            .unwrap()
            .extend(fields.as_object().unwrap().clone());
        data["body"]["slots"][1] = file;
        parse_score(&data.to_string(), Format::Json, limits)
    };
    let score = read(&case["stretch"]).unwrap();
    let text = score_text(&score, Format::Toml).unwrap();
    let Score::Instrument(score) = parse_score(&text, Format::Toml, limits).unwrap() else {
        panic!("expected sampler")
    };
    let stretch = score
        .slots()
        .stretch(&Identifier::new("file".into()).unwrap())
        .unwrap();
    assert_eq!(stretch.stretch_beats, Rational::new(3, 2).unwrap());
    assert_eq!(stretch.preserve_attack_frames, 240);
    for fields in case["invalid_stretch"].as_array().unwrap() {
        assert!(read(fields).is_err(), "{fields}");
    }
}

#[test]
fn recording_backed_sources_and_voice_controls() {
    let case = case();
    let mut data = case["score"].clone();
    let fixture: Value = serde_json::from_str(include_str!(
        "../../../conformance/sampler-instruments.json"
    ))
    .unwrap();
    data["body"]["slices"] = fixture["slices"].clone();
    data["body"]["slots"] = fixture["slots"].clone();
    data["body"]["maximum_grains"] = json!(64);
    data["body"]["settings"]["controls"] = json!({"pressure":{},"pedal":{}});
    let limits = PreparationLimits::default();
    let read = |value: &Value| parse_score(&value.to_string(), Format::Json, limits);
    let document = read(&data).unwrap();
    let Score::Instrument(score) = &document else {
        panic!("expected sampler")
    };
    assert_eq!(score.slots().maximum_grains(), 64);
    for format in [Format::Json, Format::Toml] {
        let text = score_text(&document, format).unwrap();
        let restored = parse_score(&text, format, limits).unwrap();
        // TOML places scalars before nested tables in the raw sampler body.
        assert_eq!(
            serde_json::from_str::<Value>(&score_text(&restored, Format::Json).unwrap()).unwrap(),
            serde_json::from_str::<Value>(&score_text(&document, Format::Json).unwrap()).unwrap()
        );
    }
    let events: Vec<PerformanceEvent> = serde_json::from_value(case["events"].clone()).unwrap();
    let result = serde_json::to_value(trace::prepare(score.slots(), &events, 0).unwrap()).unwrap();
    for slot in fixture["slots"].as_array().unwrap() {
        assert!(
            result["actions"]
                .as_array()
                .unwrap()
                .iter()
                .any(|a| a["source"]["kind"] == slot["source"]["kind"])
        );
    }
    for cap in [0, 4097] {
        data["body"]["maximum_grains"] = json!(cap);
        assert!(read(&data).is_err());
    }
    data["body"]
        .as_object_mut()
        .unwrap()
        .remove("maximum_grains");
    data["body"]["slots"][0]["source"]["scan"] = json!(0.75);
    assert!(read(&data).is_err());
    data["body"]["slots"] = json!([fixture["slots"][2]]);
    for source in fixture["invalid_sources"].as_array().unwrap() {
        data["body"]["slots"][0]["source"] = source.clone();
        assert!(read(&data).is_err(), "{source}");
    }
}

#[test]
fn mixed_sources_resolve_real_assets_and_emit_source_specific_traces() {
    let case = case();
    let limits = PreparationLimits::default();
    let decoded = BTreeMap::from([("clip".into(), vec![48000, 1])]);
    let document = parse_score(&case["score"].to_string(), Format::Json, limits).unwrap();
    let events: Vec<PerformanceEvent> = serde_json::from_value(case["events"].clone()).unwrap();
    let Score::Instrument(score) = &document else {
        panic!("expected a sampler");
    };
    let (rate, assets) = score.inventory().integer_rates(&decoded).unwrap();
    assert_eq!(rate, 48000);
    assert_eq!(assets, BTreeMap::from([("clip".into(), 48000)]));
    let sine = Identifier::new("sine".into()).unwrap();
    assert_eq!(
        score.slots().source(&sine),
        Some(&PreparedSource::Generated(GeneratedSource::Sine {
            phase_cycles: 0.5,
        })),
    );
    assert_eq!(
        score.prepare_slot_mixes().unwrap()[&sine].routes,
        [[1.0, 0.0]]
    );
    let sine_playback = score.slots().playback("sine").unwrap();
    assert_eq!(sine_playback.delay_frames(0.into(), rate).unwrap(), 1);
    assert_eq!(sine_playback.playback.mode, PlaybackMode::WhileHeld);
    assert_eq!(
        score.slots().playback("file").unwrap().playback.mode,
        PlaybackMode::OneShot
    );

    let prepared = trace::prepare(score.slots(), &events, 0).unwrap();
    let value = serde_json::to_value(prepared).unwrap();
    let actions = value["actions"].as_array().unwrap();
    let starts: Vec<Value> = actions
        .iter()
        .filter(|a| a["kind"] == "voice_start")
        .map(|action| {
            let mut action = action.as_object().unwrap().clone();
            action.retain(|key, _| {
                matches!(
                    key.as_str(),
                    "template"
                        | "pitch_hz"
                        | "slice"
                        | "start_frame"
                        | "alignment_frames"
                        | "source"
                )
            });
            Value::Object(action)
        })
        .collect();
    assert_eq!(json!(starts), case["starts"]);
    let retirements: Vec<_> = actions
        .iter()
        .filter(|a| a["kind"] == "voice_retirement")
        .map(|a| json!([a["tick"], a["voice_id"], a["cause"], a["action"]]))
        .collect();
    assert_eq!(json!(retirements), case["retirements"]);
    let toml = score_text(&document, Format::Toml).unwrap();
    let restored = parse_score(&toml, Format::Toml, limits).unwrap();
    let Score::Instrument(restored) = restored else {
        panic!("expected a sampler");
    };
    assert_eq!(restored.slots().source(&sine), score.slots().source(&sine));
}

#[test]
fn generated_only_score_can_prepare_without_files() {
    let limits = PreparationLimits::default();
    let mut source = case()["score"].clone();
    source["assets"] = json!([]);
    source["body"]["slices"] = json!([]);
    source["body"]["slots"].as_array_mut().unwrap().remove(1);
    let document = parse_score(&source.to_string(), Format::Json, limits).unwrap();
    let toml = score_text(&document, Format::Toml).unwrap();
    let restored = parse_score(&toml, Format::Toml, limits).unwrap();
    let Score::Instrument(score) = restored else {
        panic!("expected a sampler");
    };
    assert_eq!(
        score.inventory().integer_rates(&BTreeMap::new()).unwrap(),
        (48000, BTreeMap::new())
    );
    assert_eq!(score.prepare_slot_mixes().unwrap().len(), 2);
}

#[test]
fn invalid_generated_source_declarations_fail_score_validation() {
    let case = case();
    for invalid in case["invalid_slots"].as_array().unwrap() {
        let mut score = case["score"].clone();
        score["body"]["slots"][0]
            .as_object_mut()
            .unwrap()
            .extend(invalid.as_object().unwrap().clone());
        assert!(
            parse_score(
                &score.to_string(),
                Format::Json,
                PreparationLimits::default()
            )
            .is_err(),
            "accepted {invalid}"
        );
    }
}

#[test]
fn additional_sources_round_trip_and_retain_pitch_in_trace() {
    let case = case();
    let limits = PreparationLimits::default();
    let events: Vec<PerformanceEvent> = serde_json::from_value(case["events"].clone()).unwrap();
    for source in case["additional_sources"].as_array().unwrap() {
        let mut raw = case["score"].clone();
        raw["body"]["slots"][0]["source"] = source.clone();
        let document = parse_score(&raw.to_string(), Format::Json, limits).unwrap();
        let expected = PreparedSource::Generated(serde_json::from_value(source.clone()).unwrap());
        let name = Identifier::new("sine".into()).unwrap();
        for format in [Format::Json, Format::Toml] {
            let text = score_text(&document, format).unwrap();
            let Score::Instrument(restored) = parse_score(&text, format, limits).unwrap() else {
                panic!("expected a sampler");
            };
            assert_eq!(restored.slots().source(&name), Some(&expected));
            let prepared = trace::prepare(restored.slots(), &events, 0).unwrap();
            let value = serde_json::to_value(prepared).unwrap();
            let first = value["actions"]
                .as_array()
                .unwrap()
                .iter()
                .find(|a| a["kind"] == "voice_start")
                .unwrap();
            assert_eq!(&first["source"], source);
            assert_eq!(first["pitch_hz"], 440.0);
            if source["kind"] == "noise" {
                let voice_id = Identifier::new(first["voice_id"].as_str().unwrap().into()).unwrap();
                assert_eq!(first["noise_key"], noise_stream_key(0, &voice_id));
            } else {
                assert!(first.get("noise_key").is_none());
            }
        }
    }
}

#[test]
fn random_oscillator_phase_is_resolved_once_per_seeded_voice() {
    let case = case();
    let mut raw = case["score"].clone();
    raw["body"]["slots"][0]["random_phase"] = json!(true);
    raw["body"]["slots"][0]["source"]["phase_cycles"] = json!(0.0);
    let limits = PreparationLimits::default();
    let Score::Instrument(score) = parse_score(&raw.to_string(), Format::Json, limits).unwrap()
    else {
        panic!("expected a sampler");
    };
    let events: Vec<PerformanceEvent> = serde_json::from_value(case["events"].clone()).unwrap();
    let value = serde_json::to_value(trace::prepare(score.slots(), &events, 0).unwrap()).unwrap();
    let first = value["actions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["kind"] == "voice_start")
        .unwrap();
    let expected =
        case["random_phase_voice_zero_u53"].as_u64().unwrap() as f64 / (1_u64 << 53) as f64;
    assert_eq!(first["oscillator_phase_cycles"], expected);
}

#[test]
fn stereo_noise_routes_use_its_two_generated_inputs() {
    let case = case();
    let mut raw = case["score"].clone();
    let slot = &mut raw["body"]["slots"][0];
    slot["source"] = case["stereo_noise"]["source"].clone();
    slot["channels"] = case["stereo_noise"]["channels"].clone();
    slot["processing"] = json!({});
    let limits = PreparationLimits::default();
    let Score::Instrument(score) = parse_score(&raw.to_string(), Format::Json, limits).unwrap()
    else {
        panic!("expected a sampler");
    };
    let name = Identifier::new("sine".into()).unwrap();
    assert_eq!(
        score.prepare_slot_mixes().unwrap()[&name].routes,
        [[0.5, 0.0], [0.0, 0.25]]
    );
    raw["body"]["slots"][0]["processing"] = json!({"stereo_width": 0.5});
    raw["body"]["slots"][0]["channels"][0]["gain"] = json!(1.0);
    raw["body"]["slots"][0]["channels"][1]["gain"] = json!(1.0);
    assert!(parse_score(&raw.to_string(), Format::Json, limits).is_ok());
    raw["body"]["slots"][0]["channels"][0]["input"] = json!("mono");
    assert!(parse_score(&raw.to_string(), Format::Json, limits).is_err());
}

#[test]
fn stereo_oscillators_preserve_source_and_shared_seeded_phase() {
    let case = case();
    for kind in ["unison", "oscillator_pair"] {
        let mut raw = case["score"].clone();
        let slot = &mut raw["body"]["slots"][0];
        slot["source"] = case[kind]["source"].clone();
        slot["channels"] = case[kind]["channels"].clone();
        slot["processing"] = json!({});
        slot["random_phase"] = json!(true);
        let limits = PreparationLimits::default();
        let Score::Instrument(score) = parse_score(&raw.to_string(), Format::Json, limits).unwrap()
        else {
            panic!("expected a sampler");
        };
        let events: Vec<PerformanceEvent> = serde_json::from_value(case["events"].clone()).unwrap();
        let value =
            serde_json::to_value(trace::prepare(score.slots(), &events, 0).unwrap()).unwrap();
        let first = value["actions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|a| a["kind"] == "voice_start")
            .unwrap();
        assert_eq!(first["source"], case[kind]["source"]);
        let phase =
            case["random_phase_voice_zero_u53"].as_u64().unwrap() as f64 / (1_u64 << 53) as f64;
        assert_eq!(first["oscillator_phase_cycles"], phase);
        raw["body"]["slots"][0]["channels"][0]["input"] = json!("mono");
        assert!(parse_score(&raw.to_string(), Format::Json, limits).is_err());
    }
}

#[test]
fn oscillator_pair_parameters_require_the_matching_slot_source() {
    let case = case();
    let mut raw = case["score"].clone();
    raw["body"]["settings"]["controls"] = json!({"depth": {}});
    let slot = &mut raw["body"]["slots"][0];
    slot["source"] = case["oscillator_pair"]["source"].clone();
    slot["channels"] = case["oscillator_pair"]["channels"].clone();
    slot["processing"] = json!({});
    slot["bindings"] = json!([{
        "kind": "control", "name": "depth", "control": "depth", "callback": {"points": [0.0, 1.0]}
    }]);
    slot["modulation"] = json!({
        "sources": [{"name": "depth", "scope": "part", "minimum": 0.0, "maximum": 1.0}],
        "parameters": [{
            "target": {"name": "oscillator-pair", "parameter": "depth_scale"},
            "unit": "ratio", "scope": "voice",
            "minimum": -0.5, "default": 1.0, "maximum": 1.0
        }],
        "routes": [{
            "name": "depth", "source": "depth",
            "target": {"name": "oscillator-pair", "parameter": "depth_scale"},
            "unit": "ratio", "operation": "multiply",
            "points": [{"input": 0.0, "amount": 0.0}, {"input": 1.0, "amount": -0.5}]
        }]
    });
    let limits = PreparationLimits::default();
    parse_score(&raw.to_string(), Format::Json, limits).unwrap();

    raw["body"]["slots"][0]["source"] = case["unison"]["source"].clone();
    assert!(parse_score(&raw.to_string(), Format::Json, limits).is_err());
}

fn case() -> Value {
    serde_json::from_str(include_str!(
        "../../../conformance/generated-sampler-sources.json"
    ))
    .unwrap()
}
