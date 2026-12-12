use serde_json::{Value, json};
use ufor::codec::{Format, parse_synth_voices};
use ufor::envelfo::PreparationLimits;
use ufor::noise::{Source, brown_sample, pink_sample, white_sample, white_word};
use ufor::synth::{NoiseKind, VoiceSource};

#[test]
fn white_noise_keeps_the_existing_stream_vectors() {
    let vectors: Value =
        serde_json::from_str(include_str!("../../../conformance/noise-v1.json")).unwrap();
    for case in vectors["samples"].as_array().unwrap() {
        let key = case["key"].as_u64().unwrap();
        let index = case["index"].as_u64().unwrap();
        assert_eq!(white_word(key, index), case["word"].as_u64().unwrap());
        assert_eq!(white_sample(key, index), case["sample"].as_f64().unwrap());
    }
}

#[test]
fn colored_noise_matches_shared_vectors() {
    let vectors: Value =
        serde_json::from_str(include_str!("../../../conformance/colored-noise-v1.json")).unwrap();
    let voice_text = |color: &Value| {
        let mut voice = vectors["voice"].clone();
        voice["noise"] = color.clone();
        json!({"voices": [voice]}).to_string()
    };
    let limits = PreparationLimits::default();
    for color in vectors["colors"]
        .as_array()
        .unwrap()
        .iter()
        .chain(vectors["sources"].as_array().unwrap())
    {
        let noise: NoiseKind = serde_json::from_value(color.clone()).unwrap();
        let parsed = parse_synth_voices(&voice_text(color), Format::Json, limits).unwrap();
        assert_eq!(parsed.voices()[0].source(), &VoiceSource::Noise { noise });
        let source = Source::new(noise, 48000.0).unwrap();
        let mut state = [0.0; 12];
        for i in 0..8 {
            source.sample(0, i, &mut state, None).unwrap();
        }
        let mut saved = [0.0; 12];
        let size = source.memory_size();
        saved[..size].copy_from_slice(&state[..size]);
        assert_eq!(
            source.sample(0, 8, &mut state, None).unwrap(),
            source.sample(0, 8, &mut saved, None).unwrap()
        );
    }
    for color in vectors["invalid_colors"].as_array().unwrap() {
        assert!(parse_synth_voices(&voice_text(color), Format::Json, limits).is_err());
    }

    for case in vectors["pink"].as_array().unwrap().iter().rev() {
        let key = case["key"].as_u64().unwrap();
        let index = case["index"].as_u64().unwrap();
        let bits = u64::from_str_radix(case["sample_bits"].as_str().unwrap(), 16).unwrap();
        assert_eq!(pink_sample(key, index).to_bits(), bits, "{case}");
    }
    for case in vectors["brown"].as_array().unwrap() {
        let key = case["key"].as_u64().unwrap();
        let rate = case["sample_rate"].as_f64().unwrap();
        let cursor = case["resume_at"].as_u64().unwrap() as usize;
        let expected = case["samples"].as_array().unwrap();
        for start in [0, cursor] {
            let mut previous = if start == 0 {
                0.0
            } else {
                expected[start - 1].as_f64().unwrap()
            };
            for (index, sample) in expected.iter().enumerate().skip(start) {
                previous = brown_sample(key, index as u64, previous, rate).unwrap();
                assert!(
                    (previous - sample.as_f64().unwrap()).abs() <= 1e-15,
                    "{case}"
                );
            }
        }
    }
}

#[test]
fn brown_noise_rejects_invalid_state_or_rate() {
    for (index, previous, sample_rate) in [
        (0, 0.1, 48_000.0),
        (1, 1.1, 48_000.0),
        (1, f64::NAN, 48_000.0),
        (0, 0.0, 0.0),
        (0, 0.0, f64::INFINITY),
        (0, 0.0, f64::NAN),
    ] {
        assert!(brown_sample(0, index, previous, sample_rate).is_err());
    }
}
