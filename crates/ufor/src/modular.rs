//! Portable patch declarations and indexed frame scheduling.
use crate::{
    envelfo::PreparationLimits, error::Error, identifier::Identifier, musical::header,
    samples::controls::ControlDeclaration,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(untagged)]
pub enum Jack {
    Value(f64),
    Source(Identifier),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Unit {
    #[default]
    Signal,
    Hz,
    Cents,
    Gain,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Scope {
    #[default]
    Part,
    Trigger,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub struct Module {
    pub name: Identifier,
    #[serde(flatten)]
    pub operation: Operation,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Operation {
    NotePitch {},
    NoteGate {},
    NoteOn {},
    Noise {},
    Control {
        control: Identifier,
        #[serde(default)]
        scope: Scope,
    },
    Generator {
        binding: Identifier,
    },
    AudioInput {
        port: Identifier,
    },
    Sine {
        frequency_hz: Jack,
    },
    Saw {
        frequency_hz: Jack,
    },
    Affine {
        input: Jack,
        #[serde(default = "one")]
        scale: f64,
        #[serde(default)]
        offset: f64,
        #[serde(default)]
        unit: Unit,
    },
    Lowpass {
        input: Jack,
        cutoff_hz: Jack,
    },
    Pitch {
        base_hz: Jack,
        #[serde(default = "zero")]
        cents: Jack,
    },
    Sum {
        a: Jack,
        b: Jack,
    },
    Product {
        input: Jack,
        gain: Jack,
    },
    Threshold {
        input: Jack,
        lower: f64,
        upper: f64,
    },
    Latch {
        input: Jack,
        gate: Jack,
    },
    Slew {
        input: Jack,
        rise: f64,
        fall: f64,
    },
    Quantize {
        input: Jack,
        step: f64,
        #[serde(default)]
        origin: f64,
    },
    And {
        a: Jack,
        b: Jack,
    },
    Or {
        a: Jack,
        b: Jack,
    },
    Not {
        gate: Jack,
    },
    Pulse {
        gate: Jack,
        frames: i64,
    },
    Clock {
        period_frames: i64,
        #[serde(default = "single")]
        subdivisions: i64,
    },
    Delay {
        input: Jack,
    },
}

fn one() -> f64 {
    1.0
}
fn single() -> i64 {
    1
}
fn zero() -> Jack {
    Jack::Value(0.0)
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Patch {
    pub modules: Vec<Module>,
    pub outputs: BTreeMap<Identifier, Identifier>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Input {
    Constant(f64),
    Module(usize),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Schedule {
    pub order: Vec<usize>,
    pub delays: Vec<usize>,
    pub inputs: Vec<BTreeMap<&'static str, Input>>,
    pub outputs: BTreeMap<Identifier, usize>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Domain {
    Numeric(Unit),
    Gate,
    Dimensionless,
}

impl Operation {
    /// Absolute frame of the zero-based clock edge, using an exact intermediate.
    pub fn edge_frame(&self, index: i64) -> Result<i64, Error> {
        let Self::Clock {
            period_frames,
            subdivisions,
        } = self
        else {
            return Err(Error::Invalid("expected a clock".into()));
        };
        if !self.valid() || index < 0 {
            return Err(Error::Invalid("invalid clock or edge".into()));
        }
        i64::try_from(i128::from(index) * i128::from(*period_frames) / i128::from(*subdivisions))
            .map_err(|_| Error::Invalid("clock edge outside the frame timeline".into()))
    }

    fn affine_constant(&self) -> Option<f64> {
        match self {
            Self::Affine {
                input: Jack::Value(x),
                scale,
                offset,
                ..
            } => Some(offset + scale * x),
            Self::Affine {
                scale: 0.0, offset, ..
            } => Some(*offset),
            _ => None,
        }
    }

    fn output(&self) -> Domain {
        use Operation::*;
        match self {
            NotePitch {} | Pitch { .. } => Domain::Numeric(Unit::Hz),
            NoteGate {}
            | NoteOn {}
            | Threshold { .. }
            | And { .. }
            | Or { .. }
            | Not { .. }
            | Pulse { .. }
            | Clock { .. } => Domain::Gate,
            Affine { unit, .. } => Domain::Numeric(*unit),
            _ => Domain::Numeric(Unit::Signal),
        }
    }

    fn jacks(&self) -> Vec<(&'static str, &Jack, Domain)> {
        use Domain::{Gate, Numeric};
        use Operation::*;
        let signal = Numeric(Unit::Signal);
        let hz = Numeric(Unit::Hz);
        match self {
            Sine { frequency_hz } | Saw { frequency_hz } => {
                vec![("frequency_hz", frequency_hz, hz)]
            }
            Affine { input, .. } => vec![("input", input, Domain::Dimensionless)],
            Lowpass { input, cutoff_hz } => {
                vec![("input", input, signal), ("cutoff_hz", cutoff_hz, hz)]
            }
            Pitch { base_hz, cents } => vec![
                ("base_hz", base_hz, hz),
                ("cents", cents, Numeric(Unit::Cents)),
            ],
            Sum { a, b } => vec![("a", a, signal), ("b", b, signal)],
            Product { input, gain } => vec![
                ("input", input, signal),
                ("gain", gain, Numeric(Unit::Gain)),
            ],
            Latch { input, gate } => vec![("input", input, signal), ("gate", gate, Gate)],
            Threshold { input, .. }
            | Slew { input, .. }
            | Quantize { input, .. }
            | Delay { input } => vec![("input", input, signal)],
            And { a, b } | Or { a, b } => vec![("a", a, Gate), ("b", b, Gate)],
            Not { gate } | Pulse { gate, .. } => vec![("gate", gate, Gate)],
            _ => vec![],
        }
    }

    fn valid(&self) -> bool {
        use Operation::*;
        match self {
            Affine { scale, offset, .. } => scale.is_finite() && offset.is_finite(),
            Threshold { lower, upper, .. } => {
                lower.is_finite() && upper.is_finite() && lower < upper
            }
            Slew { rise, fall, .. } => {
                rise.is_finite() && fall.is_finite() && *rise >= 0.0 && *fall >= 0.0
            }
            Quantize { step, origin, .. } => step.is_finite() && *step > 0.0 && origin.is_finite(),
            Pulse { frames, .. } => *frames > 0,
            Clock {
                period_frames,
                subdivisions,
            } => *subdivisions > 0 && *subdivisions <= period_frames / 2,
            _ => true,
        }
    }
}

impl Patch {
    pub fn records(&self) -> usize {
        1 + self.outputs.len()
            + self
                .modules
                .iter()
                .map(|m| 1 + m.operation.jacks().len())
                .sum::<usize>()
    }

    pub fn prepare(&self, sample_rate: Option<i64>) -> Result<Schedule, Error> {
        if self.modules.is_empty() || self.outputs.is_empty() || sample_rate.is_some_and(|r| r <= 0)
        {
            return Err(Error::Invalid(
                "require modules, outputs and positive sample rate".into(),
            ));
        }
        let mut names = BTreeMap::new();
        for (i, m) in self.modules.iter().enumerate() {
            if names.insert(&m.name, i).is_some() || !m.operation.valid() {
                return Err(Error::Invalid(format!(
                    "invalid or duplicate module {}",
                    m.name.as_str()
                )));
            }
        }
        let resolve = |name: &Identifier, unit: Domain, path: &str| {
            let &index = names.get(name).ok_or_else(|| {
                Error::Invalid(format!("{path}: unknown module {}", name.as_str()))
            })?;
            let actual = self.modules[index].operation.output();
            if unit != actual
                && !(unit == Domain::Dimensionless
                    && matches!(actual, Domain::Gate | Domain::Numeric(Unit::Signal)))
            {
                return Err(Error::Invalid(format!(
                    "{path}: expected {unit:?}, got {actual:?}"
                )));
            }
            Ok(index)
        };
        let mut delays = Vec::new();
        let mut inputs = Vec::new();
        let mut readers = vec![Vec::new(); self.modules.len()];
        let mut pending = vec![0usize; self.modules.len()];
        let mut ready = BTreeSet::new();
        for (i, m) in self.modules.iter().enumerate() {
            let delay = matches!(m.operation, Operation::Delay { .. });
            let mut row = BTreeMap::new();
            for (jack, value, unit) in m.operation.jacks() {
                let path = format!("{}.{jack}", m.name.as_str());
                let check = |v: f64| {
                    if !v.is_finite()
                        || (unit == Domain::Gate && !matches!(v, 0.0 | 1.0))
                        || (unit == Domain::Numeric(Unit::Hz)
                            && (v < 0.0
                                || (jack != "frequency_hz" && v == 0.0)
                                || (jack != "base_hz"
                                    && sample_rate.is_some_and(|r| v >= r as f64 / 2.0))))
                    {
                        return Err(Error::Invalid(format!("{path}: invalid constant")));
                    }
                    Ok(())
                };
                let input = match value {
                    Jack::Source(name) => {
                        let j = resolve(name, unit, &path)?;
                        if let Some(v) = self.modules[j].operation.affine_constant() {
                            check(v)?;
                        }
                        if !delay && !matches!(self.modules[j].operation, Operation::Delay { .. }) {
                            pending[i] += 1;
                            readers[j].push(i);
                        }
                        Input::Module(j)
                    }
                    Jack::Value(v) => {
                        check(*v)?;
                        Input::Constant(*v)
                    }
                };
                row.insert(jack, input);
            }
            inputs.push(row);
            if delay {
                delays.push(i);
            } else if pending[i] == 0 {
                ready.insert(i);
            }
        }
        let mut outputs = BTreeMap::new();
        for (port, name) in &self.outputs {
            outputs.insert(
                port.clone(),
                resolve(name, Domain::Numeric(Unit::Signal), port.as_str())?,
            );
        }
        let mut order = Vec::new();
        while let Some(i) = ready.pop_first() {
            order.push(i);
            for &j in &readers[i] {
                pending[j] -= 1;
                if pending[j] == 0 {
                    ready.insert(j);
                }
            }
        }
        if let Some(mut i) = pending.iter().position(|&n| n > 0) {
            let mut path = Vec::new();
            let mut seen = BTreeSet::new();
            while seen.insert(i) {
                let (jack, j) = inputs[i]
                    .iter()
                    .find_map(|(k, v)| match v {
                        Input::Module(j) if pending[*j] > 0 => Some((k, *j)),
                        _ => None,
                    })
                    .expect("pending dependency");
                path.push(format!("{}.{jack}", self.modules[i].name.as_str()));
                i = j;
            }
            path.push(self.modules[i].name.as_str().to_owned());
            return Err(Error::Invalid(format!(
                "instantaneous cycle: {}",
                path.join(" <- ")
            )));
        }
        Ok(Schedule {
            order,
            delays,
            inputs,
            outputs,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub struct Stream {
    #[serde(default)]
    pub inputs: Vec<Identifier>,
    #[serde(default)]
    pub controls: BTreeMap<Identifier, ControlDeclaration>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end_frame: Option<i64>,
    #[serde(flatten)]
    pub patch: Patch,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ModularScore {
    format: String,
    version: i64,
    #[serde(default = "score_kind")]
    kind: String,
    pub(crate) name: String,
    pub(crate) title: String,
    #[serde(default)]
    pub(crate) tags: Vec<String>,
    pub body: Stream,
}
fn score_kind() -> String {
    "modular".into()
}

impl Stream {
    pub fn prepare_offline(&self, sample_rate: i64) -> Result<Schedule, Error> {
        if self.end_frame.is_none() {
            return Err(Error::Invalid("offline streams require end_frame".into()));
        }
        self.patch.prepare(Some(sample_rate))
    }
}

impl ModularScore {
    pub(crate) fn prepare(mut self, limits: PreparationLimits) -> Result<Self, Error> {
        let body = &self.body;
        limits.check_records(body.patch.records() + body.inputs.len() + body.controls.len())?;
        self.tags = header(&self.name, &self.title, self.tags)?;
        let ports: BTreeSet<_> = body.inputs.iter().collect();
        if self.format != "recs"
            || self.version != 4
            || self.kind != "modular"
            || ports.len() != body.inputs.len()
            || body.end_frame.is_some_and(|v| v <= 0)
        {
            return Err(Error::Invalid(
                "invalid modular stream header, inputs or end frame".into(),
            ));
        }
        for m in &body.patch.modules {
            let valid = match &m.operation {
                Operation::NotePitch {}
                | Operation::NoteGate {}
                | Operation::NoteOn {}
                | Operation::Generator { .. } => false,
                Operation::AudioInput { port } => ports.contains(port),
                Operation::Control { control, scope } => {
                    *scope == Scope::Part && body.controls.contains_key(control)
                }
                _ => true,
            };
            if !valid {
                return Err(Error::Invalid(format!(
                    "{}: invalid stream source",
                    m.name.as_str()
                )));
            }
        }
        body.patch.prepare(None)?;
        Ok(self)
    }
}
