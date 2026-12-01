use serde_json::{Value, json};
use ufor::codec::{self, Format};
use ufor::envelfo::PreparationLimits;
use ufor::events::{Action, ControlScope, PerformanceEvent};
use ufor::identifier::Identifier;
use ufor::samples::eligibility::Trigger;
use ufor::samples::selection::state::SelectionState;
use ufor::samples::selection::{Mode, Sequence};
use ufor::samples::slots::PreparedSlots;

#[test]
fn choices_and_restored_state_match_shared_vectors() {
    let data: Value =
        serde_json::from_str(include_str!("../../../conformance/selection.json")).unwrap();
    let seed = data["seed"].as_u64().unwrap();
    let input = json!({
        "part": data["part"],
        "selection": data["selection"],
        "trigger": data["trigger"],
        "key": data["key"],
        "candidates": data["candidates"],
    })
    .to_string();
    for (name, mode) in [
        ("cycle", Mode::Cycle),
        ("random", Mode::Random),
        ("shuffle", Mode::Shuffle),
    ] {
        let mut sequence = codec::parse_sample_selection_sequence(&input, Format::Json).unwrap();
        for (index, expected) in data["choices"][name].as_array().unwrap().iter().enumerate() {
            let (choice, next) = sequence.advance(mode, seed).unwrap();
            assert_eq!(
                choice.as_str(),
                expected.as_str().unwrap(),
                "{name}[{index}]"
            );
            sequence = next;
            if index == 0 {
                assert_eq!(state(&sequence), data["after_first"][name]);
                let saved = serde_json::to_string(&sequence).unwrap();
                sequence = codec::parse_sample_selection_sequence(&saved, Format::Json).unwrap();
            }
        }
        assert_eq!(state(&sequence), data["final"][name]);
        sequence.counter = u64::MAX;
        assert!(sequence.advance(mode, seed).is_err());
    }
}

fn state(sequence: &Sequence) -> Value {
    json!({
        "counter": sequence.counter,
        "remaining": sequence.remaining,
        "previous": sequence.previous,
    })
}

#[test]
fn take_selector_preserves_linked_order_and_independent_partitions() {
    let data: Value =
        serde_json::from_str(include_str!("../../../conformance/selection.json")).unwrap();
    let cases = &data["take_selector"];
    let definition = toml::to_string(&cases["definition"]).unwrap();
    let mut selector = codec::parse_sample_take_selector(
        &definition,
        Format::Toml,
        42,
        PreparationLimits::default(),
    )
    .unwrap();
    for step in cases["steps"].as_array().unwrap() {
        let eligible: Vec<Identifier> = serde_json::from_value(step["eligible"].clone()).unwrap();
        let selected = selector
            .select(
                &eligible,
                &serde_json::from_value(step["part"].clone()).unwrap(),
                serde_json::from_value(step["trigger"].clone()).unwrap(),
                step["key"].as_i64(),
            )
            .unwrap();
        assert_eq!(json!(selected), step["selected"]);
    }
    let before = json!(selector.sequences().collect::<Vec<_>>());
    assert_eq!(before, cases["final"]);
    let grouped = Identifier::new("second".into()).unwrap();
    assert!(
        selector
            .select(
                &[grouped],
                &Identifier::new("left".into()).unwrap(),
                ufor::samples::eligibility::Trigger::Control,
                None
            )
            .is_err()
    );
    assert_eq!(json!(selector.sequences().collect::<Vec<_>>()), before);
}

#[test]
fn sampler_selection_history_matches_shared_performance_vectors() {
    for fixture in [
        include_str!("../../../conformance/note-conditions.json"),
        include_str!("../../../conformance/control-triggers.json"),
    ] {
        let case: Value = serde_json::from_str(fixture).unwrap();
        let slots = PreparedSlots::from_json(
            &case["instrument"].to_string(),
            PreparationLimits::default(),
        )
        .unwrap();
        let mut state = SelectionState::new(&slots, 1).unwrap();
        let events: Vec<PerformanceEvent> = serde_json::from_value(case["events"].clone()).unwrap();
        let mut starts = Vec::new();
        for event in &events {
            let selected = match event.payload.action() {
                Action::Trigger {
                    part,
                    trigger_id,
                    key,
                    velocity,
                    ..
                } => {
                    let selected = if state.begin_onset(part, trigger_id, *key).unwrap() {
                        Vec::new()
                    } else {
                        state
                            .select(event, part, Trigger::Start, Some(*key), *velocity)
                            .unwrap()
                    };
                    state.finish_onset(part, *key);
                    selected
                }
                Action::Release { part, trigger_id } => {
                    state.release_key(part, trigger_id);
                    Vec::new()
                }
                Action::ControlChange {
                    part: Some(part),
                    scope: ControlScope::Part,
                    control,
                    value,
                    ..
                } => {
                    state.observe_part_control(part, control, *value);
                    state
                        .select(event, part, Trigger::Control, None, 1.0)
                        .unwrap()
                }
                _ => Vec::new(),
            };
            starts.extend(selected.into_iter().map(|slot| json!([event.tick, slot])));
        }
        let snapshot = serde_json::to_value(state.into_snapshot()).unwrap();
        assert_eq!(json!(starts), case["starts"]);
        assert_eq!(snapshot["previous_keys"], case["previous_keys"]);
        assert_eq!(snapshot["held_keys"], case["held_keys"]);
    }
}

#[test]
fn sampler_selection_keeps_inherited_linked_microphones_and_tracks_consumed_notes() {
    let mapping = json!({"lowest_key":60,"highest_key":64,"pitch_tracking":false});
    let slots: Vec<_> = [("beta", "room"), ("alpha", "close"), ("alpha", "room"), ("beta", "close")]
        .into_iter().map(|(take, mic)| json!({
            "name":format!("{take}-{mic}"), "slice":"sample", "group":"alternates", "mapping":mapping,
            "take":take, "microphone":mic, "sequence":{"position":2,"length":2},
            "channels":[{"input":"mono", "output":"mono", "gain":1}]
        })).collect();
    let instrument = json!({
        "slices":[{"name":"sample","asset":"sample","end_frame":48000}],
        "settings":{"selections":[{"name":"takes","mode":"cycle"}],
            "articulations":{"ids":["soft"],"default":"soft","keys":[{"key":24}]}},
        "groups":[{"name":"alternates","selection":"takes"}],
        "slots":slots,
    });
    let slots =
        PreparedSlots::from_json(&instrument.to_string(), PreparationLimits::default()).unwrap();
    let mut state = SelectionState::new(&slots, 42).unwrap();
    let part = Identifier::new("piano".into()).unwrap();
    let mut chosen = Vec::new();
    for (ordinal, key) in [24, 60, 60, 60].into_iter().enumerate() {
        if ordinal == 2 {
            state.observe_key_pressure(&part, 60, 0.5);
            let snapshot = serde_json::to_value(state.into_snapshot()).unwrap();
            let mut duplicate = snapshot.clone();
            let partitions = duplicate["sequences"].as_array_mut().unwrap();
            partitions.push(partitions[0].clone());
            assert!(
                SelectionState::from_snapshot(&slots, serde_json::from_value(duplicate).unwrap())
                    .is_err()
            );
            state =
                SelectionState::from_snapshot(&slots, serde_json::from_value(snapshot).unwrap())
                    .unwrap();
        }
        let trigger_id = Identifier::new(format!("onset-{ordinal}")).unwrap();
        let event = serde_json::from_value(json!({
            "kind":"trigger", "tick":0, "ordinal":ordinal, "part":part, "trigger_id":trigger_id, "key":key,
        })).unwrap();
        if !state.begin_onset(&part, &trigger_id, key).unwrap() {
            chosen.push(
                state
                    .select(&event, &part, Trigger::Start, Some(key), 1.0)
                    .unwrap(),
            );
        }
        state.finish_onset(&part, key);
    }
    assert_eq!(
        json!(chosen),
        json!([
            ["alpha-close", "alpha-room"],
            [],
            ["beta-room", "beta-close"]
        ])
    );
    let result = serde_json::to_value(state.into_snapshot()).unwrap();
    assert_eq!(result["articulations"], json!({"piano":null}));
    assert_eq!(result["note_on_counts"], json!({"piano":4}));
    assert_eq!(
        result["sequences"][0]["candidates"],
        json!(["alpha", "beta"])
    );
    assert_eq!(result["sequences"][0]["counter"], 2);
    assert_eq!(result["key_pressures"], json!({"piano":{"60":0.5}}));
}
