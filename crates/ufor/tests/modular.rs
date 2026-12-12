use serde_json::{Value, json};
use ufor::codec::{Format, parse_score, score_text};
use ufor::envelfo::PreparationLimits;
use ufor::events::PerformanceEvent;
use ufor::modular::{Input, Module};
use ufor::score::Score;
use ufor::synth::{VoiceSource, trace};

fn fixture() -> Value {
    serde_json::from_str(include_str!("../../../conformance/modular.json")).unwrap()
}

fn round_trip(value: &Value) -> Score {
    let limits = PreparationLimits::default();
    let score = parse_score(&value.to_string(), Format::Json, limits).unwrap();
    for format in [Format::Json, Format::Toml] {
        let text = score_text(&score, format).unwrap();
        assert_eq!(parse_score(&text, format, limits).unwrap(), score);
    }
    score
}

#[test]
fn subdivisions_round_from_the_original_edge() {
    let data = fixture();
    let clock: Module = serde_json::from_value(data["clock"].clone()).unwrap();
    for (i, frame) in data["edges"].as_array().unwrap().iter().enumerate() {
        assert_eq!(
            clock.operation.edge_frame(i as i64).unwrap(),
            frame.as_i64().unwrap()
        );
    }
}

#[test]
fn voice_schedule_survives_start_and_interchange() {
    let data = fixture();
    let mut score = data["voice"].clone();
    let events: Vec<PerformanceEvent> = serde_json::from_value(data["events"].clone()).unwrap();
    for (fields, order) in [
        (json!({}), data["voice_order"].clone()),
        (
            json!({"modular":data["feedback"]}),
            data["feedback_order"].clone(),
        ),
        (data["stepped"].clone(), json!((0..20).collect::<Vec<_>>())),
        (
            json!({"modular":data["synthesis"]}),
            json!((0..13).collect::<Vec<_>>()),
        ),
    ] {
        score["body"]["voices"][0]
            .as_object_mut()
            .unwrap()
            .extend(fields.as_object().unwrap().clone());
        let Score::SynthInstrument(instrument) = round_trip(&score) else {
            panic!()
        };
        let prepared = trace::prepare(instrument.body(), &events, 1, None).unwrap();
        let patch = prepared
            .actions
            .iter()
            .find_map(|a| {
                if let trace::Action::VoiceStart {
                    settings, pitch_hz, ..
                } = &a.action
                {
                    assert_eq!(*pitch_hz, Some(440.0));
                    if let VoiceSource::Modular { modular } = settings.source() {
                        return Some(modular);
                    }
                }
                None
            })
            .unwrap();
        let schedule = patch.prepare(Some(48000)).unwrap();
        assert_eq!(json!(schedule.order), order);
        if fields["modular"] == data["synthesis"] {
            assert_eq!(schedule.inputs[2]["position"], Input::Constant(0.25));
            assert_eq!(schedule.inputs[11]["density_hz"], Input::Constant(20.0));
            assert!(patch.prepare(Some(768001)).is_err());
        }
        if !schedule.delays.is_empty() {
            assert_eq!(schedule.delays, [2]);
            assert_eq!(schedule.inputs[2]["input"], Input::Module(4));
            assert_eq!(json!(schedule.outputs), json!({"mono":4}));
        }
    }
}

#[test]
fn spectral_morph_accepts_banks_of_different_lengths() {
    let mut score = fixture()["stream"].take();
    let frame = [1.0, 220.0, -0.5].repeat(513);
    score["body"]["modules"][1] = json!({
        "name":"carrier", "kind":"spectral", "reference_hz":220, "frequency_hz":440,
        "source_rate":48000, "frames":[frame], "morph_frames":[frame,frame]
    });
    round_trip(&score);
    score["body"]["modules"][1]["frames"][0][0] = json!(-1);
    assert!(
        parse_score(
            &score.to_string(),
            Format::Json,
            PreparationLimits::default()
        )
        .is_err()
    );
}

#[test]
fn invalid_voice_cables_and_sources() {
    let data = fixture();
    let mut score = data["voice"].clone();
    for module in data["invalid_modules"].as_array().unwrap() {
        score["body"]["voices"][0]["modular"]["modules"][2] = module.clone();
        assert!(
            parse_score(
                &score.to_string(),
                Format::Json,
                PreparationLimits::default()
            )
            .is_err(),
            "{module}"
        );
    }
}

#[test]
fn stream_rejects_voice_sources_and_unknown_ports() {
    let data = fixture();
    let mut score = data["stream"].clone();
    score["body"]["controls"] = json!({"gain":{}});
    for module in data["invalid_stream_modules"].as_array().unwrap() {
        score["body"]["modules"][0] = module.clone();
        assert!(
            parse_score(
                &score.to_string(),
                Format::Json,
                PreparationLimits::default()
            )
            .is_err(),
            "{module}"
        );
    }
}

#[test]
fn continuous_schedule_and_simultaneous_delays() {
    let mut data = fixture();
    let mut score = data["stream"].take();
    let Score::Modular(stream) = round_trip(&score) else {
        panic!()
    };
    let patch = &stream.body.patch;
    assert_eq!(
        json!(stream.body.prepare_offline(48000).unwrap().outputs),
        json!({"main":4,"monitor":0})
    );
    assert!(patch.prepare(Some(440)).is_err());
    score["body"].as_object_mut().unwrap().remove("end_frame");
    let Score::Modular(live) = round_trip(&score) else {
        panic!()
    };
    assert!(live.body.prepare_offline(48000).is_err());
    assert!(
        parse_score(
            &score.to_string(),
            Format::Json,
            PreparationLimits::new(3).unwrap()
        )
        .is_err()
    );
    let modules = data["coupled"].as_array_mut().unwrap();
    for _ in 0..2 {
        score["body"]["modules"] = json!(modules);
        score["body"]["outputs"] = json!({"main":"first"});
        let Score::Modular(stream) = round_trip(&score) else {
            panic!()
        };
        let schedule = stream.body.patch.prepare(Some(48000)).unwrap();
        assert_eq!(schedule.delays, [0, 1]);
        assert!(schedule.order.is_empty());
        assert_eq!(schedule.inputs[0]["input"], Input::Module(1));
        assert_eq!(schedule.inputs[1]["input"], Input::Module(0));
        modules.reverse();
    }
}
