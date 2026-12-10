use serde_json::{Value, json};
use std::collections::BTreeMap;
use ufor::codec::{self, Format};
use ufor::envelfo::PreparationLimits;
use ufor::identifier::Identifier;
use ufor::modulation::Target;
use ufor::samples::processing::{
    EqualizerBand, FilterBoundary, ResonantFilter, SoundSettings, TargetResolution,
    biquad_coefficients,
};

#[test]
fn peaking_eq_has_unity_dc_and_authored_center_gain() {
    for rate in [44100.0, 96000.0] {
        for gain in [-12.0, 0.0, 12.0] {
            let band: EqualizerBand = serde_json::from_value(json!({
                "name": "peak", "frequency_hz": 7500.0, "gain_db": gain, "resonance": 1.5,
            }))
            .unwrap();
            let c = band.biquad_coefficients(rate).unwrap();
            let dc = (c.b0 + c.b1 + c.b2) / (1.0 + c.a1 + c.a2);
            assert!((dc - 1.0).abs() < 1e-12);
            let omega = std::f64::consts::TAU * 7500.0 / rate;
            let magnitude = |a: f64, b: f64, c: f64| {
                (a + b * omega.cos() + c * (2.0 * omega).cos())
                    .hypot(b * omega.sin() + c * (2.0 * omega).sin())
            };
            let center = magnitude(c.b0, c.b1, c.b2) / magnitude(1.0, c.a1, c.a2);
            assert!((center - 10_f64.powf(gain / 20.0)).abs() < 1e-12);
            assert!(band.biquad_coefficients(15000.0).is_err());
            assert_eq!(
                band.try_biquad_coefficients_at(rate, 7500.0, gain, 1.5),
                Some(c),
            );
            assert!(
                band.try_biquad_coefficients_at(15000.0, 7500.0, gain, 1.5)
                    .is_none()
            );
            assert!(
                band.try_biquad_coefficients_at(rate, 7500.0, f64::MAX, 1.5)
                    .is_none()
            );
            assert!(
                band.try_biquad_coefficients_at(rate, 7500.0, gain, 0.0)
                    .is_none()
            );
        }
    }
}

#[test]
fn shelf_eq_applies_gain_on_its_side_of_the_center() {
    for gain in [-12.0, 0.0, 12.0] {
        for (response, dc_gain, nyquist_gain) in
            [("low_shelf", gain, 0.0), ("high_shelf", 0.0, gain)]
        {
            let band: EqualizerBand = serde_json::from_value(json!({
                "name": "shelf", "frequency_hz": 7500.0, "gain_db": gain,
                "resonance": 0.8, "response": response,
            }))
            .unwrap();
            let rate = 48000.0;
            let c = band.biquad_coefficients(rate).unwrap();
            for (omega, expected) in [
                (0.0, dc_gain),
                (
                    std::f64::consts::TAU * band.frequency_hz() / rate,
                    gain / 2.0,
                ),
                (std::f64::consts::PI, nyquist_gain),
            ] {
                let magnitude = |a: f64, b: f64, c: f64| {
                    (a + b * omega.cos() + c * (2.0 * omega).cos())
                        .hypot(b * omega.sin() + c * (2.0 * omega).sin())
                };
                let actual = magnitude(c.b0, c.b1, c.b2) / magnitude(1.0, c.a1, c.a2);
                assert!((actual - 10_f64.powf(expected / 20.0)).abs() < 1e-12);
            }
        }
    }
}

#[test]
fn eq_octave_width_matches_the_digital_q_at_each_center() {
    for (rate, frequency) in [(48000.0, 7500.0), (96000.0, 17500.0)] {
        for response in ["peaking", "low_shelf", "high_shelf"] {
            let bandwidth = 1.5;
            let omega = std::f64::consts::TAU * frequency / rate;
            let q = 1.0
                / (2.0 * (std::f64::consts::LN_2 * bandwidth * omega / (2.0 * omega.sin())).sinh());
            let mut raw = json!({
                "name": "band", "frequency_hz": frequency, "gain_db": 9, "response": response,
            });
            assert!(serde_json::from_value::<EqualizerBand>(raw.clone()).is_err());
            raw["bandwidth_octaves"] = json!(bandwidth);
            let by_octaves: EqualizerBand = serde_json::from_value(raw.clone()).unwrap();
            let template: EqualizerBand = serde_json::from_value(json!({
                "name": "band", "frequency_hz": 400, "gain_db": -3,
                "response": response, "bandwidth_octaves": 2,
            }))
            .unwrap();
            assert_eq!(
                template
                    .biquad_coefficients_at(rate, frequency, 9.0, bandwidth)
                    .unwrap(),
                by_octaves.biquad_coefficients(rate).unwrap(),
            );
            assert!(
                template
                    .biquad_coefficients_at(rate, frequency, 9.0, 0.0)
                    .is_err()
            );
            raw["resonance"] = json!(q);
            assert!(serde_json::from_value::<EqualizerBand>(raw.clone()).is_err());
            raw.as_object_mut().unwrap().remove("bandwidth_octaves");
            let by_q: EqualizerBand = serde_json::from_value(raw).unwrap();
            let octave_coefficients = by_octaves.biquad_coefficients(rate).unwrap();
            let q_coefficients = by_q.biquad_coefficients(rate).unwrap();
            let values =
                |c: ufor::samples::processing::BiquadCoefficients| [c.b0, c.b1, c.b2, c.a1, c.a2];
            for (a, b) in values(octave_coefficients)
                .into_iter()
                .zip(values(q_coefficients))
            {
                assert!((a - b).abs() < 1e-14);
            }
        }
    }
}

#[test]
fn biquad_respects_authored_cutoff_policy() {
    let vectors: Vec<Value> =
        serde_json::from_str(include_str!("../../../conformance/filter-cutoff.json")).unwrap();
    for case in vectors {
        let definition: ResonantFilter = serde_json::from_value(json!({
            "name": "tone", "response": case["response"], "cutoff_hz": case["cutoff"],
            "q": 1.0, "nyquist_ratio": 0.5, "boundary": case["boundary"],
        }))
        .unwrap();
        let rate = case["rate"].as_f64().unwrap();
        let bounds = definition.cutoff_bounds(rate).ok();
        assert_eq!(
            bounds,
            case["bounds"]
                .as_array()
                .map(|b| (b[0].as_f64().unwrap(), b[1].as_f64().unwrap()))
        );
        let result = biquad_coefficients(&definition, rate);
        if let Some(expected) = case["coefficients"].as_array() {
            let c = result.unwrap();
            for (actual, wanted) in [c.b0, c.b1, c.b2, c.a1, c.a2].into_iter().zip(expected) {
                assert!((actual - wanted.as_f64().unwrap()).abs() < 1e-14);
            }
        } else {
            assert!(result.is_err());
        }
    }
    assert_eq!(FilterBoundary::Clamp.resolve(0.5, 1.0, 12000.0), Some(1.0));
    assert_eq!(
        FilterBoundary::Clamp.resolve(f64::INFINITY, 1.0, 12000.0),
        None
    );
}

fn target(pair: &[Value]) -> Target {
    Target::new(
        Identifier::new(pair[0].as_str().unwrap().into()).unwrap(),
        Identifier::new(pair[1].as_str().unwrap().into()).unwrap(),
    )
}

fn parse(data: &Value, records: usize) -> Result<SoundSettings, ufor::error::Error> {
    codec::parse_sound_settings(
        &data.to_string(),
        Format::Json,
        PreparationLimits::new(records).unwrap(),
    )
}

#[test]
fn large_settings_use_one_configurable_budget() {
    let cases: Value =
        serde_json::from_str(include_str!("../../../conformance/sound-settings.json")).unwrap();
    let budget = &cases["budget"];
    let bands = budget["band_count"].as_u64().unwrap() as usize;
    let records = budget["records"].as_u64().unwrap() as usize;
    let equalizer: Vec<_> = (0..bands)
        .map(|i| {
            json!({
                "name": format!("band-{i}"), "frequency_hz": 20, "gain_db": 0, "resonance": 1,
            })
        })
        .collect();
    let data = json!({"processing": {"equalizer": equalizer}});
    assert!(parse(&data, 10000).is_err());
    let settings = parse(&data, records).unwrap();
    assert_eq!(settings.processing().equalizer().len(), bands);
    settings
        .validate_context(None, PreparationLimits::new(records).unwrap())
        .unwrap()
        .require_complete()
        .unwrap();
}

#[test]
fn shared_sound_settings_cases() {
    let cases: Value =
        serde_json::from_str(include_str!("../../../conformance/sound-settings.json")).unwrap();
    for case in cases["rejected"].as_array().unwrap() {
        assert!(parse(&case["input"], 10000).is_err(), "{}", case["id"]);
    }
    // Read the original text so the fixture parser also preserves ordered maps.
    let cases: toml::Value = toml::from_str(include_str!(
        "../../../conformance/sound-settings-order.toml"
    ))
    .unwrap();
    let text = toml::to_string(&cases).unwrap();
    let ordered =
        codec::parse_sound_settings(&text, Format::Toml, PreparationLimits::default()).unwrap();
    assert_eq!(
        ordered
            .envelfos()
            .iter()
            .map(|(n, _)| n.as_str())
            .collect::<Vec<_>>(),
        ["z-beat", "a-held"]
    );

    let cases: Value =
        serde_json::from_str(include_str!("../../../conformance/sound-settings.json")).unwrap();
    for case in cases["accepted"].as_array().unwrap() {
        let input = &case["input"];
        let limits = PreparationLimits::default();
        let settings = parse(input, 10000).unwrap_or_else(|e| panic!("{}: {e}", case["id"]));
        if let Some(commands) = case["sample_commands"].as_array() {
            let mut score: Value =
                serde_json::from_str(include_str!("../../../conformance/instrument.json")).unwrap();
            let layer = score["body"]["settings"].as_object_mut().unwrap();
            layer.extend(input.as_object().unwrap().clone());
            let controls = layer.get_mut("controls").unwrap().as_object_mut().unwrap();
            for name in case["unresolved_controls"].as_array().unwrap() {
                controls.insert(name.as_str().unwrap().to_owned(), json!({}));
            }
            let slots = codec::parse_sample_slots(&score["body"].to_string(), Format::Json, limits)
                .unwrap();
            for command in commands {
                let event = serde_json::from_value(command["input"].clone()).unwrap();
                let trace = ufor::samples::trace::prepare(&slots, &[event], 0);
                assert_eq!(trace.is_ok(), command["accepted"].as_bool().unwrap());
            }
        }
        if let Some(count) = case["records"].as_u64() {
            assert!(parse(input, count as usize).is_ok(), "{}", case["id"]);
            assert!(parse(input, count as usize - 1).is_err(), "{}", case["id"]);
        }
        let checks = settings.validate_context(None, limits).unwrap();
        let pending: Vec<_> = checks
            .generator_checks
            .unresolved_targets()
            .iter()
            .map(|t| json!([t.name().as_str(), t.parameter().as_str()]))
            .collect();
        let controls: Vec<_> = checks
            .unresolved_controls
            .iter()
            .map(Identifier::as_str)
            .collect();
        assert_eq!(
            json!(pending),
            case.get("unresolved_targets").cloned().unwrap_or(json!([]))
        );
        assert_eq!(
            json!(controls),
            case.get("unresolved_controls")
                .cloned()
                .unwrap_or(json!([]))
        );
        assert_eq!(
            checks.require_complete().is_ok(),
            pending.is_empty() && controls.is_empty()
        );
        if !case["controls"].is_null() {
            let controls = serde_json::from_value(case["controls"].clone()).unwrap();
            let wrong = serde_json::from_value(case["wrong_controls"].clone()).unwrap();
            settings
                .validate_context(Some(&controls), limits)
                .unwrap()
                .require_complete()
                .unwrap();
            assert!(settings.validate_context(Some(&wrong), limits).is_err());
            assert!(
                settings
                    .validate_context(Some(&BTreeMap::new()), limits)
                    .is_err()
            );
            let count = case["records"].as_u64().unwrap() as usize;
            assert!(
                settings
                    .validate_context(Some(&controls), PreparationLimits::new(count).unwrap())
                    .is_err()
            );
            assert!(
                settings
                    .validate_context(Some(&controls), PreparationLimits::new(count + 1).unwrap())
                    .is_ok()
            );
        }
        if !case["materialized"].is_null() {
            let mut input = input.clone();
            input["envelfos"] = case["materialized"].clone();
            parse(&input, 10000)
                .unwrap()
                .validate_context(None, limits)
                .unwrap()
                .require_complete()
                .unwrap();
            input["envelfos"] = case["incompatible"].clone();
            assert!(parse(&input, 10000).is_err());
        }
        for format in [Format::Json, Format::Toml] {
            let text = codec::sound_settings_text(&settings, format).unwrap();
            let restored = codec::parse_sound_settings(&text, format, limits)
                .unwrap_or_else(|e| panic!("{}: {e}\n{text}", case["id"]));
            assert_eq!(restored.validate_context(None, limits).unwrap(), checks);
            assert_eq!(restored.processing(), settings.processing());
            assert_eq!(restored.modulation(), settings.modulation());
            assert_eq!(restored.bindings(), settings.bindings());
            for entry in case["targets"].as_array().into_iter().flatten() {
                let entry = entry.as_array().unwrap();
                let address = target(entry);
                let Ok(TargetResolution::Resolved(value)) = restored.resolve_target(&address)
                else {
                    panic!("{address:?}")
                };
                assert_eq!(value.unit.as_str(), entry[2].as_str().unwrap());
                assert_eq!(value.default_value, entry[3].as_f64().unwrap());
                assert_eq!(
                    value.duration.map(|v| v.to_string()).as_deref(),
                    entry.get(4).and_then(Value::as_str)
                );
                assert_eq!(
                    serde_json::to_value(value.scope).unwrap().as_str(),
                    entry.get(5).and_then(Value::as_str)
                );
            }
            for entry in case["unknown"].as_array().into_iter().flatten() {
                assert!(
                    restored
                        .resolve_target(&target(entry.as_array().unwrap()))
                        .is_err()
                );
            }
            if let Some(order) = case.get("filter_order") {
                assert_eq!(
                    &json!(
                        restored
                            .processing()
                            .filters()
                            .iter()
                            .map(|f| f.name().as_str())
                            .collect::<Vec<_>>()
                    ),
                    order
                );
            }
        }
    }
}

#[test]
fn route_depth_requires_a_bounded_sampler_generator_route() {
    let cases: Value =
        serde_json::from_str(include_str!("../../../conformance/sound-settings.json")).unwrap();
    let settings = &cases["accepted"]
        .as_array()
        .unwrap()
        .iter()
        .find(|case| case["id"] == "independent-sampler-route-depths")
        .unwrap()["input"];
    let limits = PreparationLimits::default();
    let mut sampler: Value =
        serde_json::from_str(include_str!("../../../conformance/instrument.json")).unwrap();
    let layer = sampler["body"]["settings"].as_object_mut().unwrap();
    layer.extend(settings.as_object().unwrap().clone());
    let controls = layer.get_mut("controls").unwrap().as_object_mut().unwrap();
    controls.insert("pitch-cc".into(), json!({}));
    controls.insert("volume-cc".into(), json!({}));
    controls.insert("cutoff-cc".into(), json!({}));
    codec::parse_sample_slots(&sampler["body"].to_string(), Format::Json, limits).unwrap();
    sampler["body"]["settings"]["controls"]["pitch-cc"] = json!({"polarity": "bipolar"});
    let error = codec::parse_sample_slots(&sampler["body"].to_string(), Format::Json, limits)
        .err()
        .unwrap();
    assert!(
        error
            .to_string()
            .contains("callback controls require a unipolar")
    );

    let synth: Value = serde_json::from_str(include_str!(
        "../../../conformance/synth-voice-sources.json"
    ))
    .unwrap();
    let mut voice = synth["template"].as_object().unwrap().clone();
    voice.extend(synth["sources"][0].as_object().unwrap().clone());
    voice.extend(settings.as_object().unwrap().clone());
    let error = codec::parse_synth_voices(
        &json!({"voices": [voice]}).to_string(),
        Format::Json,
        limits,
    )
    .err()
    .unwrap();
    assert!(
        error
            .to_string()
            .contains("Route depth requires a sampler instrument")
    );

    for (pointer, value, message) in [
        (
            "/bindings/2/callback/points/1",
            json!(-0.5),
            "callback control points exceed",
        ),
        (
            "/bindings/2/callback/initial",
            json!(1.5),
            "callback control initial value exceeds",
        ),
        (
            "/modulation/routes/2/points/1/amount",
            json!(1.6),
            "control range",
        ),
        (
            "/modulation/routes/5/points/1/amount",
            json!(-1.6),
            "control range",
        ),
        (
            "/modulation/routes/2/source",
            json!("wobble"),
            "requires control bindings",
        ),
        (
            "/modulation/routes/10/points/1/amount",
            json!(1.5),
            "control range",
        ),
        (
            "/envelfos/wobble",
            json!({"kind":"lfo","rate":4,"center":0.25,"depth":0.5}),
            "centered voice LFO",
        ),
    ] {
        let mut invalid = settings.clone();
        *invalid.pointer_mut(pointer).unwrap() = value;
        assert!(
            parse(&invalid, 10000)
                .err()
                .unwrap()
                .to_string()
                .contains(message)
        );
    }
}
