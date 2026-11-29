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
fn shared_asset_location_policy() {
    let vectors: Value =
        serde_json::from_str(include_str!("../../../conformance/assets.json")).unwrap();
    for case in vectors["location_policy"].as_array().unwrap() {
        let mut asset = vectors["valid"]
            .as_array()
            .unwrap()
            .iter()
            .rev()
            .find(|asset| asset["location"]["kind"] == case["kind"])
            .unwrap()
            .clone();
        for (key, value) in case.as_object().unwrap() {
            if key != "valid" {
                asset["location"][key] = value.clone();
            }
        }
        assert_eq!(
            serde_json::from_value::<Asset>(asset).is_ok(),
            case["valid"].as_bool().unwrap(),
            "{case}"
        );
    }
}

#[test]
fn provider_argument_shape_has_the_shared_budget() {
    let mut asset = json!({
        "name":"take", "encoding":"float64",
        "location":{"kind":"python_provider","module":"kit","function":"tone","delivery":"buffer"}
    });
    asset["location"]["arguments"] = json!({"many": vec![0; 9_998]});
    assert!(serde_json::from_value::<Asset>(asset.clone()).is_ok());
    asset["location"]["arguments"] = json!({"many": vec![0; 9_999]});
    assert!(serde_json::from_value::<Asset>(asset.clone()).is_err());
    let mut value = Value::Null;
    for _ in 0..64 {
        value = json!([value]);
    }
    asset["location"]["arguments"] = json!({"deep": value});
    assert!(serde_json::from_value::<Asset>(asset).is_err());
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
