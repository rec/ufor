use serde_json::{Value, json};
use ufor::codec::{self, Format};
use ufor::identifier::Identifier;
use ufor::samples::variation::{DrawEvent, ResolvedVariation, Variation};

const VARIATIONS: &str = include_str!("../../../conformance/variation.json");

#[test]
fn sampler_draws_match_shared_vectors() {
    let ranges: Value =
        serde_json::from_str(include_str!("../../../conformance/random-ranges.json")).unwrap();
    for case in ranges["cases"].as_array().unwrap() {
        let event = event(&ranges, case);
        assert_eq!(
            event.random_range_value(),
            case["expected"].as_f64().unwrap()
        );
    }

    let variations: Value = serde_json::from_str(VARIATIONS).unwrap();
    let variation =
        codec::parse_sample_variation(&variations["variation"].to_string(), Format::Json).unwrap();
    for case in variations["cases"].as_array().unwrap() {
        let event = event(&variations, case);
        let identity: Identifier = serde_json::from_value(case["identity"].clone()).unwrap();
        let resolved = variation.resolve(&event, &identity).unwrap();
        assert_eq!(serde_json::to_value(&resolved).unwrap(), case["expected"]);
        assert_eq!(
            serde_json::from_value::<ResolvedVariation>(case["expected"].clone()).unwrap(),
            resolved
        );

        let largest_offset = Variation {
            offset_frames: i64::MAX,
            ..Variation::default()
        };
        assert!(
            largest_offset
                .resolve(&event, &identity)
                .unwrap()
                .offset_frames
                >= 0
        );
    }
}

#[test]
fn resolved_variation_accepts_signed_pitch_and_gain_quantities() {
    let resolved: ResolvedVariation = serde_json::from_value(json!({
        "pitch_cents":"-12.5 cents", "gain_db":"-3 dB", "offset_frames":"4 frames"
    }))
    .unwrap();
    assert_eq!(
        serde_json::to_value(resolved).unwrap(),
        json!({
            "pitch_cents":-12.5, "gain_db":-3.0, "offset_frames":4, "delay_seconds":0.0
        })
    );
    assert!(serde_json::from_value::<ResolvedVariation>(json!({"delay_seconds":"-1 ms"})).is_err());
}

#[test]
fn sampler_variation_rejects_negative_bounds_during_decode() {
    let variations: Value = serde_json::from_str(VARIATIONS).unwrap();
    for case in variations["rejected"].as_array().unwrap() {
        assert!(codec::parse_sample_variation(&case.to_string(), Format::Json).is_err());
    }
}

fn event(data: &Value, case: &Value) -> DrawEvent {
    serde_json::from_value(json!({
        "seed": data["seed"],
        "part": case["part"],
        "trigger_id": case["trigger_id"],
        "tick": case["tick"],
        "ordinal": case["ordinal"],
    }))
    .unwrap()
}
