use serde_json::{Value, json};
use ufor::{
    arrangement::PartScore,
    codec::{Format, parse_score, score_text},
    envelfo::PreparationLimits,
    score::Score,
};

const CONCERT: &str = include_str!("../../../conformance/composition/concert.toml");
const DRUMS: &str = include_str!("../../../conformance/composition/mixes/drums.toml");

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
    serde_json::to_value(toml::from_str::<toml::Value>(CONCERT).unwrap()).unwrap()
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
