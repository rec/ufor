use serde_json::{Value, json};
use std::collections::BTreeMap;
use ufor::{
    arrangement::{PartScore, PortStream},
    codec::{Format, parse_score, score_text},
    envelfo::PreparationLimits,
    error::Error,
    events::Action,
    identifier::Identifier,
    interface::ParameterValue,
    score::Score,
    time::{Rate, TickRange},
};

const CONCERT: &str = include_str!("../../../conformance/composition/concert.toml");
const DRUMS: &str = include_str!("../../../conformance/composition/mixes/drums.toml");
const REHEARSAL: &str = include_str!("../../../conformance/composition/recordings/rehearsal.toml");
const NOTES: &str = include_str!("../../../conformance/composition/sequences/piano.toml");
const PIANO: &str = include_str!("../../../conformance/composition/instruments/piano.toml");

#[test]
fn sidechain_precedes_its_consumer_and_rejects_feedback() {
    let text = include_str!("../../../conformance/composition/sidechain.toml");
    let read = |s: &str| parse_score(s, Format::Toml, PreparationLimits::default());
    let score = read(text).unwrap();
    let Score::Arrangement(ref song) = score else {
        panic!()
    };
    assert_eq!(
        song.body()
            .mix_order()
            .iter()
            .map(Identifier::as_str)
            .collect::<Vec<_>>(),
        ["kick", "bass", "master"]
    );
    assert_eq!(
        read(&score_text(&score, Format::Toml).unwrap()).unwrap(),
        score
    );
    assert!(read(&text.replace("instrument = \"kick\"", "instrument = \"master\"")).is_err());
    assert!(read(&text.replace("start = 0", "start = 48000")).is_err());
}

#[test]
fn performance_trace_follows_forwarded_inputs_and_orders_native_clocks() {
    let limits = PreparationLimits::default();
    let piano = parse_score(PIANO, Format::Toml, limits).unwrap();
    let notes = parse_score(NOTES, Format::Toml, limits).unwrap();
    let mut faster = toml_json(PIANO);
    faster["timebases"].as_array_mut().unwrap().extend([
        json!({"name":"fast", "rate":{"numerator":96000}}),
        json!({"name":"unused", "rate":{"numerator":30000,"denominator":1001}}),
    ]);
    faster["inputs"][0]["stream"]["timebase"] = json!("fast");
    let wrapper = json!({
        "kind":"arrangement","name":"wrapper","title":"Wrapped piano",
        "timebases":[{"name":"output","rate":{"numerator":48000}}],
        "inputs":[{
            "name":"incoming",
            "stream":{"family":"event","timebase":"output","kinds":["trigger","release"]},
            "binding":{"part":"inside","input":"performance"}
        }],
        "outputs":[{
            "name":"audio","stream":faster["outputs"][0]["stream"],
            "binding":{"part":"inside","output":"audio"}
        }],
        "body":{"timebase":"output","parts":[{"name":"inside","score":faster}]}
    });
    let mut concert = fixture();
    concert["body"]["parts"] = json!([
        {"name":"notes","score":{"path":"notes.toml"}},
        {"name":"piano","score":{"path":"piano.toml"}},
        {"name":"wrapped","score":wrapper}
    ]);
    concert["body"]["clips"] = json!([concert["body"]["clips"][2].clone(), {
        "name":"wrapped","source":{"part":"wrapped","output":"audio"},
        "track":"mix","source_start":0,"source_end":480000,"timeline_start":0
    }]);
    concert["body"]["connections"]
        .as_array_mut()
        .unwrap()
        .push(json!({
            "source":{"part":"notes","output":"performance"},
            "destination":{"part":"wrapped","input":"incoming"}
        }));
    let Score::Arrangement(concert) =
        parse_score(&concert.to_string(), Format::Json, limits).unwrap()
    else {
        panic!("expected an arrangement");
    };
    let graph = concert
        .resolve_streams("concert.toml", limits, |_, reference| {
            match reference.path() {
                Some("piano.toml") => Ok(("piano.toml", &piano)),
                Some("notes.toml") => Ok(("notes.toml", &notes)),
                _ => Err(Error::Invalid("missing reference".into())),
            }
        })
        .unwrap();
    let id = |name: &str| Identifier::new(name.into()).unwrap();
    let wrapped = [id("wrapped")];
    let inside = [id("wrapped"), id("inside")];
    let outward_input = graph.input(&wrapped, &id("incoming")).unwrap();
    let native_input = graph.input(&inside, &id("performance")).unwrap();
    assert_eq!(outward_input.rate, Rate::new(48000, 1).unwrap());
    assert_eq!(native_input.rate, Rate::new(96000, 1).unwrap());
    assert!(
        matches!(native_input.stream, PortStream::Event(stream) if stream.timebase == id("fast"))
    );
    let audio = graph.output(&inside, &id("audio")).unwrap();
    assert!(matches!(audio.stream, PortStream::Audio(stream) if stream.channels.len() == 2));
    assert_eq!(
        graph.timebase(&inside, &id("unused")).unwrap().rate(),
        Rate::new(30000, 1001).unwrap()
    );
    assert!(graph.input(&wrapped, &id("performance")).is_err());
    assert!(graph.output(&[id("missing")], &id("audio")).is_err());
    assert!(graph.timebase(&wrapped, &id("unused")).is_err());
    let range = |start, end| TickRange::new(start, end).unwrap();
    let deliveries = graph.performance_trace(range(48, 480_000), None).unwrap();
    let positions: Vec<_> = deliveries
        .iter()
        .map(|delivery| {
            (
                delivery.part.as_str(),
                delivery.input.as_str(),
                delivery.event.tick,
            )
        })
        .collect();
    assert_eq!(
        positions,
        [
            ("root/piano", "performance", 0),
            ("root/wrapped/inside", "performance", 0),
            ("root/piano", "performance", 432_000),
            ("root/wrapped/inside", "performance", 864_000),
        ]
    );
    assert!(matches!(
        deliveries[0].event.payload.action(),
        Action::Trigger {
            pitch_hz: Some(440.0),
            ..
        }
    ));
    assert_eq!(
        graph.performance_trace(range(48, 432_000), None).unwrap(),
        deliveries[..2]
    );

    let Score::Arrangement(wrapper) =
        parse_score(&wrapper.to_string(), Format::Json, limits).unwrap()
    else {
        panic!("expected an arrangement");
    };
    let graph = wrapper
        .resolve_streams("wrapper.toml", limits, |_, _| {
            panic!("instrument score is inline")
        })
        .unwrap();
    assert!(
        graph
            .performance_trace(range(0, 48_000), None)
            .unwrap_err()
            .to_string()
            .contains("supplied root input events")
    );
}

#[test]
fn arrangement_configures_exported_parameters_and_validates_automation_endpoints() {
    let limits = PreparationLimits::default();
    let piano = toml_json(PIANO);
    let notes = parse_score(NOTES, Format::Toml, limits).unwrap();
    let mut mix = fixture();
    mix["destinations"] = json!([]);
    mix["body"]["clips"] = json!([mix["body"]["clips"][2].clone()]);
    mix["body"]["parts"] = json!([
        {"name":"notes", "score":{"path":"notes.toml"}},
        {"name":"piano", "score":piano, "parameters":{"level_db":"-6 dB"}},
        {"name":"fade", "score":{"path":"fade.toml"}}
    ]);
    mix["body"]["control_clips"] = json!([{
        "name":"fade","source":{"part":"fade","output":"control"},
        "source_start":0,"source_end":2000,"timeline_start":0
    }]);
    mix["parameters"] = json!([{
        "name":"level", "binding":{"name":"piano","parameter":"level_db"}, "minimum":"-12 dB"
    }]);
    let outer = |mix: &Value| {
        json!({
            "kind":"arrangement", "name":"outer", "title":"Outer mix",
            "timebases":[{"name":"outer","rate":{"numerator":48000}}],
            "parameters":[{"name":"volume","binding":{"name":"nested","parameter":"level"}, "maximum":"0 dB"}],
            "body":{"timebase":"outer","parts":[{"name":"nested", "score":mix}]}
        })
    };
    let mut fade = toml_json(include_str!("../../../examples/automation/gain.toml"));
    fade["body"]["target"] = json!({"kind":"clip","name":"piano"});
    let parse = |value: &Value| parse_score(&value.to_string(), Format::Json, limits).unwrap();
    let resolve = |_: &str, reference: &ufor::envelfo::ScoreReference| match reference.path() {
        Some("notes.toml") => Ok(("notes.toml", &notes)),
        _ => Err(Error::Invalid("missing reference".into())),
    };
    let score = parse(&outer(&mix));
    let Score::Arrangement(score) = &score else {
        panic!("expected an arrangement");
    };
    let level = Identifier::new("volume".into()).unwrap();
    let internal_level = Identifier::new("level_db".into()).unwrap();
    let valid_fade = parse(&fade);
    let prepared = score
        .resolve_streams("outer.toml", limits, |origin, reference| {
            if reference.path() == Some("fade.toml") {
                Ok(("fade.toml", &valid_fade))
            } else {
                resolve(origin, reference)
            }
        })
        .unwrap();
    let contract = prepared.parameter_contract(&[], &level).unwrap();
    let id = |name: &str| Identifier::new(name.into()).unwrap();
    let control = prepared
        .output(&[id("nested"), id("fade")], &id("control"))
        .unwrap();
    assert!(
        matches!(control.stream, PortStream::Control(stream) if stream.timebase == id("milliseconds"))
    );
    assert_eq!(
        (contract.minimum, contract.default, contract.maximum),
        (-12.0, -6.0, 0.0)
    );
    let defaults = prepared.configure_parameters(&BTreeMap::new()).unwrap();
    assert_eq!(defaults["root/nested/piano"][&internal_level], -6.0);
    let values = prepared
        .configure_parameters(&BTreeMap::from([(
            level.clone(),
            ParameterValue::Text("-3 dB".into()),
        )]))
        .unwrap();
    assert_eq!(values["root/nested/piano"][&internal_level], -3.0);
    assert!(
        prepared
            .configure_parameters(&BTreeMap::from([(level, ParameterValue::Number(1.0))]))
            .is_err()
    );

    fade["body"]["curves"].as_array_mut().unwrap().push(json!({
        "name":"offset","unit":"ratio","operation":"add","at":1000,"initial":0.0,
        "segments":[{"duration":2000,"to":-3.0}]
    }));
    let invalid_fade = parse(&fade);
    let error = score
        .resolve_streams("outer.toml", limits, |origin, reference| {
            if reference.path() == Some("fade.toml") {
                Ok(("fade.toml", &invalid_fade))
            } else {
                resolve(origin, reference)
            }
        })
        .err()
        .expect("out of range endpoint must fail");
    assert!(
        error
            .to_string()
            .contains("outside the automation quantity's domain")
    );
}

#[test]
fn forwarded_event_windows_use_exact_native_ticks() {
    let limits = PreparationLimits::default();
    let notes = parse_score(NOTES, Format::Toml, limits).unwrap();
    let arrangement = json!({
        "kind":"arrangement", "name":"forwarded", "title":"Forwarded notes",
        "timebases":[{"name":"export","rate":{"numerator":96000}}],
        "outputs":[{
            "name":"performance",
            "stream":{"family":"event","timebase":"export","kinds":["trigger","release"]},
            "binding":{"part":"sequence","output":"performance"}
        }],
        "body":{"timebase":"export","parts":[{
            "name":"sequence","score":{"path":"sequences/piano.toml"}
        }]}
    });
    let Score::Arrangement(arrangement) =
        parse_score(&arrangement.to_string(), Format::Json, limits).unwrap()
    else {
        panic!("expected an arrangement");
    };
    let graph = arrangement
        .resolve_streams("forwarded.toml", limits, |_, _| Ok(("notes.toml", &notes)))
        .unwrap();
    let range = |start, end| TickRange::new(start, end).unwrap();
    let windows = graph.evaluation_windows(range(20, 40), None).unwrap();
    let port = Identifier::new("performance".into()).unwrap();
    assert_eq!(
        windows[&("root/sequence".into(), port.clone())],
        range(10, 20)
    );
    let sequence = [Identifier::new("sequence".into()).unwrap()];
    assert_eq!(
        graph.output(&[], &port).unwrap().rate,
        Rate::new(96000, 1).unwrap()
    );
    assert_eq!(
        graph.output(&sequence, &port).unwrap().rate,
        Rate::new(48000, 1).unwrap()
    );
    assert_eq!(graph.extent(&sequence, &port).unwrap(), (0, Some(480_000)));
    assert_eq!(graph.extent(&[], &port).unwrap(), (0, Some(960_000)));
    let native = graph.events(&sequence, &port).unwrap().unwrap();
    let forwarded = graph.events(&[], &port).unwrap().unwrap();
    assert!(!native.is_empty());
    assert_eq!(native.len(), forwarded.len());
    for (event, delivered) in native.iter().zip(forwarded) {
        assert_eq!(delivered.tick, 2 * event.tick);
        assert_eq!(delivered.ordinal, event.ordinal);
        assert_eq!(delivered.payload, event.payload);
    }
    assert!(
        graph
            .evaluation_windows(range(21, 40), None)
            .unwrap_err()
            .to_string()
            .contains("exact integer tick")
    );
    assert!(
        graph
            .evaluation_windows(range(20, 960_001), None)
            .unwrap_err()
            .to_string()
            .contains("exceeds output extent")
    );
}

#[test]
fn arrangement_windows_follow_nested_buses_clips_and_control_history() {
    let limits = PreparationLimits::default();
    let drums = parse_score(DRUMS, Format::Toml, limits).unwrap();
    let rehearsal = parse_score(REHEARSAL, Format::Toml, limits).unwrap();
    let piano = parse_score(PIANO, Format::Toml, limits).unwrap();
    let notes = parse_score(NOTES, Format::Toml, limits).unwrap();
    let mut fade = toml_json(include_str!("../../../examples/automation/gain.toml"));
    fade["body"]["target"] = json!({"kind":"clip","name":"rehearsal"});
    let fade = parse_score(&fade.to_string(), Format::Json, limits).unwrap();
    let control: Value =
        serde_json::from_str(include_str!("../../../conformance/control-clips.json")).unwrap();
    let mut concert = fixture();
    let stereo = concert["body"]["tracks"][0]["stream"].clone();
    concert["body"]["buses"] = json!([
        {"name":"bus", "stream":stereo}, {"name":"master", "stream":stereo}
    ]);
    concert["body"]["routes"] = json!([
        {"source":"mix","destination":"bus"}, {"source":"bus","destination":"master"}
    ]);
    concert["outputs"][0]["binding"] = json!({"bus":"master","end":576000});
    concert["body"]["clips"][0]["timeline_start"] = json!(4800);
    concert["body"]["clips"][1]["source_start"] = json!(4800);
    concert["body"]["clips"][2]["source_end"] = json!(576000);
    concert["body"]["parts"]
        .as_array_mut()
        .unwrap()
        .push(json!({
            "name":"fade","score":{"path":"fade.toml"}
        }));
    concert["body"]["control_clips"] = json!([{
        "name":"fade","source":{"part":"fade","output":"control"},
        "source_start":control["source_interval"][0],
        "source_end":control["source_interval"][1],
        "timeline_start":control["timeline_start"]
    }]);
    concert["outputs"].as_array_mut().unwrap().push(json!({
        "name":"empty","stream":stereo,"binding":{"bus":"master","start":575999}
    }));
    let Score::Arrangement(concert) =
        parse_score(&concert.to_string(), Format::Json, limits).unwrap()
    else {
        panic!("expected an arrangement");
    };
    let resolved = concert
        .resolve_streams("concert.toml", limits, |origin, reference| {
            match (origin, reference.path()) {
                ("concert.toml", Some("mixes/drums.toml")) => Ok(("mixes/drums.toml", &drums)),
                ("concert.toml", Some("recordings/rehearsal.toml"))
                | ("mixes/drums.toml", Some("../recordings/rehearsal.toml")) => {
                    Ok(("recordings/rehearsal.toml", &rehearsal))
                }
                ("concert.toml", Some("sequences/piano.toml")) => {
                    Ok(("sequences/piano.toml", &notes))
                }
                ("concert.toml", Some("instruments/piano.toml")) => {
                    Ok(("instruments/piano.toml", &piano))
                }
                ("concert.toml", Some("fade.toml")) => Ok(("fade.toml", &fade)),
                _ => Err(Error::Invalid("missing reference".into())),
            }
        })
        .unwrap();
    let main = Identifier::new("main".into()).unwrap();
    assert_eq!(resolved.extent(&[], &main).unwrap(), (0, Some(576_000)));
    assert_eq!(resolved.events(&[], &main).unwrap(), None);
    let select = Some(std::slice::from_ref(&main));
    let range = |start, end| TickRange::new(start, end).unwrap();
    let short = range(48, control["requested_timeline"][1].as_i64().unwrap());
    let windows = resolved.evaluation_windows(short, select).unwrap();
    let key = |path: &str, name: &str| (path.to_owned(), Identifier::new(name.to_owned()).unwrap());
    assert_eq!(windows[&key("root", "main")], short);
    assert_eq!(windows[&key("root/rehearsal", "desk")], range(0, 91_200));
    assert_eq!(
        windows[&key("root/drums/take", "desk")],
        range(4_848, 100_800)
    );
    let [start, end]: [i64; 2] =
        serde_json::from_value(control["requested_source"].clone()).unwrap();
    assert_eq!(windows[&key("root/fade", "control")], range(start, end));
    let long = resolved
        .evaluation_windows(range(0, 576_000), select)
        .unwrap();
    assert_eq!(long[&key("root/piano", "audio")], range(0, 576_000));
    let (render, _) = resolved
        .render_inputs(
            range(48_000, 96_000),
            range(0, 96_256),
            std::slice::from_ref(&main),
        )
        .unwrap();
    assert_eq!(render[&key("root", "main")], range(48_000, 96_000));
    assert_eq!(render[&key("root/piano", "audio")], range(0, 96_256));
    assert_eq!(long[&key("root/rehearsal", "desk")], range(0, 480_000));
    assert!(
        resolved
            .evaluation_windows(short, None)
            .unwrap_err()
            .to_string()
            .contains("exceeds output extent")
    );
    assert!(
        resolved
            .evaluation_windows(range(0, 49), select)
            .unwrap_err()
            .to_string()
            .contains("exact integer tick")
    );
}

#[test]
fn resolved_concert_checks_nested_sources_and_performance_clocks() {
    let limits = PreparationLimits::default();
    let drums = parse_score(DRUMS, Format::Toml, limits).unwrap();
    let rehearsal = parse_score(REHEARSAL, Format::Toml, limits).unwrap();
    let piano = parse_score(PIANO, Format::Toml, limits).unwrap();
    let mut notes: Value =
        serde_json::to_value(toml::from_str::<toml::Value>(NOTES).unwrap()).unwrap();
    notes["timebases"][0]["rate"]["numerator"] = json!(96_000);
    let check = |document: &Value, notes: &Value| {
        let notes = parse_score(&notes.to_string(), Format::Json, limits).unwrap();
        let Score::Arrangement(concert) =
            parse_score(&document.to_string(), Format::Json, limits).unwrap()
        else {
            panic!("expected an arrangement");
        };
        concert.validate_resolved_streams("concert.toml", limits, |origin, reference| {
            match (origin, reference.path()) {
                ("concert.toml", Some("mixes/drums.toml")) => Ok(("mixes/drums.toml", &drums)),
                ("concert.toml", Some("recordings/rehearsal.toml"))
                | ("mixes/drums.toml", Some("../recordings/rehearsal.toml")) => {
                    Ok(("recordings/rehearsal.toml", &rehearsal))
                }
                ("concert.toml", Some("sequences/piano.toml")) => {
                    Ok(("sequences/piano.toml", &notes))
                }
                ("concert.toml", Some("instruments/piano.toml")) => {
                    Ok(("instruments/piano.toml", &piano))
                }
                _ => Err(Error::Invalid("missing reference".into())),
            }
        })
    };
    let mut concert = fixture();
    check(&concert, &notes).unwrap();

    let mut forwarded = concert.clone();
    forwarded["body"]["parts"][2]["score"] = json!({
        "kind":"arrangement", "name":"forwarded", "title":"Forwarded notes",
        "timebases":[{"name":"export","rate":{"numerator":48000}}],
        "outputs":[{
            "name":"performance",
            "stream":{"family":"event","timebase":"export","kinds":["trigger","release"]},
            "binding":{"part":"sequence","output":"performance"}
        }],
        "body":{"timebase":"export","parts":[{
            "name":"sequence","score":{"path":"sequences/piano.toml"}
        }]}
    });
    check(&forwarded, &notes).unwrap();
    forwarded["body"]["parts"][2]["score"]["outputs"][0]["stream"]["kinds"] = json!(["trigger"]);
    assert!(
        check(&forwarded, &notes)
            .unwrap_err()
            .to_string()
            .contains("incompatible stream contracts")
    );

    notes["body"]["events"][1]["tick"] = json!(432_001);
    assert!(
        check(&concert, &notes)
            .unwrap_err()
            .to_string()
            .contains("exact integer tick")
    );
    notes["body"]["events"][1]["tick"] = json!(432_000);
    notes["body"]["events"][0]["pitch_hz"] = Value::Null;
    assert!(
        check(&concert, &notes)
            .unwrap_err()
            .to_string()
            .contains("requires pitch_hz")
    );
    notes["body"]["events"][0]["pitch_hz"] = json!(440.0);
    notes["body"]["events"][0]["controls"] = json!({"missing":0.5});
    assert!(
        check(&concert, &notes)
            .unwrap_err()
            .to_string()
            .contains("Unknown control")
    );
    notes["body"]["events"][0]["controls"] = json!({});
    concert["body"]["clips"][0]["source_end"] = json!(480_001);
    assert!(
        check(&concert, &notes)
            .unwrap_err()
            .to_string()
            .contains("exceeds source extent")
    );
    concert["body"]["clips"][0]["source_end"] = json!(480_000);
    concert["body"]["connections"] = json!([]);
    assert!(
        check(&concert, &notes)
            .unwrap_err()
            .to_string()
            .contains("required input is not supplied")
    );
}

#[test]
fn resolved_arrangement_rejects_reference_cycles_and_exhausted_budgets() {
    let limits = PreparationLimits::default();
    let score = parse_score(CONCERT, Format::Toml, limits).unwrap();
    let Score::Arrangement(concert) = &score else {
        panic!("expected an arrangement");
    };
    let cycle =
        concert.validate_resolved_streams("concert", limits, |_, _| Ok(("concert", &score)));
    assert!(
        cycle
            .unwrap_err()
            .to_string()
            .contains("score reference cycle")
    );
    let limited =
        concert.validate_resolved_streams("concert", PreparationLimits::new(1).unwrap(), |_, _| {
            panic!("the part count already exceeds the budget")
        });
    assert!(matches!(
        limited,
        Err(Error::Limit("resolved arrangement parts"))
    ));
}

#[test]
fn shared_arrangement_scores_round_trip_public_contracts_and_references() {
    let limits = PreparationLimits::default();
    for fixture in [CONCERT, DRUMS] {
        let score = parse_score(fixture, Format::Toml, limits).unwrap();
        let Score::Arrangement(arrangement) = &score else {
            panic!("expected an arrangement");
        };
        assert_eq!(arrangement.timebase().rate().integer_hz(), Some(48_000));
        assert!(
            arrangement
                .body()
                .parts
                .iter()
                .all(|part| matches!(part.score, PartScore::Reference(_)))
        );
        assert_eq!(arrangement.body().clips[0].source_end, 480_000);
        assert_eq!(
            parse_score(&toml_json(fixture).to_string(), Format::Json, limits).unwrap(),
            score
        );
        let json: Value = serde_json::from_str(&score_text(&score, Format::Json).unwrap()).unwrap();
        assert_eq!(json["body"]["clips"][0]["source_end"], 480_000);
        for format in [Format::Json, Format::Toml] {
            let text = score_text(&score, format).unwrap();
            assert_eq!(parse_score(&text, format, limits).unwrap(), score);
        }
    }
}

#[test]
fn arrangement_checks_declared_bus_order_and_rejects_invalid_routing() {
    let mut concert = fixture();
    let layout = concert["body"]["tracks"][0]["stream"].clone();
    concert["body"]["buses"] = json!([
        {"name":"master","stream":layout},
        {"name":"bus","stream":layout},
        {"name":"aux","stream":layout}
    ]);
    concert["body"]["routes"] = json!([
        {"source":"mix","destination":"bus"},
        {"source":"bus","destination":"master"}
    ]);
    let limits = PreparationLimits::default();
    let Score::Arrangement(score) =
        parse_score(&concert.to_string(), Format::Json, limits).unwrap()
    else {
        panic!("expected an arrangement");
    };
    let names: Vec<_> = score
        .body()
        .bus_order()
        .iter()
        .map(|name| name.as_str())
        .collect();
    assert_eq!(names, ["bus", "aux", "master"]);

    let mut invalid = concert.clone();
    invalid["body"]["routes"][0]["source"] = json!("master");
    assert_error(&invalid, "routing cycle");
    invalid = concert.clone();
    invalid["body"]["buses"][0]["stream"]["channels"] = json!(["mono"]);
    assert_error(&invalid, "route channel layouts and timebases must match");
    invalid = concert;
    invalid["outputs"][0]["binding"] = json!({"bus":"missing"});
    assert_error(&invalid, "mix export requires a matching output contract");
}

#[test]
fn arrangement_validates_part_connections_and_forwarded_inputs() {
    let mut concert = fixture();
    concert["inputs"] = json!([{
        "name":"play", "binding":{"part":"piano","input":"performance"},
        "stream":{"family":"event","timebase":"audio","kinds":["trigger"]}
    }]);
    assert_error(&concert, "duplicate input binding");
    concert["inputs"] = json!([]);
    concert["body"]["connections"].as_array_mut().unwrap().push(json!({
        "source":{"part":"piano","output":"notes"}, "destination":{"part":"notes","input":"commands"}
    }));
    assert_error(&concert, "connection cycle");
    concert["body"]["connections"].as_array_mut().unwrap().pop();
    concert["body"]["control_clips"] = json!([{
        "name":"fade","source":{"part":"absent","output":"automation"},"source_start":-3,"source_end":1,"timeline_start":0
    }]);
    assert_error(&concert, "control clip references an unknown source part");
}

#[test]
fn inline_sampler_play_counts_keep_their_json_lexemes_inside_arrangements() {
    let mut concert = fixture();
    let mut instrument: Value =
        serde_json::from_str(include_str!("../../../conformance/instrument.json")).unwrap();
    instrument["body"]["slots"][0]["playback"] =
        json!({"mode":"one_shot","play_count":"wide-count"});
    concert["body"]["parts"][3]["score"] = instrument;
    let limits = PreparationLimits::default();
    let text = concert
        .to_string()
        .replace("\"wide-count\"", "18446744073709551616");
    let score = parse_score(&text, Format::Json, limits).unwrap();
    let restored = score_text(&score, Format::Json).unwrap();
    assert!(restored.contains("18446744073709551616"));
    assert!(parse_score(&restored, Format::Json, limits).is_ok());
    assert!(
        score_text(&score, Format::Toml)
            .unwrap_err()
            .to_string()
            .contains("use JSON")
    );
    let ordinary = text.replace("18446744073709551616", "7");
    let score = parse_score(&ordinary, Format::Json, limits).unwrap();
    let toml = score_text(&score, Format::Toml).unwrap();
    let Score::Arrangement(restored) = parse_score(&toml, Format::Toml, limits).unwrap() else {
        panic!("expected an arrangement");
    };
    let PartScore::Inline(child) = &restored.body().parts[3].score else {
        panic!("expected an inline sampler");
    };
    let Score::Instrument(sampler) = child.as_ref() else {
        panic!("expected a sampler");
    };
    let slot = sampler.slots().settings().keys().next().unwrap();
    assert_eq!(
        sampler
            .slots()
            .playback(slot.as_str())
            .unwrap()
            .additional_plays,
        6
    );
}

#[test]
fn forwarded_light_outputs_preserve_geometry_and_reject_unknown_region_lights() {
    let mut concert = fixture();
    concert["outputs"].as_array_mut().unwrap().push(json!({
        "name":"lights","binding":{"part":"notes","output":"lights"},
        "stream":{
            "quantity":"light","timebase":"audio","components":["red","green","blue"],"interpretation":"linear_srgb",
            "layout":{"name":"strip","axes":["x"],"lights":[{"name":"one","position":[0.0]}],"regions":{"all":["one"]}}
        }
    }));
    assert!(
        parse_score(
            &concert.to_string(),
            Format::Json,
            PreparationLimits::default()
        )
        .is_ok()
    );
    concert["outputs"][1]["stream"]["layout"]["regions"]["all"] = json!(["unknown"]);
    assert_error(&concert, "regions require distinct known light names");
}

fn fixture() -> Value {
    toml_json(CONCERT)
}

fn toml_json(text: &str) -> Value {
    serde_json::to_value(toml::from_str::<toml::Value>(text).unwrap()).unwrap()
}

fn assert_error(value: &Value, expected: &str) {
    let error = parse_score(
        &value.to_string(),
        Format::Json,
        PreparationLimits::default(),
    )
    .unwrap_err();
    assert!(error.to_string().contains(expected), "{error}");
}
