use serde_json::{Value, json};
use std::collections::BTreeMap;
use ufor::{
    codec::{Format, parse_score},
    envelfo::{Body, PreparationLimits, Rate},
    identifier::Identifier,
    library::{Entry, Library, State},
    performance_binding::{HeldNotes, RepeatedKeyRelease},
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

    let reversed = Library::new(
        vec![
            alias("/b.toml", "b", "a.toml"),
            alias("/a.toml", "a", "tuning.toml"),
            alias("/other.toml", "other", "tuning.toml"),
            entry("/tuning.toml", TUNING),
        ],
        2,
        PreparationLimits::default(),
    )
    .unwrap();
    assert_eq!(reversed.entries()[0].state(), State::Rejected);
    assert!(
        reversed.entries()[1..]
            .iter()
            .all(|e| e.state() == State::Ready)
    );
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

#[test]
fn materialization_instantiates_independent_uses_with_alias_provenance() {
    let mut synth: Value =
        serde_json::from_str(include_str!("../../../conformance/synth-instrument.json")).unwrap();
    synth["body"]["voices"][0]["envelfos"] = json!({
        "first":{"kind":"reference","score":{"path":"presets/slow.toml"}},
        "second":{"kind":"reference","score":{"selector":"my library:motion"},"parameters":{"speed":"6 Hz"}},
    });
    let first_hash = "a".repeat(64);
    let second_hash = "b".repeat(64);
    let preset = r#"kind = 'preset'
name = 'slow'
title = 'Slow vibrato'
score = { path = '../motion.toml' }
[parameters]
speed = 3
"#;
    let slow = Entry::new(
        "my library".into(),
        "/presets/slow.toml".into(),
        Some(first_hash.clone()),
        parse(preset),
    )
    .unwrap();
    let motion = generator_entry(Some(second_hash.clone()));
    let score = parse_score(
        &synth.to_string(),
        Format::Json,
        PreparationLimits::default(),
    )
    .unwrap();
    let synth_address = "/instrument.toml";
    let synth = Entry::new("my library".into(), synth_address.into(), None, score).unwrap();
    let book = library(vec![synth, slow, motion]);
    assert!(book.diagnostics().is_empty(), "{:?}", book.diagnostics());
    let selector = synth_address.parse().unwrap();
    let prepared = book
        .materialize(&selector, PreparationLimits::default())
        .unwrap();
    let Score::SynthInstrument(prepared) = prepared else {
        panic!("expected synth instrument");
    };
    let uses = prepared.body().voices().voices()[0].settings().envelfos();
    for ((name, generator), (expected_name, expected_rate, identity, hash)) in uses.iter().zip([
        ("first", 3, "my library:/presets/slow.toml", first_hash),
        ("second", 6, "my library:/motion.toml", second_hash),
    ]) {
        assert_eq!(name.as_str(), expected_name);
        let Body::Lfo(lfo) = generator.body() else {
            panic!("expected LFO");
        };
        assert_eq!(lfo.rate(), &Rate::Literal(expected_rate.into()));
        let origin = generator.settings().origin().unwrap();
        assert_eq!(origin.identity(), identity);
        assert_eq!(origin.sha256(), Some(hash.as_str()));
    }
    assert_eq!(uses.len(), 2);
    let Some(Score::SynthInstrument(authored)) = book.resolve(&selector).unwrap().authored() else {
        panic!("expected synth instrument");
    };
    assert!(matches!(
        authored.body().voices().voices()[0].settings().envelfos()[0]
            .1
            .body(),
        Body::Reference(_)
    ));
}

#[test]
fn sampler_materialization_preserves_wide_counts_and_reports_target_failures() {
    let mut sampler: Value =
        serde_json::from_str(include_str!("../../../conformance/instrument.json")).unwrap();
    sampler["body"]["slots"][0]["playback"] = json!({"mode":"one_shot", "play_count":"wide-count"});
    sampler["body"]["slots"][0]["envelfos"] =
        json!({"pulse":{"kind":"reference","score":{"path":"motion.toml"}}});
    let sampler_entry = |value: &Value| {
        let text = value
            .to_string()
            .replace("\"wide-count\"", "18446744073709551616");
        let score = parse_score(&text, Format::Json, PreparationLimits::default()).unwrap();
        Entry::new("my library".into(), "/sampler.toml".into(), None, score).unwrap()
    };
    let selector = "/sampler.toml".parse().unwrap();
    let book = library(vec![sampler_entry(&sampler), generator_entry(None)]);
    let prepared = book
        .materialize(&selector, PreparationLimits::default())
        .unwrap();
    let Score::Instrument(prepared) = prepared else {
        panic!("expected sample instrument");
    };
    let (slot, settings) = prepared.slots().settings().iter().next().unwrap();
    assert_eq!(
        prepared
            .slots()
            .playback(slot.as_str())
            .unwrap()
            .additional_plays,
        u64::MAX
    );
    let generators: Value = serde_json::from_str(settings.settings["envelfos"].get()).unwrap();
    assert_eq!(generators["pulse"]["kind"], "lfo");
    assert_eq!(
        generators["pulse"]["origin"]["identity"],
        "my library:/motion.toml"
    );

    let book = library(vec![sampler_entry(&sampler), entry("/motion.toml", TUNING)]);
    let error = book
        .materialize(&selector, PreparationLimits::default())
        .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("Envelfo use requires an envelfo score")
    );
    sampler["body"]["slots"][0]["envelfos"]["pulse"]["parameters"] = json!({"speed":3000});
    let book = library(vec![sampler_entry(&sampler), generator_entry(None)]);
    let error = book
        .materialize(&selector, PreparationLimits::default())
        .unwrap_err();
    assert!(error.to_string().contains("outside its domain"));
}

#[test]
fn midi_library_prepares_controls_and_pitch_from_authored_score_references() {
    let limits = PreparationLimits::default();
    let mut binding: Value = serde_json::from_str(include_str!(
        "../../../conformance/performance-binding.json"
    ))
    .unwrap();
    binding["body"]["instrument"]["path"] = json!("../instrument.toml");
    binding["body"]["midi"][0]["tuning"] = json!({"selector":"concert pitch"});
    let instrument: Value =
        serde_json::from_str(include_str!("../../../conformance/synth-instrument.json")).unwrap();
    let mut instrument_with_bend = instrument.clone();
    instrument_with_bend["body"]["controls"]["bend"] = json!({"polarity":"bipolar"});
    let make_entry = |address: &str, value: &Value| {
        let score = parse_score(&value.to_string(), Format::Json, limits).unwrap();
        Entry::new("my library".into(), address.into(), None, score).unwrap()
    };
    let make_library = |instrument, tuning| {
        library(vec![
            make_entry("/bindings/midi.toml", &binding),
            entry(
                "/preset.toml",
                "kind='preset'\nname='concert pitch'\ntitle='Concert pitch'\nscore={path='tuning.toml'}",
            ),
            instrument,
            tuning,
        ])
    };
    let book = make_library(
        make_entry("/instrument.toml", &instrument_with_bend),
        entry("/tuning.toml", &TUNING.replace("440", "432")),
    );
    let selector = "/bindings/midi.toml".parse().unwrap();
    assert!(book.diagnostics().is_empty(), "{:?}", book.diagnostics());
    let midi = book.prepare_midi_bindings(&selector, limits).unwrap();
    let (part, release) = midi.note_route(2).unwrap();
    assert_eq!(
        (part.as_str(), release),
        ("main", RepeatedKeyRelease::Newest)
    );
    let mut notes = HeldNotes::new(Identifier::new("keys".into()).unwrap(), 4).unwrap();
    assert_eq!(
        notes.note_on(2, 69, 127, midi.tuning(2)).unwrap().pitch_hz,
        432.0
    );
    let bend = midi.pitch_bend(1, -8192).unwrap().unwrap();
    assert_eq!((bend.control.as_str(), bend.value), ("bend", -1.0));
    assert!(matches!(
        book.prepare_midi_bindings(&selector, PreparationLimits::new(1).unwrap()),
        Err(ufor::error::Error::Limit("MIDI binding records"))
    ));

    for (instrument, tuning, expected) in [
        (
            make_entry("/instrument.toml", &instrument),
            entry("/tuning.toml", TUNING),
            "Unknown control: bend",
        ),
        (
            make_entry("/instrument.toml", &instrument_with_bend),
            entry("/tuning.toml", WHITE),
            "requires a tuning score",
        ),
        (
            entry("/instrument.toml", WHITE),
            entry("/tuning.toml", TUNING),
            "require an instrument score",
        ),
    ] {
        let book = make_library(instrument, tuning);
        let error = book.prepare_midi_bindings(&selector, limits).err().unwrap();
        assert!(error.to_string().contains(expected), "{error}");
    }
}

fn generator_entry(sha256: Option<String>) -> Entry {
    let vectors: Value = serde_json::from_str(include_str!(
        "../../../conformance/envelfo-scores-bindings.json"
    ))
    .unwrap();
    let score = parse_score(
        &vectors["parameterized_score"].to_string(),
        Format::Json,
        PreparationLimits::default(),
    )
    .unwrap();
    Entry::new("my library".into(), "/motion.toml".into(), sha256, score).unwrap()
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
