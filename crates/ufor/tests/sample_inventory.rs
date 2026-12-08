use serde_json::{Value, json};
use std::collections::BTreeMap;
use ufor::codec::{
    Format, parse_sample_inventory, parse_sample_score_inventory, parse_score, score_text,
};
use ufor::envelfo::PreparationLimits;
use ufor::identifier::Identifier;
use ufor::interface::ParameterValue;
use ufor::score::Score;

const INVENTORY: &str = r#"{
    "timebases": [
        {"name":"output","kind":"physical","rate":{"numerator":48000}},
        {"name":"native","rate":{"numerator":44100}},
        {"name":"unused","rate":{"numerator":96000,"denominator":2}}
    ],
    "assets": [
        {"name":"clip","audio":{"timebase":"native","channels":["left","right"],"frames":"12 frames"}},
        {"name":"unused","audio":{"timebase":"unused","channels":["mono"],"frames":4}}
    ],
    "slices": [
        {"name":"start","asset":"clip","end_frame":4},
        {"name":"tail","asset":"clip","start_frame":"4 frames","end_frame":"24 frames / 2"}
    ],
    "output": {"timebase":"output","channels":["left","right"]}
}"#;

#[test]
fn playback_resolves_only_referenced_assets_at_their_native_rates() {
    let limits = PreparationLimits::new(8).unwrap();
    let inventory = parse_sample_inventory(INVENTORY, Format::Json, limits).unwrap();
    let decoded = BTreeMap::from([("clip".into(), vec![12, 2])]);
    let expected = (48000, BTreeMap::from([("clip".into(), 44100)]));
    assert_eq!(inventory.integer_rates(&decoded).unwrap(), expected);
    let value: Value = serde_json::from_str(INVENTORY).unwrap();
    let toml = toml::to_string(&value).unwrap();
    let restored = parse_sample_inventory(&toml, Format::Toml, limits).unwrap();
    assert_eq!(restored.integer_rates(&decoded).unwrap(), expected);
    assert!(inventory.integer_rates(&BTreeMap::new()).is_err());
    assert!(
        inventory
            .integer_rates(&BTreeMap::from([("clip".into(), vec![12])]))
            .is_err()
    );
    assert!(
        inventory
            .integer_rates(&BTreeMap::from([
                ("clip".into(), vec![12, 2]),
                ("unused".into(), vec![4, 1]),
            ]))
            .is_err()
    );
    assert!(
        parse_sample_inventory(INVENTORY, Format::Json, PreparationLimits::new(7).unwrap())
            .is_err()
    );
}

#[test]
fn inventory_checks_timebases_slice_extents_and_channel_names() {
    let original: Value = serde_json::from_str(INVENTORY).unwrap();
    for (field, invalid) in [
        ("/assets/0/audio/timebase", json!("missing")),
        ("/timebases/1/name", json!("output")),
        ("/timebases/1/rate/numerator", json!(0)),
        ("/slices/1/end_frame", json!(13)),
        ("/slices/1/start_frame", json!("1/2 frame")),
        ("/slices/1/asset", json!("missing")),
        ("/assets/0/audio/channels", json!(["left", "left"])),
        ("/output/channels", json!([""])),
    ] {
        let mut document = original.clone();
        *document.pointer_mut(field).unwrap() = invalid;
        assert!(
            parse_sample_inventory(
                &document.to_string(),
                Format::Json,
                PreparationLimits::default()
            )
            .is_err(),
            "accepted {field}",
        );
    }

    let mut document = original;
    document["timebases"][1]["rate"] = json!({"numerator":88200,"denominator":2});
    let inventory = parse_sample_inventory(
        &document.to_string(),
        Format::Json,
        PreparationLimits::default(),
    )
    .unwrap();
    assert!(
        inventory
            .integer_rates(&BTreeMap::from([("clip".into(), vec![12, 2])]))
            .is_err()
    );
}

#[test]
fn authored_sampler_score_prepares_the_same_inventory_in_both_formats() {
    let score = sample_score();
    let decoded = BTreeMap::from([("clip".into(), vec![12, 2])]);
    let expected = (48000, BTreeMap::from([("clip".into(), 44100)]));
    for (text, format) in [
        (score.to_string(), Format::Json),
        (toml::to_string(&score).unwrap(), Format::Toml),
    ] {
        let inventory =
            parse_sample_score_inventory(&text, format, PreparationLimits::new(8).unwrap())
                .unwrap();
        assert_eq!(inventory.integer_rates(&decoded).unwrap(), expected);
        assert!(
            parse_sample_score_inventory(&text, format, PreparationLimits::new(7).unwrap())
                .is_err()
        );
    }
}

#[test]
fn authored_sampler_score_checks_finite_sources_and_port_connections() {
    let score = sample_score();
    let limits = PreparationLimits::default();
    for (field, invalid, expected) in [
        (
            "/assets/0/location",
            json!({"kind":"stream","url":"https://example.test/stream","transport":"https"}),
            "finite, seekable",
        ),
        (
            "/assets/1/location/delivery",
            json!("callback"),
            "finite, seekable",
        ),
        (
            "/inputs/0/stream/timebase",
            json!("missing"),
            "unknown timebase",
        ),
        (
            "/inputs/0/stream/kinds/2",
            json!("key"),
            "native performance events",
        ),
        ("/body/slots/0/slice", json!("missing"), "Unknown slice"),
        (
            "/body/slots/0/channels/0/input",
            json!("mono"),
            "Unknown channel",
        ),
        (
            "/body/slots/0/channels/0/output",
            json!("mono"),
            "Unknown channel",
        ),
    ] {
        let mut document = score.clone();
        *document.pointer_mut(field).unwrap() = invalid;
        if field == "/assets/0/location" {
            document["assets"][0]
                .as_object_mut()
                .unwrap()
                .remove("content");
        }
        let err = parse_sample_score_inventory(&document.to_string(), Format::Json, limits)
            .err()
            .unwrap();
        assert!(err.to_string().contains(expected), "{err}");
    }
}

#[test]
fn versioned_sampler_score_round_trips_through_the_common_codec() {
    let limits = PreparationLimits::default();
    let source = include_str!("../../../conformance/instrument.json");
    let score = parse_score(source, Format::Json, limits).unwrap();
    let canonical = score_text(&score, Format::Toml).unwrap();
    let authored = canonical.replace("byte_length = 88244", "byte_length = \"88244 bytes\"");
    assert_ne!(authored, canonical);
    let score = parse_score(&authored, Format::Toml, limits).unwrap();
    assert_eq!(score.name(), "glass");
    for format in [Format::Json, Format::Toml] {
        let text = score_text(&score, format).unwrap();
        let restored = parse_score(&text, format, limits).unwrap();
        let Score::Instrument(sampler) = restored else {
            panic!("expected a sampler");
        };
        assert_eq!(sampler.name(), "glass");
        let asset = sampler.assets().next().unwrap();
        assert_eq!(asset.encoding(), "WAV/PCM_16");
        assert_eq!(asset.content().unwrap().byte_length, Some(88244));
        assert!(sampler.slots().settings().values().next().is_some());
        let decoded = BTreeMap::from([("asset-1".into(), vec![44100, 1])]);
        let (output, rates) = sampler.inventory().integer_rates(&decoded).unwrap();
        assert_eq!(output, 48000);
        assert_eq!(rates["asset-1"], 44100);
        let restored = score_text(&Score::Instrument(sampler), Format::Json).unwrap();
        let value: Value = serde_json::from_str(&restored).unwrap();
        assert_eq!(value["assets"][0]["location"]["path"], "audio/glass.wav");
        assert_eq!(value["assets"][0]["content"]["byte_length"], 88244);
    }
}

#[test]
fn sampler_shared_effect_bus_round_trips_with_independent_direct_gain() {
    let limits = PreparationLimits::default();
    let case: Value = serde_json::from_str(include_str!(
        "../../../conformance/generated-sampler-sources.json"
    ))
    .unwrap();
    let mut value = case["score"].clone();
    let sine = Identifier::new("sine".into()).unwrap();
    let file = Identifier::new("file".into()).unwrap();
    let Score::Instrument(original) =
        parse_score(&value.to_string(), Format::Json, limits).unwrap()
    else {
        panic!("expected a sampler");
    };
    assert!(original.effect_buses().is_empty());
    assert!(original.slot_effect_mix(&sine).is_none());
    assert!(original.slot_effect_mix(&file).is_none());

    value["outputs"][0]["stream"]["channels"] = json!(["left", "right", "wet-left", "wet-right"]);
    let bus: Value =
        serde_json::from_str(include_str!("../../../conformance/sampler_effect_bus.json")).unwrap();
    value["body"]["effect_buses"] = json!([bus]);
    value["body"]["slots"][0]["direct_gain"] = json!(0.0);
    value["body"]["slots"][0]["sends"] = json!([{"bus": "wet", "gain": 0.5}]);
    value["body"]["slots"][1]["sends"] = json!([{"bus": "wet", "gain": 0.25}]);
    let score = parse_score(&value.to_string(), Format::Json, limits).unwrap();
    for format in [Format::Json, Format::Toml] {
        let text = score_text(&score, format).unwrap();
        let Score::Instrument(sampler) = parse_score(&text, format, limits).unwrap() else {
            panic!("expected a sampler");
        };
        let buses = sampler.effect_buses();
        assert_eq!(buses.len(), 1);
        assert_eq!(buses[0].input_channels, ["left", "right"]);
        assert_eq!(buses[0].returns[0].output, "wet-left");
        let mix = sampler.slot_effect_mix(&sine).unwrap();
        assert_eq!(mix.direct_gain, 0.0);
        assert_eq!(mix.sends[0].gain, 0.5);
        let mix = sampler.slot_effect_mix(&file).unwrap();
        assert_eq!(mix.direct_gain, 1.0);
        assert_eq!(mix.sends[0].gain, 0.25);
    }
    for (field, invalid, expected) in [
        (
            "/body/slots/0/sends/0/bus",
            json!("missing"),
            "unknown effect bus",
        ),
        (
            "/body/effect_buses/0/returns/0/output",
            json!("missing"),
            "effect bus return requires valid channels",
        ),
        (
            "/body/effect_buses/0/graph/owner",
            json!("other-sampler"),
            "graph must be owned by the sampler",
        ),
        (
            "/body/slots/0/direct_gain",
            json!(-1),
            "direct gain must be finite and nonnegative",
        ),
    ] {
        let mut document = value.clone();
        *document.pointer_mut(field).unwrap() = invalid;
        let error = parse_score(&document.to_string(), Format::Json, limits)
            .err()
            .unwrap();
        assert!(error.to_string().contains(expected), "{error}");
    }
}

#[test]
fn versioned_sampler_json_keeps_generator_order_and_full_play_count() {
    let source = include_str!("../../../conformance/instrument.json");
    let mut value: Value = serde_json::from_str(source).unwrap();
    let slot = &mut value["body"]["slots"][0];
    slot["playback"] = json!({"mode":"one_shot","play_count":"wide-count"});
    slot["envelfos"] = serde_json::from_str(
        r#"{"z-held":{"kind":"envelope","segments":[{}]},"a-held":{"kind":"envelope","segments":[{}]}}"#,
    ).unwrap();
    let limits = PreparationLimits::default();
    let source = value
        .to_string()
        .replace("\"wide-count\"", "18446744073709551616");
    let score = parse_score(&source, Format::Json, limits).unwrap();
    let restored = score_text(&score, Format::Json).unwrap();
    assert!(restored.contains("18446744073709551616"));
    assert!(restored.find("z-held").unwrap() < restored.find("a-held").unwrap());
    assert!(
        score_text(&score, Format::Toml)
            .unwrap_err()
            .to_string()
            .contains("use JSON")
    );
    assert_eq!(parse_score(&restored, Format::Json, limits).unwrap(), score);
}

#[test]
fn pressure_gated_sampler_requires_an_advertised_key_pressure_event() {
    let mut value: Value =
        serde_json::from_str(include_str!("../../../conformance/instrument.json")).unwrap();
    value["body"]["slots"][0]["key_pressure"] = json!({"minimum": 0.5});
    let limits = PreparationLimits::default();
    let error = parse_score(&value.to_string(), Format::Json, limits).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("key pressure conditions require a key_pressure input"),
        "{error}"
    );
    let kinds = value["inputs"][0]["stream"]["kinds"]
        .as_array_mut()
        .unwrap();
    kinds.push(json!("key_pressure"));
    let score = parse_score(&value.to_string(), Format::Json, limits).unwrap();
    let toml = score_text(&score, Format::Toml).unwrap();
    assert!(parse_score(&toml, Format::Toml, limits).is_ok());
}

#[test]
fn versioned_sampler_validates_and_exposes_public_parameters() {
    let mut value: Value =
        serde_json::from_str(include_str!("../../../conformance/instrument.json")).unwrap();
    value["parameters"] = json!([
        {"name":"pan", "binding":{"name":"processing","parameter":"pan"},
         "minimum":-1.0, "maximum":1.0, "default":0.0},
        {"name":"volume", "binding":{"name":"processing","parameter":"volume_db"},
         "minimum":"-24 dB", "maximum":"12 dB"}
    ]);
    let limits = PreparationLimits::default();
    let score = parse_score(&value.to_string(), Format::Json, limits).unwrap();
    for format in [Format::Json, Format::Toml] {
        let text = score_text(&score, format).unwrap();
        let Score::Instrument(restored) = parse_score(&text, format, limits).unwrap() else {
            panic!("expected a sampler score");
        };
        let [pan, volume] = restored.parameters() else {
            panic!("expected pan and volume exports");
        };
        assert_eq!(pan.name().as_str(), "pan");
        assert_eq!(pan.binding().parameter().as_str(), "pan");
        assert_eq!(pan.default_value(), Some(&ParameterValue::Number(0.0)));
        assert_eq!(
            volume.minimum(),
            Some(&ParameterValue::Text("-24 dB".into()))
        );
        assert_eq!(volume.default_value(), None);
    }
    for (path, replacement, expected) in [
        (
            "/parameters/1/name",
            json!("pan"),
            "duplicate public parameter name",
        ),
        (
            "/parameters/1/binding",
            value["parameters"][0]["binding"].clone(),
            "duplicate public parameter binding",
        ),
        (
            "/parameters/0/maximum",
            json!(-2.0),
            "parameter minimum exceeds maximum",
        ),
    ] {
        let mut invalid = value.clone();
        *invalid.pointer_mut(path).unwrap() = replacement;
        let error = parse_score(&invalid.to_string(), Format::Json, limits).unwrap_err();
        assert!(error.to_string().contains(expected), "{error}");
    }
}

#[test]
fn versioned_sampler_requires_canonical_routing_for_active_spatial_axes() {
    let mut value: Value =
        serde_json::from_str(include_str!("../../../conformance/instrument.json")).unwrap();
    let slot = value["body"]["slots"][0].as_object_mut().unwrap();
    let processing = slot.remove("processing").unwrap();
    slot.insert("group".into(), json!("panned"));
    value["body"]["groups"] = json!([{"name":"panned","processing":processing}]);
    let limits = PreparationLimits::default();
    parse_score(&value.to_string(), Format::Json, limits).unwrap();
    let routes = value["body"]["slots"][0]["channels"]
        .as_array_mut()
        .unwrap();
    routes.swap(0, 1);
    let error = parse_score(&value.to_string(), Format::Json, limits).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("pan requires the canonical channel map"),
        "{error}"
    );
    value["body"]["groups"][0]["processing"]["pan"] = json!(0.0);
    value["body"]["groups"][0]["processing"]["stereo_balance"] = json!(0.25);
    let error = parse_score(&value.to_string(), Format::Json, limits).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("stereo_balance requires its native layout"),
        "{error}"
    );
    value["assets"][0]["audio"]["channels"] = json!(["left", "right"]);
    value["body"]["slots"][0]["channels"] = json!([
        {"input":"left","output":"left","gain":1.0},
        {"input":"right","output":"right","gain":1.0}
    ]);
    parse_score(&value.to_string(), Format::Json, limits).unwrap();
}

#[test]
fn sampler_composes_stereo_stages_on_the_selected_pair() {
    let vectors: Value =
        serde_json::from_str(include_str!("../../../conformance/channel-routing.json")).unwrap();
    let pair = &vectors["stereo_balance_pair"];
    let mut score: Value =
        serde_json::from_str(include_str!("../../../conformance/instrument.json")).unwrap();
    score["outputs"][0]["stream"]["channels"] = pair["outputs"].clone();
    score["assets"][0]["audio"]["channels"] = json!(["left", "right"]);
    score["body"]["settings"]["processing"]["stereo_width"] = json!(0.5);
    score["body"]["slots"][0]["channels"] = pair["routes"].clone();
    score["body"]["slots"][0]["processing"] = json!({
        "stereo_balance": -0.5,
        "stereo_width": 0.5,
        "stereo_position": 0.25,
    });
    let limits = PreparationLimits::default();
    let Score::Instrument(prepared) =
        parse_score(&score.to_string(), Format::Json, limits).unwrap()
    else {
        panic!("expected sampler score");
    };
    let mixes = prepared.prepare_slot_mixes().unwrap();
    let expected: [[f64; 2]; 2] =
        serde_json::from_value(vectors["stereo_stages"][1][4].clone()).unwrap();
    for (row, wanted) in mixes.values().next().unwrap().routes.iter().zip(expected) {
        assert_eq!(&row[..2], &[0.0, 0.0]);
        for (actual, expected) in row[2..].iter().zip(wanted) {
            assert!((actual - expected).abs() < 1e-14);
        }
    }
}

#[test]
fn sampler_spatial_control_applies_only_to_the_declared_pair() {
    let vectors: Value =
        serde_json::from_str(include_str!("../../../conformance/channel-routing.json")).unwrap();
    for (name, target, inputs) in [
        ("mono_pan_pair", "pan", json!(["mono"])),
        (
            "stereo_balance_pair",
            "stereo_balance",
            json!(["left", "right"]),
        ),
    ] {
        let pair = &vectors[name];
        let mut score: Value =
            serde_json::from_str(include_str!("../../../conformance/instrument.json")).unwrap();
        score["outputs"][0]["stream"]["channels"] = pair["outputs"].clone();
        score["assets"][0]["audio"]["channels"] = inputs;
        score["body"]["pan_law"] = json!("sfizz");
        score["body"]["slots"][0]["channels"] = pair["routes"].clone();
        score["body"]["slots"][0]["processing"]["pan"] = json!(0);
        let limits = PreparationLimits::default();
        for case in pair["cases"].as_array().unwrap() {
            score["body"]["settings"]["processing"][target] = case["common_pan"].clone();
            score["body"]["slots"][0]["processing"][target] = case["slot_pan"].clone();
            let Score::Instrument(prepared) =
                parse_score(&score.to_string(), Format::Json, limits).unwrap()
            else {
                panic!("expected sampler score");
            };
            let mixes = prepared.prepare_slot_mixes().unwrap();
            let expected: Vec<[f64; 4]> = serde_json::from_value(case["matrix"].clone()).unwrap();
            let matrix = &mixes.values().next().unwrap().routes;
            assert_eq!(matrix.len(), expected.len());
            for (row, expected) in matrix.iter().zip(expected) {
                assert_eq!(row.len(), 4);
                for (actual, expected) in row.iter().zip(expected) {
                    assert!((actual - expected).abs() < 1e-14, "{actual} != {expected}");
                }
            }
        }
        score["body"]["slots"][0]["processing"][target] = json!(1);
        for routes in pair["rejected_routes"].as_array().unwrap() {
            score["body"]["slots"][0]["channels"] = routes.clone();
            let error = parse_score(&score.to_string(), Format::Json, limits).unwrap_err();
            assert!(
                error
                    .to_string()
                    .contains(&format!("{target} requires the canonical channel map")),
                "{error}"
            );
        }
    }
}

#[test]
fn sampler_static_mix_uses_inherited_processing_and_output_rate() {
    let mut value: Value =
        serde_json::from_str(include_str!("../../../conformance/instrument.json")).unwrap();
    let body = &mut value["body"];
    body["settings"]["processing"]["pan"] = json!(0.25);
    body["settings"]["processing"]["equalizer"] = json!([
        {"name":"common", "frequency_hz":2000, "gain_db":-6, "resonance":1}
    ]);
    let slot = body["slots"][0].as_object_mut().unwrap();
    let mut inherited = slot.remove("processing").unwrap();
    inherited["equalizer"] = json!([
        {"name":"slot", "frequency_hz":4000, "gain_db":6, "resonance":1}
    ]);
    slot.insert("group".into(), json!("panned"));
    body["groups"] = json!([{"name":"panned", "processing":inherited}]);
    let Score::Instrument(score) = parse_score(
        &value.to_string(),
        Format::Json,
        PreparationLimits::default(),
    )
    .unwrap() else {
        panic!("expected sampler score");
    };
    let mixes = score.prepare_slot_mixes().unwrap();
    let mix = mixes.values().next().unwrap();
    assert_eq!(mix.routes.len(), 1);
    assert_eq!(mix.routes[0].len(), 2);
    assert!(
        mix.routes[0]
            .iter()
            .all(|gain| (*gain - std::f64::consts::FRAC_1_SQRT_2).abs() < 1e-14)
    );
    assert_eq!(mix.equalizer.len(), 2);
    assert!(mix.equalizer[0].b0 > 1.0 && mix.equalizer[1].b0 < 1.0);
    value["body"]["settings"]["processing"]["filters"] = json!([
        {"name":"edge", "response":"lowpass", "cutoff_hz":24000}
    ]);
    let Score::Instrument(score) = parse_score(
        &value.to_string(),
        Format::Json,
        PreparationLimits::default(),
    )
    .unwrap() else {
        panic!("expected sampler score");
    };
    assert!(
        score
            .prepare_slot_mixes()
            .unwrap_err()
            .to_string()
            .contains("Filter edge: invalid cutoff/Q")
    );
}

fn sample_score() -> Value {
    let mut inventory: Value = serde_json::from_str(INVENTORY).unwrap();
    inventory["assets"][0]["location"] = json!({"kind":"relative_file","path":"clip.wav"});
    inventory["assets"][0]["encoding"] = json!("wav");
    inventory["assets"][0]["content"] = json!({});
    inventory["assets"][1]["location"] =
        json!({"kind":"python_provider","module":"kit","function":"clip","delivery":"buffer"});
    inventory["assets"][1]["encoding"] = json!("float64");
    json!({
        "format":"recs",
        "version":4,
        "kind":"instrument",
        "name":"demo",
        "title":"Demo",
        "timebases":inventory["timebases"],
        "assets":inventory["assets"],
        "inputs":[{
            "name":"performance",
            "binding":{"performance":true},
            "stream":{"family":"event","timebase":"output","kinds":["trigger","release","control_change"]}
        }],
        "outputs":[{
            "name":"audio",
            "binding":{"audio":true},
            "stream":inventory["output"]
        }],
        "body":{
            "kind":"sample_instrument",
            "slices":inventory["slices"],
            "slots":[{
                "name":"voice","slice":"start","channels":[{"input":"left","output":"left","gain":1}],
                "mapping":{"reference_pitch_hz":440}
            }]
        }
    })
}
