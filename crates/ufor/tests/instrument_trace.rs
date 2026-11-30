use serde_json::{from_value, json, to_value};
use ufor::{
    identifier::Identifier,
    instrument_trace::{LifecycleSnapshot, reusable_trigger_index},
};

#[test]
fn lifecycle_snapshot_serializes_signed_tick_units_as_an_integer() {
    let snapshot: LifecycleSnapshot =
        from_value(json!({"tick": "-50 ticks", "ordinal": 0})).unwrap();
    assert_eq!(to_value(snapshot).unwrap()["tick"], -50);
    assert!(from_value::<LifecycleSnapshot>(json!({"tick": "-1/2 tick", "ordinal": 0})).is_err());
}

#[test]
fn active_trigger_reuse_requires_logical_release_and_retirement_in_its_part() {
    let value = json!({
        "tick": 50, "ordinal": 3,
        "voices": [{"voice_id": "voice-1", "part": "piano", "trigger_id": "one",
            "template": "layer", "key": 60, "template_trigger": "start", "choke_group": null}],
        "triggers": [{"part": "organ", "trigger_id": "one", "key": 60,
            "velocity": 0.5, "pitch_hz": null, "templates": [],
            "physically_released": false, "logical_released": false},
            {"part": "piano", "trigger_id": "one", "key": 60, "velocity": 0.5,
            "pitch_hz": 440.0, "templates": ["layer"],
            "physically_released": true, "logical_released": false}]
    });
    let mut snapshot: LifecycleSnapshot = from_value(value.clone()).unwrap();
    assert_eq!(to_value(&snapshot).unwrap(), value);
    let part = Identifier::new("piano".into()).unwrap();
    let trigger_id = Identifier::new("one".into()).unwrap();
    let reuse = |snapshot: &LifecycleSnapshot| {
        reusable_trigger_index(&snapshot.triggers, &snapshot.voices, &part, &trigger_id)
    };
    assert!(reuse(&snapshot).is_err());
    snapshot.triggers[1].logical_released = true;
    assert!(reuse(&snapshot).is_err());
    snapshot.voices[0].part = snapshot.triggers[0].part.clone();
    assert_eq!(reuse(&snapshot).unwrap(), Some(1));
    snapshot.triggers.pop();
    assert_eq!(reuse(&snapshot).unwrap(), None);

    let mut duplicate = value;
    let voices = duplicate["voices"].as_array_mut().unwrap();
    voices.push(voices[0].clone());
    assert!(from_value::<LifecycleSnapshot>(duplicate).is_err());
}
