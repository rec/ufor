use crate::{envelfo::ScoreReference, error::Error};
use serde::Deserialize;
use serde_json::value::RawValue;
use std::collections::BTreeMap;

type Visit = Result<(), (Option<String>, Error)>;
type Fields<'a> = BTreeMap<String, &'a RawValue>;

pub(super) fn visit_score<'a>(
    text: &'a str,
    visit: impl FnMut(String, &ScoreReference, Option<&'a RawValue>) -> Visit,
) -> Visit {
    Walker(visit).score(decode(text, "score")?, "")
}

struct Walker<F>(F);

impl<'a, F> Walker<F>
where
    F: FnMut(String, &ScoreReference, Option<&'a RawValue>) -> Visit,
{
    fn score(&mut self, node: &'a RawValue, prefix: &str) -> Visit {
        let fields: Fields<'a> = decode(node.get(), prefix)?;
        let kind: String = decode(required(&fields, "kind", prefix)?.get(), prefix)?;
        if kind == "preset" {
            return self.reference(
                required(&fields, "score", prefix)?,
                format!("{prefix}score"),
                None,
            );
        }
        let body_path = format!("{prefix}body");
        let Some(body) = fields.get("body") else {
            return Ok(());
        };
        match kind.as_str() {
            "envelfo" => self.generator(body, &body_path),
            "arrangement" | "animation" => {
                let body: Fields<'a> = decode(body.get(), &body_path)?;
                for (index, part) in array(&body, "parts", &body_path)?.into_iter().enumerate() {
                    let field = format!("{body_path}.parts[{index}].score");
                    let part: Fields<'a> = decode(part.get(), &field)?;
                    let score = required(&part, "score", &field)?;
                    let fields: Fields<'a> = decode(score.get(), &field)?;
                    if fields.contains_key("kind") {
                        self.score(score, &format!("{field}."))?;
                    } else {
                        self.reference(score, field, None)?;
                    }
                }
                Ok(())
            }
            "synth_instrument" | "instrument" => {
                self.instrument(body, &body_path, kind == "instrument")
            }
            "binding" => {
                let body: Fields<'a> = decode(body.get(), &body_path)?;
                self.reference(
                    required(&body, "definition", &body_path)?,
                    format!("{body_path}.definition"),
                    None,
                )
            }
            "performance_binding" => {
                let body: Fields<'a> = decode(body.get(), &body_path)?;
                self.reference(
                    required(&body, "instrument", &body_path)?,
                    format!("{body_path}.instrument"),
                    None,
                )?;
                for (index, input) in array(&body, "midi", &body_path)?.into_iter().enumerate() {
                    let field = format!("{body_path}.midi[{index}].tuning");
                    let input: Fields<'a> = decode(input.get(), &field)?;
                    if let Some(tuning) = input.get("tuning").filter(|raw| raw.get() != "null") {
                        self.reference(tuning, field, None)?;
                    }
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }

    fn instrument(&mut self, body: &'a RawValue, path: &str, sampler: bool) -> Visit {
        let body: Fields<'a> = decode(body.get(), path)?;
        if sampler {
            if let Some(settings) = body.get("settings").filter(|raw| raw.get() != "null") {
                let path = format!("{path}.settings");
                self.layer(&decode(settings.get(), &path)?, &path)?;
            }
            for field in ["groups", "slots"] {
                for (index, layer) in array(&body, field, path)?.into_iter().enumerate() {
                    let path = format!("{path}.{field}[{index}]");
                    self.layer(&decode(layer.get(), &path)?, &path)?;
                }
            }
        } else {
            for (index, voice) in array(&body, "voices", path)?.into_iter().enumerate() {
                let path = format!("{path}.voices[{index}]");
                let voice: Fields<'a> = decode(voice.get(), &path)?;
                self.layer(&voice, &path)?;
                if let Some(fm) = voice.get("fm").filter(|raw| raw.get() != "null") {
                    let path = format!("{path}.fm");
                    let fm: Fields<'a> = decode(fm.get(), &path)?;
                    for (index, operator) in array(&fm, "operators", &path)?.into_iter().enumerate()
                    {
                        let field = format!("{path}.operators[{index}].envelope");
                        let operator: Fields<'a> = decode(operator.get(), &field)?;
                        if let Some(envelope) = operator.get("envelope") {
                            self.generator(envelope, &field)?;
                        }
                    }
                }
            }
        }
        Ok(())
    }

    fn layer(&mut self, layer: &Fields<'a>, path: &str) -> Visit {
        if let Some(envelope) = layer.get("envelope") {
            self.generator(envelope, &format!("{path}.envelope"))?;
        }
        if let Some(generators) = layer.get("envelfos").filter(|raw| raw.get() != "null") {
            let generators: Fields<'a> = decode(generators.get(), path)?;
            for (name, generator) in generators {
                self.generator(generator, &format!("{path}.envelfos[{name}]"))?;
            }
        }
        Ok(())
    }

    fn generator(&mut self, generator: &'a RawValue, path: &str) -> Visit {
        if !generator.get().starts_with('{') {
            return Ok(());
        }
        let fields: Fields<'a> = decode(generator.get(), path)?;
        let Some(kind) = fields.get("kind") else {
            return Ok(());
        };
        let kind: String = decode(kind.get(), path)?;
        match kind.as_str() {
            "reference" => self.reference(
                required(&fields, "score", path)?,
                format!("{path}.score"),
                Some(generator),
            ),
            "patch" => self.layer(&fields, path),
            "stages" => {
                for (index, stage) in array(&fields, "stages", path)?.into_iter().enumerate() {
                    let field = format!("{path}.stages[{index}].envelfo");
                    let stage: Fields<'a> = decode(stage.get(), &field)?;
                    self.generator(required(&stage, "envelfo", &field)?, &field)?;
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }

    fn reference(
        &mut self,
        node: &'a RawValue,
        field: String,
        generator: Option<&'a RawValue>,
    ) -> Visit {
        let reference = decode(node.get(), &field)?;
        (self.0)(field, &reference, generator)
    }
}

fn required<'a>(
    fields: &Fields<'a>,
    key: &str,
    field: &str,
) -> Result<&'a RawValue, (Option<String>, Error)> {
    fields
        .get(key)
        .copied()
        .ok_or_else(|| (Some(field.into()), Error::Invalid(format!("missing {key}"))))
}

fn array<'a>(
    fields: &Fields<'a>,
    key: &str,
    field: &str,
) -> Result<Vec<&'a RawValue>, (Option<String>, Error)> {
    fields
        .get(key)
        .map(|node| decode(node.get(), field))
        .unwrap_or_else(|| Ok(Vec::new()))
}

fn decode<'a, T: Deserialize<'a>>(
    text: &'a str,
    field: &str,
) -> Result<T, (Option<String>, Error)> {
    serde_json::from_str(text)
        .map_err(|error| (Some(field.into()), Error::Invalid(error.to_string())))
}
