use serde_json::{Value, json};
use ufor::{
    arpeggiator::{rhythm::Rhythm, selection::Selection},
    codec::{Format, parse_score, score_text},
    envelfo::PreparationLimits,
    number::Rational,
    score::Score,
};

const PROFILES: &[&str] = &[
    include_str!("../../../conformance/arpeggiator/alternating.toml"),
    include_str!("../../../conformance/arpeggiator/choice.toml"),
    include_str!("../../../conformance/arpeggiator/custom-steps.toml"),
    include_str!("../../../conformance/arpeggiator/five-in-eight.toml"),
    include_str!("../../../conformance/arpeggiator/index-pattern.toml"),
    include_str!("../../../conformance/arpeggiator/inside-out.toml"),
    include_str!("../../../conformance/arpeggiator/outside-in.toml"),
    include_str!("../../../conformance/arpeggiator/phrase-wind.toml"),
    include_str!("../../../conformance/arpeggiator/sample-notes.toml"),
    include_str!("../../../conformance/arpeggiator/shuffle.toml"),
    include_str!("../../../conformance/arpeggiator/step-patterns.toml"),
    include_str!("../../../conformance/arpeggiator/swing.toml"),
    include_str!("../../../conformance/arpeggiator/up.toml"),
    include_str!("../../../conformance/arpeggiator/weighted-walk.toml"),
    include_str!("../../../conformance/arpeggiator/wind-memory.toml"),
];

#[test]
fn shared_arpeggiator_profiles_round_trip() {
    let limits = PreparationLimits::default();
    for profile in PROFILES {
        // Two fixtures exercise concrete dispatch, where the kind can be omitted.
        let score = if profile.starts_with("kind") {
            parse_score(profile, Format::Toml, limits).unwrap()
        } else {
            Score::Arpeggiator(Box::new(toml::from_str(profile).unwrap()))
        };
        assert!(matches!(score, Score::Arpeggiator(_)));
        for format in [Format::Json, Format::Toml] {
            assert_eq!(
                parse_score(&score_text(&score, format).unwrap(), format, limits).unwrap(),
                score
            );
        }
    }
}

#[test]
fn arpeggiator_seed_fits_in_signed_64_bits() {
    for seed in [i64::MIN, i64::MAX] {
        let score = read(json!({"rhythm":{"kind":"source"},"seed":seed})).unwrap();
        let Score::Arpeggiator(profile) = score else {
            panic!("expected an arpeggiator");
        };
        assert_eq!(profile.body().seed, Some(seed));
    }
    assert!(read(json!({"rhythm":{"kind":"source"},"seed":i64::MAX as u64 + 1})).is_err());
}

#[test]
fn grammar_expands_simultaneously_and_preserves_lane_and_timing_values() {
    let score = read(json!({
        "rhythm": {"kind":"grid","step":"1/4 beats","swing":"2/3"},
        "selection": {"kind":"grammar","axiom":["A"],"rules":{"A":["A","B"],"B":["A"]},
                      "terminals":{"A":0,"B":1},"rounds":3},
        "lanes": {
            "upper":{"channel":3,"rhythm":{"kind":"grid","step":"1/3 beat"}},
            "bass":{"channel":2,"rhythm":{"kind":"grid","step":"1 beat"}}
        },
        "transposition": {"semitones":"-12 semitones"}
    }))
    .unwrap();
    let Score::Arpeggiator(profile) = &score else {
        panic!("expected an arpeggiator");
    };
    let body = profile.body();
    let Selection::Grammar(grammar) = &body.selection else {
        panic!("expected grammar");
    };
    assert_eq!(grammar.expand().unwrap().indices, [0, 1, 0, 0, 1]);
    let Rhythm::Grid { step, swing, .. } = body.rhythm else {
        panic!("expected grid");
    };
    assert_eq!(step.beats(), Rational::new(1, 4).unwrap());
    assert_eq!(swing.0, Rational::new(2, 3).unwrap());
    assert_eq!(body.transposition.semitones, -12);
    let names: Vec<_> = body.lanes().iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names, ["upper", "bass"]);
    let canonical = score_text(&score, Format::Toml).unwrap();
    assert_eq!(
        parse_score(&canonical, Format::Toml, PreparationLimits::default()).unwrap(),
        score
    );
}

#[test]
fn arpeggiator_rejects_unseeded_choices_and_contradictory_rules() {
    for (patch, expected) in [
        (json!({"selection":{"kind":"choice"}}), "requires a seed"),
        (
            json!({"rhythm":{"kind":"grid","step":"1/4 beat","swing":"2/3","groove":[1,2]}}),
            "groove cannot be combined",
        ),
        (
            json!({"rhythm":{"kind":"euclidean","steps":4,"pulses":5,"step":"1 beat"}}),
            "pulses must not exceed",
        ),
        (
            json!({"rhythm":{"kind":"grid","step":"1/4"}}),
            "positive rational beat duration",
        ),
        (
            json!({"selection":{"kind":"grammar","axiom":["A"],"rules":{"A":["A","A"]},"terminals":{"A":0},"rounds":13}}),
            "grammar expansion",
        ),
        (
            json!({"selection":{"kind":"index_pattern","indices":[0,1],"intervals":[2]}}),
            "one value per index",
        ),
        (
            json!({"lanes":{"duplicate":{"rhythm":{"kind":"source"}}}}),
            "distinct MIDI channel",
        ),
    ] {
        let mut definition = json!({"rhythm":{"kind":"source"}});
        definition
            .as_object_mut()
            .unwrap()
            .extend(patch.as_object().unwrap().clone());
        let error = read(definition).unwrap_err();
        assert!(error.to_string().contains(expected), "{error}");
    }
    let limits = PreparationLimits::new(1).unwrap();
    assert!(
        parse_score(PROFILES[0], Format::Toml, limits)
            .unwrap_err()
            .to_string()
            .contains("arpeggiator records")
    );
}

fn read(body: Value) -> Result<Score, ufor::error::Error> {
    parse_score(
        &json!({"kind":"arpeggiator","name":"arp","title":"Arpeggiator","body":body}).to_string(),
        Format::Json,
        PreparationLimits::default(),
    )
}
