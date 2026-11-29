//! Yamaha WT11 voice and performance banks and PCED2 edit buffers.

use super::Patch;
use super::buffer;
use super::bulk::{Kind, Message};
use super::performance::{Model, Performance};
use super::seven_bit;
use crate::error::Error;

const RECORDS: usize = 32;

/// A validated bank borrowing the original packed bytes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Bank<'a> {
    message: Message<'a>,
    record_size: usize,
}

impl<'a> Bank<'a> {
    pub fn new(message: Message<'a>) -> Result<Self, Error> {
        let record_size = match message.kind {
            Kind::VoiceBank => 128,
            Kind::PerformanceBank => 76,
            Kind::PerformanceBank2 => 25,
            _ => return Err(Error::Invalid("expected a WT11 bank".into())),
        };
        let size = RECORDS * record_size;
        if message.payload.len() != size || !seven_bit(message.payload) {
            return Err(Error::Invalid(format!(
                "WT11 bank must contain {size} seven-bit bytes"
            )));
        }
        Ok(Self {
            message,
            record_size,
        })
    }

    pub fn data(&self) -> &'a [u8] {
        self.message.payload
    }

    /// Yield the 32 slots in wire order. Slot numbers start at 1.
    pub fn records(&self) -> impl ExactSizeIterator<Item = Record<'a>> {
        let kind = self.message.kind;
        self.data()
            .chunks_exact(self.record_size)
            .enumerate()
            .map(move |(index, data)| Record {
                number: index + 1,
                kind,
                data,
            })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Record<'a> {
    number: usize,
    kind: Kind,
    data: &'a [u8],
}

impl<'a> Record<'a> {
    pub fn number(&self) -> usize {
        self.number
    }

    pub fn data(&self) -> &'a [u8] {
        self.data
    }

    pub fn decode(&self) -> Result<DecodedRecord, Error> {
        match self.kind {
            Kind::VoiceBank => decode_voice(self.data).map(DecodedRecord::Voice),
            Kind::PerformanceBank => Performance::new(Model::Wt11, &decode_performance(self.data))
                .map(DecodedRecord::Performance),
            Kind::PerformanceBank2 => Ok(DecodedRecord::Performance2(Performance2(
                self.data.try_into().expect("validated PMEM2 record size"),
            ))),
            _ => unreachable!("validated WT11 bank kind"),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DecodedRecord {
    Voice(Patch),
    Performance(Performance),
    Performance2(Performance2),
}

/// PMEM2 has its own DSP enable bits. A PCED2 edit buffer has fixed-on enables.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Performance2([u8; 25]);

impl Performance2 {
    pub fn dsp_enables(&self) -> [bool; 8] {
        std::array::from_fn(|index| self.0[index] & 64 != 0)
    }

    pub fn settings(&self) -> Result<PerformanceSettings, Error> {
        PerformanceSettings::decode(self.0[8], self.0[9], self.0[12], self.0[15])
            .map_err(Error::Invalid)
    }
}

/// WT11 PCED2, including the reserved bytes and fixed-on DSP enable values.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PerformanceEdit2([u8; 33]);

impl PerformanceEdit2 {
    pub fn new(data: &[u8]) -> Result<Self, Error> {
        buffer("WT11 PCED2", data).map(Self)
    }

    pub fn data(&self) -> &[u8; 33] {
        &self.0
    }

    pub fn settings(&self) -> Result<PerformanceSettings, Error> {
        self.decode_settings().map_err(Error::Invalid)
    }

    pub fn parameter_diagnostic(&self) -> Option<String> {
        for (index, instrument) in self.0[..16].chunks_exact(2).enumerate() {
            if instrument[1] != 1 {
                return Some(format!(
                    "WT11 instrument {} DSP enable must be 1",
                    index + 1
                ));
            }
        }
        self.decode_settings().err()
    }

    fn decode_settings(&self) -> Result<PerformanceSettings, String> {
        PerformanceSettings::decode(self.0[16], self.0[17], self.0[20], self.0[23])
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PerformanceSettings {
    pub dsp_select: u8,
    pub balance: u8,
    pub time: u8,
    pub lfo_control: u8,
}

impl PerformanceSettings {
    fn decode(dsp_select: u8, balance: u8, time: u8, lfo_control: u8) -> Result<Self, String> {
        for (value, maximum, field) in [
            (dsp_select, 10, "dsp_select"),
            (balance, 99, "balance"),
            (time, 36, "time"),
            (lfo_control, 2, "lfo_control"),
        ] {
            if value > maximum {
                return Err(format!("WT11 performance has invalid {field}"));
            }
        }
        Ok(Self {
            dsp_select,
            balance,
            time,
            lfo_control,
        })
    }
}

fn decode_voice(packed: &[u8]) -> Result<Patch, Error> {
    let bias = match packed[86] {
        bias @ 0..=50 => bias + 50,
        bias @ 51..=100 => bias - 51,
        _ => {
            return Err(Error::Invalid(
                "WT11 packed aftertouch pitch bias is outside 0 through 100".into(),
            ));
        }
    };
    let mut voice = [0; 93];
    for (source, target) in packed[..40]
        .chunks_exact(10)
        .zip(voice[..52].chunks_exact_mut(13))
    {
        target.copy_from_slice(&[
            source[0] & 31,
            source[1] & 31,
            source[2] & 31,
            source[3] & 15,
            source[4] & 15,
            source[5],
            (source[9] >> 3) & 3,
            (source[6] >> 3) & 7,
            source[6] >> 6,
            source[6] & 7,
            source[7],
            source[8] & 63,
            source[9] & 7,
        ]);
    }
    voice[52] = packed[40] & 7;
    voice[53] = (packed[40] >> 3) & 7;
    voice[54..58].copy_from_slice(&packed[41..45]);
    voice[58..71].copy_from_slice(&[
        packed[40] >> 6,
        packed[45] & 3,
        packed[45] >> 4,
        (packed[45] >> 2) & 3,
        packed[46] & 63,
        (packed[48] >> 3) & 1,
        packed[47] & 15,
        packed[48] & 1,
        packed[49],
        packed[50],
        (packed[48] >> 2) & 1,
        (packed[48] >> 1) & 1,
        (packed[48] >> 4) & 1,
    ]);
    voice[71..].copy_from_slice(&packed[51..73]);

    let mut additional = [0; 23];
    for (source, target) in packed[73..81]
        .chunks_exact(2)
        .zip(additional[..20].chunks_exact_mut(5))
    {
        target.copy_from_slice(&[
            (source[0] >> 3) & 1,
            source[0] & 7,
            source[1] & 15,
            source[1] >> 4,
            (source[0] >> 4) & 3,
        ]);
    }
    additional[20] = packed[81] & 7;
    additional[21..].copy_from_slice(&packed[82..84]);
    let additional2 = [packed[84], packed[85], bias, packed[87], 0, 0, 0, 0, 0, 0];
    Patch::wt11(&voice, &additional, &additional2)
}

fn decode_performance(packed: &[u8]) -> [u8; 110] {
    let mut performance = [0; 110];
    for (source, target) in packed[..64]
        .chunks_exact(8)
        .zip(performance[..96].chunks_exact_mut(12))
    {
        target.copy_from_slice(&[
            source[0] & 15,
            (source[0] >> 4) & 1,
            source[1],
            source[2] & 31,
            source[3],
            source[4],
            source[5] & 15,
            source[6] & 63,
            source[7],
            source[0] >> 5,
            source[2] >> 5,
            source[6] >> 6,
        ]);
    }
    performance[96..100].copy_from_slice(&[
        packed[64] & 15,
        packed[65] & 1,
        ((packed[64] >> 4) & 3) * 4 + ((packed[65] >> 1) & 3),
        packed[65] >> 3,
    ]);
    performance[100..].copy_from_slice(&packed[66..]);
    performance
}
