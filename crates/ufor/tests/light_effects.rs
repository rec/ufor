use serde_json::{Value, json};
use ufor::{
    codec::{Format, light_effect_text, parse_light_effect, parse_value},
    light_effects::{Effect, Family},
};

#[test]
fn every_shared_light_effect_matches_python_defaults_and_round_trips() {
    let defaults: Vec<Value> = serde_json::from_str(include_str!(
        "../../../conformance/lights/effect-defaults.json"
    ))
    .unwrap();
    assert_eq!(defaults.len(), 42);
    for definition in defaults {
        let kind = definition["effect"].as_str().unwrap();
        let default =
            parse_light_effect(&json!({"effect":kind}).to_string(), Format::Json).unwrap();
        let expected = parse_light_effect(&definition.to_string(), Format::Json).unwrap();
        assert_eq!(default, expected, "{kind}");
        for format in [Format::Json, Format::Toml] {
            assert_eq!(
                parse_light_effect(&light_effect_text(&default, format).unwrap(), format).unwrap(),
                default
            );
        }
    }
}

#[test]
fn shared_score_effects_keep_host_families_and_typed_settings() {
    let ripples = include_str!("../../../conformance/lights/ripples.toml");
    let document = parse_value(ripples, Format::Toml).unwrap();
    let effect =
        parse_light_effect(&document["body"]["operation"].to_string(), Format::Json).unwrap();
    assert_eq!(effect.family(), Family::Events);
    let Effect::ExpandingRipples(ripples) = effect else {
        panic!("expected expanding ripples");
    };
    assert_eq!(ripples.seed, Some(17));
    assert_eq!(ripples.propagation_speed, 12.0);

    let aurora = include_str!("../../../conformance/lights/aurora.toml");
    let document = parse_value(aurora, Format::Toml).unwrap();
    let effect =
        parse_light_effect(&document["body"]["operation"].to_string(), Format::Json).unwrap();
    assert!(matches!(effect, Effect::Aurora(_)));
    assert_eq!(effect.family(), Family::Fields);
}

#[test]
fn light_effects_validate_units_shapes_and_cross_field_constraints() {
    let effect = parse_light_effect(
        r#"{"effect":"interference","wavelengths":["12 px"],"rates":["2 rad / s"],"phase_offsets":["1 rad"]}"#,
        Format::Json,
    ).unwrap();
    let Effect::Interference(settings) = effect else {
        panic!("expected interference");
    };
    assert_eq!(settings.wavelengths, [12.0]);
    assert_eq!(settings.rates, [2.0]);
    assert_eq!(settings.phase_offsets, [1.0]);
    let pulse = parse_light_effect(
        r#"{"effect":"pulse","tail":"2 pixels","min_speed":"2 px/frame","max_speed":"3 px/frame"}"#,
        Format::Json,
    )
    .unwrap();
    assert!(matches!(pulse, Effect::Pulse(settings) if settings.min_speed == 2));

    for document in [
        json!({"effect":"color_fill","color":[0,2,256]}),
        json!({"effect":"interference","rates":[1]}),
        json!({"effect":"packet_traffic","minimum_length":7,"maximum_length":5}),
        json!({"effect":"pulse","min_speed":"1/2 px/frame"}),
        json!({"effect":"expanding_ripples","origins":[1.1]}),
        json!({"effect":"hamiltonian","order":"rrg"}),
        json!({"effect":"random_walk","speed":2,"period":"500 ms"}),
        json!({"effect":"aurora","palette":[]}),
        json!({"effect":"rain","rate":"1 pixel"}),
        json!({"effect":"twinkle","unknown":1}),
    ] {
        assert!(
            parse_light_effect(&document.to_string(), Format::Json).is_err(),
            "{document}"
        );
    }
    assert!(parse_light_effect("effect = \"linear_gradient\"\nstart = nan", Format::Toml).is_err());
}
