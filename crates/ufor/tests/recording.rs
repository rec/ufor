use serde_json::{Value, json};
use ufor::{
    codec::{Format, parse_score, score_text},
    envelfo::PreparationLimits,
    recording::{OutputStream, Stream, stream_outputs},
    score::Score,
};

const REHEARSAL: &str = include_str!("../../../conformance/composition/recordings/rehearsal.toml");
const UNKNOWN_LOSS: &str = include_str!("../../../conformance/unknown-audio-loss.toml");

#[test]
fn derives_recording_ports_from_full_audio_and_routable_events() {
    let mut document = fixture();
    document["body"]["streams"].as_array_mut().unwrap().extend([
        json!({"kind":"events", "name":"smf", "source_id":"keyboard", "event_schema":"midi", "event_kind":"midi"}),
        json!({"kind":"events", "name":"native", "source_id":"controls", "event_schema":"recs_events", "event_kind":"lfo_change", "timebase":"audio"}),
        json!({"kind":"events", "name":"untyped", "source_id":"controls", "event_schema":"recs_events", "timebase":"audio"}),
    ]);
    let limits = PreparationLimits::default();
    let Score::Recording(score) = parse_score(&document.to_string(), Format::Json, limits).unwrap()
    else {
        panic!("expected a recording");
    };
    let outputs = stream_outputs(&score.body().streams);
    assert_eq!(outputs.len(), 2);
    assert_eq!(&outputs[0], &score.outputs()[0]);
    assert_eq!(
        serde_json::to_value(&outputs[1]).unwrap(),
        json!({
            "name":"native", "binding":{"stream":"native"},
            "stream":{"family":"event", "timebase":"audio", "kinds":["lfo_change"]}
        })
    );
    document["outputs"] = serde_json::to_value(&outputs).unwrap();
    assert!(parse_score(&document.to_string(), Format::Json, limits).is_ok());
}

#[test]
fn shared_recordings_keep_native_counts_and_unmeasured_loss() {
    let limits = PreparationLimits::default();
    for (fixture, count, discontinuity) in [
        (REHEARSAL, 480_000, None),
        (UNKNOWN_LOSS, 48_000, Some(24_000)),
    ] {
        let score = parse_score(fixture, Format::Toml, limits).unwrap();
        let Score::Recording(recording) = &score else {
            panic!("expected a recording");
        };
        let Stream::Audio(track) = &recording.body().streams[0] else {
            panic!("expected an audio track");
        };
        assert_eq!(track.end, count);
        assert_eq!(track.fragments[0].count, count);
        assert_eq!(track.fragments[0].asset_start, 0);
        assert_eq!(track.fragments[0].start, 0);
        assert_eq!(
            track.discontinuities.first().and_then(|event| event.frame),
            discontinuity
        );
        for format in [Format::Json, Format::Toml] {
            let text = score_text(&score, format).unwrap();
            assert_eq!(parse_score(&text, format, limits).unwrap(), score);
            if matches!(format, Format::Json) {
                let document: Value = serde_json::from_str(&text).unwrap();
                let stream = &document["body"]["streams"][0];
                assert_eq!(stream["end"], count);
                assert_eq!(stream["fragments"][0]["count"], count);
            }
        }
    }
}

#[test]
fn recording_audio_requires_explicit_coverage_and_exact_variants() {
    let mut recording = fixture();
    let mut alternate = recording["assets"][0].clone();
    alternate["name"] = json!("alternate");
    recording["assets"].as_array_mut().unwrap().push(alternate);
    let track = &mut recording["body"]["streams"][0];
    track["end"] = json!(10);
    track["fragments"] = json!([
        {"asset":"take","start":2,"count":4,"variant_group":"capture"},
        {"asset":"alternate","start":2,"count":4,"variant_group":"capture"}
    ]);
    track["unmapped_fragments"] = json!([{
        "asset":"take","count":5,"journal_range":{"start":6,"end":8}
    }]);
    track["gaps"] = json!([
        {"start":0,"end":2,"reason":"unknown"},
        {"start":8,"end":10,"reason":"short_capture"}
    ]);
    track["discontinuities"] = json!([{},{"frame":8}]);
    let limits = PreparationLimits::default();
    let score = parse_score(&recording.to_string(), Format::Json, limits).unwrap();
    assert_eq!(
        parse_score(
            &score_text(&score, Format::Toml).unwrap(),
            Format::Toml,
            limits
        )
        .unwrap(),
        score
    );

    for (path, value, expected) in [
        (
            "/body/streams/0/fragments/1/count",
            json!(3),
            "overlapping audio fragments",
        ),
        ("/body/streams/0/gaps/0/end", json!(1), "explicit gaps"),
        ("/body/streams/0/gaps/1/start", json!(7), "gap overlaps"),
        (
            "/body/streams/0/discontinuities/1/frame",
            json!(11),
            "discontinuities must be ordered",
        ),
        (
            "/body/streams/0/unmapped_fragments/0/asset",
            json!("missing"),
            "unknown asset",
        ),
    ] {
        let mut invalid = recording.clone();
        *invalid.pointer_mut(path).unwrap() = value;
        let error = parse_score(&invalid.to_string(), Format::Json, limits).unwrap_err();
        assert!(error.to_string().contains(expected), "{error}");
    }
}

#[test]
fn recording_native_event_exports_require_matching_capture_and_port_contracts() {
    let mut recording = fixture();
    recording["body"]["streams"] = json!([{
        "kind":"events", "name":"lfo", "source_id":"controls",
        "event_schema":"recs_events", "event_kind":"lfo_change", "timebase":"audio",
        "fragments":[{"asset":"take","event_count":1,"timing":"recs_events","start":"-2 ticks","end":"1 tick"}]
    }]);
    recording["outputs"] = json!([{
        "name":"lfo", "binding":{"stream":"lfo"}, "stream":{"family":"event","timebase":"audio","kinds":["lfo_change"]}
    }]);
    let limits = PreparationLimits::default();
    let score = parse_score(&recording.to_string(), Format::Json, limits).unwrap();
    let Score::Recording(body) = parse_score(
        &score_text(&score, Format::Toml).unwrap(),
        Format::Toml,
        limits,
    )
    .unwrap() else {
        panic!("expected a recording");
    };
    assert!(matches!(body.outputs()[0].stream, OutputStream::Events(_)));
    let Stream::Events(events) = &body.body().streams[0] else {
        panic!("expected a native event track");
    };
    assert_eq!(
        (events.fragments[0].start, events.fragments[0].end),
        (Some(-2), Some(1))
    );

    for (path, value, expected) in [
        (
            "/body/streams/0/fragments/0/end",
            json!(-2),
            "nonempty extent",
        ),
        (
            "/body/streams/0/fragments/0/end",
            json!("1/2 tick"),
            "exact integer tick",
        ),
        (
            "/body/streams/0/fragments/0/timing",
            json!("smf"),
            "timing disagrees",
        ),
        (
            "/outputs/0/stream/kinds/0",
            json!("osc"),
            "matching native stream contract",
        ),
    ] {
        let mut invalid = recording.clone();
        *invalid.pointer_mut(path).unwrap() = value;
        let error = parse_score(&invalid.to_string(), Format::Json, limits).unwrap_err();
        assert!(error.to_string().contains(expected), "{error}");
    }
}

#[test]
fn recording_counts_records_and_preserves_open_capture_metadata() {
    let mut recording = fixture();
    recording["body"]["state"] = json!("open");
    recording["body"]["journal"] = json!("take");
    recording["body"]["started_at"] = json!("2026-09-04T12:00:00Z");
    recording["body"]["observed_duration_seconds"] = json!("250 ms");
    recording["assets"].as_array_mut().unwrap().push(json!({
        "name":"live","encoding":"float64",
        "location":{"kind":"python_provider","module":"kit","function":"audio","delivery":"buffer","arguments":{"nested":[null]}}
    }));
    let limits = PreparationLimits::default();
    let score = parse_score(&recording.to_string(), Format::Json, limits).unwrap();
    assert_eq!(
        parse_score(
            &score_text(&score, Format::Json).unwrap(),
            Format::Json,
            limits
        )
        .unwrap(),
        score
    );
    assert!(
        score_text(&score, Format::Toml)
            .unwrap_err()
            .to_string()
            .contains("null provider arguments")
    );
    let tight = PreparationLimits::new(5).unwrap();
    assert!(
        parse_score(&recording.to_string(), Format::Json, tight)
            .unwrap_err()
            .to_string()
            .contains("recording records")
    );
    recording["body"]["state"] = json!("sealed");
    recording["body"]["ended_at"] = json!("2026-09-04T12:00:01Z");
    assert!(
        parse_score(&recording.to_string(), Format::Json, limits)
            .unwrap_err()
            .to_string()
            .contains("finite assets")
    );
}

#[test]
fn audio_exports_and_clock_observations_use_declared_native_coordinates() {
    let mut recording = fixture();
    recording["outputs"][0]["binding"]["channels"] = json!([1]);
    recording["outputs"][0]["stream"]["channels"] = json!(["right"]);
    recording["body"]["clock_observations"] = json!([{
        "source":{"timebase":"audio","tick":"-2 ticks"},
        "session":{"timebase":"audio","tick":0},
        "uncertainty_ticks":"3 ticks / 3", "timing_source":"device"
    }]);
    let limits = PreparationLimits::default();
    let score = parse_score(&recording.to_string(), Format::Json, limits).unwrap();
    let Score::Recording(recording_score) = &score else {
        panic!("expected a recording");
    };
    let observation = &recording_score.body().clock_observations[0];
    assert_eq!(observation.source.tick, -2);
    assert_eq!(observation.uncertainty_ticks, Some(1));
    assert_eq!(
        parse_score(
            &score_text(&score, Format::Toml).unwrap(),
            Format::Toml,
            limits
        )
        .unwrap(),
        score
    );
    for (path, value, expected) in [
        (
            "/outputs/0/binding/channels",
            json!([2]),
            "exceeds stream width",
        ),
        (
            "/outputs/0/binding/channels",
            json!([0, 2]),
            "must be consecutive",
        ),
        (
            "/body/clock_observations/0/source/timebase",
            json!("other"),
            "clock observation references an unknown timebase",
        ),
        (
            "/body/clock_observations/0/uncertainty_ticks",
            json!("-1 tick"),
            "count must be a nonnegative integer",
        ),
        (
            "/body/streams/0/fragments/0/count",
            json!("1/2 frame"),
            "frame must be a nonnegative integer",
        ),
    ] {
        let mut invalid = recording.clone();
        *invalid.pointer_mut(path).unwrap() = value;
        let error = parse_score(&invalid.to_string(), Format::Json, limits).unwrap_err();
        assert!(error.to_string().contains(expected), "{error}");
    }
}

fn fixture() -> Value {
    let value: toml::Value = toml::from_str(REHEARSAL).unwrap();
    serde_json::to_value(value).unwrap()
}
