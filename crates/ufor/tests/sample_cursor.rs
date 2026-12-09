use ufor::codec::{Format, parse_sample_slice};
use ufor::number::Rational;
use ufor::samples::cursor::{Cursor, split_step};
use ufor::samples::playback::{Direction, Playback};
use ufor::samples::window::SourceWindow;

const RATE: f64 = 48000.0;

#[test]
fn captured_window_clips_fractional_reads_and_survives_resume() {
    let slice = parse_sample_slice(
        r#"{"asset":"clip","name":"section","start_frame":2,"end_frame":12}"#,
        Format::Json,
    )
    .unwrap();
    let window: SourceWindow =
        serde_json::from_str(r#"{"start_frame":"4 frames","end_frame":"7 frames"}"#).unwrap();
    assert_eq!(
        serde_json::to_value(window).unwrap(),
        serde_json::json!({"start_frame":4,"end_frame":7})
    );
    for invalid in [
        r#"{"start_frame":"-1 frame","end_frame":7}"#,
        r#"{"start_frame":7,"end_frame":7}"#,
    ] {
        assert!(serde_json::from_str::<SourceWindow>(invalid).is_err());
    }
    for (direction, first, last) in [(Direction::Forward, 4, 6), (Direction::Backward, 6, 4)] {
        let base = Cursor::new(
            &slice,
            Playback {
                direction,
                ..Playback::default()
            },
            12,
            RATE,
            0,
            0.0,
        )
        .unwrap();
        let initial = base.with_source_window(window).unwrap();
        assert_eq!(initial.state().index, first);
        assert!(
            base.with_source_window(SourceWindow {
                start_frame: 1,
                end_frame: 7,
                terminal_frame: None
            })
            .is_none()
        );
        let mut cursor = initial;
        cursor.advance(2.5 * RATE, 1).unwrap();
        assert!(cursor.with_source_window(window).is_none());
        let mut restored = initial.resume(*cursor.state(), 1).unwrap();
        assert_eq!(
            restored.read_plan(1).unwrap().sample(|index| index as f64),
            last as f64
        );
        restored.advance(0.5 * RATE, 2).unwrap();
        restored.settle(2);
        assert!(restored.read_plan(2).is_none());
    }
}

#[test]
fn captured_window_preserves_sustain_wrap_and_shortens_the_release_tail() {
    let slice = parse_sample_slice(
        r#"{"asset":"clip","name":"section","start_frame":2,"end_frame":12,
            "loop":{"start_frame":5,"end_frame":8,"mode":"until_release"}}"#,
        Format::Json,
    )
    .unwrap();
    let base = Cursor::new(&slice, Playback::default(), 12, RATE, 0, 0.0).unwrap();
    assert!(
        base.with_source_window(SourceWindow {
            start_frame: 6,
            end_frame: 10,
            terminal_frame: None,
        })
        .is_none()
    );
    let initial = base
        .with_source_window(SourceWindow {
            start_frame: 4,
            end_frame: 10,
            terminal_frame: None,
        })
        .unwrap();
    let mut cursor = initial;
    for frame in 0..4 {
        cursor.settle(frame);
        assert_eq!(cursor.state().index, 4 + frame);
        cursor.advance(RATE, frame + 1).unwrap();
    }
    cursor.settle(4);
    assert_eq!(cursor.state().index, 5);
    let mut restored = initial.resume(*cursor.state(), 4).unwrap();
    restored.release();
    for frame in 4..9 {
        restored.settle(frame);
        assert_eq!(restored.state().index, frame + 1);
        restored.advance(RATE, frame + 1).unwrap();
    }
    restored.settle(9);
    assert!(restored.read_plan(9).is_none());
}

#[test]
fn held_loop_exit_reads_the_terminal_frame_outside_the_onset_window() {
    for (loop_direction, direction, mode, count, terminal) in [
        ("forward", Direction::Forward, "until_release", "null", 2),
        ("backward", Direction::Backward, "until_release", "null", 10),
        ("forward", Direction::Forward, "through_release", "1", 2),
        ("backward", Direction::Backward, "through_release", "1", 10),
    ] {
        let slice = parse_sample_slice(
            &format!(
                r#"{{"asset":"clip","name":"section","end_frame":12,
                    "loop":{{"start_frame":5,"end_frame":8,"direction":"{loop_direction}",
                    "mode":"{mode}","repeat_count":{count}}}}}"#
            ),
            Format::Json,
        )
        .unwrap();
        let playback = Playback {
            direction,
            ..Playback::default()
        };
        let initial = Cursor::new(&slice, playback, 12, RATE, 0, 0.0)
            .unwrap()
            .with_source_window(SourceWindow {
                start_frame: 4,
                end_frame: 9,
                terminal_frame: Some(terminal),
            })
            .unwrap();
        let mut cursor = initial;
        if mode == "until_release" {
            cursor.advance(6.25 * RATE, 1).unwrap();
            assert!(cursor.state().looping);
            assert!(cursor.state().terminal_at.is_none());
            cursor.release();
            cursor.settle(2);
        } else {
            // A stride covering multiple loops must still stop at the tail.
            assert_eq!(cursor.active_prefix(0, false, RATE, 100), 3);
            cursor.advance(12.25 * RATE, 2).unwrap();
        }
        assert_eq!(cursor.state().terminal_at, Some(2));
        assert_eq!(cursor.state().index, terminal);
        let mut restored = initial.resume(*cursor.state(), 2).unwrap();
        restored.advance(3.0 * RATE, 3).unwrap();
        assert_eq!(
            restored.read_plan(3).unwrap().sample(|index| index as f64),
            terminal as f64
        );
    }
}

#[test]
fn held_sustain_exit_can_cancel_a_wrap_at_the_release_tick() {
    let slice = parse_sample_slice(
        r#"{"asset":"clip","name":"section","end_frame":12,
            "loop":{"start_frame":5,"end_frame":8,"mode":"until_release"}}"#,
        Format::Json,
    )
    .unwrap();
    let mut cursor = Cursor::new(&slice, Playback::default(), 12, RATE, 0, 0.0)
        .unwrap()
        .with_source_window(SourceWindow {
            start_frame: 0,
            end_frame: 12,
            terminal_frame: Some(7),
        })
        .unwrap();
    cursor.advance(8.0 * RATE, 1).unwrap();
    assert_eq!(cursor.state().index, 8);
    cursor.release();
    cursor.settle(1);
    assert_eq!(cursor.state().terminal_at, Some(1));
    assert_eq!(cursor.state().index, 7);
}

#[test]
fn onset_offsets_follow_direction_and_exhaust_outside_the_slice() {
    let slice = parse_sample_slice(
        r#"{"asset":"clip","name":"section","start_frame":3,"end_frame":12}"#,
        Format::Json,
    )
    .unwrap();
    for (direction, expected) in [
        (Direction::Forward, 6),
        (Direction::Backward, 10),
        (Direction::Mirror, 6),
    ] {
        let playback = Playback {
            direction,
            ..Playback::default()
        };
        let mut cursor = Cursor::new(&slice, playback, 12, RATE, 0, 0.0).unwrap();
        let offset = cursor.start_offset(1, 2).unwrap();
        assert!(cursor.offset_start(offset, 0).unwrap());
        assert_eq!(cursor.state().index, expected);
    }
    let mut cursor = Cursor::new(&slice, Playback::default(), 12, RATE, 0, 0.0).unwrap();
    assert!(cursor.start_offset(i64::MAX, 1).is_err());
    assert!(cursor.offset_start(i64::MAX, 0).is_err());
    assert!(!cursor.offset_start(12, 0).unwrap());
    assert_eq!(cursor.state().exhausted, Some(0));
    let restored = cursor.resume(*cursor.state(), 0).unwrap();
    assert!(restored.read_plan(0).is_none());
}

#[test]
fn release_split_rounds_each_exact_product_once() {
    let vectors: serde_json::Value =
        serde_json::from_str(include_str!("../../../conformance/sample-playback.json")).unwrap();
    for row in vectors["release_splits"].as_array().unwrap() {
        let fraction = Rational::new(row[1].as_i64().unwrap(), row[2].as_i64().unwrap()).unwrap();
        let split = split_step(row[0].as_f64().unwrap(), fraction).unwrap();
        assert_eq!(split, (row[3].as_f64().unwrap(), row[4].as_f64().unwrap()));
    }
    let half = Rational::new(1, 2).unwrap();
    assert_eq!(split_step(f64::from_bits(1), half).unwrap(), (0.0, 0.0));
    let even = f64::from_bits(2);
    assert_eq!(split_step(f64::from_bits(3), half).unwrap(), (even, even));
    assert_eq!(
        split_step(f64::MAX, half).unwrap(),
        (f64::MAX / 2.0, f64::MAX / 2.0)
    );
    assert!(split_step(1.0, Rational::from(1)).is_err());
}

#[test]
fn release_can_cancel_a_wrap_pending_at_an_exact_boundary() {
    let slice = parse_sample_slice(
        r#"{"asset":"clip","name":"section","end_frame":12,"loop":{"start_frame":3,"end_frame":9}}"#,
        Format::Json,
    )
    .unwrap();
    let start = Cursor::new(&slice, Playback::default(), 12, RATE, 0, 0.0).unwrap();
    let mut pending = start;
    pending.advance(9.0 * RATE, 9).unwrap();
    assert_eq!(pending.state().index, 9);
    let mut restored = start.resume(*pending.state(), 9).unwrap();
    pending.settle(9);
    assert_eq!(pending.state().index, 3);
    restored.release();
    restored.settle(9);
    assert_eq!(restored.state().index, 9);
    assert!(!restored.state().looping);
}

#[test]
fn overlap_taps_are_linear_without_advancing_the_cursor() {
    let slice = parse_sample_slice(
        r#"{"asset":"clip","name":"section","end_frame":12,
        "loop":{"start_frame":3,"end_frame":10,"crossfade_frames":3}}"#,
        Format::Json,
    )
    .unwrap();
    let mut cursor = Cursor::new(&slice, Playback::default(), 12, RATE, 0, 0.0).unwrap();
    cursor.advance(7.5 * RATE, 8).unwrap();
    assert_eq!(cursor.overlap_tap(), Some((3, 0.0)));
    assert_eq!(cursor.following(8).overlap_tap(), Some((4, 0.5)));
    let audio = [0.0, 1.0, 2.0, 4.0, 8.0, 16.0, 32.0, 64.0, 128.0, 256.0];
    let read = cursor.read_plan(8).unwrap();
    // The overlap knots are 64 and (128 + 8) / 2.
    assert_eq!(read.sample(|index| audio[index as usize]), 66.0);
    assert_eq!(cursor.state().index, 7);
    assert_eq!(cursor.state().position, RATE / 2.0);
}

#[test]
fn pre_entry_blends_before_the_wrap_and_keeps_the_full_repeat_period() {
    let vectors: serde_json::Value =
        serde_json::from_str(include_str!("../../../conformance/sample-playback.json")).unwrap();
    let pre_entry = &vectors["pre_entry_crossfade"];
    let slice = parse_sample_slice(&pre_entry["slice"].to_string(), Format::Json).unwrap();
    let source = pre_entry["source"].as_array().unwrap();
    let sample = |index| source[index as usize].as_f64().unwrap();
    for case in pre_entry["cases"].as_array().unwrap() {
        let playback = Playback {
            direction: serde_json::from_value(case["direction"].clone()).unwrap(),
            ..Playback::default()
        };
        let base = Cursor::new(&slice, playback, source.len() as i64, RATE, 0, 0.0).unwrap();
        assert_eq!(base.active_prefix(0, false, RATE, 100), 10);
        let mut cursor = base;
        let distance = case["advance_to_middle"].as_f64().unwrap();
        cursor.advance(distance * RATE, 1).unwrap();
        assert_eq!(cursor.state().repeats_remaining, Some(1));
        let mut restored = base.resume(*cursor.state(), 1).unwrap();
        let expected = case["blended"].as_f64().unwrap();
        let value = cursor.read_plan(1).unwrap().sample(sample);
        assert!((value - expected).abs() < 1e-12);
        assert_eq!(restored.read_plan(1).unwrap().sample(sample), value);
        restored.release();
        assert_eq!(
            restored.read_plan(1).unwrap().sample(sample),
            case["released"].as_f64().unwrap()
        );
        cursor.advance(1.5 * RATE, 2).unwrap();
        cursor.settle(2);
        assert_eq!(cursor.state().index, case["wrap_index"].as_i64().unwrap());
        assert_eq!(cursor.state().repeats_remaining, Some(0));
        cursor.advance(2.5 * RATE, 3).unwrap();
        assert_eq!(
            cursor.read_plan(3).unwrap().sample(sample),
            case["released"].as_f64().unwrap()
        );
    }
    assert!(
        Cursor::new(
            &slice,
            Playback {
                direction: Direction::Backward,
                ..Playback::default()
            },
            10,
            RATE,
            0,
            0.0,
        )
        .is_err()
    );
}

#[test]
fn linear_read_holds_the_final_value_until_the_cursor_exhausts() {
    let slice = parse_sample_slice(
        r#"{"asset":"clip","name":"section","end_frame":2}"#,
        Format::Json,
    )
    .unwrap();
    let mut cursor = Cursor::new(&slice, Playback::default(), 2, RATE, 0, 0.0).unwrap();
    cursor.advance(1.5 * RATE, 1).unwrap();
    let read = cursor.read_plan(1).unwrap();
    assert_eq!(read.sample(|index| [0.0, 0.75][index as usize]), 0.75);
    assert!(cursor.state().exhausted.is_none());
    cursor.advance(0.5 * RATE, 2).unwrap();
    cursor.settle(2);
    assert!(cursor.read_plan(2).is_none());
}

#[test]
fn terminal_sample_hold_preserves_interpolation_until_its_own_tick() {
    let vectors: serde_json::Value =
        serde_json::from_str(include_str!("../../../conformance/sample-playback.json")).unwrap();
    let hold = &vectors["end_hold"];
    let slice = parse_sample_slice(&hold["slice"].to_string(), Format::Json).unwrap();
    let source = hold["source"].as_array().unwrap();
    let available = source.len() as i64;
    let sample = |index| source[index as usize].as_f64().unwrap();
    for case in hold["cases"].as_array().unwrap() {
        let playback = Playback {
            mode: ufor::samples::playback::PlaybackMode::OneShot,
            direction: serde_json::from_value(case["direction"].clone()).unwrap(),
        };
        let initial = Cursor::new_with_end_hold(&slice, playback, available, RATE).unwrap();
        assert_eq!(initial.active_prefix(0, false, RATE, 16), 2);
        let mut before = initial;
        before.advance(2.5 * RATE, 1).unwrap();
        assert!(before.state().terminal_at.is_none());
        assert_eq!(before.active_prefix(1, false, RATE, 16), 1);
        assert_eq!(
            before.read_plan(1).unwrap().sample(sample),
            case["before"].as_f64().unwrap()
        );
        for distance in [0.5, 0.75, 1e20] {
            let mut held = initial.resume(*before.state(), 1).unwrap();
            held.advance(distance * RATE, 2).unwrap();
            assert_eq!(held.state().terminal_at, Some(2));
            assert!(held.state().exhausted.is_none());
            assert_eq!(held.active_prefix(2, false, RATE, 16), 16);
            let mut replay = initial.resume(*held.state(), 2).unwrap();
            assert!(initial.resume(*held.state(), 1).is_err());
            for cursor in [&mut held, &mut replay] {
                cursor.advance(100.0 * RATE, 3).unwrap();
                cursor.settle(3);
                assert_eq!(cursor.state().terminal_at, Some(2));
                assert_eq!(
                    cursor.read_plan(3).unwrap().sample(sample),
                    case["held"].as_f64().unwrap()
                );
            }
            let unheld = Cursor::new(&slice, playback, available, RATE, 0, 0.0).unwrap();
            assert!(unheld.resume(*held.state(), 3).is_err());
        }
        let mut offset = initial;
        let start_offset = offset.start_offset(0, 3).unwrap();
        assert!(offset.offset_start(start_offset, 21).unwrap());
        assert_eq!(offset.state().terminal_at, Some(21));
    }
}

#[test]
fn explicit_repeat_seam_keeps_physical_lookahead_and_fractional_overshoot() {
    let vectors: serde_json::Value =
        serde_json::from_str(include_str!("../../../conformance/sample-playback.json")).unwrap();
    let repeat = &vectors["repeat_span"];
    let slice = parse_sample_slice(&repeat["slice"].to_string(), Format::Json).unwrap();
    let source = repeat["source"].as_array().unwrap();
    let sample = |index| source[index as usize].as_f64().unwrap();
    let frames = source.len() as i64;
    for case in repeat["cases"].as_array().unwrap() {
        let playback = Playback {
            direction: serde_json::from_value(case["direction"].clone()).unwrap(),
            ..Playback::default()
        };
        let base =
            Cursor::new_with_repeat_span(&slice, playback, frames, RATE, 2, 3, true).unwrap();
        assert_eq!(base.active_prefix(0, false, RATE, 16), 9);
        let mut cursor = base;
        assert!(cursor.offset_start(1, 0).is_err());
        assert!(cursor.advance(3.25 * RATE, 1).is_err());
        let half = Rational::new(1, 2).unwrap();
        assert!(cursor.advance_with_release(3.25 * RATE, half, 1).is_err());
        assert_eq!(cursor, base);
        cursor.advance(2.5 * RATE, 1).unwrap();
        assert_eq!(
            cursor.read_plan(1).unwrap().sample(sample),
            case["before"].as_f64().unwrap()
        );
        cursor.release();
        let mut restored = base.resume(*cursor.state(), 1).unwrap();
        for repeat_cursor in [&mut cursor, &mut restored] {
            repeat_cursor.advance(0.75 * RATE, 2).unwrap();
            assert_eq!(repeat_cursor.state().plays_remaining, 1);
            assert!(repeat_cursor.state().released);
            assert_eq!(
                repeat_cursor.read_plan(2).unwrap().sample(sample),
                case["restarted"].as_f64().unwrap()
            );
            repeat_cursor.advance(2.75 * RATE, 3).unwrap();
            assert_eq!(repeat_cursor.state().plays_remaining, 0);
            assert!(repeat_cursor.state().terminal_at.is_none());
            repeat_cursor.advance(3.75 * RATE, 4).unwrap();
            assert_eq!(
                repeat_cursor.read_plan(4).unwrap().sample(sample),
                case["final"].as_f64().unwrap()
            );
            repeat_cursor.advance(0.25 * RATE, 5).unwrap();
            assert_eq!(repeat_cursor.state().terminal_at, Some(5));
            assert_eq!(
                repeat_cursor.read_plan(5).unwrap().sample(sample),
                case["held"].as_f64().unwrap()
            );
        }
        let mut hard =
            Cursor::new_with_repeat_span(&slice, playback, frames, RATE, 1, 3, false).unwrap();
        hard.advance(2.5 * RATE, 1).unwrap();
        assert_eq!(
            hard.read_plan(1).unwrap().sample(sample),
            case["before"].as_f64().unwrap()
        );
        hard.advance(0.75 * RATE, 2).unwrap();
        assert_eq!(hard.state().plays_remaining, 0);
        hard.advance(5.75 * RATE, 3).unwrap();
        hard.settle(3);
        assert_eq!(hard.state().exhausted, Some(3));
        assert!(hard.state().terminal_at.is_none());
    }
}

#[test]
fn a_started_end_fade_keeps_its_coordinate_when_pitch_changes() {
    let slice = parse_sample_slice(
        r#"{"asset":"clip","name":"section","end_frame":12}"#,
        Format::Json,
    )
    .unwrap();
    let start = Cursor::new(&slice, Playback::default(), 12, RATE, 0, 4.0 / RATE).unwrap();
    let frame = (1_i64 << 53) + 1;
    let mut cursor = start;
    cursor.advance(8.0 * RATE, frame).unwrap();
    assert_eq!(cursor.end_gain(frame, RATE), 1.0);
    assert_eq!(cursor.state().end_fade_at, Some(frame));
    let mut resumed = start.resume(*cursor.state(), frame).unwrap();
    assert_eq!(resumed.active_prefix(frame + 1, false, RATE / 2.0, 100), 3);
    assert_eq!(resumed.active_prefix(frame + 4, false, RATE / 2.0, 100), 0);
    assert_eq!(resumed.end_gain(frame + 1, RATE / 2.0), 0.75);
    assert_eq!(resumed.end_gain(frame + 4, RATE / 2.0), 0.0);
    assert_eq!(resumed.state().exhausted, Some(frame + 4));
}

#[test]
fn finite_loops_bound_a_batch_and_release_shortens_infinite_loops() {
    let slice = parse_sample_slice(
        r#"{"asset":"clip","name":"section","end_frame":12,
        "loop":{"start_frame":3,"end_frame":9,"repeat_count":2}}"#,
        Format::Json,
    )
    .unwrap();
    let finite = Cursor::new(&slice, Playback::default(), 12, RATE, 0, 0.0).unwrap();
    assert_eq!(finite.active_prefix(0, false, RATE, 100), 23);
    assert_eq!(finite.active_prefix(0, true, RATE, 100), 11);

    let slice = parse_sample_slice(
        r#"{"asset":"clip","name":"section","end_frame":12,
        "loop":{"start_frame":3,"end_frame":9}}"#,
        Format::Json,
    )
    .unwrap();
    let mut unbounded = Cursor::new(&slice, Playback::default(), 12, RATE, 0, 0.0).unwrap();
    assert_eq!(unbounded.active_prefix(0, false, RATE, 100), 100);
    unbounded.advance(9.0 * RATE, 9).unwrap();
    assert_eq!(unbounded.active_prefix(9, true, RATE, 100), 2);
}
