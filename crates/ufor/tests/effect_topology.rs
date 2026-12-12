use serde_json::{Value, json};
use ufor::codec::{self, Format};
use ufor::effects::Processor;
use ufor::effects::actions::{LooperCommand, PreparedAction};
use ufor::effects::topology::Topology;
use ufor::envelfo::PreparationLimits;
use ufor::samples::processing::Binding;

#[test]
fn pitch_tracker_accepts_a_mono_follower_source() {
    let data: Value =
        serde_json::from_str(include_str!("../../../conformance/follower.json")).unwrap();
    let mut graph = data["graph"].clone();
    let level = graph["processors"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|processor| processor["name"] == "level")
        .unwrap();
    *level = json!({"name":"level","kind":"pitch_tracker","sample_and_hold":true});
    graph["inputs"][0]["channels"] = json!(["left", "right"]);
    assert!(Topology::decode(projection(graph.clone()), PreparationLimits::default()).is_err());
    graph["inputs"][0]["channels"] = json!(["mono"]);
    let topology = Topology::decode(projection(graph), PreparationLimits::default()).unwrap();
    assert_eq!(
        json!(topology.latencies(48000).unwrap())["level"],
        json!(48)
    );
    let action = json!({"kind":"capture","tick":16,"ordinal":0,"processor":"level"});
    let action = codec::parse_effect_action(&action.to_string(), Format::Json).unwrap();
    assert!(topology.prepare_action(&action).is_ok());
}

#[test]
fn follower_capture_requires_opt_in() {
    let data: Value =
        serde_json::from_str(include_str!("../../../conformance/follower.json")).unwrap();
    let mut graph = data["graph"].clone();
    let ordinary =
        Topology::decode(projection(graph.clone()), PreparationLimits::default()).unwrap();
    let level = graph["processors"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|processor| processor["name"] == "level")
        .unwrap();
    level["sample_and_hold"] = json!(true);
    let enabled = Topology::decode(projection(graph), PreparationLimits::default()).unwrap();
    for (kind, release) in [("capture", false), ("capture_release", true)] {
        let wire = json!({"kind": kind, "tick": 16, "ordinal": 0, "processor": "level"});
        let action = codec::parse_effect_action(&wire.to_string(), Format::Json).unwrap();
        assert!(ordinary.prepare_action(&action).is_err());
        assert!(matches!(
            enabled.prepare_action(&action).unwrap(),
            PreparedAction::Capture { release: actual, .. } if actual == release
        ));
    }
}

#[test]
fn restoration_profiles_prepare_fixed_delays_and_noise_bounds() {
    let data: Value =
        serde_json::from_str(include_str!("../../../conformance/restoration.json")).unwrap();
    let graph = data["graph"].clone();
    let topology =
        Topology::decode(projection(graph.clone()), PreparationLimits::default()).unwrap();
    assert_eq!(
        json!(topology.latencies(48000).unwrap()),
        json!({"declick": 1, "denoise": 1025})
    );
    for (node, field, invalid) in [
        (0, "threshold", 0.0),
        (1, "noise_magnitude", -1.0),
        (1, "minimum_gain", 1.01),
    ] {
        let mut wire = graph.clone();
        wire["processors"][node][field] = json!(invalid);
        assert!(Topology::decode(projection(wire), PreparationLimits::default()).is_err());
    }
}

#[test]
fn spectral_morph_aligns_channels_and_admits_unit_interval_actions() {
    let data: Value =
        serde_json::from_str(include_str!("../../../conformance/spectral-morph.json")).unwrap();
    let mut graph = data["graph"].clone();
    let topology =
        Topology::decode(projection(graph.clone()), PreparationLimits::default()).unwrap();
    assert_eq!(
        json!(topology.latencies(48000).unwrap()),
        json!({"blend": 1024})
    );
    let mut wire = data["action"].clone();
    let action = codec::parse_effect_action(&wire.to_string(), Format::Json).unwrap();
    assert!(matches!(
        topology.prepare_action(&action).unwrap(),
        PreparedAction::Parameter { value: 0.75, .. }
    ));
    wire["value"] = json!(1.01);
    let action = codec::parse_effect_action(&wire.to_string(), Format::Json).unwrap();
    assert!(topology.prepare_action(&action).is_err());
    graph["inputs"][1]["channels"] = json!(["right", "left"]);
    assert!(Topology::decode(projection(graph), PreparationLimits::default()).is_err());
}

#[test]
fn equalizer_admits_the_authored_band_controls() {
    let data: Value =
        serde_json::from_str(include_str!("../../../conformance/equalizer.json")).unwrap();
    let topology = Topology::decode(
        projection(data["graph"].clone()),
        PreparationLimits::default(),
    )
    .unwrap();
    assert_eq!(
        json!(topology.latencies(48000).unwrap()),
        json!({"tone": 0})
    );
    for (wire, expected) in data["actions"]
        .as_array()
        .unwrap()
        .iter()
        .zip([1000.0, 2.0])
    {
        let action = codec::parse_effect_action(&wire.to_string(), Format::Json).unwrap();
        let PreparedAction::Parameter { value, .. } = topology.prepare_action(&action).unwrap()
        else {
            panic!("expected equalizer parameter");
        };
        assert_eq!(value, expected);
    }
}

#[test]
fn spectral_delay_requires_a_complete_causal_partition() {
    let data: Value =
        serde_json::from_str(include_str!("../../../conformance/spectral-delay.json")).unwrap();
    let graph = data["graph"].clone();
    let topology =
        Topology::decode(projection(graph.clone()), PreparationLimits::default()).unwrap();
    assert_eq!(
        json!(topology.latencies(48000).unwrap()),
        json!({"echo": 1024})
    );
    for (band, field, invalid) in [
        (0, "feedback", json!(0.2)),
        (1, "upper_bin", json!(16)),
        (1, "delay_hops", json!(65)),
        (1, "feedback", json!(0.96)),
        (2, "upper_bin", json!(512)),
    ] {
        let mut graph = graph.clone();
        graph["processors"][0]["bands"][band][field] = invalid;
        assert!(Topology::decode(projection(graph), PreparationLimits::default()).is_err());
    }
}

#[test]
fn spectral_blur_declares_latency_and_rejects_unbounded_history() {
    let data: Value =
        serde_json::from_str(include_str!("../../../conformance/spectral-blur.json")).unwrap();
    let graph = data["graph"].clone();
    let topology =
        Topology::decode(projection(graph.clone()), PreparationLimits::default()).unwrap();
    assert_eq!(
        json!(topology.latencies(48000).unwrap()),
        json!({"blur": 1024})
    );
    for (field, invalid) in [
        ("time_hops", 0),
        ("time_hops", 9),
        ("frequency_radius_bins", 9),
    ] {
        let mut graph = graph.clone();
        graph["processors"][0][field] = json!(invalid);
        assert!(Topology::decode(projection(graph), PreparationLimits::default()).is_err());
    }
}

#[test]
fn spectral_freeze_declares_transform_latency_and_accepts_freeze() {
    let data: Value =
        serde_json::from_str(include_str!("../../../conformance/spectral-freeze.json")).unwrap();
    let decode = |fields: &Value| {
        let mut wire = data["graph"]["processors"][0].clone();
        wire.as_object_mut()
            .unwrap()
            .extend(fields.as_object().unwrap().clone());
        serde_json::from_value::<Processor>(wire)
    };
    for interval in data["intervals"].as_array().unwrap() {
        let ratio = decode(&interval[0]).unwrap().held_pitch_ratio().unwrap();
        assert!((ratio - interval[1].as_f64().unwrap()).abs() < 1e-12);
    }
    for fields in data["invalid_intervals"].as_array().unwrap() {
        assert!(decode(fields).is_err(), "{fields}");
    }
    let topology = Topology::decode(
        projection(data["graph"].clone()),
        PreparationLimits::default(),
    )
    .unwrap();
    assert_eq!(
        json!(topology.latencies(48000).unwrap()),
        json!({"spectrum": 1024})
    );
    for wire in data["actions"].as_array().unwrap() {
        let action = codec::parse_effect_action(&wire.to_string(), Format::Json).unwrap();
        match topology.prepare_action(&action).unwrap() {
            PreparedAction::Freeze { processor, frozen } => {
                assert_eq!(processor.as_str(), "spectrum");
                assert_eq!(wire["frozen"], frozen);
            }
            PreparedAction::Capture {
                processor,
                release: false,
            } => {
                assert_eq!(processor.as_str(), "spectrum");
                assert_eq!(wire["kind"], "capture");
            }
            _ => panic!("unexpected spectral action"),
        }
    }
    let mut release = data["actions"][1].clone();
    release["kind"] = json!("capture_release");
    let action = codec::parse_effect_action(&release.to_string(), Format::Json).unwrap();
    assert!(topology.prepare_action(&action).is_err());
}

#[test]
fn looper_topology_and_commands_match_shared_contract() {
    let data: Value =
        serde_json::from_str(include_str!("../../../conformance/looper.json")).unwrap();
    let topology = Topology::decode(
        projection(data["graph"].clone()),
        PreparationLimits::default(),
    )
    .unwrap();
    assert_eq!(json!(topology.output_channels()), json!(["left", "right"]));
    assert_eq!(
        json!(topology.latencies(48000).unwrap()),
        json!({"loop": 0})
    );
    let actions = data["actions"].as_array().unwrap().iter();
    for (wire, expected) in actions.zip([
        LooperCommand::Record,
        LooperCommand::Play,
        LooperCommand::Stop,
    ]) {
        let action = codec::parse_effect_action(&wire.to_string(), Format::Json).unwrap();
        let PreparedAction::Looper { processor, command } =
            topology.prepare_action(&action).unwrap()
        else {
            panic!("expected looper action");
        };
        assert_eq!((processor.as_str(), command), ("loop", expected));
        assert_eq!(action.lifecycle(), command == LooperCommand::Stop);
    }
}

#[test]
fn follower_dependency_and_latency_match_shared_effect_cases() {
    let data: Value =
        serde_json::from_str(include_str!("../../../conformance/follower.json")).unwrap();
    let graph = projection(data["graph"].clone());
    let limits = PreparationLimits::default();
    for (text, format) in [
        (graph.to_string(), Format::Json),
        (toml::to_string(&graph).unwrap(), Format::Toml),
    ] {
        let topology = codec::parse_effect_topology(&text, format, limits).unwrap();
        assert_eq!(json!(topology.order()), data["order"]);
        assert_eq!(json!(topology.output_channels()), data["channels"]);
        assert_eq!(json!(topology.latencies(48000).unwrap()), data["latencies"]);
        let [Binding::Follower(binding)] = topology.bindings() else {
            panic!("expected the validated follower binding");
        };
        assert_eq!(binding.processor().as_str(), "level");
        let [route] = topology.modulation().routes() else {
            panic!("expected the validated modulation route");
        };
        assert_eq!(route.source(), binding.name());
        assert_eq!(route.target().name().as_str(), "output");
        assert_eq!(
            json!(topology.layouts()),
            json!({"detector_shape": ["left", "right"], "level": ["level"], "output": ["left", "right"]})
        );
    }

    let mut cycle = graph.clone();
    cycle["connections"][1]["source"] = json!({"kind": "processor", "processor": "output"});
    assert!(
        Topology::decode(cycle, limits)
            .unwrap_err()
            .to_string()
            .contains("cycle")
    );
    let mut audio_follower = graph.clone();
    audio_follower["connections"][0]["source"] = json!({"kind": "processor", "processor": "level"});
    assert!(Topology::decode(audio_follower, limits).is_err());
    let mut wrong_default = graph.clone();
    wrong_default["modulation"]["parameters"][0]["default"] = json!(-6);
    assert!(
        Topology::decode(wrong_default, limits)
            .unwrap_err()
            .to_string()
            .contains("default must match the processor")
    );
    let mut detached = graph;
    detached["bindings"] = json!([]);
    detached["modulation"] = json!({});
    assert!(Topology::decode(detached, limits).is_err());
}

#[test]
fn effect_graph_validates_envelfo_bindings_and_event_ports() {
    let vectors: Value = serde_json::from_str(include_str!(
        "../../../conformance/envelfo-scores-bindings.json"
    ))
    .unwrap();
    let mut graph = vectors["bindings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|case| case["id"] == "known-event-ports-and-cues")
        .unwrap()["input"]
        .clone();
    graph["scope"] = json!("master");
    graph["inputs"] = json!([{"name":"main","channels":["mono"],"source":{"kind":"main"}}]);
    graph["processors"] = json!([{"name":"level","kind":"gain"}]);
    graph["connections"] =
        json!([{"processor":"level","port":"input","source":{"kind":"input","input":"main"}}]);
    graph["output"] = json!({"kind":"processor","processor":"level"});
    let limits = PreparationLimits::default();
    let topology = Topology::decode(graph.clone(), limits).unwrap();
    assert_eq!(json!(topology.order()), json!(["level"]));
    let mut without_generators = graph.clone();
    without_generators
        .as_object_mut()
        .unwrap()
        .remove("envelfos");
    assert!(Topology::decode(without_generators.clone(), limits).is_err());
    without_generators
        .as_object_mut()
        .unwrap()
        .remove("event_connections");
    assert!(Topology::decode(without_generators, limits).is_ok());
    let mut invalid = graph.clone();
    invalid["event_connections"][0]["port"] = json!("missing");
    assert!(
        Topology::decode(invalid, limits)
            .unwrap_err()
            .to_string()
            .contains("port")
    );
    let mut invalid = graph.clone();
    invalid["bindings"][0]["reference"] = json!("absent");
    assert!(
        Topology::decode(invalid, limits)
            .unwrap_err()
            .to_string()
            .contains("unknown local generator")
    );
    graph["envelfos"]["osc"]["scope"] = json!("part");
    assert!(
        Topology::decode(graph, limits)
            .unwrap_err()
            .to_string()
            .contains("effect generators use voice scope")
    );
}

#[test]
fn effect_graph_checks_coupled_delay_domains_before_runtime_preparation() {
    let vectors: Value =
        serde_json::from_str(include_str!("../../../conformance/effect-targets.json")).unwrap();
    let processor = vectors["processors"]
        .as_array()
        .unwrap()
        .iter()
        .find(|processor| processor["kind"] == "modulated_delay")
        .unwrap();
    let mut graph = json!({
        "scope":"master", "inputs":[{"name":"main","channels":["left","right"],"source":{"kind":"main"}}],
        "processors":[processor], "connections":[{"processor":"chorus","port":"input","source":{"kind":"input","input":"main"}}],
        "output":{"kind":"processor","processor":"chorus"},
        "modulation":{"parameters":[
            {"target":{"name":"chorus","parameter":"base_delay_seconds"},"scope":"voice","unit":"seconds","default":0.125,"minimum":0.09,"maximum":0.16},
            {"target":{"name":"chorus","parameter":"depth_seconds"},"scope":"voice","unit":"seconds","default":0.03125,"minimum":0,"maximum":0.08}
        ]}
    });
    let limits = PreparationLimits::default();
    assert!(Topology::decode(graph.clone(), limits).is_ok());
    graph["modulation"]["parameters"][0]["maximum"] = json!(0.18);
    assert!(
        Topology::decode(graph, limits)
            .unwrap_err()
            .to_string()
            .contains("prepared delay span")
    );
}

#[test]
fn mixer_layout_and_convolution_latency_match_shared_effect_cases() {
    let mix: Value = serde_json::from_str(include_str!("../../../conformance/mixer.json")).unwrap();
    let limits = PreparationLimits::default();
    let mut graph = projection(mix["graph"].clone());
    let topology = Topology::decode(graph.clone(), limits).unwrap();
    assert_eq!(json!(topology.output_channels()), json!(["left", "right"]));
    graph["inputs"][1]["channels"] = json!(["right", "left"]);
    assert!(Topology::decode(graph, limits).is_err());

    let convolution: Value =
        serde_json::from_str(include_str!("../../../conformance/convolution.json")).unwrap();
    for (text, format) in [
        (convolution.to_string(), Format::Json),
        (toml::to_string(&convolution).unwrap(), Format::Toml),
    ] {
        let topology = codec::parse_effect_topology(&text, format, limits).unwrap();
        assert_eq!(
            json!(topology.latencies(48000).unwrap()),
            json!({"room": convolution["processors"][0]["partition_frames"]})
        );
    }
}

#[test]
fn convolution_requires_declared_clocks_and_finite_nonempty_impulses() {
    let mut graph: Value =
        serde_json::from_str(include_str!("../../../conformance/convolution.json")).unwrap();
    let limits = PreparationLimits::default();
    for (pointer, replacement, message) in [
        ("/timebases", json!([]), "declared local timebase"),
        ("/assets", json!([]), "unknown convolution asset"),
        (
            "/assets/0/audio/frames",
            json!(0),
            "finite nonempty impulse",
        ),
        ("/assets/0/audio/frames", Value::Null, "audio extent"),
        (
            "/assets/0/audio/channels",
            json!(["ll", "ll"]),
            "distinct named channels",
        ),
        (
            "/processors/0/kernels/0/channel",
            json!("missing"),
            "unknown impulse channel",
        ),
    ] {
        let mut invalid = graph.clone();
        *invalid.pointer_mut(pointer).unwrap() = replacement;
        let error = Topology::decode(invalid, limits).unwrap_err();
        assert!(error.to_string().contains(message), "{error}");
    }
    graph["assets"][0]["location"] = json!({"kind":"python_provider","module":"impulses","function":"open_asset","delivery":"callback"});
    graph["assets"][0]
        .as_object_mut()
        .unwrap()
        .remove("content");
    assert!(
        Topology::decode(graph, limits)
            .unwrap_err()
            .to_string()
            .contains("finite nonempty impulse")
    );
}

#[test]
fn authored_effect_capacities_are_positive_and_assets_share_the_record_budget() {
    let mut graph: Value =
        serde_json::from_str(include_str!("../../../conformance/convolution.json")).unwrap();
    let limits = PreparationLimits::default();
    graph["maximum_block_frames"] = json!("256 frames");
    graph["scheduling_lead_frames"] = json!("1 frame");
    graph["assets"][0]["audio"]["frames"] = json!("48000 frames");
    assert!(Topology::decode(graph.clone(), limits).is_ok());
    for (key, value) in [
        ("maximum_block_frames", json!("1/2 frame")),
        ("maximum_voices", json!(0)),
        ("maximum_actions_per_batch", json!(false)),
        ("tail_retirement_fade_frames", Value::Null),
    ] {
        let mut invalid = graph.clone();
        invalid[key] = value;
        assert!(Topology::decode(invalid, limits).is_err(), "{key}");
    }
    let records = ufor::envelfo::preparation_records(&graph, limits).unwrap();
    assert!(Topology::decode(graph.clone(), PreparationLimits::new(records + 1).unwrap()).is_err());
    assert!(Topology::decode(graph, PreparationLimits::new(records + 2).unwrap()).is_ok());
}

#[test]
fn effect_action_batches_match_the_shared_authored_contract() {
    let data: Value =
        serde_json::from_str(include_str!("../../../conformance/effects.json")).unwrap();
    let topology = Topology::decode(
        projection(data["graph"].clone()),
        PreparationLimits::default(),
    )
    .unwrap();
    let batch = codec::parse_effect_action_batch(&data["batch"].to_string(), Format::Json).unwrap();
    topology.validate_batch(&batch, 2).unwrap();
    assert!(!batch.lifecycle());
    assert_eq!(batch.actions()[0].tick(), 1024);
    assert!(topology.validate_batch(&batch, 1).is_err());
    let mut limited = projection(data["graph"].clone());
    limited["maximum_actions_per_batch"] = json!(1);
    assert!(
        Topology::decode(limited, PreparationLimits::default())
            .unwrap()
            .validate_batch(&batch, 2)
            .is_err()
    );
    let batch_text = toml::to_string(&batch).unwrap();
    let round_trip = codec::parse_effect_action_batch(&batch_text, Format::Toml).unwrap();
    assert_eq!(round_trip, batch);

    let mut invalid_batch = data["batch"].clone();
    invalid_batch["actions"][1]["ordinal"] = json!(7);
    assert!(codec::parse_effect_action_batch(&invalid_batch.to_string(), Format::Json).is_err());

    let release = codec::parse_effect_action(
        r#"{"kind":"input_end","input":"main","tick":1024,"ordinal":7}"#,
        Format::Json,
    )
    .unwrap();
    assert!(release.lifecycle());
    topology.validate_action(&release).unwrap();

    let invalid = codec::parse_effect_action(
        r#"{"kind":"freeze","processor":"ring","tick":0,"ordinal":0,"frozen":true}"#,
        Format::Json,
    )
    .unwrap();
    assert!(topology.validate_action(&invalid).is_err());
}

#[test]
fn prepared_actions_keep_authored_bypass_fades_and_normalized_values() {
    let data: Value =
        serde_json::from_str(include_str!("../../../conformance/effects.json")).unwrap();
    let mut graph = projection(data["graph"].clone());
    graph["processors"][0]["bypass_fade_frames"] = json!(91);
    let name = graph["processors"][0]["name"].as_str().unwrap().to_owned();
    let topology = Topology::decode(graph, PreparationLimits::default()).unwrap();
    let action = codec::parse_effect_action(
        &json!({"kind":"bypass", "processor":name, "bypassed":true, "tick":42, "ordinal":3})
            .to_string(),
        Format::Json,
    )
    .unwrap();
    let PreparedAction::Bypass {
        processor,
        bypassed,
        duration_frames,
    } = topology.prepare_action(&action).unwrap()
    else {
        panic!("expected bypass")
    };
    assert_eq!(
        (processor.as_str(), bypassed, duration_frames),
        (name.as_str(), true, 91)
    );
    assert_eq!((action.tick(), action.ordinal()), (42, 3));
    let parameter = codec::parse_effect_action(
        r#"{"kind":"parameter","processor":"trim","parameter":"gain_db","tick":"44 frames","ordinal":0,"value":"-3 dB","duration_frames":"12 frames"}"#,
        Format::Json,
    ).unwrap();
    assert!(matches!(
        topology.prepare_action(&parameter).unwrap(),
        PreparedAction::Parameter {
            value: -3.0,
            duration_frames: 12,
            ..
        }
    ));
    let release = codec::parse_effect_action(
        r#"{"kind":"input_end","input":"main","tick":45,"ordinal":0}"#,
        Format::Json,
    )
    .unwrap();
    assert!(
        matches!(topology.prepare_action(&release).unwrap(), PreparedAction::InputEnd { input } if input.as_str() == "main")
    );
}

#[test]
fn mixer_selectors_and_bitcrusher_actions_require_immediate_requests() {
    let mix: Value = serde_json::from_str(include_str!("../../../conformance/mixer.json")).unwrap();
    let limits = PreparationLimits::default();
    let mixer = Topology::decode(projection(mix["graph"].clone()), limits).unwrap();
    let mut graph = projection(mix["graph"].clone());
    graph["processors"] = json!([{"name":"sum","kind":"bitcrusher"}]);
    graph["connections"] = json!([
        {"processor":"sum","port":"input","source":{"kind":"input","input":"main"}}
    ]);
    let bitcrusher = Topology::decode(graph, limits).unwrap();
    for (topology, parameter, value) in [(&mixer, "a-muted", 1), (&bitcrusher, "bits", 12)] {
        let mut action = json!({
            "kind":"parameter","processor":"sum","parameter":parameter,
            "tick":0,"ordinal":0,"value":value
        });
        topology
            .validate_action(
                &codec::parse_effect_action(&action.to_string(), Format::Json).unwrap(),
            )
            .unwrap();
        action["duration_frames"] = json!(1);
        assert!(
            topology
                .validate_action(
                    &codec::parse_effect_action(&action.to_string(), Format::Json).unwrap()
                )
                .is_err()
        );
    }
}

fn projection(mut graph: Value) -> Value {
    graph.as_object_mut().unwrap().retain(|key, _| {
        [
            "scope",
            "owner",
            "inputs",
            "processors",
            "connections",
            "output",
            "modulation",
            "bindings",
            "envelfos",
            "event_connections",
        ]
        .contains(&key.as_str())
    });
    graph
}
