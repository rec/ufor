use serde_json::{Value, json};
use std::collections::BTreeMap;
use ufor::codec::{self, Format};
use ufor::effects::{
    bitcrusher, compressor, dynamics, granular, highpass, phaser, resonant_delay, reverb, smoothing,
};
use ufor::envelfo::PreparationLimits;
use ufor::modulation::Parameter;

#[test]
fn modal_bank_placements_and_limits() {
    let case: Value =
        serde_json::from_str(include_str!("../../../conformance/modal-bank.json")).unwrap();
    let limits = PreparationLimits::default();
    let graph =
        codec::parse_effect_topology(&case["graph"].to_string(), Format::Json, limits).unwrap();
    for value in case["actions"].as_array().unwrap() {
        let action = codec::parse_effect_action(&value.to_string(), Format::Json).unwrap();
        graph.prepare_action(&action).unwrap();
    }
    let processor = &case["graph"]["processors"][0];
    let bank = &processor["bank"];
    let effect =
        codec::parse_effect_processor(&processor.to_string(), Format::Json, limits).unwrap();
    let settings = effect.modal_bank().unwrap();
    assert_eq!(settings.modes()[0].frequency_hz, 440.0);
    assert_eq!(settings.modes()[0].decay_seconds, 2.0);
    let mut synth = json!({"voices":[case["voice"]]});
    synth["voices"][0]["processing"] = json!({"modal_bank":bank});
    let voices = codec::parse_synth_voices(&synth.to_string(), Format::Json, limits).unwrap();
    assert_eq!(
        voices.voices()[0].settings().processing().modal_bank(),
        Some(settings)
    );
    synth["voices"][0]["modulation"]["parameters"][1]["maximum"] = json!(1.1);
    assert!(codec::parse_synth_voices(&synth.to_string(), Format::Json, limits).is_err());
    let mut sample: Value =
        serde_json::from_str(include_str!("../../../conformance/instrument.json")).unwrap();
    sample["body"]["slots"][0]["processing"]["modal_bank"] = bank.clone();
    let score = codec::parse_score(&sample.to_string(), Format::Json, limits).unwrap();
    assert!(
        codec::score_text(&score, Format::Json)
            .unwrap()
            .contains("modal_bank")
    );
    sample["body"]["settings"]["processing"]["modal_bank"] = bank.clone();
    assert!(codec::parse_score(&sample.to_string(), Format::Json, limits).is_err());
    let too_many = json!({"modes":vec![bank["modes"][0].clone();65]});
    for fields in case["invalid"]
        .as_array()
        .unwrap()
        .iter()
        .chain([&too_many])
    {
        let mut bad = processor.clone();
        bad["bank"]
            .as_object_mut()
            .unwrap()
            .extend(fields.as_object().unwrap().clone());
        assert!(codec::parse_effect_processor(&bad.to_string(), Format::Json, limits).is_err());
    }
}

#[test]
fn mix_keeps_cancelled_signal_and_distinguishes_product_and_sum_overflow() {
    use ufor::effects::mix::{MixError, absolute_row_sum, weighted_sum};
    use ufor::modulation::math::CalculationError;

    let mut scratch = [0.0; 3];
    assert_eq!(
        weighted_sum([(1e16, 1.0), (1.0, 1.0), (1e16, -1.0)], &mut scratch).unwrap(),
        1.0
    );
    assert_eq!(
        weighted_sum([(f64::MAX, 2.0)], &mut scratch),
        Err(MixError::Product)
    );
    assert_eq!(
        weighted_sum([(f64::MAX, 1.0); 2], &mut scratch),
        Err(MixError::Sum(CalculationError::NonFinite))
    );
    assert_eq!(absolute_row_sum([0.5, -0.5], &mut scratch).unwrap(), 1.0);
    assert!(absolute_row_sum([0.5, -0.5, f64::EPSILON], &mut scratch).unwrap() > 1.0);
}

#[test]
fn selector_fade_retargets_from_current_gain_and_lands_at_the_endpoint() {
    use std::num::NonZeroUsize;
    use ufor::effects::mix::SelectorFade;

    let duration = NonZeroUsize::new(4).unwrap();
    let mut fade = SelectorFade::steady(true);
    fade.retarget(false, duration);
    assert_eq!(fade.value, 1.0);
    fade.advance();
    assert_eq!(fade.value, 0.75);
    fade.retarget(true, duration);
    assert_eq!(fade.value, 0.75);
    fade.advance();
    assert_eq!(fade.value, 0.8125);
    fade.retarget(true, duration);
    for _ in 0..3 {
        fade.advance();
    }
    assert_eq!(fade.value, 1.0);
    assert_eq!(fade.remaining, 0);
}

#[test]
fn octave_divider_toggles_on_armed_crossings_and_resets_at_the_floor() {
    use ufor::effects::peak::{Follower, OctaveState};

    let case: Value =
        serde_json::from_str(include_str!("../../../conformance/octave-divider.json")).unwrap();
    let threshold = case["processors"][0]["threshold"].as_f64().unwrap();
    let controls = [threshold, 0.0, 0.0];
    let mut follower = Follower::default();
    let mut octave = OctaveState::default();
    for (input, expected) in [
        (0.5, 0.0),
        (-0.5, 0.0),
        (0.25, 0.25),
        (0.5, 0.5),
        (-0.5, 0.5),
        (0.25, -0.25),
        (0.0, 0.0),
        (0.5, 0.0),
    ] {
        let actual = octave
            .advance(&mut follower, input, controls, 48_000.0, 1e-30)
            .unwrap();
        assert_eq!(actual, expected);
    }
}

#[test]
fn transient_shaper_applies_rise_and_decay_gains_from_linked_peak_detectors() {
    use ufor::effects::peak::TransientState;

    let case: Value =
        serde_json::from_str(include_str!("../../../conformance/transient-shaper.json")).unwrap();
    let processor = codec::parse_effect_processor(
        &case["processors"][0].to_string(),
        Format::Json,
        PreparationLimits::default(),
    )
    .unwrap();
    let attack = processor
        .resolve_target("attack_gain_db")
        .unwrap()
        .default_value;
    let sustain = processor
        .resolve_target("sustain_gain_db")
        .unwrap()
        .default_value;
    let mut state = TransientState::default();
    let rate = 48_000.0;
    let fast = -(-1.0_f64 / (0.001 * rate)).exp_m1();
    let slow = -(-1.0_f64 / (0.01 * rate)).exp_m1();
    let expected = 10_f64.powf(attack * (fast - slow) / fast / 20.0);
    assert!((state.advance(1.0, attack, sustain, rate).unwrap() - expected).abs() < 1e-14);
    state.fast = 1.0;
    state.slow = 1.0;
    assert!(state.advance(0.0, attack, sustain, rate).unwrap() < 1.0);
    assert!(state.advance(-1.0, attack, sustain, rate).is_err());
}

#[test]
fn frequency_shifter_pairs_odd_taps_and_advances_after_rotating() {
    use ufor::effects::frequency_shifter::{HilbertFir, LATENCY, ShiftFrame};

    let hilbert = HilbertFir::default();
    let before = hilbert.quadrature(|lag| f64::from(lag == LATENCY - 1));
    let after = hilbert.quadrature(|lag| f64::from(lag == LATENCY + 1));
    assert!((before + std::f64::consts::FRAC_2_PI).abs() < 1e-5);
    assert_eq!(before, -after);
    assert_eq!(hilbert.quadrature(|lag| f64::from(lag == LATENCY)), 0.0);
    assert_eq!(hilbert.quadrature(|_| 1.0), 0.0);

    let case: Value =
        serde_json::from_str(include_str!("../../../conformance/frequency-shifter.json")).unwrap();
    let shift_hz = case["shift_hz"].as_f64().unwrap();
    let first = ShiftFrame::new(0.0, shift_hz, 48_000.0).unwrap();
    assert_eq!(first.translate(0.5, 1.0), 0.5);
    assert_eq!(first.next_phase, 1.0 + shift_hz / 48_000.0);
    let held = ShiftFrame::new(0.25, 0.0, 48_000.0).unwrap();
    assert_eq!(held.next_phase, 0.25);
    assert_eq!(held.translate(0.0, 0.5), -0.5);
    assert_eq!(
        ShiftFrame::new(0.0, -f64::EPSILON, 48_000.0)
            .unwrap()
            .next_phase,
        0.0
    );
    assert!(ShiftFrame::new(0.0, 2001.0, 48_000.0).is_err());
}

#[test]
fn modulated_delay_reads_the_current_channel_phase_before_advancing() {
    use ufor::effects::delay::{advance_phase, modulated_frames};
    use ufor::envelfo::Waveform;

    let case: Value =
        serde_json::from_str(include_str!("../../../conformance/vibrato-tremolo.json")).unwrap();
    let vibrato = &case["vibrato"];
    let base = vibrato["base_delay_seconds"].as_f64().unwrap();
    let depth = vibrato["depth_seconds"].as_f64().unwrap();
    let rate_hz = vibrato["rate_hz"].as_f64().unwrap();
    let rate = 48_000.0;
    for (waveform, phase, offset, expected) in [
        (Waveform::Sine, 0.875, 0.375, 264.0),
        (Waveform::Sine, 0.0, 0.75, 216.0),
        (Waveform::Square, 0.5, 0.0, 216.0),
        (Waveform::Square, 0.0, 1.0, 264.0),
        (Waveform::Triangle, 0.25, 0.0, 240.0),
        (Waveform::Triangle, 0.5, 0.0, 264.0),
    ] {
        let actual = modulated_frames(waveform, phase, offset, base, depth, rate).unwrap();
        assert!((actual - expected).abs() < 1e-12);
    }
    assert_eq!(advance_phase(0.0, rate_hz, rate).unwrap(), rate_hz / rate);
    assert_eq!(advance_phase(0.875, rate / 4.0, rate).unwrap(), 0.125);
    assert_eq!(advance_phase(0.5, 0.0, rate).unwrap(), 0.5);
    assert_eq!(
        modulated_frames(Waveform::Sine, 0.0, 0.0, 0.00001, 0.0, rate).unwrap(),
        1.0
    );
    assert!(advance_phase(0.5, f64::MAX, 0.25).is_err());
    assert!(modulated_frames(Waveform::Sine, 0.0, 0.0, depth, depth, rate).is_err());
}

#[test]
fn delay_taps_interpolate_across_the_ring_boundary() {
    use ufor::effects::delay::LinearTap;

    let history = [20.0, 10.0, 15.0, 18.0];
    for (delay, expected) in [(0.0, 20.0), (0.25, 19.5), (1.5, 16.5), (4.0, 20.0)] {
        let tap = LinearTap::new(0, history.len(), delay).unwrap();
        assert_eq!(tap.read(|index| history[index]), expected);
    }
    assert!(LinearTap::new(0, history.len(), 4.25).is_err());
    assert!(LinearTap::new(0, 0, 0.0).is_err());
}

#[test]
fn retiming_preserves_each_retiring_heads_deadline_and_residual_gain() {
    use ufor::effects::delay::{ReadHead, advance_heads, retime};

    let mut current = 0;
    let mut heads = [ReadHead::default(); 3];
    heads[0] = ReadHead {
        delay: 1.0,
        gain: 1.0,
        active: true,
        ..ReadHead::default()
    };
    retime(&mut heads, &mut current, 2.0, 2).unwrap();
    assert_eq!(heads.map(|head| head.gain), [1.0, 0.0, 0.0]);
    advance_heads(&mut heads, current);
    retime(&mut heads, &mut current, 3.0, 2).unwrap();
    assert_eq!(heads.map(|head| head.gain), [0.5, 0.5, 0.0]);
    assert!(retime(&mut heads, &mut current, 4.0, 2).is_err());
    advance_heads(&mut heads, current);
    retime(&mut heads, &mut current, 3.0, 2).unwrap();
    assert_eq!(heads.map(|head| head.gain), [0.0, 0.25, 0.75]);
    retime(&mut heads, &mut current, 4.0, 2).unwrap();
    assert_eq!(heads.map(|head| head.gain), [0.0, 0.25, 0.75]);
    advance_heads(&mut heads, current);
    retime(&mut heads, &mut current, 4.0, 2).unwrap();
    assert_eq!(heads.map(|head| head.gain), [0.625, 0.0, 0.375]);
}

#[test]
fn state_variable_filter_preserves_state_under_cutoff_and_q_changes() {
    use ufor::effects::state_variable::Coefficients;

    let standard = Coefficients::new(12_000.0, 1.0, 48_000.0).unwrap();
    let impulse = standard.step(1.0, [0.0; 2]);
    assert!((impulse.low - 1.0 / 3.0).abs() < 1e-14);
    assert!((impulse.band - 1.0 / 3.0).abs() < 1e-14);
    let small_q = Coefficients::new(12_000.0, f64::MIN_POSITIVE / 16.0, 48_000.0).unwrap();
    assert!((small_q.step(1.0, [0.0; 2]).band - 1.0).abs() < 1e-14);

    let mut state = impulse.state;
    let other = Coefficients::new(18_000.0, 0.2, 48_000.0).unwrap();
    for coefficients in [standard, other].into_iter().cycle().take(100) {
        let next = coefficients.step(0.0, state).state;
        let previous_norm = state[0].hypot(state[1]);
        let next_norm = next[0].hypot(next[1]);
        // A step with zero band response preserves the norm in exact arithmetic.
        // Allow roundoff from the integrator arithmetic and the platform hypot.
        assert!(
            next_norm <= previous_norm * (1.0 + 8.0 * f64::EPSILON),
            "filter state norm grew from {previous_norm} to {next_norm}",
        );
        state = next;
    }
    assert!(state[0].hypot(state[1]) < 1e-12);
    assert!(Coefficients::new(24_000.0, 1.0, 48_000.0).is_err());
    assert!(Coefficients::new(12_000.0, 0.0, 48_000.0).is_err());
}

#[test]
fn waveshaper_curves_and_taps_follow_the_fixed_oversampling_profile() {
    use ufor::effects::waveshaper::{Curve, halfband_coefficients};

    let taps = halfband_coefficients();
    assert!((taps.iter().sum::<f64>() - 1.0).abs() < 1e-14);
    assert!((taps[32] - 0.5).abs() < 1e-5);
    for (index, tap) in taps.iter().enumerate() {
        assert!((tap - taps[64 - index]).abs() < 1e-15);
        if index % 2 == 0 && index != 32 {
            assert_eq!(*tap, 0.0);
        }
    }
    assert_eq!(Curve::Hard.apply(2.0), 1.0);
    assert!((Curve::Soft.apply(1.0) - 0.761_594_155_955_764_9).abs() < 1e-15);
    assert_eq!(Curve::Fold.apply(-1.5), -0.5);
    assert_eq!(Curve::Fold.apply(2.5), -0.5);
    assert_eq!(Curve::HalfWave.apply(-0.25), 0.0);
    assert_eq!(Curve::FullWave.apply(-0.25), 0.25);
}

#[test]
fn gate_uses_the_current_hold_and_resets_it_in_the_hysteresis_band() {
    let case: Value =
        serde_json::from_str(include_str!("../../../conformance/gate-expander.json")).unwrap();
    let gate = codec::parse_effect_processor(
        &case["graph"]["processors"][0].to_string(),
        Format::Json,
        PreparationLimits::default(),
    )
    .unwrap();
    let threshold = gate.resolve_target("threshold_db").unwrap().default_value;
    let hysteresis = gate.resolve_target("hysteresis_db").unwrap().default_value;
    let hold = gate.resolve_target("hold_seconds").unwrap().default_value;
    let rate = 48_000.0;
    assert_eq!(dynamics::gate_hold_frames(hold, rate).unwrap(), 480);
    assert_eq!(dynamics::gate_hold_frames(1.5 / rate, rate).unwrap(), 2);

    let mut state = dynamics::GateState::default();
    let mut parameters = [threshold, hysteresis, hold, 0.0, 0.0];
    let in_band = 10_f64.powf((threshold - hysteresis / 2.0) / 20.0);
    assert_eq!(state.advance(in_band, parameters, rate).unwrap(), 0.0);
    assert_eq!(state.advance(1.0, parameters, rate).unwrap(), 1.0);
    for _ in 0..480 {
        assert_eq!(state.advance(0.0, parameters, rate).unwrap(), 1.0);
    }
    assert_eq!(state.advance(in_band, parameters, rate).unwrap(), 1.0);
    assert_eq!(state.advance(0.0, parameters, rate).unwrap(), 1.0);
    parameters[2] = 1.0 / rate;
    assert_eq!(state.advance(0.0, parameters, rate).unwrap(), 0.0);
}

#[test]
fn expander_and_limiter_apply_the_authored_gain_laws() {
    let parameters = [-40.0, 2.0, 0.0, 0.0];
    let rate = 48_000.0;
    let reduced = dynamics::expand_gain(1.0, 0.001, parameters, rate).unwrap();
    assert!((reduced - 0.1).abs() < 1e-14);
    assert_eq!(
        dynamics::expand_gain(1.0, 0.0, parameters, rate).unwrap(),
        0.0
    );
    assert_eq!(
        dynamics::expand_gain(0.0, 0.0, [-40.0, 1.0, 0.0, 0.0], rate).unwrap(),
        1.0
    );

    let case: Value =
        serde_json::from_str(include_str!("../../../conformance/limiter.json")).unwrap();
    let limiter = codec::parse_effect_processor(
        &case["processors"][0].to_string(),
        Format::Json,
        PreparationLimits::default(),
    )
    .unwrap();
    let ceiling_db = limiter.resolve_target("ceiling_db").unwrap().default_value;
    let release = limiter
        .resolve_target("release_seconds")
        .unwrap()
        .default_value;
    let (gain, ceiling) = dynamics::limit_gain(1.0, 2.0, ceiling_db, release, rate).unwrap();
    assert!((ceiling - 0.891_250_938_133_745_6).abs() < 1e-14);
    assert_eq!(gain * 2.0, ceiling);
    let mut recovered = gain;
    for _ in 0..2400 {
        (recovered, _) = dynamics::limit_gain(recovered, 0.0, ceiling_db, release, rate).unwrap();
    }
    assert!(((1.0 - recovered) / (1.0 - gain) - (-1_f64).exp()).abs() < 1e-13);
    assert!(dynamics::limit_gain(gain, -1.0, ceiling_db, release, rate).is_err());
}

#[test]
fn compressor_target_reduction_matches_the_shared_knee_curve() {
    let case: Value =
        serde_json::from_str(include_str!("../../../conformance/compressor.json")).unwrap();
    let processor = &case["graph"]["processors"][0];
    let threshold = processor["threshold_db"].as_f64().unwrap();
    let ratio = processor["ratio"].as_f64().unwrap();
    let knee = processor["knee_db"].as_f64().unwrap();
    for point in case["soft_knee"].as_array().unwrap() {
        let relative_db = point["relative_level_db"].as_f64().unwrap();
        let peak = 10_f64.powf((threshold + relative_db) / 20.0);
        let expected = point["gain_reduction_db"].as_f64().unwrap();
        let actual = compressor::target_reduction(peak, threshold, ratio, knee).unwrap();
        assert!(
            (actual - expected).abs() < 1e-12,
            "relative level {relative_db}"
        );
    }
    assert_eq!(
        compressor::target_reduction(1.0, threshold, ratio, 0.0).unwrap(),
        -9.0
    );
    assert_eq!(
        compressor::target_reduction(0.0, threshold, ratio, knee).unwrap(),
        0.0
    );
    assert_eq!(
        compressor::target_reduction(1.0, threshold, 1.0, knee).unwrap(),
        0.0
    );
    assert!(compressor::target_reduction(-1.0, threshold, ratio, knee).is_err());
    assert!(compressor::target_reduction(1.0, threshold, 0.5, knee).is_err());
    assert!(compressor::target_reduction(1.0, threshold, ratio, f64::INFINITY).is_err());
}

#[test]
fn bitcrusher_rounds_signed_ties_and_clips_to_the_integer_range() {
    let input = [-2.0, -0.25, 0.25, 2.0];
    let mut output = [0.0; 4];
    bitcrusher::quantize_frame(&input, &mut output, 2).unwrap();
    assert_eq!(output, [-1.0, -0.5, 0.5, 0.5]);
    bitcrusher::quantize_frame(&input, &mut output, 1).unwrap();
    assert_eq!(output, [-1.0, 0.0, 0.0, 0.0]);
    bitcrusher::quantize_frame(&input, &mut output, 24).unwrap();
    assert_eq!(output[3], 1.0 - 2.0_f64.powi(-23));
    let mut output = [0.25; 2];
    assert!(bitcrusher::quantize_frame(&[0.0, f64::NAN], &mut output, 8).is_err());
    assert!(bitcrusher::quantize_frame(&[0.0], &mut output, 8).is_err());
    assert!(bitcrusher::quantize_frame(&[0.0, 0.0], &mut output, 25).is_err());
    assert_eq!(output, [0.25; 2]);
}

#[test]
fn one_pole_weight_preserves_zero_and_slow_attack_times() {
    let rate = 48_000.0;
    assert_eq!(smoothing::coefficient(0.0, rate).unwrap(), 1.0);
    let weight = smoothing::coefficient(0.001, rate).unwrap();
    let distance = (1.0 - weight).powi(48);
    assert!((distance - (-1.0_f64).exp()).abs() < 1e-14);
    let slow = smoothing::coefficient(1e15, rate).unwrap();
    assert!((slow * (rate * 1e15) - 1.0).abs() < 1e-14);
    assert!(smoothing::coefficient(-1.0, rate).is_err());
    assert!(smoothing::coefficient(f64::INFINITY, rate).is_err());
    assert!(smoothing::coefficient(0.001, 0.0).is_err());
}

#[test]
fn highpass_coefficient_matches_the_shared_cutoff() {
    let case: Value =
        serde_json::from_str(include_str!("../../../conformance/highpass.json")).unwrap();
    let processor = codec::parse_effect_processor(
        &case["graph"]["processors"][0].to_string(),
        Format::Json,
        PreparationLimits::default(),
    )
    .unwrap();
    let cutoff = processor.resolve_target("cutoff_hz").unwrap().default_value;
    let rate = case["sample_rate"].as_f64().unwrap();
    let coefficient = highpass::coefficient(cutoff, rate).unwrap();
    assert!((coefficient - (-0.9973854270966023)).abs() < 1e-14);
    assert!(highpass::coefficient(rate / 2.0, rate).is_err());
    assert!(highpass::coefficient(f64::MIN_POSITIVE, rate).is_err());
    assert!(highpass::coefficient(cutoff, f64::INFINITY).is_err());
}

#[test]
fn resonant_delay_tuning_and_loss_remain_stable() {
    let (frames, coefficient) = resonant_delay::tuning(440.0, 6_000.0, 48_000.0).unwrap();
    assert_eq!(frames, 107);
    assert!((coefficient - 0.06080733360883674).abs() < 1e-13);
    let gain = resonant_delay::loss(440.0, 1.0).unwrap();
    assert!((gain.powi(440) - 0.001).abs() < 1e-14);
    assert!(resonant_delay::tuning(12_001.0, 6_000.0, 48_000.0).is_err());
    assert!(resonant_delay::tuning(440.0, 24_000.0, 48_000.0).is_err());
    assert!(resonant_delay::loss(440.0, f64::MAX).is_err());
}

#[test]
fn phaser_coefficients_follow_the_shared_swept_frequencies() {
    let case: Value =
        serde_json::from_str(include_str!("../../../conformance/phaser.json")).unwrap();
    let graph = case["graph"].to_string();
    let limits = PreparationLimits::default();
    let topology = codec::parse_effect_topology(&graph, Format::Json, limits).unwrap();
    assert_eq!(
        json!(topology.latencies(48_000).unwrap())["motion"],
        case["latency_frames"]
    );
    let processor = codec::parse_effect_processor(
        &case["graph"]["processors"][0].to_string(),
        Format::Json,
        limits,
    )
    .unwrap();
    let center = processor.resolve_target("center_hz").unwrap().default_value;
    let depth = processor
        .resolve_target("depth_cents")
        .unwrap()
        .default_value;
    let rate = 48_000.0;
    for (name, sweep) in [("negative", -1.0), ("zero", 0.0), ("positive", 1.0)] {
        let frequency = case["swept_frequency_hz"][name].as_f64().unwrap();
        let tangent = (std::f64::consts::PI * frequency / rate).tan();
        let expected = (tangent - 1.0) / (tangent + 1.0);
        assert!(
            (phaser::coefficient(center, depth, sweep, rate).unwrap() - expected).abs() < 1e-14
        );
    }
    assert!(phaser::coefficient(24_000.0, 0.0, 0.0, rate).is_err());
    assert!(phaser::coefficient(8_000.0, depth, 1.0, rate).is_err());
    assert!(phaser::coefficient(f64::MIN_POSITIVE, depth, 0.0, rate).is_err());
    assert!(phaser::coefficient(center, depth, 1.5, rate).is_err());
}

#[test]
fn reverb_delay_geometry_matches_the_shared_frames() {
    let case: Value =
        serde_json::from_str(include_str!("../../../conformance/reverb.json")).unwrap();
    let lengths = reverb::delay_frames(case["sample_rate"].as_f64().unwrap()).unwrap();
    assert_eq!(json!(lengths), case["delay_frames"]);
    let odd_and_even_halves = reverb::delay_frames(5_000.0).unwrap();
    assert_eq!(odd_and_even_halves[..2], [148, 186]);
    assert_eq!(reverb::delay_frames(1.0).unwrap(), [1; 8]);
    assert!(reverb::delay_frames(0.0).is_err());
    assert!(reverb::delay_frames(f64::MAX).is_err());
}

#[test]
fn reverb_coefficients_preserve_line_order_and_reject_unity_feedback() {
    let lengths = reverb::delay_frames(48_000.0).unwrap();
    let (damping, gains) = reverb::coefficients(lengths, 2.0, 6_000.0, 48_000.0).unwrap();
    assert!((damping - 0.45593812776599624).abs() < 1e-14);
    assert!((gains[0] - 0.902479820838718).abs() < 1e-14);
    assert!((gains[7] - 0.7593421366865234).abs() < 1e-14);
    assert!(gains.windows(2).all(|pair| pair[0] > pair[1]));
    assert!(reverb::coefficients(lengths, f64::MAX, 6_000.0, 48_000.0).is_err());
    assert!(reverb::coefficients(lengths, 2.0, f64::MIN_POSITIVE, 48_000.0).is_err());
    assert!(reverb::coefficients(lengths, 2.0, 6_000.0, 0.0).is_err());
    assert!(reverb::coefficients([0; 8], 2.0, 6_000.0, 48_000.0).is_err());
}

#[test]
fn granular_kernels_match_the_shared_playback_cases() {
    let cases: Value =
        serde_json::from_str(include_str!("../../../conformance/effects.json")).unwrap();
    for window in cases["grain_windows"].as_array().unwrap() {
        let index = window["index"].as_u64().unwrap() as usize;
        let frames = window["frames"].as_u64().unwrap() as usize;
        assert!(
            (granular::window(index, frames) - window["value"].as_f64().unwrap()).abs() < 1e-14
        );
    }
    let scheduler = &cases["grain_scheduler"];
    let density = scheduler["density_hz"].as_f64().unwrap();
    let rate = scheduler["sample_rate"].as_f64().unwrap();
    let mut phase = 0.0;
    for expected in scheduler["launches"].as_array().unwrap() {
        let (launch, next_phase) = granular::advance(phase, density, rate);
        phase = next_phase;
        assert_eq!(launch, expected.as_bool().unwrap());
    }
    for jitter in cases["grain_jitter"].as_array().unwrap() {
        assert_eq!(
            granular::jitter(jitter["counter"].as_u64().unwrap()),
            jitter["value"].as_f64().unwrap()
        );
    }
    assert_eq!(granular::overlap_gain(2.0, 0.25), 1.0);
    assert_eq!(granular::overlap_gain(16.0, 0.25), 0.5);
}

#[test]
fn effect_processor_targets_match_the_shared_contract() {
    let cases: Value =
        serde_json::from_str(include_str!("../../../conformance/effect-targets.json")).unwrap();
    let limits = PreparationLimits::default();
    let processors: BTreeMap<_, _> = cases["processors"]
        .as_array()
        .unwrap()
        .iter()
        .map(|value| {
            let processor =
                codec::parse_effect_processor(&value.to_string(), Format::Json, limits).unwrap();
            let text = toml::to_string(&processor).unwrap();
            let restored = codec::parse_effect_processor(&text, Format::Toml, limits).unwrap();
            assert_eq!(restored, processor);
            (processor.name().as_str().to_owned(), processor)
        })
        .collect();
    for (group, accepted) in [("accepted", true), ("rejected", false)] {
        for case in cases[group].as_array().unwrap() {
            let parameter: Parameter = serde_json::from_value(json!({
                "target": {"name": case[0], "parameter": case[1]}, "unit": case[2],
                "default": case[3], "minimum": case[4], "maximum": case[5], "scope": "voice",
            }))
            .unwrap();
            let processor = &processors[case[0].as_str().unwrap()];
            assert_eq!(
                processor.validate_parameter(&parameter).is_ok(),
                accepted,
                "{case}"
            );
        }
    }
    for value in cases["invalid_processors"].as_array().unwrap() {
        assert!(codec::parse_effect_processor(&value.to_string(), Format::Json, limits).is_err());
    }
}
