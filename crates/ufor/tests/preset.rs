use serde_json::{Value, json};
use ufor::{
    codec::{Format, parse_score, score_text},
    envelfo::PreparationLimits,
    interface::ParameterValue,
    preset::PresetScore,
    score::Score,
};

#[test]
fn versioned_presets_round_trip_canonical_references_and_quantity_values() {
    let limits = PreparationLimits::default();
    let text = r##"{
        "kind":"preset", "name":"quiet frogs", "title":"Quiet frogs", "tags":["#frogs","#frogs"],
        "score":{"selector":"my library: pretty score #lake"},
        "parameters":{"volume":"-6 dB","pitch":2}
    }"##;
    let score = parse_score(text, Format::Json, limits).unwrap();
    let Score::Preset(preset) = &score else {
        panic!("expected a preset");
    };
    assert_eq!(preset.tags(), ["#frogs"]);
    assert_eq!(
        preset.score().selector(),
        Some("my library:pretty score#lake")
    );
    for format in [Format::Json, Format::Toml] {
        let text = score_text(&score, format).unwrap();
        assert_eq!(parse_score(&text, format, limits).unwrap(), score);
    }
    for reference in [
        json!({}),
        json!({"path":"a.toml","selector":"a"}),
        json!({"path":"C:/a.toml"}),
    ] {
        let mut data: Value = serde_json::from_str(text).unwrap();
        data["score"] = reference;
        assert!(parse_score(&data.to_string(), Format::Json, limits).is_err());
    }
    let limit = PreparationLimits::new(3).unwrap();
    assert!(
        parse_score(text, Format::Json, limit)
            .unwrap_err()
            .to_string()
            .contains("preset records")
    );
}

#[test]
fn presets_apply_envelfo_overrides_in_the_target_domain() {
    let limits = PreparationLimits::default();
    let vectors: Value = serde_json::from_str(include_str!(
        "../../../conformance/envelfo-scores-bindings.json"
    ))
    .unwrap();
    let target = parse_score(
        &vectors["parameterized_score"].to_string(),
        Format::Json,
        limits,
    )
    .unwrap();
    let name = match &target {
        Score::Envelfo(score) => score.parameters()[0].0.as_str(),
        _ => panic!("expected an envelfo"),
    };
    let configured = preset(json!({(name):"1 kHz / 2"}))
        .apply(&target, limits)
        .unwrap();
    let Score::Envelfo(configured) = configured else {
        panic!("expected an envelfo");
    };
    assert_eq!(configured.name(), "configured");
    assert_eq!(configured.parameters()[0].1.default_value(), 500.0);
    for (values, expected) in [
        (json!({"absent":2}), "unknown public envelfo parameter"),
        (json!({(name):"-1 Hz"}), "outside its range"),
    ] {
        assert!(
            preset(values)
                .apply(&target, limits)
                .unwrap_err()
                .to_string()
                .contains(expected)
        );
    }
}

#[test]
fn presets_narrow_sampler_defaults_without_changing_authored_slots() {
    let limits = PreparationLimits::default();
    let mut value: Value =
        serde_json::from_str(include_str!("../../../conformance/instrument.json")).unwrap();
    let binding = json!({"name":"processing","parameter":"volume_db"});
    value["parameters"] = json!([{
        "name":"volume","binding":binding,"minimum":"-6 dB","maximum":"6 dB"
    }]);
    value["body"]["settings"]["modulation"]["parameters"] = json!([{
        "target":binding,"unit":"db","scope":"voice","minimum":-12.0,"maximum":12.0,"default":0.0
    }]);
    value["body"]["slots"][0]["playback"] = json!({"mode":"one_shot","play_count":"wide-count"});
    let text = value
        .to_string()
        .replace("\"wide-count\"", "18446744073709551616");
    let target = parse_score(&text, Format::Json, limits).unwrap();
    let configured = preset(json!({"volume":"-4 dB"}))
        .apply(&target, limits)
        .unwrap();
    let Score::Instrument(configured) = configured else {
        panic!("expected a sampler");
    };
    assert_eq!(
        configured.parameters()[0].default_value(),
        Some(&ParameterValue::Number(-4.0))
    );
    let name = configured
        .slots()
        .settings()
        .keys()
        .next()
        .unwrap()
        .as_str();
    assert_eq!(
        configured.slots().playback(name).unwrap().additional_plays,
        u64::MAX
    );
    assert!(
        preset(json!({"volume":10}))
            .apply(&target, limits)
            .unwrap_err()
            .to_string()
            .contains("outside its range")
    );
}

#[test]
fn a_parameterless_preset_can_alias_a_resolved_recording() {
    let source = include_str!("../../../conformance/unknown-audio-loss.toml");
    let limits = PreparationLimits::default();
    let target = parse_score(source, Format::Toml, limits).unwrap();
    let applied = preset(json!({})).apply(&target, limits).unwrap();
    let (Score::Recording(original), Score::Recording(alias)) = (target, applied) else {
        panic!("expected recordings");
    };
    assert_eq!(alias.name(), "configured");
    assert_eq!(alias.body(), original.body());
    assert_eq!(alias.assets(), original.assets());
}

fn preset(parameters: Value) -> PresetScore {
    serde_json::from_value(json!({
        "name":"configured","title":"Configured","score":{"path":"score.toml"},
        "parameters":parameters
    }))
    .unwrap()
}
