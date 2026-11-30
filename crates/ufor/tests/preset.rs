use serde_json::{Value, json};
use std::collections::BTreeMap;
use ufor::{
    codec::{Format, parse_score, score_text},
    envelfo::PreparationLimits,
    identifier::Identifier,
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
fn preset_toml_rejects_nonnumeric_or_nonfinite_overrides() {
    for value in ["true", "false", "inf", "-inf", "nan"] {
        let text = format!(
            "kind = \"preset\"\nname = \"level\"\ntitle = \"Level\"\nparameters = {{ gain = {value} }}\nscore = {{ selector = \"target\" }}\n"
        );
        assert!(parse_score(&text, Format::Toml, PreparationLimits::default()).is_err());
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

#[test]
fn composition_presets_change_resolved_defaults_through_nested_exports() {
    let limits = PreparationLimits::default();
    let parse = |text| parse_score(text, Format::Toml, limits).unwrap();
    let pretty = parse(include_str!(
        "../../../conformance/library/scores/pretty.toml"
    ));
    let white = parse(include_str!(
        "../../../conformance/library/scores/white.toml"
    ));
    let Score::Preset(quiet) = parse(include_str!(
        "../../../conformance/library/scores/quiet.toml"
    )) else {
        panic!("expected preset");
    };
    let Score::Preset(half) = parse(include_str!(
        "../../../conformance/library/scores/half.toml"
    )) else {
        panic!("expected preset");
    };
    let quiet = quiet
        .apply_with_resolver(&pretty, "/pretty.toml", limits, |identity, reference| {
            assert_eq!(identity, "/pretty.toml");
            assert_eq!(reference.selector(), Some("white"));
            Ok(("/white.toml", &white))
        })
        .unwrap();
    let half = half
        .apply_with_resolver(&quiet, "/pretty.toml", limits, |identity, reference| {
            assert_eq!(identity, "/pretty.toml");
            assert_eq!(reference.selector(), Some("white"));
            Ok(("/white.toml", &white))
        })
        .unwrap();
    let Score::Animation(animation) = &half else {
        panic!("expected animation");
    };
    assert_eq!(animation.name(), "half frogs");
    assert_eq!(
        animation.parameters()[0].default_value(),
        Some(&ParameterValue::Number(0.5))
    );

    let mut output = serde_json::to_value(animation.output()).unwrap();
    output["binding"] = json!({"part":"animation", "output":"light"});
    let arrangement = json!({
        "kind":"arrangement", "name":"parent", "title":"Parent",
        "timebases":[animation.timebase()], "outputs":[output],
        "parameters":[{"name":"view", "binding":{"name":"animation", "parameter":"brightness"}, "maximum":1.0}],
        "body":{"timebase":"frames", "media_types":["light"], "parts":[{"name":"animation", "score":{"path":"half.toml"}}]}
    });
    let arrangement = parse_score(&arrangement.to_string(), Format::Json, limits).unwrap();
    let lookup = |_: &str, reference: &ufor::envelfo::ScoreReference| match reference.path() {
        Some("half.toml") => Ok(("/half.toml", &half)),
        _ => {
            assert_eq!(reference.selector(), Some("white"));
            Ok(("/white.toml", &white))
        }
    };
    let applied = preset(json!({"view":"3/4"}))
        .apply_with_resolver(&arrangement, "/parent.toml", limits, lookup)
        .unwrap();
    let Score::Arrangement(applied) = &applied else {
        panic!("expected arrangement");
    };
    let configured = applied
        .resolve_streams("/parent.toml", limits, lookup)
        .unwrap()
        .configure_parameters(&BTreeMap::new())
        .unwrap();
    let public = Identifier::new("brightness".into()).unwrap();
    assert_eq!(configured["root/animation"][&public], 0.75);
    for (values, expected) in [
        (json!({"view":1.5}), "outside public range"),
        (json!({"missing":0.75}), "unknown public parameter"),
    ] {
        let error = preset(values)
            .apply_with_resolver(&arrangement, "/parent.toml", limits, lookup)
            .unwrap_err();
        assert!(error.to_string().contains(expected), "{error}");
    }
    assert!(
        preset(json!({"view":0.75}))
            .apply(&arrangement, limits)
            .is_err()
    );
}

fn preset(parameters: Value) -> PresetScore {
    serde_json::from_value(json!({
        "name":"configured","title":"Configured","score":{"path":"score.toml"},
        "parameters":parameters
    }))
    .unwrap()
}
