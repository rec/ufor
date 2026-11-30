use serde::Deserialize;
use serde_json::Value;
use ufor::codec::{Format, curve_text, parse_curve, parse_generator};
use ufor::control::tempo::TempoMap;
use ufor::envelfo::{Body, PreparationLimits};
use ufor::envelope::{
    FrameAnchor, ResolvedPhase, curve_progress, frame_spans, modulation_frame_spans,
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
fn reverse_spans_keep_exact_boundaries_and_zero_duration_jumps() {
    let generator = parse_generator(
        r#"{"kind":"envelope","segments":[{"duration":"0 s","to":0.125},{"duration":"1/4 s","to":0.5},{"duration":"0 s","to":0.75},{"duration":"1/4 s","to":1}]}"#,
        Format::Json,
        PreparationLimits::default(),
    )
    .unwrap();
    let Body::Envelope(envelope) = generator.body() else {
        panic!("expected Envelope");
    };
    let spans = frame_spans(
        0.0,
        envelope.segments(),
        Rational::new(1, 2).unwrap(),
        (-1).into(),
        7,
        8,
        true,
    )
    .unwrap();
    let samples: Vec<f64> = (0..7)
        .map(|frame| {
            let span = spans
                .iter()
                .rfind(|s| s.first <= frame && frame < s.end)
                .unwrap();
            let progress = span.origin + (frame - span.origin_frame) as f64 / span.duration_frames;
            span.entry + span.delta * curve_progress(progress, span.curve)
        })
        .collect();
    assert_eq!(samples, [0.0, 0.875, 0.75, 0.3125, 0.125, 0.125, 0.125]);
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
