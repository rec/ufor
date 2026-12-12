use serde_json::{Value, json};
use ufor::codec::{
    Format, parse_synth_instrument, parse_yamaha_patch, synth_instrument_text, yamaha_patch_text,
};
use ufor::envelfo::PreparationLimits;
use ufor::score::Score;
use ufor::synth::VoiceSource;
use ufor::yamaha::Dx7PitchEnvelope;
use ufor::yamaha::dx7::algorithm;
use ufor::yamaha::tx81z;

#[test]
fn dx7_pitch_envelopes_decode_both_formats_and_retain_invalid_wire_bytes() {
    for (size, start) in [(128, 102), (155, 126)] {
        let mut data = vec![0; size];
        data[start..start + 8].copy_from_slice(&[0, 99, 83, 41, 99, 0, 50, 72]);
        let voice = Dx7Voice::new(&data).unwrap();
        assert_eq!(
            voice.pitch_envelope(),
            Ok(Dx7PitchEnvelope {
                rates: [0, 99, 83, 41],
                levels: [99, 0, 50, 72]
            })
        );
        for offset in [0, 7] {
            let mut invalid = data.clone();
            invalid[start + offset] = 100;
            let voice = Dx7Voice::new(&invalid).unwrap();
            assert_eq!(
                voice.pitch_envelope(),
                Err("DX7 pitch envelope rates and levels must be from 0 through 99")
            );
            assert_eq!(voice.data(), &invalid);
        }
    }
}
use ufor::yamaha::{FourOperatorAdditionalGlobals, FourOperatorGlobals, FourOperatorModel};

#[test]
fn tx81z_algorithms_preserve_carriers_and_evaluate_sources_first() {
    for (number, carriers) in (1..=8).zip([
        &[1][..],
        &[1],
        &[1],
        &[1],
        &[1, 3],
        &[1, 2, 3],
        &[1, 2, 3],
        &[1, 2, 3, 4],
    ]) {
        let algorithm = tx81z::algorithm(number).unwrap();
        assert_eq!(algorithm.carriers, carriers);
        for &(source, destination) in algorithm.edges {
            assert!(
                tx81z::OPERATOR_ORDER
                    .iter()
                    .position(|&n| n == source)
                    .unwrap()
                    < tx81z::OPERATOR_ORDER
                        .iter()
                        .position(|&n| n == destination)
                        .unwrap()
            );
        }
    }
    assert_eq!(tx81z::algorithm(5).unwrap().edges, &[(4, 3), (2, 1)]);
    assert_eq!(
        tx81z::algorithm(6).unwrap().edges,
        &[(4, 3), (4, 2), (4, 1)]
    );
    assert!(tx81z::algorithm(8).unwrap().edges.is_empty());
    assert_eq!(tx81z::FEEDBACK_OPERATOR, 4);
    assert!(tx81z::algorithm(0).is_err());
    assert!(tx81z::algorithm(9).is_err());
}

#[test]
fn decodes_aced_reverb_and_foot_assignments() {
    let mut data = [0; 23];
    data[20..].copy_from_slice(&[7, 99, 81]);
    assert_eq!(
        FourOperatorAdditionalGlobals::new(&data),
        Ok(FourOperatorAdditionalGlobals {
            reverb_rate: 7,
            foot_pitch: 99,
            foot_amplitude: 81,
        })
    );
    data[20] = 8;
    data[22] = 100;
    assert_eq!(
        FourOperatorAdditionalGlobals::new(&data).unwrap_err(),
        "TX81Z ACED parameter 20 must be from 0 through 7"
    );
    data[20] = 7;
    assert_eq!(
        FourOperatorAdditionalGlobals::new(&data).unwrap_err(),
        "TX81Z ACED parameter 22 must be from 0 through 99"
    );
}

#[test]
fn validates_tx81z_and_wt11_global_parameter_domains() {
    let mut data = [0; 93];
    data[54..77].copy_from_slice(&[
        95, 86, 77, 68, 1, 3, 7, 2, 48, 1, 12, 1, 90, 89, 1, 1, 0, 78, 67, 56, 45, 100, 34,
    ]);
    let globals = FourOperatorGlobals::new(&data, FourOperatorModel::Wt11).unwrap();
    assert_eq!(globals.lfo_speed, 95);
    assert_eq!(globals.lfo_delay, 86);
    assert!(globals.lfo_sync);
    assert_eq!(globals.lfo_waveform, 3);
    assert_eq!(globals.transpose, 48);
    assert_eq!(globals.breath_pitch_bias, 100);
    assert_eq!(globals.breath_eg_bias, 34);
    assert_eq!(globals.pitch_bend_range, 12);
    assert_eq!(globals.modulation_wheel_pitch, 78);
    assert_eq!(globals.breath_amplitude, 45);
    assert_eq!(
        FourOperatorGlobals::new(&data, FourOperatorModel::Tx81z).unwrap_err(),
        "TX81Z VCED parameter 75 must be from 0 through 99"
    );
    data[59] = 4;
    assert_eq!(
        FourOperatorGlobals::new(&data, FourOperatorModel::Wt11).unwrap_err(),
        "WT11 VCED parameter 59 must be from 0 through 3"
    );
    assert!(FourOperatorGlobals::new(&data[..92], FourOperatorModel::Wt11).is_err());
}
use ufor::yamaha::{
    Dx7Operator, Dx7Voice, FourOperator, Patch, Tx81zVoice, Wt11Aftertouch, Wt11PitchEnvelope,
    Wt11Voice,
};

#[test]
fn decodes_four_operator_voice_and_extension_in_model_specific_order() {
    let mut voice = [0; 93];
    let mut extra = [0; 23];
    voice[13..26].copy_from_slice(&[31, 30, 29, 15, 14, 99, 3, 6, 2, 7, 98, 63, 4]);
    extra[5..10].copy_from_slice(&[3, 7, 15, 6, 2]);
    let tx = Tx81zVoice::new(&voice, &extra).unwrap();
    let wt = Wt11Voice::new(&voice, &extra, &[0; 10]).unwrap();
    let expected = FourOperator {
        number: 3,
        attack_rate: 31,
        decay_1_rate: 30,
        decay_2_rate: 29,
        release_rate: 15,
        decay_1_level: 14,
        level_scaling: 99,
        rate_scaling: 3,
        eg_bias_sensitivity: 6,
        amplitude_modulation_enable: 2,
        key_velocity_sensitivity: 7,
        output_level: 98,
        coarse: 63,
        detune: 4,
        fixed_frequency: 3,
        fixed_frequency_range: 7,
        fine: 15,
        waveform: 6,
        eg_shift: 2,
    };
    assert_eq!(tx.operators().unwrap()[2], expected);
    assert_eq!(
        wt.operators().unwrap()[1],
        FourOperator {
            number: 2,
            ..expected
        }
    );
    extra[8] = 8;
    let wt = Wt11Voice::new(&voice, &extra, &[0; 10]).unwrap();
    assert_eq!(
        wt.operators().unwrap_err(),
        "WT11 additional operator 2 has invalid waveform"
    );
}

#[test]
fn dx7_algorithms_order_current_sample_edges_and_preserve_delayed_feedback() {
    for number in 1..=32 {
        let topology = algorithm(number).unwrap();
        let order = topology.operator_order();
        let mut sorted = order;
        sorted.sort_unstable();
        assert_eq!(sorted, [1, 2, 3, 4, 5, 6]);
        for &(source, destination) in topology.edges() {
            assert!(
                order.iter().position(|&n| n == source).unwrap()
                    < order.iter().position(|&n| n == destination).unwrap()
            );
        }
    }
    let first = algorithm(1).unwrap();
    assert_eq!(first.edges(), &[(2, 1), (6, 5), (5, 4), (4, 3)]);
    assert_eq!(first.operator_order(), [6, 5, 4, 3, 2, 1]);
    assert_eq!(first.carriers(), &[1, 3]);
    assert_eq!(algorithm(4).unwrap().feedback(), (4, 6));
    assert_eq!(algorithm(6).unwrap().feedback(), (5, 6));
    let branch = algorithm(23).unwrap();
    assert_eq!(branch.edges(), &[(3, 2), (6, 4), (6, 5)]);
    assert_eq!(branch.operator_order(), [6, 5, 4, 3, 2, 1]);
    assert_eq!(branch.carriers(), &[1, 2, 4, 5]);
    let last = algorithm(32).unwrap();
    assert!(last.edges().is_empty());
    assert_eq!(last.carriers(), &[1, 2, 3, 4, 5, 6]);
    assert!(algorithm(0).is_err());
    assert!(algorithm(33).is_err());
}

#[test]
fn shared_instrument_patches_round_trip_as_yamaha_edit_buffers() {
    for instrument in [
        include_str!("../../../conformance/tx81z-output.json"),
        include_str!("../../../conformance/wt11-instrument.json"),
    ] {
        let score: Value = serde_json::from_str(instrument).unwrap();
        let voice = &score["body"]["voices"][0];
        let mut wire = json!({
            "yamaha": voice["yamaha"],
            "patch": voice["patch"],
            "additional": voice["additional"],
        });
        if let Some(additional2) = voice.get("additional2") {
            wire["additional2"] = additional2.clone();
        }
        let patch = parse_yamaha_patch(&wire.to_string(), Format::Json).unwrap();
        assert_eq!(patch.parameter_diagnostic(), None);
        assert_eq!(
            serde_json::from_str::<Value>(&yamaha_patch_text(&patch, Format::Json).unwrap())
                .unwrap(),
            wire
        );
        let toml = yamaha_patch_text(&patch, Format::Toml).unwrap();
        assert_eq!(parse_yamaha_patch(&toml, Format::Toml).unwrap(), patch);
    }
}

#[test]
fn dx7_packed_and_unpacked_voices_decode_the_same_fields() {
    let mut packed = [0; 128];
    let mut unpacked = [0; 155];
    packed[85..102].copy_from_slice(&[
        99, 80, 60, 50, 10, 20, 30, 40, 48, 78, 87, 14, 118, 29, 97, 63, 95,
    ]);
    unpacked[105..126].copy_from_slice(&[
        99, 80, 60, 50, 10, 20, 30, 40, 48, 78, 87, 2, 3, 6, 1, 7, 97, 1, 31, 95, 14,
    ]);
    packed[111..118].copy_from_slice(&[13, 95, 90, 99, 87, 123, 48]);
    let globals = [1, 95, 90, 99, 87, 1, 5, 7, 48];
    unpacked[136..145].copy_from_slice(&globals);
    let expected = Dx7Operator {
        number: 1,
        rates: [99, 80, 60, 50],
        levels: [10, 20, 30, 40],
        breakpoint: 48,
        left_depth: 78,
        right_depth: 87,
        left_curve: 2,
        right_curve: 3,
        rate_scaling: 6,
        amplitude_modulation_sensitivity: 1,
        key_velocity_sensitivity: 7,
        output_level: 97,
        fixed_frequency: true,
        coarse: 31,
        fine: 95,
        detune: 14,
    };
    for data in [packed.as_slice(), unpacked.as_slice()] {
        let voice = Dx7Voice::new(data).unwrap();
        assert_eq!(voice.operator(1), Ok(expected));
        let operators = voice.operators().unwrap();
        assert_eq!(
            operators.map(|operator| operator.number),
            [1, 2, 3, 4, 5, 6]
        );
        assert_eq!(operators[0], expected);
        assert_eq!(voice.operator(6).unwrap().rates, [0; 4]);
        assert!(voice.operator(0).is_err());
        assert!(voice.operator(7).is_err());
        assert_eq!(voice.global_parameters(), Ok(globals));
        assert_eq!(voice.data(), data);
    }
    packed[116] = (packed[116] & !14) | (6 << 1);
    let voice = Dx7Voice::new(&packed).unwrap();
    assert_eq!(
        voice.global_parameters().unwrap_err(),
        "DX7 parameter 142 must be from 0 through 5"
    );
    unpacked[122] = 2;
    let voice = Dx7Voice::new(&unpacked).unwrap();
    assert!(voice.operator(1).unwrap().fixed_frequency);
    assert_eq!(
        voice.global_parameters().unwrap_err(),
        "DX7 oscillator mode must be 0 or 1"
    );
}

#[test]
fn dx7_keeps_packed_and_unpacked_bytes_and_reports_invalid_parameters() {
    for (length, width, algorithm, title) in [(128, 17, 110, 118), (155, 21, 134, 145)] {
        let mut bytes = vec![0; length];
        bytes[algorithm] = 31;
        bytes[title..title + 10].copy_from_slice(b"DX7 patch ");
        // The last operator block is OP1 in both dump layouts.
        bytes[5 * width + 8] = 100;
        let patch = Patch::dx7(&bytes).unwrap();
        let Patch::Dx7(voice) = &patch else {
            panic!("expected DX7");
        };
        assert_eq!(voice.packed(), length == 128);
        assert_eq!(voice.algorithm(), 32);
        assert_eq!(voice.title(), "DX7 patch ");
        assert_eq!(voice.data(), bytes);
        assert_eq!(
            patch.parameter_diagnostic().as_deref(),
            Some("DX7 operator 1 has invalid breakpoint")
        );
        assert_eq!(
            parse_yamaha_patch(
                &yamaha_patch_text(&patch, Format::Toml).unwrap(),
                Format::Toml
            )
            .unwrap(),
            patch
        );
    }
}

#[test]
fn tx81z_and_wt11_report_the_same_invalid_byte_in_different_operator_orders() {
    let voice = [0; 93];
    let mut additional = [0; 23];
    additional[5 + 3] = 8;
    for (patch, expected) in [
        (
            Patch::tx81z(&voice, &additional).unwrap(),
            "TX81Z additional operator 3 has invalid waveform",
        ),
        (
            Patch::wt11(&voice, &additional, &[0; 10]).unwrap(),
            "WT11 additional operator 2 has invalid waveform",
        ),
    ] {
        assert_eq!(patch.parameter_diagnostic().as_deref(), Some(expected));
    }
    let mut aftertouch = [0; 10];
    aftertouch[2] = 101;
    let patch = Patch::wt11(&voice, &[0; 23], &aftertouch).unwrap();
    assert_eq!(
        patch.parameter_diagnostic().as_deref(),
        Some("WT11 aftertouch has invalid pitch_bias")
    );
}

#[test]
fn malformed_wire_bytes_fail_and_hex_normalizes_like_python() {
    let mut bytes = [0; 128];
    bytes[0] = 128;
    assert!(Patch::dx7(&bytes).is_err());
    assert!(Patch::tx81z(&[0; 93], &[0; 22]).is_err());
    assert!(Patch::wt11(&[0; 93], &[0; 23], &[0; 11]).is_err());
    let malformed = json!({"yamaha": "dx7", "patch": "0 0".repeat(128)});
    assert!(parse_yamaha_patch(&malformed.to_string(), Format::Json).is_err());
    let separated = json!({"yamaha":"dx7","patch":"0A\t".repeat(128)});
    assert_eq!(
        parse_yamaha_patch(&separated.to_string(), Format::Json).unwrap(),
        Patch::dx7(&[10; 128]).unwrap()
    );
}

#[test]
fn shared_yamaha_instruments_preserve_patches_and_routing() {
    for (text, outputs, lfos) in [
        (include_str!("../../../conformance/tx81z-output.json"), 1, 0),
        (include_str!("../../../conformance/tx81z-lfo.json"), 1, 1),
        (
            include_str!("../../../conformance/wt11-instrument.json"),
            0,
            0,
        ),
    ] {
        let score: Value = serde_json::from_str(text).unwrap();
        let limits = PreparationLimits::default();
        let body =
            parse_synth_instrument(&score["body"].to_string(), Format::Json, limits).unwrap();
        let VoiceSource::Yamaha { patch, .. } = body.voices().voices()[0].source() else {
            panic!("expected Yamaha source");
        };
        assert_eq!(patch.parameter_diagnostic(), None);
        assert_eq!(body.tx81z_outputs().len(), outputs);
        assert_eq!(body.tx81z_lfos().len(), lfos);
        for format in [Format::Json, Format::Toml] {
            let text = synth_instrument_text(&body, format).unwrap();
            let restored = parse_synth_instrument(&text, format, limits).unwrap();
            assert_eq!(
                serde_json::to_value(restored).unwrap(),
                serde_json::to_value(&body).unwrap()
            );
        }
    }
}

#[test]
fn tx81z_instruments_require_valid_output_membership_and_lfo_owners() {
    let score: Value =
        serde_json::from_str(include_str!("../../../conformance/tx81z-lfo.json")).unwrap();
    for (field, invalid, expected) in [
        ("/tx81z_outputs", json!([]), "Unrouted TX81Z voices"),
        (
            "/tx81z_outputs/0/voices/0",
            json!("missing"),
            "existing TX81Z templates",
        ),
        (
            "/tx81z_lfos/0/first",
            json!("missing"),
            "owners must be group members",
        ),
        (
            "/tx81z_lfos/0/routes/patch",
            json!("second"),
            "routing requires an owner",
        ),
    ] {
        let mut body = score["body"].clone();
        *body.pointer_mut(field).unwrap() = invalid;
        let error = parse_synth_instrument(
            &body.to_string(),
            Format::Json,
            PreparationLimits::default(),
        )
        .unwrap_err();
        assert!(error.to_string().contains(expected), "{error}");
    }
}

#[test]
fn shared_synth_scores_preserve_the_port_contract_and_body() {
    let limits = PreparationLimits::default();
    for text in [
        include_str!("../../../conformance/tx81z-output.json"),
        include_str!("../../../conformance/tx81z-lfo.json"),
        include_str!("../../../conformance/wt11-instrument.json"),
    ] {
        let score = ufor::codec::parse_score(text, Format::Json, limits).unwrap();
        let Score::SynthInstrument(instrument) = &score else {
            panic!("expected a synth instrument score");
        };
        assert_eq!(instrument.output().stream.channels, ["left", "right"]);
        assert_eq!(
            instrument.timebases()[0].name(),
            &instrument.input().stream.timebase
        );
        for format in [Format::Json, Format::Toml] {
            let serialized = ufor::codec::score_text(&score, format).unwrap();
            assert_eq!(
                ufor::codec::parse_score(&serialized, format, limits).unwrap(),
                score
            );
        }
    }
}

#[test]
fn synth_scores_reject_inconsistent_ports_and_shared_output_routes() {
    let score: Value =
        serde_json::from_str(include_str!("../../../conformance/tx81z-output.json")).unwrap();
    let limits = PreparationLimits::default();
    for (field, invalid, expected) in [
        (
            "/inputs/0/stream/timebase",
            json!("missing"),
            "unknown timebase",
        ),
        (
            "/inputs/0/stream/kinds/0",
            json!("release"),
            "native performance events",
        ),
        (
            "/outputs/0/stream/channels",
            json!(["left", "left"]),
            "distinct nonempty channel names",
        ),
        (
            "/body/tx81z_outputs/0/channels/0/output",
            json!("center"),
            "mono input and known outputs",
        ),
    ] {
        let mut document = score.clone();
        *document.pointer_mut(field).unwrap() = invalid;
        let error =
            ufor::codec::parse_score(&document.to_string(), Format::Json, limits).unwrap_err();
        assert!(error.to_string().contains(expected), "{error}");
    }
}

#[test]
fn synth_scores_count_the_envelope_and_body_under_one_budget() {
    let text = include_str!("../../../conformance/tx81z-lfo.json");
    let score: Value = serde_json::from_str(text).unwrap();
    let body = score["body"].to_string();
    let required = (1..100)
        .find(|&records| {
            parse_synth_instrument(
                &body,
                Format::Json,
                PreparationLimits::new(records).unwrap(),
            )
            .is_ok()
        })
        .unwrap();
    assert_eq!(required + 8, 19);
    for (records, accepted) in [(required + 7, false), (required + 8, true)] {
        assert_eq!(
            ufor::codec::parse_score(text, Format::Json, PreparationLimits::new(records).unwrap())
                .is_ok(),
            accepted,
        );
    }
}

#[test]
fn dx7_instrument_keeps_performance_settings_and_rejects_a_second_envelope() {
    let mut body = json!({"voices":[{
        "name":"dx7", "yamaha":"dx7", "patch":"00".repeat(155),
        "mapping":{"lowest_key":0,"highest_key":127,"reference_pitch_hz":440},
        "channels":[{"input":"mono","output":"left","gain":1}],
        "performance":{"pitch_bend_range":12,"breath":{"range":35,"pitch":true}}
    }]});
    let parse = |value: &Value| {
        parse_synth_instrument(
            &value.to_string(),
            Format::Json,
            PreparationLimits::default(),
        )
    };
    let instrument = parse(&body).unwrap();
    let VoiceSource::Yamaha {
        performance: Some(performance),
        ..
    } = instrument.voices().voices()[0].source()
    else {
        panic!("expected DX7 performance settings");
    };
    assert_eq!(performance.pitch_bend_range, 12);
    assert!(performance.breath.pitch);
    assert_eq!(performance.breath.range, 35);
    body["voices"][0]["performance"]["pitch_bend_range"] = json!(13);
    assert!(parse(&body).is_err());
    body["voices"][0]["performance"]["pitch_bend_range"] = json!(2);
    body["voices"][0]["envelope"] = json!({"segments":[{"duration":"0 s","to":1}]});
    assert!(
        parse(&body)
            .unwrap_err()
            .to_string()
            .contains("patch operator envelopes")
    );
}
#[test]
fn wt11_exposes_pitch_and_aftertouch_and_reorders_only_operator_blocks() {
    let mut voice = [0; 93];
    for (block, marker) in voice[..52].chunks_exact_mut(13).zip([4, 2, 3, 1]) {
        block.fill(marker);
    }
    voice[75] = 100;
    voice[87..].copy_from_slice(&[3, 40, 99, 0, 50, 99]);
    let mut additional = [0; 23];
    for (block, marker) in additional[..20].chunks_exact_mut(5).zip([4, 2, 3, 1]) {
        block.fill(marker);
    }
    additional[20..].copy_from_slice(&[7, 23, 45]);
    let additional2 = [95, 88, 50, 77, 1, 2, 3, 4, 5, 6];
    let Patch::Wt11(patch) = Patch::wt11(&voice, &additional, &additional2).unwrap() else {
        panic!("expected a WT11 patch");
    };
    let (ordered_voice, ordered_additional) = patch.tx81z_operator_order();
    for (slot, marker) in [4, 3, 2, 1].into_iter().enumerate() {
        assert_eq!(&ordered_voice[slot * 13..slot * 13 + 13], &[marker; 13]);
        assert_eq!(&ordered_additional[slot * 5..slot * 5 + 5], &[marker; 5]);
    }
    assert_eq!(&ordered_voice[52..], &voice[52..]);
    assert_eq!(&ordered_additional[20..], &additional[20..]);
    assert_eq!(patch.data(), &voice);
    assert_eq!(patch.additional(), &additional);
    assert_eq!(patch.additional2(), &additional2);
    assert_eq!(
        patch.pitch_envelope(),
        Ok(Wt11PitchEnvelope {
            rates: [3, 40, 99],
            levels: [0, 50, 99]
        })
    );
    assert_eq!(
        patch.aftertouch(),
        Ok(Wt11Aftertouch {
            pitch: 95,
            amplitude: 88,
            pitch_bias: 50,
            eg_bias: 77
        })
    );
}
