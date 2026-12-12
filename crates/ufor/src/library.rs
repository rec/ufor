//! In-memory resolution of authored score libraries supplied by a host.

pub mod files;
mod materialization;
mod references;

use crate::{
    envelfo::{PreparationLimits, ScoreReference},
    error::Error,
    performance_binding::MidiBindings,
    score::Score,
    selector::{ScoreSelector, validate_address, validate_name},
};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum State {
    Pending,
    Ready,
    Rejected,
    Blocked,
}

#[derive(Debug)]
pub struct Entry {
    key: String,
    library: String,
    address: String,
    sha256: Option<String>,
    name: Option<String>,
    tags: Vec<String>,
    authored: Option<Box<Score>>,
    applied: Option<Box<Score>>,
    content_origin: Option<String>,
    state: State,
}

impl Entry {
    pub fn new(
        library: String,
        address: String,
        sha256: Option<String>,
        score: Score,
    ) -> Result<Self, Error> {
        let name = Some(score.name().to_owned());
        let tags = score.tags().to_vec();
        let mut entry = Self::unavailable(library, address, sha256, name, tags)?;
        entry.authored = Some(Box::new(score));
        Ok(entry)
    }

    /// Reserve the identity of an unreadable or invalid declaration for selection.
    pub fn unavailable(
        library: String,
        address: String,
        sha256: Option<String>,
        name: Option<String>,
        tags: Vec<String>,
    ) -> Result<Self, Error> {
        validate_name(&library, false)?;
        validate_address(&address)?;
        let tags = crate::musical::header(name.as_deref().unwrap_or("unavailable"), "entry", tags)?;
        if sha256.as_ref().is_some_and(|hash| {
            hash.len() != 64
                || !hash
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        }) {
            return Err(invalid("invalid SHA-256"));
        }
        Ok(Self {
            key: format!("{library}:{address}"),
            library,
            address,
            sha256,
            name,
            tags,
            authored: None,
            applied: None,
            content_origin: None,
            state: State::Pending,
        })
    }

    pub fn key(&self) -> &str {
        &self.key
    }
    pub fn address(&self) -> &str {
        &self.address
    }
    pub fn name(&self) -> Option<&str> {
        self.name.as_deref()
    }
    pub fn tags(&self) -> &[String] {
        &self.tags
    }
    pub fn sha256(&self) -> Option<&str> {
        self.sha256.as_deref()
    }
    pub fn authored(&self) -> Option<&Score> {
        self.authored.as_deref()
    }
    pub fn resolved(&self) -> Option<&Score> {
        if self.state == State::Ready {
            self.applied.as_deref().or_else(|| self.authored())
        } else {
            None
        }
    }
    pub fn content_origin(&self) -> Option<&str> {
        self.content_origin.as_deref()
    }
    pub fn state(&self) -> State {
        self.state
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Diagnostic {
    pub key: String,
    pub code: &'static str,
    pub message: String,
    pub field: Option<String>,
    pub cycle: Vec<String>,
}

#[derive(Debug)]
pub struct Library {
    entries: Vec<Entry>,
    identities: BTreeMap<String, usize>,
    diagnostics: Vec<Diagnostic>,
}

impl Library {
    /// Resolve entries in registration order. Invalid definitions and their
    /// dependents are diagnosed while independent entries remain available.
    pub fn new(
        entries: Vec<Entry>,
        max_depth: usize,
        limits: PreparationLimits,
    ) -> Result<Self, Error> {
        if !(1..=160).contains(&max_depth) {
            return Err(invalid("max_depth must be from 1 through 160"));
        }
        if entries.len() > limits.max_records() {
            return Err(Error::Limit("score library entries"));
        }
        let mut identities = BTreeMap::new();
        for (index, entry) in entries.iter().enumerate() {
            if identities.insert(entry.key.clone(), index).is_some() {
                return Err(invalid(format!(
                    "duplicate library/address identity: {}",
                    entry.key
                )));
            }
        }
        let mut library = Self {
            entries,
            identities,
            diagnostics: Vec::new(),
        };
        let dependencies = (0..library.entries.len())
            .map(|index| library.bind(index))
            .collect::<Vec<_>>();
        let mut depths = vec![0; library.entries.len()];
        let mut active = vec![None; library.entries.len()];
        for root in 0..library.entries.len() {
            if library.entries[root].state != State::Pending {
                continue;
            }
            // Traverse on the heap. Dependency height is computed bottom-up
            // and cannot depend on which parent happened to be visited first.
            let mut stack = vec![(root, 0)];
            active[root] = Some(0);
            while let Some(&(index, next)) = stack.last() {
                if let Some(dependency) = dependencies[index].get(next) {
                    let target = dependency.target;
                    if let Some(position) = active[target] {
                        let cycle = stack[position..]
                            .iter()
                            .map(|&(i, _)| library.entries[i].key.clone())
                            .chain([library.entries[target].key.clone()])
                            .collect();
                        library.fail(
                            index,
                            "cycle",
                            "circular score reference",
                            Some(dependency.field.clone()),
                            cycle,
                        );
                    } else if library.entries[target].state == State::Pending {
                        active[target] = Some(stack.len());
                        stack.push((target, 0));
                        continue;
                    } else if library.entries[target].state == State::Ready {
                        stack.last_mut().expect("active entry").1 += 1;
                        continue;
                    } else {
                        library.fail(
                            index,
                            "dependency",
                            format!(
                                "required score is unavailable: {}",
                                library.entries[target].key
                            ),
                            Some(dependency.field.clone()),
                            Vec::new(),
                        );
                    }
                } else {
                    let depth = 1 + dependencies[index]
                        .iter()
                        .map(|d| depths[d.target])
                        .max()
                        .unwrap_or(0);
                    if depth > max_depth {
                        library.fail(
                            index,
                            "depth",
                            format!("score dependency depth exceeds {max_depth}"),
                            None,
                            Vec::new(),
                        );
                    } else if let Err(error) = library.prepare(index, &dependencies[index], limits)
                    {
                        library.fail(index, "invalid", error.to_string(), None, Vec::new());
                    } else {
                        depths[index] = depth;
                    }
                }
                stack.pop();
                active[index] = None;
            }
        }
        Ok(library)
    }

    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }
    pub fn diagnostics(&self) -> &[Diagnostic] {
        &self.diagnostics
    }

    pub fn find<'a>(&'a self, selector: &'a ScoreSelector) -> impl Iterator<Item = &'a Entry> {
        self.entries
            .iter()
            .filter(move |entry| entry.state == State::Ready && matches_entry(selector, entry))
    }

    pub fn resolve(&self, selector: &ScoreSelector) -> Result<&Entry, Error> {
        let entry = &self.entries[self.select(selector)?];
        if entry.state != State::Ready {
            return Err(invalid(format!(
                "{}: score is {:?}",
                entry.key, entry.state
            )));
        }
        Ok(entry)
    }

    /// Prepare MIDI routes using the selected binding's instrument controls and tunings.
    pub fn prepare_midi_bindings(
        &self,
        selector: &ScoreSelector,
        limits: PreparationLimits,
    ) -> Result<MidiBindings, Error> {
        let entry = self.resolve(selector)?;
        let Some(Score::PerformanceBinding(binding)) = entry.resolved() else {
            return Err(invalid("expected a performance binding score"));
        };
        let (identity, instrument) = self.resolve_reference(entry.key(), binding.instrument())?;
        let controls = match instrument {
            Score::SynthInstrument(score) => score.body().controls(),
            Score::Instrument(score) => score.slots().controls(),
            _ => {
                return Err(invalid(format!(
                    "{identity}: MIDI bindings require an instrument score"
                )));
            }
        };
        MidiBindings::prepare(binding, Some(controls), limits, |reference, _| {
            let (identity, target) = self.resolve_reference(entry.key(), reference)?;
            let Score::Tuning(score) = target else {
                return Err(invalid(format!(
                    "{identity}: MIDI tuning requires a tuning score"
                )));
            };
            Ok(score.body().clone())
        })
    }

    /// Adapter for the arrangement and animation stream resolvers. References
    /// in a preset's inherited body resolve from its ultimate content owner.
    pub fn resolve_reference(
        &self,
        containing: &str,
        reference: &ScoreReference,
    ) -> Result<(&str, &Score), Error> {
        let root = &self.entries[*self
            .identities
            .get(containing)
            .ok_or_else(|| invalid(format!("unknown containing score {containing}")))?];
        let origin = root.content_origin.as_deref().unwrap_or(containing);
        let target = self.reference_index(&self.entries[self.identities[origin]], reference)?;
        let target = &self.entries[target];
        let score = target
            .resolved()
            .ok_or_else(|| invalid(format!("required score is unavailable: {}", target.key)))?;
        Ok((&target.key, score))
    }

    fn select(&self, selector: &ScoreSelector) -> Result<usize, Error> {
        let mut matches = self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, entry)| matches_entry(selector, entry));
        let (index, first) = matches
            .next()
            .ok_or_else(|| invalid(format!("no score matches {selector}")))?;
        if let Some((_, second)) = matches.next() {
            let identities: Vec<_> = [first, second]
                .into_iter()
                .chain(matches.map(|(_, entry)| entry))
                .map(Entry::key)
                .collect();
            return Err(invalid(format!(
                "ambiguous selector {selector}: {identities:?}"
            )));
        }
        Ok(index)
    }

    fn reference_index(
        &self,
        containing: &Entry,
        reference: &ScoreReference,
    ) -> Result<usize, Error> {
        let index = if let Some(path) = reference.path() {
            let key = relative_key(containing, path)?;
            *self
                .identities
                .get(&key)
                .ok_or_else(|| invalid(format!("missing score {key}")))?
        } else {
            self.select(&reference.selector().expect("validated selector").parse()?)?
        };
        let target = &self.entries[index];
        if reference
            .sha256()
            .is_some_and(|hash| Some(hash) != target.sha256())
        {
            return Err(invalid(format!(
                "score reference digest mismatch: {}",
                target.key
            )));
        }
        Ok(index)
    }

    fn bind(&mut self, index: usize) -> Vec<Dependency> {
        let entry = &self.entries[index];
        if entry.state == State::Rejected {
            return Vec::new();
        }
        let Some(score) = entry.authored() else {
            self.fail(
                index,
                "invalid",
                "score declaration is missing",
                None,
                Vec::new(),
            );
            return Vec::new();
        };
        let mut dependencies = Vec::new();
        let result = serde_json::to_string(score)
            .map_err(|error| (None, invalid(error.to_string())))
            .and_then(|text| {
                references::visit_score(&text, |field, reference, _| {
                    match self.reference_index(entry, reference) {
                        Ok(target) => {
                            dependencies.push(Dependency { field, target });
                            Ok(())
                        }
                        Err(error) => Err((Some(field), error)),
                    }
                })
            });
        if let Err((field, error)) = result {
            self.fail(index, "reference", error.to_string(), field, Vec::new());
        }
        dependencies
    }

    fn prepare(
        &mut self,
        index: usize,
        dependencies: &[Dependency],
        limits: PreparationLimits,
    ) -> Result<(), Error> {
        let entry = &self.entries[index];
        let resolve = |containing: &str, reference: &ScoreReference| {
            self.resolve_reference(containing, reference)
        };
        let authored = entry.authored().expect("bound entry has authored score");
        let (applied, origin) = if let Score::Preset(preset) = authored {
            let target = &self.entries[dependencies[0].target];
            let resolved = target.resolved().expect("dependency is ready");
            let origin = target.content_origin().expect("ready entry has origin");
            (
                Some(Box::new(
                    preset.apply_with_resolver(resolved, origin, limits, resolve)?,
                )),
                origin,
            )
        } else {
            (None, entry.key())
        };
        match applied.as_deref().unwrap_or(authored) {
            Score::Arrangement(score) => {
                score
                    .resolve_streams(origin, limits, resolve)?
                    .configure_parameters(&BTreeMap::new())?;
            }
            Score::Animation(score) => {
                score
                    .resolve_streams(origin, limits, resolve)?
                    .configure_parameters(&BTreeMap::new())?;
            }
            _ => {}
        }
        let origin = origin.to_owned();
        let entry = &mut self.entries[index];
        entry.applied = applied;
        entry.content_origin = Some(origin);
        entry.state = State::Ready;
        Ok(())
    }

    fn fail(
        &mut self,
        index: usize,
        code: &'static str,
        message: impl Into<String>,
        field: Option<String>,
        cycle: Vec<String>,
    ) {
        let entry = &mut self.entries[index];
        entry.state = if code == "dependency" {
            State::Blocked
        } else {
            State::Rejected
        };
        self.diagnostics.push(Diagnostic {
            key: entry.key.clone(),
            code,
            message: message.into(),
            field,
            cycle,
        });
    }
}

struct Dependency {
    field: String,
    target: usize,
}

fn matches_entry(selector: &ScoreSelector, entry: &Entry) -> bool {
    selector.matches(&entry.library, entry.name(), entry.tags(), entry.address())
}

fn relative_key(containing: &Entry, path: &str) -> Result<String, Error> {
    let (parent, _) = containing.address[1..].rsplit_once('/').unwrap_or(("", ""));
    let mut parts: Vec<_> = parent.split('/').filter(|part| !part.is_empty()).collect();
    for component in path.split('/') {
        match component {
            "" | "." => {}
            ".." => {
                parts
                    .pop()
                    .ok_or_else(|| invalid("relative score path escapes its library"))?;
            }
            _ => parts.push(component),
        }
    }
    Ok(format!("{}:/{}", containing.library, parts.join("/")))
}

fn invalid(message: impl Into<String>) -> Error {
    Error::Invalid(message.into())
}
