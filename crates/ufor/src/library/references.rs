use crate::{
    envelfo::{Body, Generator, PatchNode, ScoreReference},
    error::Error,
    interface::{Part, PartScore},
    score::Score,
    synth::VoiceSource,
};
use serde_json::Value;

type Visit = Result<(), (Option<String>, Error)>;

pub(super) fn visit_score(
    score: &Score,
    prefix: &str,
    visit: &mut impl FnMut(String, &ScoreReference) -> Visit,
) -> Visit {
    match score {
        Score::Arrangement(score) => visit_parts(&score.body().parts, prefix, visit),
        Score::Animation(score) => visit_parts(&score.body().parts, prefix, visit),
        Score::Preset(score) => visit(format!("{prefix}score"), score.score()),
        Score::Binding(score) => visit(
            format!("{prefix}body.definition"),
            score.body().definition(),
        ),
        Score::PerformanceBinding(score) => {
            visit(format!("{prefix}body.instrument"), score.instrument())?;
            for (index, reference) in score.indexed_tuning_references() {
                visit(format!("{prefix}body.midi[{index}].tuning"), reference)?;
            }
            Ok(())
        }
        Score::Envelfo(score) => visit_generator(score.body(), &format!("{prefix}body"), visit),
        Score::SynthInstrument(score) => {
            for (index, voice) in score.body().voices().voices().iter().enumerate() {
                let path = format!("{prefix}body.voices[{index}]");
                if let Some(envelope) = voice.settings().envelope() {
                    visit_generator(envelope, &format!("{path}.envelope"), visit)?;
                }
                for (name, generator) in voice.settings().envelfos() {
                    visit_generator(
                        generator,
                        &format!("{path}.envelfos[{}]", name.as_str()),
                        visit,
                    )?;
                }
                if let VoiceSource::Fm { fm } = voice.source() {
                    for (index, operator) in fm.operators().iter().enumerate() {
                        visit_generator(
                            operator.envelope(),
                            &format!("{path}.fm.operators[{index}].envelope"),
                            visit,
                        )?;
                    }
                }
            }
            Ok(())
        }
        Score::Instrument(score) => {
            // Read authored layers, including groups that no slot currently uses.
            let body: Value =
                serde_json::from_str(score.authored_body().get()).map_err(|error| {
                    (
                        Some(format!("{prefix}body")),
                        Error::Invalid(error.to_string()),
                    )
                })?;
            visit_layer(&body["settings"], &format!("{prefix}body.settings"), visit)?;
            for field in ["groups", "slots"] {
                if let Some(layers) = body[field].as_array() {
                    for (index, layer) in layers.iter().enumerate() {
                        visit_layer(layer, &format!("{prefix}body.{field}[{index}]"), visit)?;
                    }
                }
            }
            Ok(())
        }
        Score::Tuning(_)
        | Score::Scale(_)
        | Score::Oscillator(_)
        | Score::Sequence(_)
        | Score::Automation(_)
        | Score::Recording(_)
        | Score::Fixture(_)
        | Score::Slideshow(_)
        | Score::Arpeggiator(_)
        | Score::Broadcast(_) => Ok(()),
    }
}

fn visit_parts(
    parts: &[Part],
    prefix: &str,
    visit: &mut impl FnMut(String, &ScoreReference) -> Visit,
) -> Visit {
    for (index, part) in parts.iter().enumerate() {
        let field = format!("{prefix}body.parts[{index}].score");
        match &part.score {
            PartScore::Reference(reference) => visit(field, reference)?,
            PartScore::Inline(score) => visit_score(score, &format!("{field}."), visit)?,
        }
    }
    Ok(())
}

fn visit_generator(
    generator: &Generator,
    field: &str,
    visit: &mut impl FnMut(String, &ScoreReference) -> Visit,
) -> Visit {
    match generator.body() {
        Body::Reference(reference) => visit(format!("{field}.score"), reference.score()),
        Body::Patch(patch) => {
            for (name, node) in patch.envelfos() {
                if let PatchNode::Generator(generator) = node {
                    visit_generator(
                        generator,
                        &format!("{field}.envelfos[{}]", name.as_str()),
                        visit,
                    )?;
                }
            }
            Ok(())
        }
        Body::Stages(stages) => {
            for (index, stage) in stages.stages().iter().enumerate() {
                visit_generator(
                    stage.envelfo(),
                    &format!("{field}.stages[{index}].envelfo"),
                    visit,
                )?;
            }
            Ok(())
        }
        Body::Lfo(_) | Body::SampleHold(_) | Body::Envelope(_) => Ok(()),
    }
}

fn visit_layer(
    layer: &Value,
    field: &str,
    visit: &mut impl FnMut(String, &ScoreReference) -> Visit,
) -> Visit {
    visit_generator_value(&layer["envelope"], &format!("{field}.envelope"), visit)?;
    if let Some(generators) = layer["envelfos"].as_object() {
        for (name, generator) in generators {
            visit_generator_value(generator, &format!("{field}.envelfos[{name}]"), visit)?;
        }
    }
    Ok(())
}

fn visit_generator_value(
    generator: &Value,
    field: &str,
    visit: &mut impl FnMut(String, &ScoreReference) -> Visit,
) -> Visit {
    match generator.get("kind").and_then(Value::as_str) {
        Some("reference") => {
            let field = format!("{field}.score");
            let reference = serde_json::from_value(generator["score"].clone())
                .map_err(|error| (Some(field.clone()), Error::Invalid(error.to_string())))?;
            visit(field, &reference)
        }
        Some("patch") => visit_layer(generator, field, visit),
        Some("stages") => {
            if let Some(stages) = generator["stages"].as_array() {
                for (index, stage) in stages.iter().enumerate() {
                    visit_generator_value(
                        &stage["envelfo"],
                        &format!("{field}.stages[{index}].envelfo"),
                        visit,
                    )?;
                }
            }
            Ok(())
        }
        _ => Ok(()),
    }
}
