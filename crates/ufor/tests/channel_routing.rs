use serde::Deserialize;
use ufor::codec::{self, Format};
use ufor::envelfo::PreparationLimits;
use ufor::samples::routing::{
    ChannelRoute, PanLaw, SpatialTarget, channel_matrix, pan_gains, sampler_matrix, spatial_bounds,
    stereo_matrix, validate_sampler_spatial,
};
use ufor::samples::slots::PreparedSlots;

type StereoStageCase = (PanLaw, f64, f64, f64, [[f64; 2]; 2]);

#[derive(Deserialize)]
struct Vectors {
    pan: Vec<(PanLaw, bool, f64, [f64; 2])>,
    matrices: Vec<MatrixCase>,
    stereo_stages: Vec<StereoStageCase>,
}

#[derive(Deserialize)]
struct MatrixCase {
    inputs: Vec<String>,
    outputs: Vec<String>,
    routes: Vec<ChannelRoute>,
    spatial: Option<(PanLaw, f64, f64)>,
    expected: Vec<Vec<f64>>,
}

#[test]
fn pan_and_routes_match_shared_vectors() {
    let vectors: Vectors =
        serde_json::from_str(include_str!("../../../conformance/channel-routing.json")).unwrap();
    for (law, stereo, position, expected) in vectors.pan {
        let actual = pan_gains(position, law, stereo).unwrap();
        for (value, wanted) in actual.into_iter().zip(expected) {
            assert!((value - wanted).abs() <= 1e-14);
        }
    }
    for (law, balance, width, position, expected) in vectors.stereo_stages {
        let actual = stereo_matrix(balance, width, position, law).unwrap();
        for (value, wanted) in actual
            .into_iter()
            .flatten()
            .zip(expected.into_iter().flatten())
        {
            assert!((value - wanted).abs() <= 1e-14);
        }
    }
    for spec in vectors.matrices {
        let matrix = if let Some((law, pan, balance)) = spec.spatial {
            sampler_matrix(&spec.inputs, &spec.outputs, &spec.routes, law, pan, balance)
        } else {
            channel_matrix(&spec.inputs, &spec.outputs, &spec.routes)
        }
        .unwrap();
        assert_eq!(matrix.len(), spec.expected.len());
        for (row, expected) in matrix.iter().zip(&spec.expected) {
            assert_eq!(row.len(), expected.len());
            for (value, wanted) in row.iter().zip(expected) {
                assert!((value - wanted).abs() <= 1e-14);
            }
        }
    }
    assert!(pan_gains(f64::NAN, PanLaw::Native, false).is_err());
}

#[test]
fn sampler_spatial_bounds_include_activation_and_layering() {
    let vectors: serde_json::Value =
        serde_json::from_str(include_str!("../../../conformance/sampler-spatial.json")).unwrap();
    let instrument = codec::parse_sound_settings(
        &vectors["instrument"].to_string(),
        Format::Json,
        PreparationLimits::default(),
    )
    .unwrap();
    for (name, target) in [
        ("pan", SpatialTarget::Pan),
        ("stereo_balance", SpatialTarget::StereoBalance),
        ("stereo_width", SpatialTarget::StereoWidth),
        ("stereo_position", SpatialTarget::StereoPosition),
    ] {
        let expected: (f64, f64) = serde_json::from_value(vectors[name].clone()).unwrap();
        assert_eq!(spatial_bounds(&instrument, target).unwrap(), expected);
    }
    for case in vectors["slots"].as_array().unwrap() {
        let slot = codec::parse_sound_settings(
            &serde_json::json!({"processing": case["processing"]}).to_string(),
            Format::Json,
            PreparationLimits::default(),
        )
        .unwrap();
        assert_eq!(
            validate_sampler_spatial(&instrument, &slot).is_ok(),
            case["valid"].as_bool().unwrap(),
        );
    }
}

#[test]
fn sfizz_pan_saturates_composed_positions() {
    let score: serde_json::Value =
        serde_json::from_str(include_str!("../../../conformance/instrument.json")).unwrap();
    for (target, stereo) in [("pan", false), ("stereo_balance", true)] {
        for endpoint in [-1.0, 1.0] {
            let position = endpoint * 1.25;
            let mut body = score["body"].clone();
            body["settings"]["processing"][target] = (position / 2.0).into();
            body["slots"][0]["processing"][target] = (position / 2.0).into();
            let limits = PreparationLimits::default();
            assert!(PreparedSlots::from_json(&body.to_string(), limits).is_err());
            body["pan_law"] = "sfizz".into();
            assert!(PreparedSlots::from_json(&body.to_string(), limits).is_ok());
            assert_eq!(
                pan_gains(position, PanLaw::Sfizz, stereo).unwrap(),
                pan_gains(endpoint, PanLaw::Sfizz, stereo).unwrap(),
            );
        }
    }
    assert!(pan_gains(f64::INFINITY, PanLaw::Sfizz, true).is_err());
}
