use serde_json::{Value, json};
use ufor::{
    binding::StateOrder,
    codec::{Format, parse_score, score_text},
    control::Scope,
    envelfo::PreparationLimits,
    identifier::Identifier,
    score::Score,
};

const BINDING: &str = include_str!("../../../conformance/binding.json");
const VL70M: &str = include_str!("../../../examples/bindings/vl70m.toml");

#[test]
fn binding_round_trips_metadata_and_native_parameter_conversions() {
    let limits = PreparationLimits::default();
    let score = parse_score(BINDING, Format::Json, limits).unwrap();
    let Score::Binding(binding) = &score else {
        panic!("expected a binding");
    };
    let body = binding.body();
    assert_eq!(
        body.definition().selector(),
        Some("library:instrument#demo")
    );
    assert_eq!(body.streams()[0].rate, Some(48000));
    assert_eq!(body.stream_mappings()[0].native.as_str(), "out_1_2");
    assert_eq!(body.controls()[0].scope, Scope::Part);
    assert_eq!(
        body.opaque_state().unwrap().order,
        StateOrder::OpaqueThenCanonical
    );
    let [cutoff, gain, gobo, delay, pan, mix] = body.parameters() else {
        panic!("expected six mappings");
    };
    let geometric_midpoint = 20.0 * 1000.0_f64.sqrt();
    assert!((cutoff.map_parameter(geometric_midpoint).unwrap().unwrap() - 0.5).abs() < 1e-15);
    assert!(cutoff.map_parameter(100_000.0).is_err());
    assert_eq!(gain.map_parameter(0.0).unwrap(), None);
    assert_eq!(gain.map_parameter(1.0).unwrap(), Some(0.0));
    let dots = Identifier::new("dots".into()).unwrap();
    assert_eq!(gobo.map_enum_parameter(&dots).unwrap(), "12");
    assert!(gobo.map_parameter(0.0).is_err());
    assert_eq!(delay.map_parameter(2.5).unwrap(), Some(0.625));
    assert_eq!(delay.map_parameter(5.0).unwrap(), Some(1.0));
    assert_eq!(delay.update_ticks(), 2);
    assert_eq!(pan.map_parameter(0.0).unwrap(), Some(0.5));
    assert_eq!(mix.map_parameter(0.25).unwrap(), Some(0.25));
    let example = parse_score(VL70M, Format::Toml, limits).unwrap();
    for score in [score, example] {
        for format in [Format::Json, Format::Toml] {
            assert_eq!(
                parse_score(&score_text(&score, format).unwrap(), format, limits).unwrap(),
                score
            );
        }
    }
}

#[test]
fn binding_rejects_invalid_mappings_and_ambiguous_endpoints() {
    let original: Value = serde_json::from_str(BINDING).unwrap();
    let mut binding = original.clone();
    binding["body"]["parameters"][1]["native_id"] = json!("cutoff");
    assert_error(&binding, "duplicate native parameter");
    binding = original.clone();
    binding["body"]["stream_mappings"][0]["direction"] = json!("input");
    assert_error(&binding, "unknown logical stream");
    binding = original.clone();
    binding["body"]["streams"][0]["family"] = json!("event");
    assert_error(&binding, "only audio stream contracts");
    binding = original.clone();
    binding["body"]["parameters"][2]["input_min"] = json!(0);
    assert_error(&binding, "does not declare numeric bounds");
    binding = original.clone();
    binding["body"]["parameters"][3]["points"][2]["input"] = json!("2999 ms");
    assert_error(&binding, "must cover the input endpoints");
    binding = original;
    binding["body"]["parameters"][3]["points"][1]["output"] = json!(1.25);
    assert_error(&binding, "stay within the output range");
    assert!(
        parse_score(BINDING, Format::Json, PreparationLimits::new(1).unwrap())
            .unwrap_err()
            .to_string()
            .contains("binding score records")
    );
}

fn assert_error(binding: &Value, expected: &str) {
    let error = parse_score(
        &binding.to_string(),
        Format::Json,
        PreparationLimits::default(),
    )
    .unwrap_err();
    assert!(error.to_string().contains(expected), "{error}");
}
