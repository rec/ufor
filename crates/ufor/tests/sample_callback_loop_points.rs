use serde_json::{Value, json};
use ufor::codec::{Format, parse_sample_slice};
use ufor::envelfo::PreparationLimits;
use ufor::identifier::Identifier;
use ufor::samples::cursor::Cursor;
use ufor::samples::loop_points::ResolvedLoopPoints;
use ufor::samples::playback::{Direction, Playback};
use ufor::samples::slots::PreparedSlots;
use ufor::samples::window::SourceWindow;

#[test]
fn callback_loop_points_resolve_in_playback_order() {
    let case: Value = serde_json::from_str(include_str!(
        "../../../conformance/sample-callback-loop-points.json"
    ))
    .unwrap();
    let name = Identifier::new("held".into()).unwrap();
    for (direction, key) in [
        (Direction::Forward, "forward"),
        (Direction::Backward, "backward"),
    ] {
        let mut raw = case["instrument"].clone();
        if direction == Direction::Backward {
            raw["slices"][0] = case["backward_slice"].clone();
            raw["slots"][0]["playback"] = json!({"direction": "backward"});
        }
        let source = parse_sample_slice(&raw["slices"][0].to_string(), Format::Json).unwrap();
        let prepared =
            PreparedSlots::from_json(&raw.to_string(), PreparationLimits::default()).unwrap();
        let controls = prepared.loop_point_controls(&name).unwrap();
        for callback in case["callbacks"].as_array().unwrap() {
            let points = controls
                .resolve(
                    &source,
                    direction,
                    case["asset_frames"].as_i64().unwrap(),
                    |name| callback["controls"][name.as_str()].as_f64(),
                )
                .unwrap();
            assert_eq!(
                json!([
                    points.start_frame,
                    points.end_frame,
                    points.pre_entry_fade_frames
                ]),
                callback[key]
            );
        }

        raw["slots"][0]["source_window"] = case["onset_window"].clone();
        PreparedSlots::from_json(&raw.to_string(), PreparationLimits::default()).unwrap();
        raw["slots"][0]["source_window"]["loop_policy"] = json!("capture_containing_loop");
        let error =
            PreparedSlots::from_json(&raw.to_string(), PreparationLimits::default()).unwrap_err();
        assert!(error.to_string().contains("an unchanged end"));
        raw["slots"][0]
            .as_object_mut()
            .unwrap()
            .remove("source_window");
        raw["settings"]["controls"]["start"] = json!({"polarity": "bipolar"});
        let error =
            PreparedSlots::from_json(&raw.to_string(), PreparationLimits::default()).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("require a declared unipolar control")
        );
    }
}

#[test]
fn callback_loop_changes_preserve_cursor_phase_and_authored_onset() {
    let case: Value = serde_json::from_str(include_str!(
        "../../../conformance/sample-callback-loop-points.json"
    ))
    .unwrap();
    let rate = 48000.0;
    for (direction, raw, onset, terminal) in [
        (
            Direction::Forward,
            &case["instrument"]["slices"][0],
            100,
            640,
        ),
        (Direction::Backward, &case["backward_slice"], 3995, 3455),
    ] {
        let slice = parse_sample_slice(&raw.to_string(), Format::Json).unwrap();
        let base = Cursor::new(
            &slice,
            Playback {
                direction,
                ..Playback::default()
            },
            4096,
            rate,
            0,
            0.0,
        )
        .unwrap();
        let short = ResolvedLoopPoints {
            start_frame: terminal,
            end_frame: terminal + 1,
            pre_entry_fade_frames: 48,
        };
        let authored = slice.loop_settings().unwrap();
        let reopened = ResolvedLoopPoints {
            start_frame: authored.start_frame(),
            end_frame: authored.end_frame(),
            pre_entry_fade_frames: 48,
        };
        let mut playing = base;
        assert_eq!(playing.state().index, onset);
        playing.advance(1200.25 * rate, 1).unwrap();
        let prior = *playing.state();
        playing.update_loop_points(short).unwrap();
        assert_eq!(*playing.state(), prior);
        playing.settle(1);
        assert_eq!(playing.state().index, terminal);
        assert_eq!(playing.state().position, 0.25 * rate);
        assert!(playing.read_plan(1).is_some());

        let mut restored = base;
        restored.update_loop_points(short).unwrap();
        restored = restored.resume(*playing.state(), 1).unwrap();
        for cursor in [&mut playing, &mut restored] {
            cursor.update_loop_points(reopened).unwrap();
            cursor.advance(rate, 2).unwrap();
            cursor.settle(2);
        }
        assert_eq!(*playing.state(), *restored.state());
        assert_eq!(playing.state().position, 0.25 * rate);
        assert_eq!(
            playing.state().index,
            terminal
                + if direction == Direction::Forward {
                    1
                } else {
                    -1
                },
        );
    }
}

#[test]
fn callback_loop_points_keep_the_captured_terminal_for_release() {
    let case: Value = serde_json::from_str(include_str!(
        "../../../conformance/sample-callback-loop-points.json"
    ))
    .unwrap();
    for (direction, mut raw, terminal, point) in [
        (
            Direction::Forward,
            case["instrument"]["slices"][0].clone(),
            115,
            640,
        ),
        (
            Direction::Backward,
            case["backward_slice"].clone(),
            3980,
            3455,
        ),
    ] {
        raw["loop"]["mode"] = json!("until_release");
        let slice = parse_sample_slice(&raw.to_string(), Format::Json).unwrap();
        let mut cursor = Cursor::new(
            &slice,
            Playback {
                direction,
                ..Playback::default()
            },
            4096,
            48_000.0,
            0,
            0.0,
        )
        .unwrap()
        .with_source_window(SourceWindow {
            start_frame: slice.start_frame(),
            end_frame: slice.end_frame(),
            terminal_frame: Some(terminal),
        })
        .unwrap();
        cursor
            .update_loop_points(ResolvedLoopPoints {
                start_frame: point,
                end_frame: point + 1,
                pre_entry_fade_frames: 0,
            })
            .unwrap();
        cursor.advance(1200.0 * 48_000.0, 1).unwrap();
        cursor.settle(1);
        assert_eq!(cursor.state().index, point);
        assert_eq!(cursor.state().terminal_at, None);
        cursor.release();
        cursor.settle(2);
        assert_eq!(cursor.state().index, terminal);
        assert_eq!(cursor.state().terminal_at, Some(2));
    }
}
