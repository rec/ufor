use serde_json::{Value, json};
use ufor::{
    codec::{Format, parse_score, score_text},
    envelfo::PreparationLimits,
    score::Score,
    slideshow::playback::{PlaybackCommand, StillCommand, evaluate_slideshow, evaluate_still_run},
    slideshow::{Advance, ManualAudioPolicy, RunAction, VisualKind, resolve_selection},
};

const SHOW: &str = include_str!("../../../conformance/slideshow.json");
const STILLS: &str = include_str!("../../../conformance/slideshow-stills.json");
const PLAYBACK: &str = include_str!("../../../conformance/slideshow-playback.json");

#[test]
fn visual_playback_matches_shared_conformance() {
    let fixture: Value = serde_json::from_str(PLAYBACK).unwrap();
    for case in fixture["cases"]
        .as_array()
        .unwrap()
        .iter()
        .chain(fixture["invalid_cases"].as_array().unwrap().iter())
    {
        let mut document = fixture["score"].clone();
        for (index, key) in ["first", "middle"].into_iter().enumerate() {
            if let Some(fields) = case[key].as_object() {
                for (field, value) in fields {
                    document["body"]["items"][index][field] = value.clone();
                }
            }
        }
        let Score::Slideshow(score) = parse_score(
            &document.to_string(),
            Format::Json,
            PreparationLimits::default(),
        )
        .unwrap() else {
            panic!("expected a slideshow score");
        };
        let commands: Vec<PlaybackCommand> =
            case.get("commands").map_or_else(Vec::new, |commands| {
                serde_json::from_value(commands.clone()).unwrap()
            });
        let actual = evaluate_slideshow(
            score.body(),
            &commands,
            case["through"].as_i64().unwrap_or(0),
        );
        if let Some(error) = case["error"].as_str() {
            assert!(
                actual.unwrap_err().to_string().contains(error),
                "{}",
                case["name"]
            );
        } else {
            let mut expected = case["state"].clone();
            expected["run"] = json!({"events": case["events"]});
            assert_eq!(json!(actual.unwrap()), expected, "{}", case["name"]);
        }
    }
}

#[test]
fn still_playback_matches_shared_run_observations_and_state() {
    let fixture: Value = serde_json::from_str(STILLS).unwrap();
    for case in fixture["cases"].as_array().unwrap() {
        let mut document = fixture["score"].clone();
        let run = json!({"events": case["observations"]});
        document["body"]["run"] = run.clone();
        if let Some(mode) = case.get("default_advance") {
            document["body"]["default_advance"] = mode.clone();
        }
        let Score::Slideshow(score) = parse_score(
            &document.to_string(),
            Format::Json,
            PreparationLimits::default(),
        )
        .unwrap() else {
            panic!("expected a slideshow score");
        };
        let commands: Vec<StillCommand> = serde_json::from_value(case["commands"].clone()).unwrap();
        let through = case["through"].as_i64().unwrap();
        let actual = evaluate_still_run(score.body(), &commands, through).unwrap();
        assert_eq!(
            Some(&actual.run),
            score.body().run.as_ref(),
            "{}",
            case["name"]
        );
        let mut expected = case["state"].clone();
        expected["run"] = run;
        assert_eq!(json!(actual), expected, "{}", case["name"]);
    }
}

#[test]
fn still_playback_rejects_shared_invalid_timing_cases() {
    let fixture: Value = serde_json::from_str(STILLS).unwrap();
    let Score::Slideshow(score) = parse_score(
        &fixture["score"].to_string(),
        Format::Json,
        PreparationLimits::default(),
    )
    .unwrap() else {
        panic!("expected a slideshow score");
    };
    for case in fixture["invalid_cases"].as_array().unwrap() {
        let commands: Vec<StillCommand> = serde_json::from_value(case["commands"].clone()).unwrap();
        let through = case["through"].as_i64().unwrap();
        assert!(
            evaluate_still_run(score.body(), &commands, through).is_err(),
            "{}",
            case["name"]
        );
    }
}

#[test]
fn shared_slideshow_round_trips_native_timeline_and_operator_observations() {
    let limits = PreparationLimits::default();
    let score = parse_score(SHOW, Format::Json, limits).unwrap();
    let Score::Slideshow(show) = &score else {
        panic!("expected a slideshow");
    };
    let body = show.body();
    assert_eq!(body.items[0].visual_kind, VisualKind::Video);
    assert!(evaluate_still_run(body, &[], 0).is_err());
    assert_eq!(
        (body.items[0].source_start, body.items[0].source_end),
        (Some(2), Some(12))
    );
    assert_eq!(body.items[0].advance, None);
    assert_eq!(body.items[1].advance, Some(Advance::Automatic));
    assert_eq!(body.items[1].rotation, 90);
    assert_eq!(body.manual_audio, ManualAudioPolicy::Pause);
    assert_eq!(body.run.as_ref().unwrap().events[1].action, RunAction::Cue);
    for format in [Format::Json, Format::Toml] {
        assert_eq!(
            parse_score(&score_text(&score, format).unwrap(), format, limits).unwrap(),
            score
        );
    }
}

#[test]
fn slideshow_rejects_invalid_timeline_and_missing_assets() {
    let original: Value = serde_json::from_str(SHOW).unwrap();
    let mut show = original.clone();
    show["body"]["items"][0]["cue"] = Value::Null;
    assert_error(&show, "effective cue advance");
    show = original.clone();
    show["body"]["items"][0]["source_end"] = json!(1);
    assert_error(&show, "finite source range");
    show = original.clone();
    show["body"]["transitions"][0]["duration"] = json!(4);
    assert_error(&show, "exceeds a visible item duration");
    show = original.clone();
    show["body"]["captions"] = json!([]);
    assert_error(&show, "accompaniment requires captions");
    show = original.clone();
    show["body"]["captions"][0]["captions"][0]["language"] = json!("fr");
    assert_error(&show, "language must match");
    show = original.clone();
    show["body"]["run"]["events"][2]["ordinal"] = json!(0);
    assert_error(&show, "ordered unique ordinals");
    show = original;
    show["body"]["assets"][0]["location"] = json!({
        "kind":"stream","transport":"hls","url":"https://example.org/live"
    });
    show["body"]["assets"][0]
        .as_object_mut()
        .unwrap()
        .remove("content");
    assert_error(&show, "slideshows require finite assets");
}

#[test]
fn directory_selection_preserves_path_order_and_rejects_parent_components() {
    let Score::Slideshow(show) =
        parse_score(SHOW, Format::Json, PreparationLimits::default()).unwrap()
    else {
        panic!("expected a slideshow");
    };
    let mut selection = show.body().selections[0].clone();
    let candidates = [
        "photos/été/é.png",
        "photos/draft-old.jpg",
        "photos/z.jpg",
        "photos/a.jpg",
        "photos/B.jpg",
        "photos/../other/a.jpg",
        "photos/",
        "/photos/a.jpg",
    ];
    assert_eq!(
        resolve_selection(&selection, &candidates),
        ["photos/a.jpg", "photos/z.jpg", "photos/été/é.png"]
    );
    selection.recursive = false;
    assert_eq!(
        resolve_selection(&selection, &candidates),
        ["photos/a.jpg", "photos/z.jpg"]
    );
}

fn assert_error(show: &Value, expected: &str) {
    let error = parse_score(
        &show.to_string(),
        Format::Json,
        PreparationLimits::default(),
    )
    .unwrap_err();
    assert!(error.to_string().contains(expected), "{error}");
}
