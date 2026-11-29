use serde_json::{Value, json};
use std::collections::BTreeMap;
use ufor::{
    codec::{Format, parse_score},
    envelfo::PreparationLimits,
    identifier::Identifier,
    library::{Entry, Library, State},
    score::Score,
};

const PRETTY: &str = include_str!("../../../conformance/library/scores/pretty.toml");
const WHITE: &str = include_str!("../../../conformance/library/scores/white.toml");
const TUNING: &str = include_str!("../../../conformance/library/scores/tuning.toml");

#[test]
fn portable_library_fixture_resolves_forward_references_and_chained_presets() {
    let book = library(vec![
        entry(
            "/half.toml",
            include_str!("../../../conformance/library/scores/half.toml"),
        ),
        entry(
            "/pond.toml",
            include_str!("../../../conformance/library/scores/pond.toml"),
        ),
        entry("/pretty.toml", PRETTY),
        entry(
            "/quiet.toml",
            include_str!("../../../conformance/library/scores/quiet.toml"),
        ),
        entry("/tuning.toml", TUNING),
        entry("/white.toml", WHITE),
    ]);
    assert!(book.diagnostics().is_empty(), "{:?}", book.diagnostics());
    let expected: Vec<Value> =
        serde_json::from_str(include_str!("../../../conformance/library/expected.json")).unwrap();
    let actual: Vec<_> = book
        .find(&"".parse().unwrap())
        .map(|entry| {
            json!({
                "name": entry.name(), "address": entry.address(), "tags": entry.tags(),
            })
        })
        .collect();
    assert_eq!(
        actual,
        expected
            .into_iter()
            .filter(|entry| entry["address"] != "/tone.py")
            .collect::<Vec<_>>()
    );
    assert_eq!(
        book.resolve(&"my library:pretty score#frogs#lake/pretty".parse().unwrap())
            .unwrap()
            .address(),
        "/pretty.toml"
    );

    let pond = book.resolve(&"pond".parse().unwrap()).unwrap();
    let Some(Score::Animation(score)) = pond.resolved() else {
        panic!("expected animation");
    };
    let prepared = score
        .resolve_streams(
            pond.key(),
            PreparationLimits::default(),
            |containing, reference| book.resolve_reference(containing, reference),
        )
        .unwrap();
    let configured = prepared.configure_parameters(&BTreeMap::new()).unwrap();
    let brightness = Identifier::new("brightness".into()).unwrap();
    assert_eq!(configured["root/left"][&brightness], 0.25);
    assert_eq!(configured["root/right"][&brightness], 0.5);
    let half = book.resolve(&"half frogs".parse().unwrap()).unwrap();
    assert_eq!(half.content_origin(), Some("my library:/pretty.toml"));
    assert!(matches!(half.authored(), Some(Score::Preset(_))));
}

#[test]
fn presets_keep_the_target_directory_and_authored_digest_context() {
    let hash = "a".repeat(64);
    let pretty = parse(PRETTY);
    let mut document = serde_json::to_value(pretty).unwrap();
    document["body"]["parts"][0]["score"] = json!({"path":"../shared/white.toml", "sha256":hash});
    let declared = parse_score(
        &document.to_string(),
        Format::Json,
        PreparationLimits::default(),
    )
    .unwrap();
    let declared = Entry::new(
        "my library".into(),
        "/source/pretty.toml".into(),
        None,
        declared,
    )
    .unwrap();
    let white = Entry::new(
        "my library".into(),
        "/shared/white.toml".into(),
        Some(hash.clone()),
        parse(WHITE),
    )
    .unwrap();
    let quiet = entry(
        "/view/quiet.toml",
        include_str!("../../../conformance/library/scores/quiet.toml"),
    );
    let book = library(vec![quiet, declared, white]);
    assert!(book.diagnostics().is_empty(), "{:?}", book.diagnostics());
    let quiet = book.resolve(&"quiet frogs".parse().unwrap()).unwrap();
    assert_eq!(
        quiet.content_origin(),
        Some("my library:/source/pretty.toml")
    );
    let Some(Score::Animation(score)) = quiet.resolved() else {
        panic!("expected animation");
    };
    let ufor::interface::PartScore::Reference(reference) = &score.body().parts[0].score else {
        panic!("expected reference");
    };
    assert_eq!(reference.sha256(), Some(hash.as_str()));
    let (identity, _) = book.resolve_reference(quiet.key(), reference).unwrap();
    assert_eq!(identity, "my library:/shared/white.toml");

    let bad = Entry::new(
        "my library".into(),
        "/source/pretty.toml".into(),
        None,
        parse_score(
            &document.to_string(),
            Format::Json,
            PreparationLimits::default(),
        )
        .unwrap(),
    )
    .unwrap();
    let book = library(vec![bad, entry("/shared/white.toml", WHITE)]);
    assert_eq!(
        book.diagnostics()[0].field.as_deref(),
        Some("body.parts[0].score")
    );
    assert!(book.diagnostics()[0].message.contains("digest mismatch"));
}

#[test]
fn cycle_depth_and_ambiguous_failed_entries_do_not_hide_independent_scores() {
    let book = library(vec![
        alias("/a.toml", "a", "b.toml"),
        alias("/b.toml", "b", "a.toml"),
        alias("/escape.toml", "escape", "../tuning.toml"),
        entry("/tuning.toml", TUNING),
        Entry::unavailable(
            "my library".into(),
            "/tuning.py".into(),
            None,
            Some("western".into()),
            Vec::new(),
        )
        .unwrap(),
    ]);
    assert!(
        book.resolve(&"western".parse().unwrap())
            .unwrap_err()
            .to_string()
            .contains("ambiguous")
    );
    assert!(book.resolve(&"/tuning.toml".parse().unwrap()).is_ok());
    assert_eq!(book.entries()[0].state(), State::Blocked);
    assert_eq!(book.entries()[1].state(), State::Rejected);
    let cycle = book
        .diagnostics()
        .iter()
        .find(|diagnostic| diagnostic.code == "cycle")
        .unwrap();
    assert_eq!(
        cycle.cycle,
        [
            "my library:/a.toml",
            "my library:/b.toml",
            "my library:/a.toml"
        ]
    );
    assert_eq!(cycle.field.as_deref(), Some("score"));
    assert!(
        book.diagnostics()
            .iter()
            .any(|diagnostic| diagnostic.message.contains("escapes its library"))
    );
    assert_eq!(book.find(&"/tuning".parse().unwrap()).count(), 1);

    let book = Library::new(
        vec![
            entry("/tuning.toml", TUNING),
            alias("/a.toml", "a", "tuning.toml"),
            alias("/b.toml", "b", "a.toml"),
        ],
        2,
        PreparationLimits::default(),
    )
    .unwrap();
    assert!(book.resolve(&"a".parse().unwrap()).is_ok());
    assert_eq!(book.diagnostics()[0].code, "depth");
    assert_eq!(book.entries()[2].state(), State::Rejected);
}

#[test]
fn authored_generator_uses_participate_in_library_dependency_checks() {
    let mut synth: Value =
        serde_json::from_str(include_str!("../../../conformance/synth-instrument.json")).unwrap();
    let mut sampler: Value =
        serde_json::from_str(include_str!("../../../conformance/instrument.json")).unwrap();
    let reference = json!({"kind":"reference", "score":{"path":"missing.toml"}});
    synth["body"]["voices"][0]["envelfos"] = json!({"pulse":reference});
    sampler["body"]["groups"] = json!([{"name":"unused", "envelfos":{"pulse":reference}}]);
    let book = library(
        [("/synth.toml", synth), ("/sampler.toml", sampler)]
            .into_iter()
            .map(|(address, document)| {
                let score = parse_score(
                    &document.to_string(),
                    Format::Json,
                    PreparationLimits::default(),
                )
                .unwrap();
                Entry::new("my library".into(), address.into(), None, score).unwrap()
            })
            .collect(),
    );
    assert_eq!(book.entries()[0].state(), State::Rejected);
    assert_eq!(book.entries()[1].state(), State::Rejected);
    assert_eq!(
        book.diagnostics()[0].field.as_deref(),
        Some("body.voices[0].envelfos[pulse].score")
    );
    assert_eq!(
        book.diagnostics()[1].field.as_deref(),
        Some("body.groups[0].envelfos[pulse].score")
    );
}

fn alias(address: &str, name: &str, path: &str) -> Entry {
    entry(
        address,
        &format!(
            "kind = 'preset'\nname = '{name}'\ntitle = '{name}'\nscore = {{ path = '{path}' }}"
        ),
    )
}

fn entry(address: &str, text: &str) -> Entry {
    Entry::new("my library".into(), address.into(), None, parse(text)).unwrap()
}

fn parse(text: &str) -> Score {
    parse_score(text, Format::Toml, PreparationLimits::default()).unwrap()
}

fn library(entries: Vec<Entry>) -> Library {
    Library::new(entries, 128, PreparationLimits::default()).unwrap()
}
