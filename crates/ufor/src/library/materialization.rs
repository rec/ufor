use super::{Entry, Library, invalid, references};
use crate::{
    codec::{self, Format},
    envelfo::{Body, Origin, PreparationLimits, ScoreReference, Settings},
    error::Error,
    score::Score,
    selector::ScoreSelector,
};
use serde_json::value::RawValue;

impl Library {
    /// Resolve Envelfo uses in the selected score and validate the resulting score.
    /// Referenced scores retain their own library identity and source digest.
    pub fn materialize(
        &self,
        selector: &ScoreSelector,
        limits: PreparationLimits,
    ) -> Result<Score, Error> {
        let entry = self.resolve(selector)?;
        let score = entry.resolved().expect("resolved entry has a score");
        let text = serde_json::to_string(score).map_err(|error| invalid(error.to_string()))?;
        let mut replacements = Vec::new();
        let mut characters = 0;
        references::visit_score(&text, |field, reference, generator| {
            let Some(generator) = generator else {
                return Ok(());
            };
            limits
                .check_records(replacements.len() + 1)
                .map_err(|error| (Some(field.clone()), error))?;
            let replacement = self
                .instantiate_use(entry, reference, generator, limits)
                .map_err(|error| (Some(field.clone()), error))?;
            characters += replacement.chars().count();
            if characters > codec::MAX_SCORE_CHARACTERS {
                return Err((Some(field), Error::Limit("score characters")));
            }
            // A borrowed RawValue references the exact JSON fragment in `text`.
            let offset = generator.get().as_ptr() as usize - text.as_ptr() as usize;
            replacements.push((offset, generator.get().len(), replacement));
            Ok(())
        })
        .map_err(|(field, error)| match (field, error) {
            (Some(field), Error::Invalid(message)) => invalid(format!("{field}: {message}")),
            (_, error) => error,
        })?;
        if replacements.is_empty() {
            return codec::parse_score(&text, Format::Json, limits);
        }
        replacements.sort_unstable_by_key(|(offset, _, _)| *offset);
        let mut rewritten = String::with_capacity(text.len());
        let mut cursor = 0;
        for (start, length, replacement) in replacements {
            rewritten.push_str(&text[cursor..start]);
            rewritten.push_str(&replacement);
            cursor = start + length;
        }
        rewritten.push_str(&text[cursor..]);
        codec::parse_score(&rewritten, Format::Json, limits)
    }

    fn instantiate_use(
        &self,
        containing: &Entry,
        reference: &ScoreReference,
        generator: &RawValue,
        limits: PreparationLimits,
    ) -> Result<String, Error> {
        let (identity, target) = self.resolve_reference(containing.key(), reference)?;
        let Score::Envelfo(definition) = target else {
            return Err(invalid(format!(
                "{identity}: Envelfo use requires an envelfo score"
            )));
        };
        let use_definition = codec::parse_generator(generator.get(), Format::Json, limits)?;
        let Body::Reference(use_reference) = use_definition.body() else {
            unreachable!("only reference generators are materialized");
        };
        let origin = Origin::new(
            identity.into(),
            self.entries[self.identities[identity]].sha256.clone(),
        )?;
        let settings = use_definition.settings();
        let settings = Settings::new(
            settings.scope(),
            settings.clock(),
            settings.position_driver(),
            Some(origin),
        );
        let parameters = use_reference.parameters().iter().cloned().collect();
        let materialized = definition.instantiate(&parameters, settings, limits)?;
        codec::generator_text(&materialized, Format::Json)
    }
}
