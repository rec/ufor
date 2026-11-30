use serde::Deserialize;
use serde_json::Value;
use ufor::codec::{Format, curve_text, parse_curve, parse_generator};
use ufor::control::tempo::TempoMap;
use ufor::envelfo::{Body, Clock, Endpoint, EnvelopeSegment, PreparationLimits, Segment};
use ufor::envelope::{
    FrameAnchor, FrameSpan, ResolvedPhase, curve_progress, frame_spans, modulation_frame_spans,
    segment_progress,
};
use ufor::number::Rational;
use ufor::quantity::exact;

#[test]
fn evaluates_and_round_trips_shared_envelope_curves() {
    #[derive(Deserialize)]
    struct Fixture {
        cases: Vec<Case>,
    }
    #[derive(Deserialize)]
    struct Case {
        name: String,
        curve: Value,
        queries: Vec<Query>,
    }
    #[derive(Deserialize)]
    struct Query {
        at: String,
        value: f64,
    }

    let fixture: Fixture =
        serde_json::from_str(include_str!("../../../conformance/envelope-curves.json")).unwrap();
    let limits = PreparationLimits::default();
    for case in fixture.cases {
        let curve = parse_curve(&case.curve.to_string(), Format::Json, limits).unwrap();
        for query in case.queries {
            let actual = curve.at(exact(&query.at, "ratio").unwrap()).unwrap();
            assert!(
                (actual - query.value).abs() <= 1e-14,
                "{} at {}",
                case.name,
                query.at
            );
        }
        for format in [Format::Json, Format::Toml] {
            let encoded = curve_text(&curve, format).unwrap();
            assert_eq!(parse_curve(&encoded, format, limits).unwrap(), curve);
        }
    }
}

#[test]
fn rejects_empty_curves_zero_periods_and_negative_positions() {
    let limits = PreparationLimits::default();
    assert!(parse_curve(r#"{"segments":[]}"#, Format::Json, limits).is_err());
    let zero_period = r#"{"segments":[{"duration":0,"to":1}],"repeat":true}"#;
    assert!(parse_curve(zero_period, Format::Json, limits).is_err());
    let curve = r#"{"segments":[{"duration":1,"to":1}]}"#;
    assert!(parse_curve(curve, Format::Json, PreparationLimits::new(1).unwrap()).is_err());
    let curve = parse_curve(curve, Format::Json, limits).unwrap();
    assert!(curve.at((-1).into()).is_err());
}

#[test]
fn shapes_progress_with_exact_endpoints_and_stable_extreme_curves() {
    for curve in [-1000.0, -2.0, 0.0, 2.0, 1000.0] {
        assert_eq!(curve_progress(0.0, curve), 0.0);
        assert_eq!(curve_progress(1.0, curve), 1.0);
    }
    assert_eq!(curve_progress(0.25, 0.0), 0.25);
    // At halfway, factoring exp(2) - 1 gives 1 / (1 + exp(1)).
    let upward = 1.0 / (1.0 + std::f64::consts::E);
    assert!((curve_progress(0.5, 2.0) - upward).abs() <= f64::EPSILON);
    assert!((curve_progress(0.5, -2.0) - (1.0 - upward)).abs() <= f64::EPSILON);
    let extreme = curve_progress(0.999, 1000.0);
    assert!((extreme - (-1.0_f64).exp()).abs() < 1e-14);
    assert_eq!(curve_progress(0.5, -1000.0), 1.0);
}

#[test]
fn release_spans_end_on_the_first_frame_at_or_after_the_boundary() {
    let generator = parse_generator(
        r#"{"kind":"envelope","segments":[{"duration":"1 s","to":1}],"release":[{"duration":"3/16 s","to":0.25}]}"#,
        Format::Json,
        PreparationLimits::default(),
    ).unwrap();
    let Body::Envelope(envelope) = generator.body() else {
        panic!("expected Envelope");
    };
    let spans = frame_spans(
        1.0,
        envelope.release(),
        exact("1/16", "seconds").unwrap(),
        1.into(),
        4,
        8,
        true,
    )
    .unwrap();
    assert_eq!(spans.len(), 3);
    assert_eq!((spans[1].first, spans[1].end), (0, 1));
    assert_eq!(spans[1].origin, 1.0 / 3.0);
    assert_eq!(spans[1].duration_frames, 1.5);
    assert_eq!((spans[2].first, spans[2].end, spans[2].entry), (1, 4, 0.0),);

    let spans = modulation_frame_spans(
        1.0,
        envelope.release(),
        exact("-1/16", "seconds").unwrap(),
        1.into(),
        4,
        8,
    )
    .unwrap();
    assert_eq!((spans[0].first, spans[0].end, spans[0].entry), (0, 4, 1.0));
    assert_eq!((spans[1].first, spans[1].end), (1, 2));
    assert_eq!((spans[2].first, spans[2].end, spans[2].entry), (2, 4, 0.25));
}

#[test]
fn forward_phase_timing_uses_exact_event_anchors_and_phase_duration() {
    let generator = parse_generator(
        r#"{"kind":"envelope","segments":[{"duration":"3/16 s","to":1}]}"#,
        Format::Json,
        PreparationLimits::default(),
    )
    .unwrap();
    let Body::Envelope(envelope) = generator.body() else {
        panic!("expected Envelope");
    };
    let start = (1_i64 << 53) + 37;
    let anchor = FrameAnchor {
        at: Rational::new(start, 48_000).unwrap(),
        coordinate: Rational::new(1, 4).unwrap(),
        rate: 2.into(),
    };
    let next = Rational::new(start + 1, 48_000).unwrap();
    let elapsed = Rational::new(6_001, 48_000).unwrap();
    assert_eq!(
        anchor.timing(envelope.segments(), false, next).unwrap(),
        Some((elapsed, Rational::new(3, 8).unwrap()))
    );
    assert_eq!(
        anchor.timing(envelope.segments(), true, next).unwrap(),
        Some((elapsed, 2.into()))
    );
    assert_eq!(anchor.timing(&[], false, next).unwrap(), None);

    let reverse = FrameAnchor {
        rate: (-2).into(),
        ..anchor
    };
    assert_eq!(
        reverse.timing(envelope.segments(), false, next).unwrap(),
        Some((
            Rational::new(5_999, 48_000).unwrap(),
            Rational::new(-3, 8).unwrap()
        ))
    );
}

#[test]
fn spans_keep_exact_boundaries_and_zero_duration_jumps() {
    let generator = parse_generator(
        r#"{"kind":"envelope","segments":[{"duration":"0 s","to":0.125},{"duration":"1/4 s","to":0.5},{"duration":"0 s","to":0.75},{"duration":"1/4 s","to":1}]}"#,
        Format::Json,
        PreparationLimits::default(),
    )
    .unwrap();
    let Body::Envelope(envelope) = generator.body() else {
        panic!("expected Envelope");
    };
    let reverse = frame_spans(
        0.0,
        envelope.segments(),
        Rational::new(1, 2).unwrap(),
        (-1).into(),
        7,
        8,
        true,
    )
    .unwrap();
    let forward = modulation_frame_spans(
        0.0,
        envelope.segments(),
        Rational::new(-1, 8).unwrap(),
        1.into(),
        7,
        8,
    )
    .unwrap();
    let amplitude = frame_spans(
        0.0,
        envelope.segments(),
        Rational::new(-1, 8).unwrap(),
        1.into(),
        7,
        8,
        false,
    )
    .unwrap();
    for (spans, expected) in [
        (reverse, [0.0, 0.875, 0.75, 0.3125, 0.125, 0.125, 0.125]),
        (forward, [0.125, 0.125, 0.3125, 0.75, 0.875, 1.0, 1.0]),
        (amplitude, [0.125, 0.125, 0.3125, 0.75, 0.875, 1.0, 1.0]),
    ] {
        let samples: Vec<f64> = (0..7)
            .map(|frame| {
                let span = spans
                    .iter()
                    .rfind(|s| s.first <= frame && frame < s.end)
                    .unwrap();
                let progress =
                    span.origin + (frame - span.origin_frame) as f64 / span.duration_frames;
                span.entry + span.delta * curve_progress(progress, span.curve)
            })
            .collect();
        assert_eq!(samples, expected);
    }
}

#[test]
fn beat_samples_respect_subframe_clock_changes_and_exact_segment_boundaries() {
    let generator = parse_generator(
        r#"{"kind":"envelope","clock":"beats","segments":[{"duration":"0 beats","to":0.25},{"duration":"1 beat","to":0.5},{"duration":"0 beats","to":0.75},{"duration":"1 beat","to":1}]}"#,
        Format::Json,
        PreparationLimits::default(),
    ).unwrap();
    let Body::Envelope(envelope) = generator.body() else {
        panic!("expected Envelope");
    };
    let tempo = TempoMap::decode(
        serde_json::json!({"points": [
            {"at_seconds": 0, "beat": 0, "bpm": 120},
            {"at_seconds": "1/8", "beat": 4, "bpm": 60, "running": false},
            {"at_seconds": "5/8", "beat": 8, "bpm": 120}
        ]}),
        PreparationLimits::default(),
    )
    .unwrap();
    let phase = ResolvedPhase::new(0.0, envelope.segments(), false).unwrap();
    assert_eq!(
        phase.value_at(Rational::new(1, 2).unwrap()).unwrap(),
        (0.75, false)
    );
    assert_eq!(phase.value_at(1.into()).unwrap(), (1.0, true));
    let anchor = FrameAnchor {
        at: 0.into(),
        coordinate: 0.into(),
        rate: Rational::new(1, 2).unwrap(),
    };
    assert_eq!(
        phase.beat_samples(anchor, &tempo, 0, 5, 4).unwrap(),
        [0.25, 0.3125, 0.3125, 0.375, 0.75]
    );
    let reverse = FrameAnchor {
        coordinate: Rational::new(1, 2).unwrap(),
        rate: Rational::new(-1, 2).unwrap(),
        ..anchor
    };
    assert_eq!(
        phase.beat_samples(reverse, &tempo, 0, 5, 4).unwrap(),
        [0.75, 0.4375, 0.4375, 0.375, 0.25]
    );
    let paused = FrameAnchor {
        rate: 0.into(),
        ..reverse
    };
    assert_eq!(
        phase.beat_samples(paused, &tempo, 1, 3, 4).unwrap(),
        [0.75; 3]
    );
}

#[test]
fn sampled_segments_prepare_forward_reverse_and_partitioned_spans() {
    let generator = parse_generator(
        r#"{"kind":"envelope","segments":[{"duration":"3/8 s","to":0.25,"progress_table":[0,0.125,0.875,1]}],"release":[{"duration":"1/4 s","to":0,"progress_table":[0,0.25,1]}]}"#,
        Format::Json,
        PreparationLimits::default(),
    )
    .unwrap();
    let Body::Envelope(envelope) = generator.body() else {
        panic!("expected Envelope");
    };
    let forward = [0.734375, 0.703125, 0.59375, 0.40625, 0.296875, 0.265625];
    for (anchor, speed, samples, held_end) in [
        (Rational::new(1, 32).unwrap(), 1, forward, 0.25),
        (
            Rational::new(11, 32).unwrap(),
            -1,
            {
                let mut samples = forward;
                samples.reverse();
                samples
            },
            0.75,
        ),
    ] {
        let expected = [samples.as_slice(), &[held_end]].concat();
        let block =
            modulation_frame_spans(0.75, envelope.segments(), anchor, speed.into(), 7, 16).unwrap();
        assert_eq!(observe(&block, 7), expected);
        let partitioned: Vec<_> = (0..7)
            .map(|frame| {
                let elapsed = anchor
                    .checked_add(Rational::new(frame * speed, 16).unwrap())
                    .unwrap();
                let block =
                    modulation_frame_spans(0.75, envelope.segments(), elapsed, speed.into(), 1, 16)
                        .unwrap();
                observe(&block, 1)[0]
            })
            .collect();
        assert_eq!(partitioned, expected);
    }
    let captured = observe(
        &modulation_frame_spans(
            0.75,
            envelope.segments(),
            Rational::new(3, 16).unwrap(),
            1.into(),
            1,
            16,
        )
        .unwrap(),
        1,
    )[0];
    let release = frame_spans(
        captured,
        envelope.release(),
        0.into(),
        1.into(),
        6,
        16,
        true,
    )
    .unwrap();
    assert_eq!(observe(&release, 6), [0.5, 0.4375, 0.375, 0.1875, 0.0, 0.0]);
}

#[test]
fn sampled_segments_validate_knots_and_account_for_preparation_records() {
    for (table, curve) in [
        (serde_json::json!([0]), 0),
        (serde_json::json!([0.1, 1]), 0),
        (serde_json::json!([0, 0.9]), 0),
        (serde_json::json!([0, 0.6, 0.5, 1]), 0),
        (serde_json::json!([0, true, 1]), 0),
        (serde_json::json!([0, 1]), 2),
    ] {
        let curve = serde_json::json!({
            "segments": [{"duration":"1 s","to":1,"curve":curve,"progress_table":table}]
        });
        assert!(
            parse_curve(
                &curve.to_string(),
                Format::Json,
                PreparationLimits::default()
            )
            .is_err()
        );
    }
    let knots: Vec<_> = (0..128).map(|k| f64::from(k) / 127.0).collect();
    let curve = serde_json::json!({
        "segments": [{"duration":"1 s","to":1,"progress_table":knots}]
    });
    let encoded = curve.to_string();
    let accepted = PreparationLimits::new(130).unwrap();
    let rejected = PreparationLimits::new(129).unwrap();
    let curve = parse_curve(&encoded, Format::Json, accepted).unwrap();
    assert_eq!(segment_progress(0.0, &curve.segments()[0]), 0.0);
    assert_eq!(segment_progress(1.0, &curve.segments()[0]), 1.0);
    assert!(parse_curve(&encoded, Format::Json, rejected).is_err());
    let envelope = format!(r#"{{"kind":"envelope",{}"#, &encoded[1..]);
    assert!(parse_generator(&envelope, Format::Json, accepted).is_ok());
    assert!(parse_generator(&envelope, Format::Json, rejected).is_err());
    let legacy = parse_curve(
        r#"{"segments":[{"duration":"1 s","to":1,"curve":2}]}"#,
        Format::Json,
        PreparationLimits::default(),
    )
    .unwrap();
    assert!(
        !curve_text(&legacy, Format::Json)
            .unwrap()
            .contains("progress_table")
    );
}

#[test]
fn full_sampled_power_tables_match_scalar_observations() {
    for reflected in [false, true] {
        let knots: Vec<_> = (0..128)
            .map(|i| {
                let x = f64::from(i) / 127.0;
                if reflected {
                    1.0 - (1.0 - x).powi(17)
                } else {
                    x.powi(17)
                }
            })
            .collect();
        let segment = Segment::new(
            Rational::new(1, 8).unwrap(),
            Clock::Seconds,
            Endpoint::Number(1.0),
            0.0,
        )
        .unwrap()
        .with_progress_table(knots)
        .unwrap();
        let spans = modulation_frame_spans(
            0.0,
            &[EnvelopeSegment::Definite(segment.clone())],
            0.into(),
            1.into(),
            6001,
            48_000,
        )
        .unwrap();
        for (frame, actual) in observe(&spans, 6001).into_iter().enumerate() {
            let expected = segment_progress(frame as f64 / 6000.0, &segment);
            assert!((expected - actual).abs() < 2e-14, "frame {frame}");
        }
    }
}

fn observe(spans: &[FrameSpan], frames: i64) -> Vec<f64> {
    (0..frames)
        .map(|frame| {
            let span = spans
                .iter()
                .rfind(|s| s.first <= frame && frame < s.end)
                .unwrap();
            let progress = span.origin + (frame - span.origin_frame) as f64 / span.duration_frames;
            span.entry + span.delta * curve_progress(progress, span.curve)
        })
        .collect()
}
