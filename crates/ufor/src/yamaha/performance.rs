//! Lossless TX81Z and WT11 PCED performance edit buffers.

use super::{Bound, ascii, buffer, outside};
use crate::error::Error;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Model {
    Tx81z,
    Wt11,
}

/// A structurally valid PCED buffer whose parameters may still be invalid.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Performance {
    model: Model,
    data: [u8; 110],
}

impl Performance {
    pub fn new(model: Model, data: &[u8]) -> Result<Self, Error> {
        let name = match model {
            Model::Tx81z => "TX81Z PCED",
            Model::Wt11 => "WT11 PCED",
        };
        Ok(Self {
            model,
            data: buffer(name, data)?,
        })
    }

    pub fn data(&self) -> &[u8; 110] {
        &self.data
    }

    pub fn title(&self) -> &str {
        ascii(&self.data[100..])
    }

    /// Decode a one-based instrument slot with the model's parameter ranges.
    pub fn instrument(&self, number: usize) -> Result<Instrument, Error> {
        if !(1..=8).contains(&number) {
            return Err(Error::Invalid(format!(
                "{} instrument number must be from 1 through 8",
                self.model.name()
            )));
        }
        self.decode_instrument(number).map_err(Error::Invalid)
    }

    pub fn parameter_diagnostic(&self) -> Option<String> {
        for number in 1..=8 {
            if let Err(diagnostic) = self.decode_instrument(number) {
                return Some(diagnostic);
            }
        }
        let effect_max = match self.model {
            Model::Tx81z => 3,
            Model::Wt11 => 12,
        };
        let field = outside(
            &self.data,
            &[
                (96, 12, "micro tune table"),
                (97, 1, "assign mode"),
                (98, effect_max, "effect select"),
                (99, 11, "micro tune key"),
            ],
        )
        .or_else(|| {
            self.data[100..]
                .iter()
                .any(|&value| value < 32)
                .then_some("title")
        });
        field.map(|field| format!("{} performance has invalid {field}", self.model.name()))
    }

    fn decode_instrument(&self, number: usize) -> Result<Instrument, String> {
        let data = &self.data[(number - 1) * 12..number * 12];
        let voice_number = u16::from(data[1]) * 128 + u16::from(data[2]);
        let maximum_voice_number = match self.model {
            Model::Tx81z => 159,
            Model::Wt11 => 255,
        };
        let field = (data[0] > 8)
            .then_some("maximum_notes")
            .or_else(|| (voice_number > maximum_voice_number).then_some("voice_number"))
            .or_else(|| outside(data, INSTRUMENT_RANGES));
        if let Some(field) = field {
            return Err(format!(
                "{} instrument {number} has invalid {field}",
                self.model.name()
            ));
        }
        Ok(Instrument {
            number,
            maximum_notes: data[0],
            voice_number,
            receive_channel: data[3],
            low_note: data[4],
            high_note: data[5],
            detune: data[6],
            note_shift: data[7],
            volume: data[8],
            output_assign: data[9],
            lfo_select: data[10],
            micro_tune_enable: data[11],
        })
    }
}

/// An instrument allocation using Yamaha's wire numbering.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Instrument {
    pub number: usize,
    pub maximum_notes: u8,
    pub voice_number: u16,
    pub receive_channel: u8,
    pub low_note: u8,
    pub high_note: u8,
    pub detune: u8,
    pub note_shift: u8,
    pub volume: u8,
    pub output_assign: u8,
    pub lfo_select: u8,
    pub micro_tune_enable: u8,
}

impl Model {
    fn name(self) -> &'static str {
        match self {
            Self::Tx81z => "TX81Z",
            Self::Wt11 => "WT11",
        }
    }
}

const INSTRUMENT_RANGES: &[Bound] = &[
    (3, 16, "receive_channel"),
    (6, 14, "detune"),
    (7, 48, "note_shift"),
    (8, 99, "volume"),
    (9, 3, "output_assign"),
    (10, 3, "lfo_select"),
    (11, 1, "micro_tune_enable"),
];
