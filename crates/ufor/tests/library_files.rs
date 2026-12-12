use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{fs, path::Path};
use ufor::envelfo::PreparationLimits;
use ufor::library::{
    State,
    files::{FileLimits, read},
};
use ufor::selector::ScoreSelector;

const FIXTURE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../conformance/library/library.toml"
);

#[test]
fn reads_the_shared_library_and_resolves_declarative_scores() {
    let path = Path::new(FIXTURE);
    let library = read(
        path,
        128,
        FileLimits::default(),
        PreparationLimits::default(),
    )
    .unwrap();
    let expected: Vec<Value> =
        serde_json::from_str(include_str!("../../../conformance/library/expected.json")).unwrap();
    let everything: ScoreSelector = "".parse().unwrap();
    let mut expected: Vec<_> = expected
        .iter()
        .filter(|entry| entry["address"].as_str().unwrap().ends_with(".toml"))
        .collect();
    expected.sort_unstable_by_key(|entry| entry["address"].as_str().unwrap());
    let entries: Vec<_> = library.find(&everything).collect();
    assert_eq!(entries.len(), expected.len(), "{:?}", library.diagnostics());
    for (entry, expected) in entries.into_iter().zip(expected) {
        assert_eq!(entry.name(), expected["name"].as_str());
        assert_eq!(entry.address(), expected["address"].as_str().unwrap());
        let bytes = fs::read(
            path.parent()
                .unwrap()
                .join("scores")
                .join(&entry.address()[1..]),
        )
        .unwrap();
        assert_eq!(
            entry.sha256(),
            Some(format!("{:x}", Sha256::digest(bytes)).as_str())
        );
    }
    let preset = library
        .resolve(&"my library:/half".parse().unwrap())
        .unwrap();
    assert_eq!(preset.state(), State::Ready);
    assert_eq!(preset.content_origin(), Some("my library:/pretty.toml"));
    let python = library
        .entries()
        .iter()
        .find(|entry| entry.address() == "/tone.py")
        .unwrap();
    assert_eq!(python.state(), State::Rejected);
    assert!(python.sha256().is_some());
    assert_eq!(library.diagnostics().len(), 1);
    assert_eq!(library.diagnostics()[0].code, "python");
}

#[test]
fn library_file_limits_bound_discovery_and_total_reads() {
    let path = Path::new(FIXTURE);
    let limits = PreparationLimits::default();
    let library = read(
        path,
        128,
        FileLimits {
            max_files: 1,
            ..FileLimits::default()
        },
        limits,
    )
    .unwrap();
    assert_eq!(library.entries().len(), 1);
    assert_eq!(library.entries()[0].address(), "/half.toml");
    assert!(
        library
            .diagnostics()
            .iter()
            .any(|entry| entry.code == "limit")
    );
    let configuration_bytes = fs::metadata(path).unwrap().len();
    // Both files exceed the configuration-sized cap. The first rejected
    // file consumes its probe, leaving only one cap for the second file.
    let oversized = read(
        path,
        128,
        FileLimits {
            max_file_bytes: configuration_bytes,
            max_total_bytes: 3 * configuration_bytes + 1,
            ..FileLimits::default()
        },
        limits,
    )
    .unwrap();
    assert_eq!(oversized.entries().len(), 2);
    assert_eq!(
        oversized.diagnostics()[0].message,
        "score file exceeds max_file_bytes"
    );
    assert_eq!(
        oversized.diagnostics()[1].message,
        "score file exceeds max_total_bytes"
    );
    let library = read(
        path,
        128,
        FileLimits {
            max_total_bytes: configuration_bytes,
            ..FileLimits::default()
        },
        limits,
    )
    .unwrap();
    assert_eq!(library.entries().len(), 1);
    assert_eq!(library.entries()[0].state(), State::Rejected);
    assert_eq!(library.entries()[0].sha256(), None);
    assert_eq!(
        library.diagnostics()[0].message,
        "score file exceeds max_total_bytes"
    );
    assert!(
        read(
            path,
            128,
            FileLimits {
                max_file_bytes: configuration_bytes - 1,
                ..FileLimits::default()
            },
            limits
        )
        .is_err()
    );
}
