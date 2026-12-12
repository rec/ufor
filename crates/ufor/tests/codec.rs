use std::{fs, path::Path};

use serde_json::Value;
use ufor::codec::{self, Format};
use ufor::envelfo::PreparationLimits;
use ufor::error::Error;
use ufor::musical::TuningScore;
use ufor::score::Score;

#[test]
fn bounded_values_support_consumer_declarations_without_claiming_domain_validity() {
    let json = r#"{"bindings":[],"modulation":{"parameters":[]}}"#;
    let toml = "bindings=[]\n[modulation]\nparameters=[]";
    let value = codec::parse_value(json, Format::Json).unwrap();
    assert_eq!(value, codec::parse_value(toml, Format::Toml).unwrap());
    assert!(value["bindings"].as_array().unwrap().is_empty());
    assert!(codec::parse_value("not JSON", Format::Json).is_err());
    for text in [r#"{"a":1,"a":2}"#, r#"{"x":[{"pitch":1,"\u0070itch":2}]}"#] {
        assert!(
            codec::parse_value(text, Format::Json)
                .unwrap_err()
                .to_string()
                .contains("duplicate JSON key")
        );
    }
}

#[test]
fn musical_format_examples_load_as_tunings() {
    let guide = include_str!("../../../doc/musical-format.md");
    let mut examples = guide.split("```toml").skip(1);
    for name in ["absolute", "relative"] {
        let text = examples.next().unwrap().split("```").next().unwrap();
        let score = codec::parse_score(text, Format::Toml, PreparationLimits::default()).unwrap();
        assert_eq!(score.name(), name);
        assert!(matches!(score, Score::Tuning(_)));
    }
}

#[test]
fn shared_python_document_roundtrips_json_and_toml() {
    let source = include_str!("../../../conformance/library/scores/tuning.toml");
    let score = codec::parse_score(source, Format::Toml, PreparationLimits::default()).unwrap();
    assert_eq!(score.name(), "western");
    let Score::Tuning(tuning) = &score else {
        panic!("expected tuning");
    };
    assert_eq!(tuning.body().evaluate(69).unwrap().to_string(), "440");
    for format in [Format::Json, Format::Toml] {
        let text = codec::score_text(&score, format).unwrap();
        if matches!(format, Format::Json) {
            assert!(!text.contains('\n'));
            assert!(text.contains(r#""kind":"tuning""#));
        }
        assert_eq!(
            codec::parse_score(&text, format, PreparationLimits::default()).unwrap(),
            score
        );
    }
}

#[test]
fn every_score_kind_round_trips_in_json_and_toml() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let cases: Value =
        serde_json::from_str(include_str!("../../../conformance/score-interchange.json")).unwrap();
    let limits = PreparationLimits::default();
    for (kind, case) in cases.as_object().unwrap() {
        let path = root.join(case["path"].as_str().unwrap());
        let format = if path
            .extension()
            .is_some_and(|extension| extension == "toml")
        {
            Format::Toml
        } else {
            Format::Json
        };
        let mut input = fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("{kind} fixture {}: {error}", path.display()));
        if let Some(field) = case["field"].as_str() {
            input = serde_json::from_str::<Value>(&input).unwrap()[field].to_string();
        }
        let score = codec::parse_score(&input, format, limits)
            .unwrap_or_else(|error| panic!("{kind} fixture: {error}"));
        let roundtrip_limits = if let Some(count) = case["records"].as_u64() {
            let maximum = usize::try_from(count).unwrap();
            let exact = PreparationLimits::new(maximum).unwrap();
            let short = PreparationLimits::new(maximum - 1).unwrap();
            assert!(codec::parse_score(&input, format, exact).is_ok(), "{kind}");
            assert!(codec::parse_score(&input, format, short).is_err(), "{kind}");
            exact
        } else {
            limits
        };
        for output_format in [Format::Json, Format::Toml] {
            let text = codec::score_text(&score, output_format)
                .unwrap_or_else(|error| panic!("{kind} {output_format:?} export: {error}"));
            let encoded = codec::parse_value(&text, output_format).unwrap();
            assert_eq!(encoded["kind"], *kind);
            let restored = codec::parse_score(&text, output_format, roundtrip_limits)
                .unwrap_or_else(|error| panic!("{kind} {output_format:?} round trip: {error}"));
            let again = codec::score_text(&restored, output_format).unwrap();
            assert_eq!(
                codec::parse_value(&again, output_format).unwrap(),
                encoded,
                "{kind} {output_format:?}"
            );
        }
    }
}

#[test]
fn version_three_assets_migrate_only_through_the_explicit_boundary() {
    let limits = PreparationLimits::default();
    for (source, format) in [
        (
            include_str!("../../../conformance/instrument.json"),
            Format::Json,
        ),
        (
            include_str!("../../../conformance/composition/recordings/rehearsal.toml"),
            Format::Toml,
        ),
        (
            include_str!("../../../conformance/slideshow.json"),
            Format::Json,
        ),
    ] {
        let expected = codec::parse_score(source, format, limits).unwrap();
        let mut old = codec::parse_value(source, format).unwrap();
        assert!(codec::migrate_score_v3(old.clone(), limits).is_err());
        old["version"] = serde_json::json!(3);
        assert!(codec::migrate_score_v3(old.clone(), limits).is_err());
        let owner = if old["kind"] == "slideshow" {
            &mut old["body"]
        } else {
            &mut old
        };
        for item in owner["assets"].as_array_mut().unwrap() {
            let asset = item.as_object_mut().unwrap();
            let mut location = asset.remove("location").unwrap();
            let content = asset.remove("content").unwrap();
            asset.insert(
                "path".into(),
                location.as_object_mut().unwrap().remove("path").unwrap(),
            );
            asset.extend(content.as_object().unwrap().clone());
        }
        assert!(codec::parse_score(&old.to_string(), Format::Json, limits).is_err());
        if old["kind"] == "recording" {
            let mut concert = codec::parse_value(
                include_str!("../../../conformance/composition/concert.toml"),
                Format::Toml,
            )
            .unwrap();
            concert["version"] = 3.into();
            concert["body"]["parts"][0]["score"] = old.clone();
            let migrated =
                serde_json::to_value(codec::migrate_score_v3(concert, limits).unwrap()).unwrap();
            let parts = &migrated["body"]["parts"];
            assert_eq!(parts[0]["score"], serde_json::to_value(&expected).unwrap());
            assert_eq!(parts[1]["score"]["path"], "mixes/drums.toml");
        }
        let migrated = codec::migrate_score_v3(old, limits).unwrap();
        assert_eq!(
            serde_json::to_value(migrated).unwrap(),
            serde_json::to_value(expected).unwrap()
        );
    }
}

#[test]
fn toml_score_preserves_the_signed_integer_boundary() {
    let source = include_str!("../../../conformance/composition/sequences/piano.toml");
    let limits = PreparationLimits::default();
    let largest = source.replace("ordinal = 1", &format!("ordinal = {}", i64::MAX));
    let score = codec::parse_score(&largest, Format::Toml, limits).unwrap();
    let toml = codec::score_text(&score, Format::Toml).unwrap();
    assert_eq!(
        codec::parse_score(&toml, Format::Toml, limits).unwrap(),
        score
    );
    let overflow = i64::MAX as u64 + 1;
    let toml = source.replace("ordinal = 1", &format!("ordinal = {overflow}"));
    assert!(codec::parse_score(&toml, Format::Toml, limits).is_err());
    let json = codec::score_text(&score, Format::Json)
        .unwrap()
        .replace(&i64::MAX.to_string(), &overflow.to_string());
    let wide = codec::parse_score(&json, Format::Json, limits).unwrap();
    assert!(codec::score_text(&wide, Format::Toml).is_err());
}

#[test]
fn headers_and_unknown_fields_use_the_same_validated_boundary() {
    let valid = serde_json::json!({"kind":"tuning", "name":"a", "title":"A", "body":{"source":{}}});
    for (key, value) in [
        ("name", serde_json::json!(" a")),
        ("name", serde_json::json!("a.*")),
        ("format", serde_json::json!("ufor")),
        ("kind", serde_json::json!("scale")),
        ("extra", serde_json::json!(1)),
        ("tags", serde_json::json!(["#ok", "#bad tag"])),
    ] {
        let mut input = valid.clone();
        input[key] = value;
        assert!(
            serde_json::from_value::<TuningScore>(input.clone()).is_err(),
            "{input}"
        );
        assert!(
            codec::parse_score(
                &input.to_string(),
                Format::Json,
                PreparationLimits::default()
            )
            .is_err(),
            "{input}"
        );
    }
    let mut no_kind = valid;
    no_kind.as_object_mut().unwrap().remove("kind");
    assert!(serde_json::from_value::<TuningScore>(no_kind.clone()).is_ok());
    assert!(
        codec::parse_score(
            &no_kind.to_string(),
            Format::Json,
            PreparationLimits::default()
        )
        .is_err()
    );
    assert!(
        codec::parse_score(
            "version = 4.0\nkind='tuning'\nname='a'\ntitle='A'\n[body.source]\n",
            Format::Toml,
            PreparationLimits::default()
        )
        .is_err()
    );
    assert!(codec::parse_tuning("[source]\nnotes_per_octave=12.0", Format::Toml).is_err());
    assert!(codec::parse_tuning("detune_cents=nan\n[source]\n", Format::Toml).is_err());
}

#[test]
fn document_limits_reject_excessive_preparation_work() {
    let mut nested = "0".to_owned();
    for _ in 0..65 {
        nested = format!("[{nested}]");
    }
    assert!(matches!(
        codec::parse_tuning(&nested, Format::Json),
        Err(Error::Limit("document values or depth"))
    ));
    let text = format!(
        "{{\"source\":{{\"kind\":\"computed\"}},\"extra\":[{}]}}",
        vec!["0"; 100001].join(",")
    );
    assert!(matches!(
        codec::parse_tuning(&text, Format::Json),
        Err(Error::Limit("document values or depth"))
    ));
    assert!(matches!(
        codec::parse_tuning(&" ".repeat(codec::MAX_SCORE_CHARACTERS + 1), Format::Toml),
        Err(Error::Limit("score characters"))
    ));
}

#[test]
fn score_writers_reject_documents_above_the_character_limit() {
    let body = codec::parse_tuning("[source]", Format::Toml).unwrap();
    let score = Score::Tuning(
        TuningScore::new(
            "large".into(),
            "a".repeat(codec::MAX_SCORE_CHARACTERS),
            vec![],
            body,
        )
        .unwrap(),
    );
    for format in [Format::Json, Format::Toml] {
        assert!(matches!(
            codec::score_text(&score, format),
            Err(Error::Limit("score characters"))
        ));
    }
}

#[test]
fn score_writers_reject_documents_above_the_value_limit() {
    let body = codec::parse_tuning("[source]", Format::Toml).unwrap();
    let tags = (0..codec::MAX_DOCUMENT_VALUES)
        .map(|index| format!("#tag{index}"))
        .collect();
    let score =
        Score::Tuning(TuningScore::new("large".into(), "Large score".into(), tags, body).unwrap());
    for format in [Format::Json, Format::Toml] {
        assert!(matches!(
            codec::score_text(&score, format),
            Err(Error::Limit("document values or depth"))
        ));
    }
}
