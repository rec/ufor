//! Declared-order, indexed evaluation for repeated scalar observations.

use super::{Modulation, Operation, SourceValue, invalid, map_value, math};
use crate::{error::Error, quantity::finite};
use std::{borrow::Borrow, collections::BTreeMap};

pub struct PreparedEvaluation<M> {
    modulation: M,
    sources: BTreeMap<String, usize>,
    parameters: BTreeMap<(String, String), usize>,
    routes: Vec<Vec<(usize, usize)>>,
    scratch_len: usize,
}

impl<M: Borrow<Modulation>> PreparedEvaluation<M> {
    /// Prepare routing once for a borrowed or owned declaration.
    pub fn new(modulation: M) -> Self {
        let definition = modulation.borrow();
        let sources: BTreeMap<_, _> = definition
            .sources
            .iter()
            .enumerate()
            .map(|(index, source)| (source.name.as_str().to_owned(), index))
            .collect();
        let parameters = definition
            .parameters
            .iter()
            .enumerate()
            .map(|(index, value)| {
                (
                    (
                        value.target.name().as_str().to_owned(),
                        value.target.parameter().as_str().to_owned(),
                    ),
                    index,
                )
            })
            .collect();
        let target_indexes: BTreeMap<_, _> = definition
            .parameters
            .iter()
            .enumerate()
            .map(|(index, value)| (&value.target, index))
            .collect();
        let mut ordered: Vec<_> = definition.routes.iter().enumerate().collect();
        ordered.sort_by_key(|(_, route)| (&route.source, &route.name));
        let mut routes = vec![Vec::new(); definition.parameters.len()];
        for (index, route) in ordered {
            routes[target_indexes[&route.target]].push((index, sources[route.source.as_str()]));
        }
        let scratch_len = routes
            .iter()
            .map(|routes| {
                routes
                    .iter()
                    .filter(|(index, _)| definition.routes[*index].operation == Operation::Add)
                    .count()
            })
            .max()
            .unwrap_or_default();
        Self {
            modulation,
            sources,
            parameters,
            routes,
            scratch_len,
        }
    }

    pub fn definition(&self) -> &Modulation {
        self.modulation.borrow()
    }

    pub fn source_index(&self, name: &str) -> Option<usize> {
        self.sources.get(name).copied()
    }

    pub fn parameter_index(&self, name: &str, parameter: &str) -> Option<usize> {
        self.parameters
            .get(&(name.into(), parameter.into()))
            .copied()
    }

    pub fn scratch_len(&self) -> usize {
        self.scratch_len
    }

    /// Evaluate one observation in declaration order, reusing caller storage.
    /// Unrouted sources and base overrides may be absent. Output should only be
    /// consumed after success.
    pub fn evaluate_frame(
        &self,
        sources: &[Option<SourceValue>],
        bases: &[Option<f64>],
        output: &mut [f64],
        partials: &mut [f64],
    ) -> Result<(), Error> {
        let definition = self.definition();
        if sources.len() != definition.sources.len()
            || bases.len() != definition.parameters.len()
            || output.len() != definition.parameters.len()
            || partials.len() < self.scratch_len
        {
            return Err(invalid("invalid prepared modulation storage"));
        }
        for (source, value) in definition.sources.iter().zip(sources) {
            if value.is_some_and(|value| !(source.minimum..=source.maximum).contains(&value.value))
            {
                return Err(Error::Invalid(format!(
                    "source {} value is outside its domain",
                    source.name.as_str()
                )));
            }
        }
        for (index, parameter) in definition.parameters.iter().enumerate() {
            let base = bases[index].unwrap_or(parameter.default);
            if !(parameter.minimum..=parameter.maximum).contains(&base) {
                return Err(invalid("base value outside domain"));
            }
            let mut count = 0;
            let mut product = 1.0;
            for &(route, source) in &self.routes[index] {
                let route = &definition.routes[route];
                let source = sources[source].ok_or_else(|| {
                    Error::Invalid(format!(
                        "missing modulation source {}",
                        route.source.as_str()
                    ))
                })?;
                let amount = map_value(route, source.value)?;
                let neutral = if route.operation == Operation::Add {
                    0.0
                } else {
                    1.0
                };
                let weighted =
                    finite(neutral + finite(source.weight * finite(amount - neutral)?)?)?;
                match route.operation {
                    Operation::Add => math::add_partial(partials, &mut count, weighted)
                        .map_err(|_| Error::ArithmeticRange)?,
                    Operation::Multiply => {
                        product = finite(product * weighted)?;
                    }
                }
            }
            let sum = math::sum_partials(&partials[..count]).map_err(|_| Error::ArithmeticRange)?;
            let value = finite(finite(base + sum)? * product)?;
            if !(parameter.minimum..=parameter.maximum).contains(&value) {
                return Err(Error::Invalid(format!(
                    "modulated {}.{} is outside its domain",
                    parameter.target.name().as_str(),
                    parameter.target.parameter().as_str()
                )));
            }
            output[index] = value;
        }
        Ok(())
    }
}
