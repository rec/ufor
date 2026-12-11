use serde_json::{Value, json};
use ufor::codec::{self, Format};
use ufor::control::tempo::TempoMap;
use ufor::envelfo::PreparationLimits;
use ufor::events::PerformanceEvent;
use ufor::samples::{slots::PreparedSlots, trace};

#[test]
fn sampler_trace_resumes_pending_grid_starts_without_replaying_events() {
    let case: Value =
        serde_json::from_str(include_str!("../../../conformance/sample-onset-grid.json")).unwrap();
    let limits = PreparationLimits::default();
    let text = case["instrument"].to_string();
    let slots = PreparedSlots::from_json(&text, limits).unwrap();
    let restored_slots = PreparedSlots::from_json(&text, limits).unwrap();
    let mut different = case["instrument"].clone();
    different["slots"][0]["mapping"]["lowest_key"] = json!(58);
    let other_slots = PreparedSlots::from_json(&different.to_string(), limits).unwrap();
    let events: Vec<PerformanceEvent> = serde_json::from_value(case["events"].clone()).unwrap();
    let clock = TempoMap::decode(case["tempo_map"].clone(), limits).unwrap();
    let rate = case["sample_rate"].as_i64().unwrap();
    let expected = trace::prepare_with_clock(&slots, &events, 0, &clock, rate).unwrap();
    let mut trace = trace::TraceSession::new(&slots, 0, 0, Some((&clock, rate))).unwrap();
    let mut actual = trace.advance(12, &events[..4]).unwrap();
    assert!(actual.iter().all(|action| action.tick < 12));

    let mut wrong = trace::TraceSession::new(&other_slots, 0, 0, Some((&clock, rate))).unwrap();
    assert!(wrong.restore(trace.checkpoint()).is_err());
    let mut wrong_clock = trace::TraceSession::new(&slots, 0, 0, Some((&clock, rate + 1))).unwrap();
    assert!(wrong_clock.restore(trace.checkpoint()).is_err());
    let mut resumed =
        trace::TraceSession::new(&restored_slots, 0, 0, Some((&clock, rate))).unwrap();
    let mut bad = json!(trace.checkpoint());
    bad["pending"][0]["slots"][0] = json!("unknown-slot");
    assert!(
        resumed
            .restore(trace::TraceCheckpoint::from_json(&bad.to_string()).unwrap())
            .is_err()
    );
    let mut bad = json!(trace.checkpoint());
    bad["voices"][0]["voice_id"] = json!("voice-9999");
    assert!(
        resumed
            .restore(trace::TraceCheckpoint::from_json(&bad.to_string()).unwrap())
            .is_err()
    );
    let saved = trace.checkpoint().to_json().unwrap();
    resumed
        .restore(trace::TraceCheckpoint::from_json(&saved).unwrap())
        .unwrap();
    assert_eq!(resumed.next_frame(), 12);
    assert!(resumed.advance(13, &events[3..5]).is_err());
    assert_eq!(resumed.next_frame(), 12);
    let invalid = serde_json::from_value(json!({
        "kind": "control_change", "tick": 12, "ordinal": 1, "scope": "part",
        "part": "main", "control": "undeclared", "value": 0
    }))
    .unwrap();
    assert!(resumed.advance(13, &[events[4].clone(), invalid]).is_err());
    assert_eq!(resumed.next_frame(), 12);

    actual.extend(resumed.advance(13, &events[4..5]).unwrap());
    actual.extend(resumed.advance(30, &events[5..9]).unwrap());
    actual.extend(resumed.advance(51, &events[9..15]).unwrap());
    actual.extend(resumed.advance(52, &[]).unwrap());
    actual.extend(resumed.advance(66, &events[15..]).unwrap());
    assert_eq!(json!(actual), json!(expected.actions));
}

#[test]
fn sampler_trace_checkpoint_restores_long_trigger_history() {
    let body = json!({
        "slices": [{"name": "sample", "asset": "sample", "end_frame": 512}],
        "slots": [{
            "name": "take", "slice": "sample",
            "mapping": {"lowest_key": 60, "highest_key": 60, "pitch_tracking": false},
            "channels": [{"input": "mono", "output": "mono", "gain": 1}]
        }]
    });
    let slots = PreparedSlots::from_json(&body.to_string(), PreparationLimits::default()).unwrap();
    let mut trace = trace::TraceSession::new(&slots, 0, 0, None).unwrap();
    let events: Vec<PerformanceEvent> = (0..10_000)
        .map(|tick| {
            serde_json::from_value(json!({
                "kind": "trigger", "tick": tick, "ordinal": 0, "part": "main",
                "trigger_id": format!("note-{tick}"), "key": 61
            }))
            .unwrap()
        })
        .collect();
    trace.advance(10_000, &events).unwrap();
    let encoded = trace.checkpoint().to_json().unwrap();
    let mut restored = trace::TraceSession::new(&slots, 0, 0, None).unwrap();
    restored
        .restore(trace::TraceCheckpoint::from_json(&encoded).unwrap())
        .unwrap();
    assert_eq!(restored.next_frame(), 10_000);
    assert_eq!(restored.checkpoint().to_json().unwrap(), encoded);
}

#[test]
fn sampler_trace_checkpoint_restores_cycle_random_and_shuffle_choices() {
    let events: Vec<PerformanceEvent> = (0..12)
        .map(|tick| {
            let event = if tick % 2 == 0 {
                json!({"kind": "trigger", "tick": tick, "ordinal": 0, "part": "main",
                       "trigger_id": "repeat", "key": 60})
            } else {
                json!({"kind": "release", "tick": tick, "ordinal": 0, "part": "main",
                       "trigger_id": "repeat"})
            };
            serde_json::from_value(event).unwrap()
        })
        .collect();
    for mode in ["cycle", "random", "shuffle"] {
        let mut instrument = json!({
            "slices": [{"name": "sample", "asset": "sample", "end_frame": 512}],
            "settings": {"selections": [{"name": "takes", "mode": mode}]},
            "slots": []
        });
        for name in ["first", "second", "third"] {
            instrument["slots"].as_array_mut().unwrap().push(json!({
                "name": name, "slice": "sample", "selection": "takes",
                "channels": [{"input": "mono", "output": "mono", "gain": 1}],
                "mapping": {"lowest_key": 60, "highest_key": 60, "pitch_tracking": false}
            }));
        }
        let slots = PreparedSlots::from_json(&instrument.to_string(), PreparationLimits::default())
            .unwrap();
        let expected = trace::prepare(&slots, &events, 73).unwrap();
        let mut original = trace::TraceSession::new(&slots, 73, 0, None).unwrap();
        let mut actual = original.advance(3, &events[..3]).unwrap();
        let mut resumed = trace::TraceSession::new(&slots, 73, 0, None).unwrap();
        resumed.restore(original.checkpoint()).unwrap();
        actual.extend(resumed.advance(8, &events[3..8]).unwrap());
        actual.extend(resumed.advance(12, &events[8..]).unwrap());
        assert_eq!(json!(actual), json!(expected.actions), "{mode}");
    }
}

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
fn sampler_modulation_stage_controls_require_a_note_on_and_part_controls() {
    let text = include_str!("../../../conformance/sample-modulation-stage-controls.json");
    let limits = PreparationLimits::default();
    let prepared = PreparedSlots::from_json(text, limits).unwrap();
    let layer = prepared.settings().values().next().unwrap();
    let settings = serde_json::to_string(&layer.settings).unwrap();
    let sound = codec::parse_sampler_sound_settings(&settings, Format::Json, limits).unwrap();
    let unresolved = sound.validate_context(None, limits).unwrap();
    assert_eq!(
        unresolved
            .unresolved_controls
            .iter()
            .map(|name| name.as_str())
            .collect::<Vec<_>>(),
        ["accent", "shorten", "tail"],
    );
    sound
        .validate_context(Some(prepared.controls()), limits)
        .unwrap()
        .require_complete()
        .unwrap();
    assert!(codec::parse_sound_settings(&settings, Format::Json, limits).is_err());
    let mut definition: Value = serde_json::from_str(text).unwrap();
    definition["settings"]["controls"]
        .as_object_mut()
        .unwrap()
        .remove("shorten");
    let error = PreparedSlots::from_json(&definition.to_string(), limits).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("Unknown envelope stage control: shorten"),
        "{error}"
    );

    definition["settings"]["controls"]["shorten"] = json!({"polarity": "bipolar"});
    let error = PreparedSlots::from_json(&definition.to_string(), limits).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("Envelope stage control must be unipolar: shorten"),
        "{error}"
    );

    definition["settings"]["controls"]["shorten"] = json!({});
    definition["slots"][0]["trigger"] = json!("release");
    definition["slots"][0]["playback"] = json!({"mode": "one_shot"});
    let error = PreparedSlots::from_json(&definition.to_string(), limits).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("Stage-controlled modulation requires a note-on"),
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
    let mut captured = case.clone();
    captured["instrument"]["slots"][0]["source_window"]
        .as_object_mut()
        .unwrap()
        .extend(case["captured_offset"].as_object().unwrap().clone());
    let captured = run(&captured);
    let voice = captured["actions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["kind"] == "voice_start")
        .unwrap();
    assert_eq!(voice["window"], case["captured_window"]);
    for overrides in case["invalid_windows"].as_array().unwrap() {
        let mut invalid = case["instrument"].clone();
        invalid["slots"][0]["source_window"]
            .as_object_mut()
            .unwrap()
            .extend(overrides[0].as_object().unwrap().clone());
        let error = PreparedSlots::from_json(&invalid.to_string(), PreparationLimits::default())
            .unwrap_err();
        assert!(error.to_string().contains(overrides[1].as_str().unwrap()));
    }
    for overrides in case["invalid_loops"].as_array().unwrap() {
        let mut invalid = case["instrument"].clone();
        invalid["slices"][0]["loop"]
            .as_object_mut()
            .unwrap()
            .extend(overrides.as_object().unwrap().clone());
        let error = PreparedSlots::from_json(&invalid.to_string(), PreparationLimits::default())
            .unwrap_err();
        assert!(error.to_string().contains("indefinite directional loop"));
    }
    let mut invalid = case["instrument"].clone();
    invalid["slots"][0]["playback"] = json!({"direction": "backward"});
    let error =
        PreparedSlots::from_json(&invalid.to_string(), PreparationLimits::default()).unwrap_err();
    assert!(error.to_string().contains("loop matching playback"));
    case["instrument"]["slots"][0]
        .as_object_mut()
        .unwrap()
        .remove("source_window");
    assert_eq!(output, run(&case));
}

#[test]
fn source_windows_capture_bounds_around_the_authored_loop() {
    let mut case: Value = serde_json::from_str(include_str!(
        "../../../conformance/sample-contained-loop-window.json"
    ))
    .unwrap();
    check_contained_loop_window(&case);
    check_held_exit_window(&case, "forward_exit_windows");
    case["instrument"]["slots"][0]["playback"] = json!({"direction": "backward"});
    case["instrument"]["slices"][0]["loop"] = json!({
        "direction": "backward", "mode": "until_release", "start_frame": 868, "end_frame": 1380
    });
    case["windows"] = json!([{"start_frame":868,"end_frame":1380},
                            {"start_frame":100,"end_frame":2020}]);
    check_contained_loop_window(&case);
    check_held_exit_window(&case, "backward_exit_windows");
}

fn check_held_exit_window(case: &Value, expected: &str) {
    let mut held = case.clone();
    held["instrument"]["slots"][0]["source_window"]
        .as_object_mut()
        .unwrap()
        .extend(case["held_exit"].as_object().unwrap().clone());
    let result = run(&held);
    let windows: Vec<_> = result["actions"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|action| action["kind"] == "voice_start")
        .map(|action| &action["window"])
        .collect();
    assert_eq!(json!(windows), case[expected]);
    held["instrument"]["slots"][0]["source_window"]["end_depths"] = json!({"bounds":-1948});
    let error = PreparedSlots::from_json(
        &held["instrument"].to_string(),
        PreparationLimits::default(),
    )
    .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("requires a terminal frame in the slice")
    );
}

fn check_contained_loop_window(case: &Value) {
    let result = run(case);
    let windows: Vec<_> = result["actions"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|action| action["kind"] == "voice_start")
        .map(|action| &action["window"])
        .collect();
    assert_eq!(json!(windows), case["windows"]);
    for overrides in case["invalid_windows"].as_array().unwrap() {
        let mut invalid = case["instrument"].clone();
        invalid["slots"][0]["source_window"]
            .as_object_mut()
            .unwrap()
            .extend(overrides.as_object().unwrap().clone());
        let error = PreparedSlots::from_json(&invalid.to_string(), PreparationLimits::default())
            .unwrap_err();
        assert!(error.to_string().contains("can exclude part of the loop"));
    }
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
        include_str!("../../../conformance/control-trigger-changes.json"),
        include_str!("../../../conformance/sample-key-latch.json"),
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
        assert_eq!(selection["key_latches"], case["key_latches"]);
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
fn restored_key_latch_keeps_physical_release_override() {
    let case: Value =
        serde_json::from_str(include_str!("../../../conformance/sample-key-latch.json")).unwrap();
    let slots = PreparedSlots::from_json(
        &case["instrument"].to_string(),
        PreparationLimits::default(),
    )
    .unwrap();
    let events: Vec<PerformanceEvent> = serde_json::from_value(case["events"].clone()).unwrap();
    let expected = trace::prepare(&slots, &events, 1).unwrap();
    let mut before = trace::TraceSession::new(&slots, 1, 0, None).unwrap();
    let mut actual = before.advance(3, &events[..3]).unwrap();
    let mut restored = trace::TraceSession::new(&slots, 1, 0, None).unwrap();
    restored
        .restore(
            trace::TraceCheckpoint::from_json(&before.checkpoint().to_json().unwrap()).unwrap(),
        )
        .unwrap();
    actual.extend(restored.advance(10, &events[3..]).unwrap());
    assert_eq!(json!(actual), json!(expected.actions));
}

#[test]
fn restored_controller_ranges_remember_values_seen_before_the_checkpoint() {
    let case: Value = serde_json::from_str(include_str!(
        "../../../conformance/control-trigger-changes.json"
    ))
    .unwrap();
    let slots = PreparedSlots::from_json(
        &case["instrument"].to_string(),
        PreparationLimits::default(),
    )
    .unwrap();
    let events: Vec<PerformanceEvent> = serde_json::from_value(case["events"].clone()).unwrap();
    let expected = trace::prepare(&slots, &events, 1).unwrap();
    let mut before = trace::TraceSession::new(&slots, 1, 0, None).unwrap();
    let mut actual = before.advance(2, &events[..3]).unwrap();
    let mut restored = trace::TraceSession::new(&slots, 1, 0, None).unwrap();
    restored
        .restore(
            trace::TraceCheckpoint::from_json(&before.checkpoint().to_json().unwrap()).unwrap(),
        )
        .unwrap();
    actual.extend(restored.advance(5, &events[3..]).unwrap());
    assert_eq!(json!(actual), json!(expected.actions));
}

#[test]
fn restored_slot_sequence_is_shared_by_note_and_control_starts() {
    for (mode, random_gate) in [
        ("one_shot", false),
        ("while_held", false),
        ("one_shot", true),
    ] {
        assert_mixed_starts_with_playback(mode, random_gate);
    }
}

fn assert_mixed_starts_with_playback(mode: &str, random_gate: bool) {
    let mut case: Value = serde_json::from_str(include_str!(
        "../../../conformance/mixed-trigger-sequence.json"
    ))
    .unwrap();
    case["instrument"]["slots"][0]["playback"]["mode"] = json!(mode);
    let prefix = if random_gate {
        case["instrument"]["slots"][0]["random_range"] = case["random_range"].clone();
        "random_"
    } else {
        ""
    };
    let slots = PreparedSlots::from_json(
        &case["instrument"].to_string(),
        PreparationLimits::default(),
    )
    .unwrap();
    let events: Vec<PerformanceEvent> = serde_json::from_value(case["events"].clone()).unwrap();
    let expected = run(&case);
    let starts: Vec<_> = expected["actions"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|action| action["kind"] == "voice_start")
        .map(|action| {
            json!([
                action["tick"],
                action["template"],
                action["trigger_id"],
                action["pitch_hz"],
                action["velocity"]
            ])
        })
        .collect();
    assert_eq!(json!(starts), case[format!("{prefix}starts")]);
    let retirements: Vec<_> = expected["actions"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|action| action["kind"] == "voice_retirement")
        .map(|action| json!([action["tick"], action["voice_id"]]))
        .collect();
    let expected_retirements = if mode == "while_held" {
        case["while_held_retirements"].clone()
    } else {
        json!([])
    };
    assert_eq!(json!(retirements), expected_retirements);
    assert_eq!(
        expected["snapshots"][0]["selection"]["slot_sequence_positions"],
        case[format!("{prefix}slot_sequence_positions")]
    );

    let mut before = trace::TraceSession::new(&slots, 1, 0, None).unwrap();
    let mut actual = before.advance(13, &events[..13]).unwrap();
    let mut restored = trace::TraceSession::new(&slots, 1, 0, None).unwrap();
    restored
        .restore(
            trace::TraceCheckpoint::from_json(&before.checkpoint().to_json().unwrap()).unwrap(),
        )
        .unwrap();
    actual.extend(restored.advance(16, &events[13..]).unwrap());
    assert_eq!(json!(actual), expected["actions"]);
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
fn logical_release_without_attack_is_per_slot() {
    let case: Value = serde_json::from_str(include_str!(
        "../../../conformance/logical-release-without-attack.json"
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
}

#[test]
fn callback_attack_eligibility_precedes_choke_dispatch() {
    let case: Value = serde_json::from_str(include_str!(
        "../../../conformance/callback-logical-release.json"
    ))
    .unwrap();
    let slots = PreparedSlots::from_json(
        &case["instrument"].to_string(),
        PreparationLimits::default(),
    )
    .unwrap();
    let events: Vec<PerformanceEvent> = serde_json::from_value(case["events"].clone()).unwrap();

    assert!(trace::prepare(&slots, &events, 1).is_err());
    let mut trace = trace::TraceSession::new(&slots, 1, 0, None).unwrap();
    assert!(trace.advance(5, &events).is_err());

    let mut single = trace::TraceSession::new(&slots, 1, 0, None).unwrap();
    let full = json!(single.advance_callback(5, &events, &[]).unwrap());
    assert_eq!(full[4]["kind"], "control");
    assert_eq!(full[5]["kind"], "voice_retirement");
    assert_eq!(full[5]["voice_id"], "voice-0");
    assert_eq!(full[6]["template"], "tail");

    trace.advance_callback(3, &events[..3], &[]).unwrap();
    let saved = trace.checkpoint().to_json().unwrap();
    let voice = json!({"voice_id":"voice-0","attack":{"part":"main","key":61,"velocity":0.75}});
    for (voices, sounds) in [
        (json!([voice]), true),
        (json!([]), false),
        (json!([{"voice_id":"voice-0","attack":null}]), false),
        (
            json!([{"voice_id":"voice-0","attack":{"part":"main","key":62,"velocity":0.75}}]),
            false,
        ),
        (
            json!([{"voice_id":"voice-0","attack":{"part":"main","key":61,"velocity":0.25}}]),
            false,
        ),
        (
            json!([{"voice_id":"voice-0","attack":{"part":"other","key":61,"velocity":0.75}}]),
            false,
        ),
    ] {
        let mut restored = trace::TraceSession::new(&slots, 1, 0, None).unwrap();
        restored
            .restore(trace::TraceCheckpoint::from_json(&saved).unwrap())
            .unwrap();
        let voices: Vec<trace::CallbackVoice> = serde_json::from_value(voices).unwrap();
        let actions = json!(restored.advance_callback(5, &events[3..], &voices).unwrap());
        let end = if sounds { 7 } else { 5 };
        assert_eq!(actions, json!(full.as_array().unwrap()[4..end]));
    }
}

#[test]
fn sostenuto_holds_only_prior_attacks_and_restores_transferred_releases() {
    let case: Value =
        serde_json::from_str(include_str!("../../../conformance/sostenuto.json")).unwrap();
    let slots = PreparedSlots::from_json(
        &case["instrument"].to_string(),
        PreparationLimits::default(),
    )
    .unwrap();
    let events: Vec<PerformanceEvent> = serde_json::from_value(case["events"].clone()).unwrap();
    let mut session = trace::TraceSession::new(&slots, 1, 0, None).unwrap();
    session.advance_callback(2, &events[..2], &[]).unwrap();
    let captured = session.checkpoint().to_json().unwrap();
    let mut session = trace::TraceSession::new(&slots, 1, 0, None).unwrap();
    session
        .restore(trace::TraceCheckpoint::from_json(&captured).unwrap())
        .unwrap();
    let allocated: Vec<trace::CallbackVoice> = serde_json::from_value(json!([
        {"voice_id":"voice-0","attack":{"part":"main","key":60,"velocity":0.25}}
    ]))
    .unwrap();
    let prefix = json!(
        session
            .advance_callback(7, &events[2..7], &allocated)
            .unwrap()
    );
    let prefix = prefix.as_array().unwrap();
    let retired: Vec<_> = prefix
        .iter()
        .filter(|action| action["kind"] == "voice_retirement")
        .map(|action| json!([action["tick"], action["voice_id"]]))
        .collect();
    assert_eq!(json!(retired), json!([[3, "voice-1"]]));
    assert_eq!(prefix.iter().filter(|a| a["template"] == "tail").count(), 1);
    let mut restored = trace::TraceSession::new(&slots, 1, 0, None).unwrap();
    let saved = session.checkpoint().to_json().unwrap();
    restored
        .restore(trace::TraceCheckpoint::from_json(&saved).unwrap())
        .unwrap();
    let expected = json!(
        session
            .advance_callback(8, &events[7..], &allocated)
            .unwrap()
    );
    let replay = json!(
        restored
            .advance_callback(8, &events[7..], &allocated)
            .unwrap()
    );
    assert_eq!(replay, expected);
    assert_eq!(replay[1]["template"], "tail");
    assert_eq!(replay[1]["velocity"], 0.25);
    assert_eq!(replay[2]["kind"], "voice_retirement");
    assert_eq!(replay[2]["voice_id"], "voice-0");
}

#[test]
fn key_release_retires_each_attack_when_its_pedal_latch_clears() {
    let mut case: Value =
        serde_json::from_str(include_str!("../../../conformance/sostenuto.json")).unwrap();
    case["instrument"]["release_attacks_by_key"] = json!(true);
    case["events"][2]["key"] = json!(60);
    case["events"].as_array_mut().unwrap().remove(3);
    let slots = PreparedSlots::from_json(
        &case["instrument"].to_string(),
        PreparationLimits::default(),
    )
    .unwrap();
    let events: Vec<PerformanceEvent> = serde_json::from_value(case["events"].clone()).unwrap();
    let mut session = trace::TraceSession::new(&slots, 1, 0, None).unwrap();
    let prefix = json!(session.advance_callback(7, &events[..6], &[]).unwrap());
    let actions = prefix.as_array().unwrap();
    let retired: Vec<_> = actions
        .iter()
        .filter(|action| action["kind"] == "voice_retirement")
        .map(|action| json!([action["tick"], action["voice_id"]]))
        .collect();
    assert_eq!(json!(retired), json!([[4, "voice-1"]]));
    let physical: Vec<_> = actions
        .iter()
        .filter(|action| action["kind"] == "trigger_release")
        .map(|action| action["trigger_id"].clone())
        .collect();
    assert_eq!(json!(physical), json!(["early"]));
    let saved = session.checkpoint().to_json().unwrap();
    let mut restored = trace::TraceSession::new(&slots, 1, 0, None).unwrap();
    restored
        .restore(trace::TraceCheckpoint::from_json(&saved).unwrap())
        .unwrap();
    let allocations: Vec<trace::CallbackVoice> = serde_json::from_value(json!([
        {"voice_id":"voice-0","attack":{"part":"main","key":60,"velocity":0.25}}
    ]))
    .unwrap();
    let actions = json!(
        restored
            .advance_callback(8, &events[6..], &allocations)
            .unwrap()
    );
    assert_eq!(actions[2]["kind"], "voice_retirement");
    assert_eq!(actions[2]["voice_id"], "voice-0");
    assert_eq!(actions[2]["tick"], 7);
}

#[test]
fn sostenuto_starts_a_captured_release_even_while_the_key_is_held() {
    let case: Value =
        serde_json::from_str(include_str!("../../../conformance/sostenuto.json")).unwrap();
    let slots = PreparedSlots::from_json(
        &case["instrument"].to_string(),
        PreparationLimits::default(),
    )
    .unwrap();
    let mut events = case["events"].as_array().unwrap().clone();
    events[0]["velocity"] = json!(0.75);
    let events = serde_json::from_value::<Vec<PerformanceEvent>>(json!([
        events[0], events[1], events[6], {
            "kind":"release", "tick":8, "ordinal":0, "part":"main", "trigger_id":"early"
        }
    ]))
    .unwrap();
    let mut session = trace::TraceSession::new(&slots, 1, 0, None).unwrap();
    let actions = json!(session.advance_callback(9, &events, &[]).unwrap());
    let tails: Vec<_> = actions
        .as_array()
        .unwrap()
        .iter()
        .filter(|a| a["template"] == "tail")
        .map(|a| a["tick"].clone())
        .collect();
    assert_eq!(json!(tails), json!([6, 8]));
}

#[test]
fn logical_release_can_skip_chokes_at_pedal_up() {
    let mut case: Value = serde_json::from_str(include_str!(
        "../../../conformance/callback-logical-release.json"
    ))
    .unwrap();
    case["instrument"]["suppress_delayed_release_chokes"] = json!(true);
    let events: Vec<PerformanceEvent> = serde_json::from_value(case["events"].clone()).unwrap();
    for (delayed, tick) in [(false, 2), (true, 4)] {
        case["instrument"]["settings"]["controls"]["sustain"]["default"] =
            json!(i32::from(delayed));
        let slots = PreparedSlots::from_json(
            &case["instrument"].to_string(),
            PreparationLimits::default(),
        )
        .unwrap();
        let mut session = trace::TraceSession::new(&slots, 1, 0, None).unwrap();
        let actions = json!(session.advance_callback(5, &events, &[]).unwrap());
        let actions = actions.as_array().unwrap();
        assert!(
            actions
                .iter()
                .any(|a| a["template"] == "tail" && a["tick"] == tick)
        );
        assert_eq!(
            actions
                .iter()
                .any(|a| a["kind"] == "voice_retirement" && a["cause"] == "choke"),
            !delayed,
        );
    }
}

#[test]
fn note_choke_dispatches_release_layers_and_keeps_the_physical_key() {
    let mut case: Value = serde_json::from_str(include_str!(
        "../../../conformance/callback-logical-release.json"
    ))
    .unwrap();
    let instrument = &mut case["instrument"];
    instrument["release_choked_attacks"] = json!(true);
    instrument["physical_release_without_attack"] = json!(true);
    instrument["settings"]["controls"]["sustain"]["default"] = json!(0);
    instrument["slots"][1]["chokes"] = json!([]);
    let mut release_key = instrument["slots"][1].clone();
    release_key["name"] = json!("release-key");
    release_key["trigger"] = json!("release");
    instrument["slots"].as_array_mut().unwrap().extend([
        release_key,
        json!({
            "name": "choker", "slice": "sample",
            "mapping": {"lowest_key": 60, "highest_key": 60, "pitch_tracking": false},
            "chokes": [{"group": "attack", "mode": "release"}],
            "channels": [{"input": "mono", "output": "mono", "gain": 1}]
        }),
    ]);
    let slots =
        PreparedSlots::from_json(&instrument.to_string(), PreparationLimits::default()).unwrap();
    let events: Vec<PerformanceEvent> = serde_json::from_value(case["events"].clone()).unwrap();
    let mut session = trace::TraceSession::new(&slots, 1, 0, None).unwrap();
    let first = json!(session.advance_callback(2, &events[..2], &[]).unwrap());
    let starts: Vec<_> = first
        .as_array()
        .unwrap()
        .iter()
        .filter(|action| action["kind"] == "voice_start")
        .map(|action| json!([&action["template"], &action["tick"], &action["key"]]))
        .collect();
    assert_eq!(
        json!(starts),
        json!([
            ["attack", 0, 61],
            ["release-key", 1, 61],
            ["tail", 1, 61],
            ["choker", 1, 60]
        ])
    );
    assert!(
        first
            .as_array()
            .unwrap()
            .iter()
            .all(|action| action["kind"] != "trigger_release")
    );
    let release = serde_json::from_value(json!({
        "kind":"release", "tick":2, "ordinal":0, "part":"main", "trigger_id":"witness"
    }))
    .unwrap();
    let later = json!(session.advance_callback(3, &[release], &[]).unwrap());
    assert_eq!(later[0]["kind"], "trigger_release");
    assert_eq!(later[0]["trigger_id"], "witness");
    assert_eq!(later[1]["template"], "release-key");
    assert_eq!(later[1]["key"], 61);

    case["instrument"]["settings"]["controls"]["sustain"]["default"] = json!(1);
    case["instrument"]["slots"][1]["logical_release_without_attack"] = json!(true);
    let slots = PreparedSlots::from_json(
        &case["instrument"].to_string(),
        PreparationLimits::default(),
    )
    .unwrap();
    let mut session = trace::TraceSession::new(&slots, 1, 0, None).unwrap();
    let first = json!(session.advance_callback(2, &events[..2], &[]).unwrap());
    assert!(
        first
            .as_array()
            .unwrap()
            .iter()
            .all(|action| action["template"] != "tail")
    );
    let saved = session.checkpoint().to_json().unwrap();
    let mut restored = trace::TraceSession::new(&slots, 1, 0, None).unwrap();
    restored
        .restore(trace::TraceCheckpoint::from_json(&saved).unwrap())
        .unwrap();
    let at_pedal_up = json!(restored.advance_callback(5, &events[3..], &[]).unwrap());
    assert_eq!(at_pedal_up[1]["template"], "tail");
    assert_eq!(at_pedal_up[1]["tick"], 4);
    assert_eq!(at_pedal_up[1]["key"], 61);
    assert_eq!(at_pedal_up[1]["velocity"], 0.75);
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
fn callback_key_pressure_requires_a_bound_note_on_source() {
    let data: Value = serde_json::from_str(include_str!(
        "../../../conformance/callback-key-pressure.json"
    ))
    .unwrap();
    assert!(PreparedSlots::from_json(&data.to_string(), PreparationLimits::default()).is_ok());
    for (field, invalid, expected) in [
        (
            "/slots/0/bindings/0/control",
            json!("other"),
            "requires the key pressure control",
        ),
        ("/slots/0/trigger", json!("release"), "note-on sampler slot"),
        ("/slots/1/trigger", json!("release"), "note-on sampler slot"),
        (
            "/slots/1/bindings/0/control",
            json!("other"),
            "requires the key pressure control",
        ),
        (
            "/slots/1/bindings/0/smoothing",
            json!("1/100 s"),
            "per-key callback pressure requires raw",
        ),
        (
            "/slots/0/modulation/sources/0/scope",
            json!("part"),
            "trigger-scoped source",
        ),
    ] {
        let mut changed = data.clone();
        *changed.pointer_mut(field).unwrap() = invalid;
        let Err(error) =
            PreparedSlots::from_json(&changed.to_string(), PreparationLimits::default())
        else {
            panic!("accepted {field}");
        };
        assert!(error.to_string().contains(expected), "{error}");
    }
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
    let mut events: Vec<PerformanceEvent> = serde_json::from_value(case["events"].clone()).unwrap();
    let expected = trace::prepare(&slots, &events, 1).unwrap();
    events.sort_unstable_by_key(|event| event.tick);
    let start_frame = events.first().map_or(0, |event| event.tick);
    let mut resumed = trace::TraceSession::new(&slots, 1, start_frame, None).unwrap();
    let mut actions = Vec::new();
    for batch in events.chunk_by(|first, second| first.tick == second.tick) {
        actions.extend(resumed.advance(batch[0].tick + 1, batch).unwrap());
        let saved = resumed.checkpoint().to_json().unwrap();
        resumed
            .restore(trace::TraceCheckpoint::from_json(&saved).unwrap())
            .unwrap();
    }
    assert_eq!(json!(actions), json!(expected.actions));
    serde_json::from_str(&serde_json::to_string(&expected).unwrap()).unwrap()
}
