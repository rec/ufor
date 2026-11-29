use serde_json::{Value, json};
use ufor::codec::{self, Format};
use ufor::envelfo::PreparationLimits;
use ufor::events::PerformanceEvent;
use ufor::synth::{SynthInstrument, trace};

#[test]
fn synth_trace_matches_shared_lifecycle_actions_and_final_voices() {
    let data: Value = serde_json::from_str(include_str!(
        "../../../conformance/instrument-lifecycle.json"
    ))
    .unwrap();
    let fields = data["action_fields"].as_array().unwrap();
    for case in data["cases"].as_array().unwrap() {
        let instrument = instrument(case["settings"].clone(), case["templates"].clone());
        let events: Vec<_> = serde_json::from_value(case["events"].clone()).unwrap();
        let result = trace::prepare(&instrument, &events, 42, None).unwrap();
        let mut actions = serde_json::to_value(result.actions).unwrap();
        for action in actions.as_array_mut().unwrap() {
            action.as_object_mut().unwrap().retain(|key, value| {
                !value.is_null() && fields.iter().any(|field| field == key.as_str())
            });
        }
        let mut expected = case["actions"].clone();
        for action in expected.as_array_mut().unwrap() {
            if let Some(pitch) = action["pitch_hz"].as_f64() {
                action["pitch_hz"] = json!(pitch);
            }
        }
        assert_eq!(actions, expected, "{}", case["name"]);
        let ids: Vec<_> = result.snapshots[0]
            .voices
            .iter()
            .map(|voice| &voice.voice_id)
            .collect();
        assert_eq!(json!(ids), case["active_voice_ids"]);
    }
}

#[test]
fn synth_trace_preserves_onset_pitch_and_applies_deferred_release_in_order() {
    let instrument = instrument(
        json!({"controls": {"pedal": {"default": 1}}, "sustain": {"control": "pedal"}}),
        json!([
            {"name": "main"},
            {"name": "physical", "trigger": "release", "frequency_offset_hz": 10},
            {"name": "logical", "trigger": "logical_release", "frequency_offset_hz": 20},
            {"name": "pedal", "trigger": "sustain_release", "mapping": {"lowest_key": 60, "highest_key": 60, "pitch_tracking": false, "event_key": 60}}
        ]),
    );
    let events: Vec<PerformanceEvent> = serde_json::from_value(json!([
        {"kind":"control_change", "tick":3, "ordinal":0, "part":"piano", "scope":"part", "control":"pedal", "value":0},
        {"kind":"trigger", "tick":0, "ordinal":0, "part":"piano", "trigger_id":"one", "key":60, "pitch_hz":440},
        {"kind":"release", "tick":1, "ordinal":0, "part":"piano", "trigger_id":"one"},
        {"kind":"release", "tick":2, "ordinal":0, "part":"piano", "trigger_id":"one"},
    ])).unwrap();
    let result = trace::prepare(&instrument, &events, u64::MAX, None).unwrap();
    let actions = serde_json::to_value(result.actions).unwrap();
    let order: Vec<_> = actions
        .as_array()
        .unwrap()
        .iter()
        .map(|action| {
            (
                action["tick"].as_i64().unwrap(),
                action["kind"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        order,
        [
            (0, "trigger_context"),
            (0, "voice_start"),
            (1, "trigger_release"),
            (1, "voice_start"),
            (3, "control"),
            (3, "voice_start"),
            (3, "voice_retirement"),
            (3, "voice_start")
        ]
    );
    assert_eq!(actions[3]["pitch_hz"], json!(450.0));
    assert_eq!(actions[5]["pitch_hz"], json!(460.0));
    assert_eq!(actions[6]["cause"], "logical_release");
    assert_eq!(actions[7]["template"], "pedal");
    assert_eq!(actions[7]["pitch_hz"], Value::Null);
    let snapshot = &result.snapshots[0];
    assert_eq!((snapshot.tick, snapshot.ordinal), (3, 0));
    assert!(snapshot.triggers[0].physically_released && snapshot.triggers[0].logical_released);
    assert_eq!(snapshot.voices.len(), 3);
    let mut reused = events.clone();
    let mut trigger = events[1].clone();
    trigger.tick = 4;
    reused.push(trigger);
    assert!(
        trace::prepare(&instrument, &reused, 0, None)
            .unwrap_err()
            .to_string()
            .contains("trigger ID is still active")
    );
}

fn instrument(mut settings: Value, templates: Value) -> SynthInstrument {
    let voices: Vec<_> = templates.as_array().unwrap().iter().map(|template| {
        let mut voice = json!({"oscillator": {"waveform": "sine"}, "channels": [{"input":"mono", "output":"mono", "gain":1}],
            "mapping": {"lowest_key":0,"highest_key":127,"pitch_tracking":false}});
        voice.as_object_mut().unwrap().extend(template.as_object().unwrap().clone());
        voice
    }).collect();
    settings["voices"] = json!(voices);
    codec::parse_synth_instrument(
        &settings.to_string(),
        Format::Json,
        PreparationLimits::default(),
    )
    .unwrap()
}
