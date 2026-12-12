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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WaveguideModel {
    Pluck,
    Bow,
    Reed,
    Flute,
    Brass,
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
    Waveguide {
        model: WaveguideModel,
        frequency_hz: Jack,
        drive: Jack,
        #[serde(default = "half")]
        pressure: Jack,
        #[serde(default = "quarter")]
        position: Jack,
        #[serde(default = "half")]
        damping: Jack,
        #[serde(default = "zero")]
        stiffness: Jack,
        #[serde(default = "three")]
        decay_seconds: Jack,
    },
    Spectral {
        frames: Vec<Vec<f64>>,
        #[serde(skip_serializing_if = "Option::is_none")]
        morph_frames: Option<Vec<Vec<f64>>>,
        source_rate: i64,
        reference_hz: f64,
        frequency_hz: Jack,
        #[serde(default = "zero")]
        position: Jack,
        #[serde(default = "zero")]
        morph: Jack,
        #[serde(default = "zero")]
        tilt: Jack,
        #[serde(default = "unity")]
        phase_speed: Jack,
    },
    Scanned {
        shape: Vec<f64>,
        #[serde(skip_serializing_if = "Option::is_none")]
        path: Option<Vec<usize>>,
        frequency_hz: Jack,
        #[serde(default = "unity")]
        mass: Jack,
        #[serde(default = "tenth")]
        tension: Jack,
        #[serde(default = "tenth")]
        damping: Jack,
        #[serde(default = "zero")]
        input: Jack,
    },
    PhaseDistortion {
        frequency_hz: Jack,
        #[serde(default = "half")]
        breakpoint: Jack,
        #[serde(default = "unity")]
        depth: Jack,
        #[serde(default = "unity")]
        resonance: Jack,
    },
    Stochastic {
        frequency_hz: Jack,
        #[serde(default = "zero")]
        amplitude_drift: Jack,
        #[serde(default = "zero")]
        time_drift: Jack,
        #[serde(default)]
        free: bool,
        #[serde(default)]
        gaussian: bool,
        #[serde(default = "two")]
        points: usize,
    },
    ModalResonator {
        input: Jack,
        frequency_hz: Jack,
        decay_seconds: Jack,
    },
    Formant {
        input: Jack,
        frequency_hz: Jack,
        bandwidth_hz: Jack,
    },
    Harmonic {
        frequency_hz: Jack,
        #[serde(default = "unity")]
        ratio: Jack,
        #[serde(default = "zero")]
        detune_cents: Jack,
        #[serde(default = "zero")]
        drift_cents: Jack,
        #[serde(default)]
        phase: f64,
    },
    Wavetable {
        frequency_hz: Jack,
        #[serde(default = "zero")]
        position: Jack,
        cycles: Vec<Vec<f64>>,
    },
    Granular {
        samples: Vec<f64>,
        reference_hz: f64,
        frequency_hz: Jack,
        position: Jack,
        #[serde(default = "zero")]
        freeze: Jack,
        #[serde(default = "tenth")]
        duration_seconds: Jack,
        #[serde(default = "twenty")]
        density_hz: Jack,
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
fn half() -> Jack {
    Jack::Value(0.5)
}
fn quarter() -> Jack {
    Jack::Value(0.25)
}
fn tenth() -> Jack {
    Jack::Value(0.1)
}
fn unity() -> Jack {
    Jack::Value(1.0)
}
fn three() -> Jack {
    Jack::Value(3.0)
}
fn twenty() -> Jack {
    Jack::Value(20.0)
}
fn two() -> usize {
    2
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
            Waveguide {
                frequency_hz,
                drive,
                pressure,
                position,
                damping,
                stiffness,
                decay_seconds,
                ..
            } => vec![
                ("frequency_hz", frequency_hz, hz),
                ("drive", drive, Domain::Dimensionless),
                ("pressure", pressure, signal),
                ("position", position, signal),
                ("damping", damping, signal),
                ("stiffness", stiffness, signal),
                ("decay_seconds", decay_seconds, signal),
            ],
            Spectral {
                frequency_hz,
                position,
                morph,
                tilt,
                phase_speed,
                ..
            } => vec![
                ("frequency_hz", frequency_hz, hz),
                ("position", position, signal),
                ("morph", morph, signal),
                ("tilt", tilt, signal),
                ("phase_speed", phase_speed, signal),
            ],
            Scanned {
                frequency_hz,
                mass,
                tension,
                damping,
                input,
                ..
            } => vec![
                ("frequency_hz", frequency_hz, hz),
                ("mass", mass, signal),
                ("tension", tension, signal),
                ("damping", damping, signal),
                ("input", input, Domain::Dimensionless),
            ],
            PhaseDistortion {
                frequency_hz,
                breakpoint,
                depth,
                resonance,
            } => vec![
                ("frequency_hz", frequency_hz, hz),
                ("breakpoint", breakpoint, signal),
                ("depth", depth, signal),
                ("resonance", resonance, signal),
            ],
            Stochastic {
                frequency_hz,
                amplitude_drift,
                time_drift,
                ..
            } => vec![
                ("frequency_hz", frequency_hz, hz),
                ("amplitude_drift", amplitude_drift, signal),
                ("time_drift", time_drift, signal),
            ],
            ModalResonator {
                input,
                frequency_hz,
                decay_seconds,
            } => vec![
                ("input", input, Domain::Dimensionless),
                ("frequency_hz", frequency_hz, hz),
                ("decay_seconds", decay_seconds, signal),
            ],
            Formant {
                input,
                frequency_hz,
                bandwidth_hz,
            } => vec![
                ("input", input, signal),
                ("frequency_hz", frequency_hz, hz),
                ("bandwidth_hz", bandwidth_hz, hz),
            ],
            Harmonic {
                frequency_hz,
                ratio,
                detune_cents,
                drift_cents,
                ..
            } => vec![
                ("frequency_hz", frequency_hz, hz),
                ("ratio", ratio, signal),
                ("detune_cents", detune_cents, Numeric(Unit::Cents)),
                ("drift_cents", drift_cents, Numeric(Unit::Cents)),
            ],
            Wavetable {
                frequency_hz,
                position,
                ..
            } => vec![
                ("frequency_hz", frequency_hz, hz),
                ("position", position, signal),
            ],
            Granular {
                frequency_hz,
                position,
                freeze,
                duration_seconds,
                density_hz,
                ..
            } => vec![
                ("frequency_hz", frequency_hz, hz),
                ("position", position, signal),
                ("freeze", freeze, signal),
                ("duration_seconds", duration_seconds, signal),
                ("density_hz", density_hz, hz),
            ],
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
            Spectral {
                frames,
                morph_frames,
                source_rate,
                reference_hz,
                ..
            } => {
                let valid = |bank: &Vec<Vec<f64>>| {
                    !bank.is_empty()
                        && bank.iter().all(|f| {
                            f.len() == 1539
                                && f.iter().all(|v| v.is_finite())
                                && f.chunks_exact(3).all(|bin| bin[0] >= 0.0 && bin[1] >= 0.0)
                        })
                };
                *source_rate > 0
                    && reference_hz.is_finite()
                    && *reference_hz > 0.0
                    && valid(frames)
                    && morph_frames.as_ref().is_none_or(valid)
            }
            Scanned { shape, path, .. } => {
                (3..=256).contains(&shape.len())
                    && shape.iter().all(|v| (-1.0..=1.0).contains(v))
                    && path.as_ref().is_none_or(|p| {
                        (2..=256).contains(&p.len()) && p.iter().all(|&i| i < shape.len())
                    })
            }
            Stochastic { points, .. } => (2..=64).contains(points),
            Harmonic { phase, .. } => (0.0..=1.0).contains(phase),
            Wavetable { cycles, .. } => {
                (1..=256).contains(&cycles.len())
                    && (2..=2048).contains(&cycles[0].len())
                    && cycles
                        .iter()
                        .all(|c| c.len() == cycles[0].len() && c.iter().all(|v| v.is_finite()))
            }
            Granular {
                samples,
                reference_hz,
                ..
            } => {
                !samples.is_empty()
                    && samples.iter().all(|v| v.is_finite())
                    && reference_hz.is_finite()
                    && *reference_hz > 0.0
            }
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

    fn valid_constant(&self, jack: &str, v: f64, rate: Option<i64>) -> bool {
        use Operation::*;
        match jack {
            "frequency_hz" if matches!(self, ModalResonator { .. }) => v > 0.0,
            "frequency_hz" if matches!(self, Waveguide { .. }) => {
                v >= 20.0 && rate.is_none_or(|r| v <= r as f64 / 8.0)
            }
            "frequency_hz" | "cutoff_hz" => {
                (v > 0.0 || v == 0.0 && matches!(self, Sine { .. } | Saw { .. } | Scanned { .. }))
                    && rate.is_none_or(|r| v < r as f64 / 2.0)
            }
            "decay_seconds" if matches!(self, Waveguide { .. }) => (0.01..=60.0).contains(&v),
            "base_hz" | "ratio" | "decay_seconds" | "bandwidth_hz" => v > 0.0,
            "drive" | "tilt" => (-1.0..=1.0).contains(&v),
            "depth" | "time_drift" | "amplitude_drift" | "pressure" | "position" | "damping"
            | "stiffness" | "morph" | "tension" | "freeze" => (0.0..=1.0).contains(&v),
            "phase_speed" => (0.0..=2.0).contains(&v),
            "mass" => (0.25..=4.0).contains(&v),
            "breakpoint" => v > 0.0 && v < 1.0,
            "resonance" => (1.0..=16.0).contains(&v),
            "detune_cents" => v.abs() <= 12700.0,
            "drift_cents" => (0.0..=12700.0).contains(&v),
            "duration_seconds" => (0.001..=2.0).contains(&v),
            "density_hz" => (0.1..=1000.0).contains(&v) && rate.is_none_or(|r| v <= r as f64),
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
            if matches!(m.operation, Operation::Waveguide { .. })
                && sample_rate.is_some_and(|r| r > 768000)
            {
                return Err(Error::Invalid(format!(
                    "{}: waveguide rate exceeds 768000 Hz",
                    m.name.as_str()
                )));
            }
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
                        || !m.operation.valid_constant(jack, v, sample_rate)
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
