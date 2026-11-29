use serde_json::{Value, json};
use ufor::assets::Asset;

#[test]
fn shared_asset_declarations_round_trip() {
    let vectors: Value =
        serde_json::from_str(include_str!("../../../conformance/assets.json")).unwrap();
    for value in vectors["valid"].as_array().unwrap() {
        let asset: Asset = serde_json::from_value(value.clone()).unwrap();
        let json = serde_json::to_string(&asset).unwrap();
        assert_eq!(serde_json::from_str::<Asset>(&json).unwrap(), asset);
        let toml = toml::to_string(&asset).unwrap();
        assert_eq!(toml::from_str::<Asset>(&toml).unwrap(), asset);
    }
    for value in vectors["invalid"].as_array().unwrap() {
        assert!(
            serde_json::from_value::<Asset>(value.clone()).is_err(),
            "{value}"
        );
    }
}

#[test]
fn file_declarations_reject_drive_paths_and_malformed_content_identity() {
    for path in [
        "C:/audio/take.wav",
        r"folder\take.wav",
        "folder//take.wav",
        "a/../take.wav",
        " https://example.test/take.wav",
    ] {
        let value = json!({
            "name":"take",
            "encoding":"wav",
            "location":{"kind":"relative_file","path":path},
            "content":{}
        });
        assert!(serde_json::from_value::<Asset>(value).is_err(), "{path}");
    }
    for identity in [json!({"byte_length": -1}), json!({"sha256": "BAD"})] {
        let value = json!({
            "name":"take", "encoding":"wav",
            "location":{"kind":"relative_file","path":"take.wav"},
            "content":identity
        });
        assert!(serde_json::from_value::<Asset>(value).is_err());
    }
}
