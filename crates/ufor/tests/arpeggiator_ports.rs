use serde_json::{Value, from_value, json, to_value};
use ufor::{
    arpeggiator_capture::Occurrence,
    arpeggiator_ports::{Control, MAX_BATCH_ENTRIES, NotePort, OutputPort, PortBatch},
};

const CASES: &str = include_str!("../../../conformance/arpeggiator/ports.json");

#[test]
fn arpeggiator_controls_match_shared_exact_values_and_domains() {
    let cases: Value = serde_json::from_str(CASES).unwrap();
    for case in cases["controls"].as_array().unwrap() {
        let control: Control = from_value(case.clone()).unwrap();
        assert_eq!(to_value(control).unwrap(), *case);
    }
    for case in cases["invalid_controls"].as_array().unwrap() {
        assert!(from_value::<Control>(case.clone()).is_err(), "{case}");
    }
}

#[test]
fn notification_batches_preserve_order_and_validate_midi_fields() {
    let cases: Value = serde_json::from_str(CASES).unwrap();
    let batch: PortBatch = from_value(cases["batch"].clone()).unwrap();
    assert_eq!(
        batch
            .events
            .iter()
            .map(|event| event.port)
            .collect::<Vec<_>>(),
        [
            OutputPort::CaptureReady,
            OutputPort::Cycle,
            OutputPort::Step,
            OutputPort::Hit
        ]
    );
    assert!(batch.events.iter().all(|event| event.channel == 1));
    assert!(batch.exhausted);
    assert_eq!(batch.notes[0].port, NotePort::NoteStart);
    assert_eq!(batch.notes[1].port, NotePort::NoteEnd);
    assert_eq!(batch.notes[0].occurrence, batch.notes[1].occurrence);
    let toml = toml::to_string(&batch).unwrap();
    assert_eq!(toml::from_str::<PortBatch>(&toml).unwrap(), batch);
    for (field, invalid) in [
        ("key", json!(128)),
        ("channel", json!(0)),
        ("at", json!("-1/4")),
        ("velocity", json!(true)),
        ("source", json!("")),
    ] {
        let mut raw = cases["batch"].clone();
        raw["notes"][0][field] = invalid;
        assert!(from_value::<PortBatch>(raw).is_err(), "{field}");
    }
}

#[test]
fn notification_decoding_rejects_entries_past_the_interchange_limit() {
    let event = r#"{"at":0,"port":"step","index":0,"revision":0}"#;
    let tail = format!(",{event}").repeat(MAX_BATCH_ENTRIES - 1);
    let allowed = format!(r#"{{"events":[{event}{tail}]}}"#);
    assert_eq!(
        serde_json::from_str::<PortBatch>(&allowed)
            .unwrap()
            .events
            .len(),
        MAX_BATCH_ENTRIES
    );
    let too_many = format!(r#"{{"events":[{event}{tail},{event}]}}"#);
    assert!(
        serde_json::from_str::<PortBatch>(&too_many)
            .unwrap_err()
            .to_string()
            .contains("batch entries limit")
    );
}

#[test]
fn occurrence_clocks_and_transposition_match_shared_exact_quantities() {
    let cases: Value = serde_json::from_str(CASES).unwrap();
    for (record, expected) in cases["occurrences"]
        .as_array()
        .unwrap()
        .iter()
        .zip(cases["resolved_occurrences"].as_array().unwrap())
    {
        let occurrence: Occurrence = from_value(record.clone()).unwrap();
        let canonical = to_value(&occurrence).unwrap();
        assert_eq!(
            json!([
                canonical["onset"],
                canonical["gate_end"],
                canonical["transposition_cents"]
            ]),
            *expected
        );
        assert_eq!(from_value::<Occurrence>(canonical).unwrap(), occurrence);
    }
    let mut invalid = cases["occurrences"][0].clone();
    invalid["gate_end"] = json!("1/8 beat");
    assert!(from_value::<Occurrence>(invalid.clone()).is_err());
    invalid["gate_end"] = json!("500 ms");
    assert!(from_value::<Occurrence>(invalid).is_err());
}
