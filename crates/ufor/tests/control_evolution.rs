use serde_json::Value;
use ufor::number::Rational;
use ufor::quantity;
use ufor::samples::controls::{ControlDeclaration, ControlState, FrameRamp, FrameSmoothing};

#[test]
fn interrupted_ramps_and_snapshot_restore_match_the_shared_cases() {
    let data: Value =
        serde_json::from_str(include_str!("../../../conformance/control-evolution.json")).unwrap();
    let tolerance = data["absolute_tolerance"].as_f64().unwrap();
    for case in data["smoothing"].as_array().unwrap() {
        let declaration = serde_json::from_value(case["declaration"].clone()).unwrap();
        let mut state = ControlState::initial(
            &declaration,
            time(&case["start"]),
            time(&case["smoothing"]),
            case["initial"].as_f64(),
        )
        .unwrap();
        let mut events = case["events"].as_array().unwrap().iter().peekable();
        for observation in case["observations"].as_array().unwrap() {
            let at = time(&observation["at"]);
            while let Some(event) = events.next_if(|event| time(&event["at"]) <= at) {
                state = state
                    .apply(
                        &declaration,
                        time(&event["at"]),
                        event["ordinal"].as_i64().unwrap(),
                        event["value"].as_f64().unwrap(),
                    )
                    .unwrap();
            }
            let restored: ControlState =
                serde_json::from_str(&serde_json::to_string(&state).unwrap()).unwrap();
            assert_eq!(restored, state);
            let actual = restored.value_at(at).unwrap();
            let expected = observation["value"].as_f64().unwrap();
            assert!(
                (actual - expected).abs() <= tolerance,
                "{} at {at}: {actual} != {expected}",
                case["name"]
            );
            state = restored;
        }
    }
}

#[test]
fn frame_blocks_keep_fractional_endpoints_on_large_clocks() {
    let rate = 48_000;
    let start = (1_i64 << 53) + 37;
    let anchor = Rational::new(start, rate).unwrap();
    let smoothing = Rational::new(4_801, 96_000).unwrap();
    let declaration = ControlDeclaration::default();
    let state = ControlState::initial(&declaration, anchor, smoothing, None)
        .unwrap()
        .apply(&declaration, anchor, 0, 1.0)
        .unwrap();
    let mut block = [0.0; 3_000];
    let (first, second) = block.split_at_mut(1_301);
    state.fill_frames(start, rate, first).unwrap();
    state.fill_frames(start + 1_301, rate, second).unwrap();
    for (offset, value) in block.iter().enumerate() {
        let time = Rational::new(start + offset as i64, rate).unwrap();
        assert!((*value - state.value_at(time).unwrap()).abs() < 1e-15);
    }
    assert!(block[2_400] < 1.0);
    assert_eq!(block[2_401], 1.0);
}

#[test]
fn controls_reject_reordered_events_invalid_values_and_rewinds() {
    let declaration = ControlDeclaration::default();
    let state = ControlState::initial(&declaration, 0.into(), 1.into(), None)
        .unwrap()
        .apply(&declaration, 1.into(), 2, 1.0)
        .unwrap();
    for (at, ordinal, value) in [(1, 2, 0.0), (0, 3, 0.0), (2, -1, 0.0), (2, 0, -1.0)] {
        assert!(
            state
                .apply(&declaration, at.into(), ordinal, value)
                .is_err()
        );
    }
    assert!(state.value_at(0.into()).is_err());
    assert!(ControlState::initial(&declaration, 0.into(), (-1).into(), None).is_err());
    assert!(
        serde_json::from_str::<ControlState>(
            r#"{"at":0,"ordinal":-2,"value":0,"target":1,"smoothing":"1/2"}"#
        )
        .is_err()
    );
    assert_eq!(state.value_at(Rational::new(3, 2).unwrap()).unwrap(), 0.5);
}

#[test]
fn callback_ramps_interrupt_at_fractional_frame_durations() {
    let smoothing = FrameSmoothing::new(3, 2).unwrap();
    let mut ramp = FrameRamp::new(0.0);
    ramp.retarget(1.0, smoothing);
    assert_eq!(ramp.value(smoothing), 0.0);
    ramp.advance();
    assert_eq!(ramp.value(smoothing), 2.0 / 3.0);
    ramp.retarget(-1.0, smoothing);
    assert_eq!(ramp.value(smoothing), 2.0 / 3.0);
    ramp.advance();
    assert!((ramp.value(smoothing) + 4.0 / 9.0).abs() < 1e-15);
    ramp.advance();
    assert_eq!(ramp.value(smoothing), -1.0);

    let immediate = FrameSmoothing::new(0, 1).unwrap();
    ramp.retarget(0.25, immediate);
    assert_eq!(ramp.value(immediate), 0.25);
    assert!(FrameSmoothing::new(1, 0).is_err());

    let smoothing = FrameSmoothing::new(11, 3).unwrap();
    let mut ramp = FrameRamp::new(0.0);
    ramp.retarget(0.87, smoothing);
    ramp.advance();
    assert_eq!(ramp.value(smoothing), 0.23727272727272727);
}

fn time(value: &Value) -> Rational {
    quantity::exact(value.as_str().unwrap(), "ratio").unwrap()
}
