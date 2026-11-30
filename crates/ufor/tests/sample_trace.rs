use serde_json::{Value, json};
use ufor::control::tempo::TempoMap;
use ufor::envelfo::PreparationLimits;
use ufor::events::PerformanceEvent;
use ufor::samples::{slots::PreparedSlots, trace};

#[test]
fn sampler_onset_grids_defer_only_selected_voices() {
    let case: Value =
        serde_json::from_str(include_str!("../../../conformance/sample-onset-grid.json")).unwrap();
    let limits = PreparationLimits::default();
    let slots = PreparedSlots::from_json(&case["instrument"].to_string(), limits).unwrap();
    let events: Vec<PerformanceEvent> = serde_json::from_value(case["events"].clone()).unwrap();
    let clock = TempoMap::decode(case["tempo_map"].clone(), limits).unwrap();
    let rate = case["sample_rate"].as_i64().unwrap();
    let invalid = trace::prepare(&slots, &events, 0).unwrap_err();
    assert!(
        invalid
            .to_string()
            .contains("require a host tempo map and sample rate")
    );
    let prepared = trace::prepare_with_clock(&slots, &events, 0, &clock, rate).unwrap();
    let result = serde_json::to_value(prepared).unwrap();
    let actions = result["actions"].as_array().unwrap();
    let starts: Vec<_> = actions
        .iter()
        .filter(|a| a["kind"] == "voice_start")
        .map(|a| json!([a["tick"], a["ordinal"], a["template"], a["trigger_id"]]))
        .collect();
    let retirements: Vec<_> = actions
        .iter()
        .filter(|a| a["kind"] == "voice_retirement")
        .map(|a| json!([a["tick"], a["ordinal"], a["voice_id"], a["cause"]]))
        .collect();
    assert_eq!(json!(starts), case["starts"]);
    assert_eq!(json!(retirements), case["retirements"]);
    let tail = trace::prepare_with_clock(&slots, &events[..4], 0, &clock, rate).unwrap();
    assert_eq!(tail.snapshots[0].lifecycle.tick, 12);

    for (fields, reason) in [
        (
            json!({"playback": {"start_delay_seconds": "1 ms"}}),
            "without start delay",
        ),
        (
            json!({"variation": {"delay_seconds": 0.1}}),
            "without start delay",
        ),
        (
            json!({"source_window": {}}),
            "controller-dependent source windows",
        ),
        (
            json!({"trigger": "logical_release"}),
            "require note-on playback",
        ),
        (
            json!({"onset_grid": {"period_beats": 0}}),
            "period must be positive",
        ),
        (
            json!({"onset_grid": {"period_beats": 1, "offset_beats": -1}}),
            "offset nonnegative",
        ),
    ] {
        let mut invalid = case["instrument"].clone();
        invalid["slots"][1]
            .as_object_mut()
            .unwrap()
            .extend(fields.as_object().unwrap().clone());
        let error = PreparedSlots::from_json(&invalid.to_string(), limits).unwrap_err();
        assert!(error.to_string().contains(reason), "{error}");
    }
}

#[test]
fn sampler_amplitude_stage_controls_require_declared_unipolar_sources() {
    let text = include_str!("../../../conformance/sample-stage-controls.json");
    let limits = PreparationLimits::default();
    PreparedSlots::from_json(text, limits).unwrap();
    let mut definition: Value = serde_json::from_str(text).unwrap();
    definition["settings"]["controls"]
        .as_object_mut()
        .unwrap()
        .remove("shorten");
    let error = PreparedSlots::from_json(&definition.to_string(), limits).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("Unknown envelope stage control: shorten")
    );
    definition["settings"]["controls"]["shorten"] = json!({"polarity": "bipolar"});
    let error = PreparedSlots::from_json(&definition.to_string(), limits).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("Envelope stage control must be unipolar: shorten")
    );
    definition["settings"]["controls"]["shorten"] = json!({});
    definition["slots"][0]["trigger"] = json!("release");
    definition["slots"][0]["playback"] = json!({"mode": "one_shot"});
    let error = PreparedSlots::from_json(&definition.to_string(), limits).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("Stage-controlled amplitude requires a note-on"),
        "{error}"
    );
}

#[test]
fn sample_trace_freezes_each_note_source_window() {
    let mut case: Value = serde_json::from_str(include_str!(
        "../../../conformance/sample-source-window.json"
    ))
    .unwrap();
    case["instrument"]["slots"][0]["source_window"]["offset_frames"] = json!("924 frames");
    let result = run(&case);
    let actions = result["actions"].as_array().unwrap();
    let windows: Vec<_> = actions
        .iter()
        .filter(|a| a["kind"] == "voice_start")
        .map(|a| {
            assert_eq!(a["start_frame"], 100);
            if a["template"] == "fixed" {
                assert!(a.get("window").is_none());
            }
            json!([a["tick"], a["template"], a["window"]])
        })
        .collect();
    assert_eq!(json!(windows), case["windows"]);
    let snapshot = &result["snapshots"][0];
    let restored: trace::SampleSnapshot = serde_json::from_value(snapshot.clone()).unwrap();
    assert_eq!(serde_json::to_value(restored).unwrap(), *snapshot);
    let mut invalid_snapshot = snapshot.clone();
    invalid_snapshot["unknown"] = json!(0);
    assert!(serde_json::from_value::<trace::SampleSnapshot>(invalid_snapshot).is_err());
    let mut invalid_snapshot = snapshot.clone();
    invalid_snapshot["triggers"][0]["release_velocity"] = json!(1.5);
    assert!(serde_json::from_value::<trace::SampleSnapshot>(invalid_snapshot).is_err());
    let mut prefix = case.clone();
    prefix["events"].as_array_mut().unwrap().truncate(4);
    assert_eq!(run(&prefix)["actions"].as_array().unwrap(), &actions[..7]);

    for (depths, message) in [
        (json!({"unbound": -1}), "Unknown source window control"),
        (json!({"end": -4000}), "can produce an empty interval"),
    ] {
        let mut invalid = case.clone();
        invalid["instrument"]["slots"][0]["source_window"]["end_depths"] = depths;
        let error = PreparedSlots::from_json(
            &invalid["instrument"].to_string(),
            PreparationLimits::default(),
        )
        .unwrap_err();
        assert!(error.to_string().contains(message), "{error}");
    }
    case["instrument"]["slices"][0]["loop"] = json!({"start_frame":1500,"end_frame":2000});
    let error = PreparedSlots::from_json(
        &case["instrument"].to_string(),
        PreparationLimits::default(),
    )
    .unwrap_err();
    assert!(
        error.to_string().contains("require directional unlooped"),
        "{error}"
    );
}

#[test]
fn continuous_source_window_keeps_the_authored_trace() {
    let mut case: Value = serde_json::from_str(include_str!(
        "../../../conformance/sample-continuous-window.json"
    ))
    .unwrap();
    let output = run(&case);
    let voice = output["actions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["kind"] == "voice_start")
        .unwrap();
    assert_eq!(voice["start_frame"], 128);
    assert!(voice.get("window").is_none());
    for overrides in case["invalid_windows"].as_array().unwrap() {
        let mut invalid = case["instrument"].clone();
        invalid["slots"][0]["source_window"]
            .as_object_mut()
            .unwrap()
            .extend(overrides.as_object().unwrap().clone());
        let error = PreparedSlots::from_json(&invalid.to_string(), PreparationLimits::default())
            .unwrap_err();
        assert!(error.to_string().contains("require end-only depths"));
    }
    for overrides in case["invalid_loops"].as_array().unwrap() {
        let mut invalid = case["instrument"].clone();
        invalid["slices"][0]["loop"]
            .as_object_mut()
            .unwrap()
            .extend(overrides.as_object().unwrap().clone());
        let error = PreparedSlots::from_json(&invalid.to_string(), PreparationLimits::default())
            .unwrap_err();
        assert!(error.to_string().contains("indefinite forward loop"));
    }
    let mut invalid = case["instrument"].clone();
    invalid["slots"][0]["playback"] = json!({"direction": "backward"});
    let error =
        PreparedSlots::from_json(&invalid.to_string(), PreparationLimits::default()).unwrap_err();
    assert!(error.to_string().contains("require forward playback"));
    case["instrument"]["slots"][0]
        .as_object_mut()
        .unwrap()
        .remove("source_window");
    assert_eq!(output, run(&case));
}

#[test]
fn empty_source_window_chokes_without_admitting_a_voice() {
    let case: Value = serde_json::from_str(include_str!(
        "../../../conformance/sample-empty-window.json"
    ))
    .unwrap();
    let result = run(&case);
    let actions = result["actions"].as_array().unwrap();
    let starts: Vec<_> = actions
        .iter()
        .filter(|a| a["kind"] == "voice_start")
        .map(|a| json!([a["tick"], a["template"], a["voice_id"]]))
        .collect();
    let retirements: Vec<_> = actions
        .iter()
        .filter(|a| a["kind"] == "voice_retirement")
        .map(|a| json!([a["tick"], a["voice_id"], a["cause"], a["action"]]))
        .collect();
    let survivors: Vec<_> = result["snapshots"][0]["voices"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| &v["template"])
        .collect();
    let silent_trigger: Vec<_> = actions
        .iter()
        .filter(|a| a["trigger_id"] == "silent")
        .map(|a| json!([a["tick"], a["kind"], a["trigger_id"]]))
        .collect();
    assert_eq!(json!(starts), case["starts"]);
    assert_eq!(json!(retirements), case["retirements"]);
    assert_eq!(json!(survivors), case["survivors"]);
    assert_eq!(
        json!(silent_trigger),
        json!([
            [2, "trigger_context", "silent"],
            [3, "trigger_release", "silent"]
        ])
    );
}

#[test]
fn sample_trace_carries_the_captured_choke_release_override() {
    let mut case: Value = serde_json::from_str(include_str!(
        "../../../conformance/sample-choke-release.json"
    ))
    .unwrap();
    let result = run(&case);
    let retirements: Vec<_> = result["actions"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|action| action["kind"] == "voice_retirement")
        .collect();
    assert_eq!(retirements, [&case["retirement"]]);

    case["instrument"]["groups"][0]["envelope"]["release"] = json!([{"duration":"1 s","to":0}]);
    let error = PreparedSlots::from_json(
        &case["instrument"].to_string(),
        PreparationLimits::default(),
    )
    .unwrap_err();
    assert!(error.to_string().contains("captured exponential release"));
}

#[test]
fn sample_trace_preserves_control_scope_admission_and_selection_history() {
    for fixture in [
        include_str!("../../../conformance/note-conditions.json"),
        include_str!("../../../conformance/control-triggers.json"),
    ] {
        let mut case: Value = serde_json::from_str(fixture).unwrap();
        case["events"].as_array_mut().unwrap().reverse();
        let result = run(&case);
        let actions = result["actions"].as_array().unwrap();
        let starts: Vec<_> = actions
            .iter()
            .filter(|action| action["kind"] == "voice_start")
            .collect();
        assert_eq!(
            json!(
                starts
                    .iter()
                    .map(|action| json!([action["tick"], action["template"]]))
                    .collect::<Vec<_>>()
            ),
            case["starts"]
        );
        let selection = &result["snapshots"][0]["selection"];
        assert_eq!(selection["previous_keys"], case["previous_keys"]);
        assert_eq!(selection["held_keys"], case["held_keys"]);
        if let Some(retirements) = case.get("retirements") {
            let actual: Vec<_> = actions
                .iter()
                .filter(|action| action["kind"] == "voice_retirement")
                .map(|action| json!([action["tick"], action["cause"]]))
                .collect();
            assert_eq!(json!(actual), *retirements);
            assert_eq!(starts[0]["pitch_hz"], 220.0);
            assert_eq!(starts[0]["velocity"], 0.75);
            assert!(
                starts
                    .iter()
                    .all(|action| action["trigger_id"].is_null() && action["key"].is_null())
            );
        }
    }
}

#[test]
fn sample_trace_starts_release_layers_after_key_up_and_leaves_one_shots_active() {
    let mut case: Value =
        serde_json::from_str(include_str!("../../../conformance/note-conditions.json")).unwrap();
    let instrument = &mut case["instrument"];
    instrument["settings"]["articulations"] = Value::Null;
    instrument["settings"]["controls"]["sustain"]["default"] = json!(1);
    let slots = instrument["slots"].as_array_mut().unwrap();
    slots[0].as_object_mut().unwrap().remove("key_conditions");
    slots[0]["playback"] = json!({"mode":"one_shot"});
    slots[1].as_object_mut().unwrap().remove("previous_key");
    slots[1]["trigger"] = json!("logical_release");
    slots[1]["playback"] = json!({"mode":"one_shot"});
    slots[1]["key_conditions"] = json!([{"key":60,"pressed":false}]);
    case["events"] = json!([
        {"kind":"trigger","tick":0,"ordinal":0,"part":"main","trigger_id":"note","key":60,"pitch_hz":432},
        {"kind":"release","tick":1,"ordinal":0,"part":"main","trigger_id":"note"},
        {"kind":"control_change","tick":2,"ordinal":0,"part":"main","scope":"part","control":"sustain","value":0},
    ]);
    let result = run(&case);
    let actions = result["actions"].as_array().unwrap();
    assert_eq!(
        actions
            .iter()
            .map(|action| action["kind"].as_str().unwrap())
            .collect::<Vec<_>>(),
        [
            "trigger_context",
            "voice_start",
            "trigger_release",
            "control",
            "voice_start"
        ]
    );
    assert_eq!(actions[4]["tick"], 2);
    assert_eq!(actions[4]["pitch_hz"], 432.0);
    assert_eq!(actions[4]["template"], "previous");
    assert_eq!(
        result["snapshots"][0]["voices"].as_array().unwrap().len(),
        2
    );
    assert_eq!(
        result["snapshots"][0]["triggers"][0]["logical_released"],
        true
    );
}

#[test]
fn logical_release_uses_each_triggers_note_off_selection() {
    let case: Value = serde_json::from_str(include_str!(
        "../../../conformance/logical-release-history.json"
    ))
    .unwrap();
    let result = run(&case);
    let starts: Vec<_> = result["actions"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|action| action["kind"] == "voice_start")
        .map(|action| json!([action["tick"], action["trigger_id"], action["template"]]))
        .collect();
    assert_eq!(json!(starts), case["starts"]);
    assert_eq!(
        result["snapshots"][0]["triggers"][0]["logical_release_templates"],
        json!(["tail"])
    );
}

#[test]
fn key_pressure_is_local_to_part_and_key_and_captured_at_note_off() {
    let case: Value =
        serde_json::from_str(include_str!("../../../conformance/key-pressure.json")).unwrap();
    let result = run(&case);
    let starts: Vec<_> = result["actions"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|action| action["kind"] == "voice_start")
        .map(|action| json!([action["tick"], action["trigger_id"], action["template"]]))
        .collect();
    assert_eq!(json!(starts), case["starts"]);
    assert_eq!(
        result["snapshots"][0]["selection"]["key_pressures"],
        case["key_pressures"]
    );
}

#[test]
fn live_key_pressure_seeds_only_matching_trigger_contexts() {
    let mut case: Value =
        serde_json::from_str(include_str!("../../../conformance/key-pressure.json")).unwrap();
    case["instrument"]["settings"]["key_pressure_control"] = json!("pressure");
    case["instrument"]["settings"]["controls"]["pressure"] = json!({});
    let result = run(&case);
    let actions = result["actions"].as_array().unwrap();
    let initial: Vec<_> = actions
        .iter()
        .filter(|a| a["kind"] == "trigger_context")
        .map(|a| json!([a["key"], a["controls"]["pressure"]]))
        .collect();
    assert_eq!(json!(initial), json!([[60, 0.5], [61, 0.0], [60, 0.0]]));
    let updates: Vec<_> = actions
        .iter()
        .filter(|a| a["kind"] == "key_pressure")
        .map(|a| json!([a["tick"], a["part"], a["key"], a["control"], a["value"]]))
        .collect();
    assert_eq!(
        json!(updates),
        json!([
            [0, "main", 60, "pressure", 0.5],
            [2, "main", 60, "pressure", 0.0]
        ])
    );
}

#[test]
fn physical_release_can_start_without_an_attack_voice() {
    let mut case: Value = serde_json::from_str(include_str!(
        "../../../conformance/physical-release-without-attack.json"
    ))
    .unwrap();
    for enabled in [false, true] {
        case["instrument"]["physical_release_without_attack"] = json!(enabled);
        let result = run(&case);
        let starts: Vec<_> = result["actions"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|action| action["kind"] == "voice_start")
            .map(|action| json!([action["tick"], action["trigger_id"], action["template"]]))
            .collect();
        let expected = if enabled {
            case["starts"].clone()
        } else {
            json!([])
        };
        assert_eq!(json!(starts), expected);
    }
}

#[test]
fn latest_key_velocity_is_captured_before_sustain_release() {
    let case: Value = serde_json::from_str(include_str!(
        "../../../conformance/latest-key-release-velocity.json"
    ))
    .unwrap();
    let result = run(&case);
    let starts: Vec<_> = result["actions"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|a| a["kind"] == "voice_start" && a["template"] != "attack")
        .map(|a| json!([a["tick"], a["trigger_id"], a["template"], a["velocity"]]))
        .collect();
    assert_eq!(json!(starts), case["starts"]);
    assert_eq!(result["snapshots"][0]["triggers"][0]["velocity"], 0.25);
    assert_eq!(
        result["snapshots"][0]["triggers"][0]["release_velocity"],
        0.75
    );
}

#[test]
fn note_voice_pools_retire_selected_onset_layers() {
    let mut data: Value =
        serde_json::from_str(include_str!("../../../conformance/note-voice-pools.json")).unwrap();
    for case in data["cases"].as_array().unwrap().clone() {
        data["instrument"]["note_voice_pools"][0]["victim"] = case["victim"].clone();
        data["instrument"]["note_voice_pools"][0]["maximum_voices"] = case["limit"].clone();
        data["events"][3]["velocity"] = case["last_velocity"].clone();
        let result = run(&data);
        let actions = result["actions"].as_array().unwrap();
        let retirements: Vec<_> = actions
            .iter()
            .filter(|a| a["kind"] == "voice_retirement" && a["action"] == "release")
            .map(|a| {
                let voice = actions
                    .iter()
                    .find(|v| v["kind"] == "voice_start" && v["voice_id"] == a["voice_id"])
                    .unwrap();
                json!([a["tick"], voice["template"]])
            })
            .collect();
        let survivors: Vec<_> = result["snapshots"][0]["voices"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| &v["template"])
            .collect();
        assert_eq!(json!(retirements), case["retirements"]);
        assert_eq!(json!(survivors), case["survivors"]);
    }
}

fn run(case: &Value) -> Value {
    let slots = PreparedSlots::from_json(
        &case["instrument"].to_string(),
        PreparationLimits::default(),
    )
    .unwrap();
    let events: Vec<PerformanceEvent> = serde_json::from_value(case["events"].clone()).unwrap();
    let trace = trace::prepare(&slots, &events, 1).unwrap();
    serde_json::from_str(&serde_json::to_string(&trace).unwrap()).unwrap()
}
