//! Lossless Yamaha edit buffers as stored in synth instrument declarations.

pub mod bulk;
pub mod dx7;
pub mod performance;
pub mod tx81z;
pub mod wt11;

use crate::error::Error;
use serde::{Deserialize, Serialize};
use std::fmt::Write;

#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(try_from = "PatchWire", into = "PatchWire")]
pub enum Patch {
    Dx7(Dx7Voice),
    Tx81z(Tx81zVoice),
    Wt11(Wt11Voice),
}

impl Patch {
    pub fn dx7(patch: &[u8]) -> Result<Self, Error> {
        Dx7Voice::new(patch).map(Self::Dx7)
    }

    pub fn tx81z(patch: &[u8], additional: &[u8]) -> Result<Self, Error> {
        Tx81zVoice::new(patch, additional).map(Self::Tx81z)
    }

    pub fn wt11(patch: &[u8], additional: &[u8], additional2: &[u8]) -> Result<Self, Error> {
        Wt11Voice::new(patch, additional, additional2).map(Self::Wt11)
    }

    /// Return the first invalid decoded parameter, even when the dump can be stored.
    pub fn parameter_diagnostic(&self) -> Option<String> {
        match self {
            Self::Dx7(voice) => voice.operators().err(),
            Self::Tx81z(voice) => voice.parameter_diagnostic(),
            Self::Wt11(voice) => voice.parameter_diagnostic(),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Dx7Voice(Dx7Data);

#[derive(Clone, Debug, Eq, PartialEq)]
enum Dx7Data {
    Packed([u8; 128]),
    Unpacked([u8; 155]),
}

impl Dx7Voice {
    pub fn new(patch: &[u8]) -> Result<Self, Error> {
        match patch.len() {
            128 => Ok(Self(Dx7Data::Packed(buffer("DX7 packed voice", patch)?))),
            155 => Ok(Self(Dx7Data::Unpacked(buffer(
                "DX7 unpacked voice",
                patch,
            )?))),
            _ => Err(Error::Invalid(
                "DX7 voice data must contain 128 or 155 seven-bit bytes".into(),
            )),
        }
    }

    pub fn data(&self) -> &[u8] {
        match &self.0 {
            Dx7Data::Packed(data) => data,
            Dx7Data::Unpacked(data) => data,
        }
    }

    pub fn packed(&self) -> bool {
        matches!(&self.0, Dx7Data::Packed(_))
    }

    pub fn algorithm(&self) -> u8 {
        self.data()[if self.packed() { 110 } else { 134 }] + 1
    }

    pub fn feedback(&self) -> u8 {
        if self.packed() {
            self.data()[111] & 7
        } else {
            self.data()[135]
        }
    }

    pub fn title(&self) -> &str {
        let start = if self.packed() { 118 } else { 145 };
        ascii(&self.data()[start..start + 10])
    }

    /// Decode one operator in front-panel order, preserving the original bytes.
    pub fn operator(&self, number: usize) -> Result<Dx7Operator, String> {
        if !(1..=6).contains(&number) {
            return Err("DX7 operator number must be from 1 through 6".into());
        }
        let width = if self.packed() { 17 } else { 21 };
        let offset = (6 - number) * width;
        let data = &self.data()[offset..offset + width];
        let ranges = if self.packed() {
            DX7_PACKED
        } else {
            DX7_UNPACKED
        };
        if let Some(field) = outside(data, ranges)
            .or_else(|| (self.packed() && data[12] >> 3 > 14).then_some("detune"))
        {
            return Err(format!("DX7 operator {number} has invalid {field}"));
        }
        let [
            left_curve,
            right_curve,
            rate_scaling,
            amplitude_modulation_sensitivity,
            key_velocity_sensitivity,
            output_level,
            mode,
            coarse,
            fine,
            detune,
        ] = if self.packed() {
            [
                data[11] & 3,
                (data[11] >> 2) & 3,
                data[12] & 7,
                data[13] & 3,
                (data[13] >> 2) & 7,
                data[14],
                data[15] & 1,
                (data[15] >> 1) & 31,
                data[16],
                data[12] >> 3,
            ]
        } else {
            data[11..].try_into().expect("DX7 unpacked operator width")
        };
        Ok(Dx7Operator {
            number,
            rates: data[..4].try_into().expect("DX7 rate count"),
            levels: data[4..8].try_into().expect("DX7 level count"),
            breakpoint: data[8],
            left_depth: data[9],
            right_depth: data[10],
            left_curve,
            right_curve,
            rate_scaling,
            amplitude_modulation_sensitivity,
            key_velocity_sensitivity,
            output_level,
            fixed_frequency: mode != 0,
            coarse,
            fine,
            detune,
        })
    }

    /// Decode globals in canonical VCED order (offsets 136 through 144).
    /// Also verify that unpacked operator modes are valid hardware flags.
    pub fn global_parameters(&self) -> Result<[u8; 9], String> {
        let data = self.data();
        let parameters = if self.packed() {
            [
                (data[111] >> 3) & 1,
                data[112],
                data[113],
                data[114],
                data[115],
                data[116] & 1,
                (data[116] >> 1) & 7,
                data[116] >> 4,
                data[117],
            ]
        } else {
            if data[..126]
                .chunks_exact(21)
                .any(|operator| operator[17] > 1)
            {
                return Err("DX7 oscillator mode must be 0 or 1".into());
            }
            data[136..145]
                .try_into()
                .expect("DX7 global parameter count")
        };
        for (index, (&value, maximum)) in parameters
            .iter()
            .zip([1, 99, 99, 99, 99, 1, 5, 7, 48])
            .enumerate()
        {
            if value > maximum {
                return Err(format!(
                    "DX7 parameter {} must be from 0 through {maximum}",
                    136 + index
                ));
            }
        }
        Ok(parameters)
    }

    /// Decode the four pitch-envelope rates and levels (50 is the pitch center).
    pub fn pitch_envelope(&self) -> Result<Dx7PitchEnvelope, &'static str> {
        let start = if self.packed() { 102 } else { 126 };
        let data = &self.data()[start..start + 8];
        if data.iter().any(|&value| value > 99) {
            return Err("DX7 pitch envelope rates and levels must be from 0 through 99");
        }
        Ok(Dx7PitchEnvelope {
            rates: data[..4].try_into().expect("DX7 pitch envelope rate count"),
            levels: data[4..]
                .try_into()
                .expect("DX7 pitch envelope level count"),
        })
    }

    /// Validate the algorithm and feedback and decode all six operators.
    /// Operator envelope values retain their raw wire range for inspection.
    pub fn operators(&self) -> Result<[Dx7Operator; 6], String> {
        let algorithm = self.algorithm();
        if algorithm > 32 {
            return Err(format!("DX7 algorithm {algorithm} is outside 1 through 32"));
        }
        let feedback = self.feedback();
        if feedback > 7 {
            return Err(format!("DX7 feedback {feedback} is outside 0 through 7"));
        }
        Ok([
            self.operator(1)?,
            self.operator(2)?,
            self.operator(3)?,
            self.operator(4)?,
            self.operator(5)?,
            self.operator(6)?,
        ])
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Dx7PitchEnvelope {
    pub rates: [u8; 4],
    pub levels: [u8; 4],
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Dx7Operator {
    pub number: usize,
    pub rates: [u8; 4],
    pub levels: [u8; 4],
    pub breakpoint: u8,
    pub left_depth: u8,
    pub right_depth: u8,
    pub left_curve: u8,
    pub right_curve: u8,
    pub rate_scaling: u8,
    pub amplitude_modulation_sensitivity: u8,
    pub key_velocity_sensitivity: u8,
    pub output_level: u8,
    pub fixed_frequency: bool,
    pub coarse: u8,
    pub fine: u8,
    pub detune: u8,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Tx81zVoice(FourOperatorData);

impl Tx81zVoice {
    pub fn new(patch: &[u8], additional: &[u8]) -> Result<Self, Error> {
        four_operator_data(["TX81Z VCED", "TX81Z ACED"], patch, additional).map(Self)
    }

    /// Decode paired VCED and ACED parameters in front-panel order.
    pub fn operators(&self) -> Result<[FourOperator; 4], String> {
        if let Some(error) = self.parameter_diagnostic() {
            return Err(error);
        }
        Ok(self.0.operators(TX81Z_ORDER))
    }

    pub fn data(&self) -> &[u8; 93] {
        &self.0.patch
    }

    pub fn additional(&self) -> &[u8; 23] {
        &self.0.additional
    }

    pub fn algorithm(&self) -> u8 {
        self.0.patch[52] + 1
    }

    pub fn feedback(&self) -> u8 {
        self.0.patch[53]
    }

    pub fn title(&self) -> &str {
        ascii(&self.0.patch[77..87])
    }

    fn parameter_diagnostic(&self) -> Option<String> {
        let algorithm = self.algorithm();
        if algorithm > 8 {
            return Some(format!(
                "TX81Z algorithm {algorithm} is outside 1 through 8"
            ));
        }
        let feedback = self.feedback();
        if feedback > 7 {
            return Some(format!("TX81Z feedback {feedback} is outside 0 through 7"));
        }
        self.0
            .voice_diagnostic("TX81Z", TX81Z_ORDER)
            .or_else(|| self.0.additional_diagnostic("TX81Z", TX81Z_ORDER))
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Wt11Voice {
    data: FourOperatorData,
    additional2: [u8; 10],
}

impl Wt11Voice {
    pub fn new(patch: &[u8], additional: &[u8], additional2: &[u8]) -> Result<Self, Error> {
        Ok(Self {
            data: four_operator_data(["WT11 VCED", "WT11 ACED"], patch, additional)?,
            additional2: buffer("WT11 ACED2", additional2)?,
        })
    }

    pub fn data(&self) -> &[u8; 93] {
        &self.data.patch
    }

    pub fn additional(&self) -> &[u8; 23] {
        &self.data.additional
    }

    pub fn additional2(&self) -> &[u8; 10] {
        &self.additional2
    }

    /// Decode paired VCED and ACED parameters in front-panel order.
    pub fn operators(&self) -> Result<[FourOperator; 4], String> {
        if let Some(error) = self.parameter_diagnostic() {
            return Err(error);
        }
        Ok(self.data.operators(WT11_ORDER))
    }

    /// Copy the voice and additional buffers in TX81Z operator order.
    /// The global fields retain their WT11 meanings and values.
    pub fn tx81z_operator_order(&self) -> ([u8; 93], [u8; 23]) {
        let mut voice = self.data.patch;
        let mut additional = self.data.additional;
        for (target, source) in TX81Z_ORDER.into_iter().zip(WT11_ORDER) {
            let target_voice = target * 13;
            let source_voice = source * 13;
            voice[target_voice..target_voice + 13]
                .copy_from_slice(&self.data.patch[source_voice..source_voice + 13]);
            let target_additional = target * 5;
            let source_additional = source * 5;
            additional[target_additional..target_additional + 5]
                .copy_from_slice(&self.data.additional[source_additional..source_additional + 5]);
        }
        (voice, additional)
    }

    /// Three rates and three levels in wire order. Level 50 is the pitch center.
    pub fn pitch_envelope(&self) -> Result<Wt11PitchEnvelope, &'static str> {
        let [rate1, rate2, rate3, level1, level2, level3] = self.data.patch[87..93]
            .try_into()
            .expect("WT11 pitch envelope size");
        if [rate1, rate2, rate3, level1, level2, level3]
            .into_iter()
            .any(|value| value > 99)
        {
            return Err("WT11 pitch envelope has a rate or level outside 0 through 99");
        }
        Ok(Wt11PitchEnvelope {
            rates: [rate1, rate2, rate3],
            levels: [level1, level2, level3],
        })
    }

    pub fn aftertouch(&self) -> Result<Wt11Aftertouch, String> {
        if let Some(field) = outside(&self.additional2, WT11_AFTERTOUCH) {
            return Err(format!("WT11 aftertouch has invalid {field}"));
        }
        Ok(Wt11Aftertouch {
            pitch: self.additional2[0],
            amplitude: self.additional2[1],
            pitch_bias: self.additional2[2],
            eg_bias: self.additional2[3],
        })
    }

    pub fn parameter_diagnostic(&self) -> Option<String> {
        let data = &self.data.patch;
        if data[52] > 7 || data[53] > 7 {
            return Some("WT11 algorithm or feedback is outside 0 through 7".into());
        }
        if let Some(diagnostic) = self.data.voice_diagnostic("WT11", WT11_ORDER) {
            return Some(diagnostic);
        }
        if data[75] > 100 {
            return Some("WT11 breath pitch bias is outside 0 through 100".into());
        }
        if let Err(diagnostic) = self.pitch_envelope() {
            return Some(diagnostic.into());
        }
        self.data
            .additional_diagnostic("WT11", WT11_ORDER)
            .or_else(|| self.aftertouch().err())
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Wt11PitchEnvelope {
    pub rates: [u8; 3],
    pub levels: [u8; 3],
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Wt11Aftertouch {
    pub pitch: u8,
    pub amplitude: u8,
    pub pitch_bias: u8,
    pub eg_bias: u8,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct FourOperatorData {
    patch: [u8; 93],
    additional: [u8; 23],
}

/// One paired VCED and ACED operator. Flag bytes retain the wire values.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FourOperator {
    pub number: usize,
    pub attack_rate: u8,
    pub decay_1_rate: u8,
    pub decay_2_rate: u8,
    pub release_rate: u8,
    pub decay_1_level: u8,
    pub level_scaling: u8,
    pub rate_scaling: u8,
    pub eg_bias_sensitivity: u8,
    pub amplitude_modulation_enable: u8,
    pub key_velocity_sensitivity: u8,
    pub output_level: u8,
    pub coarse: u8,
    pub detune: u8,
    pub fixed_frequency: u8,
    pub fixed_frequency_range: u8,
    pub fine: u8,
    pub waveform: u8,
    pub eg_shift: u8,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FourOperatorModel {
    Tx81z,
    Wt11,
}

/// Validated VCED global parameters, in the stored Yamaha parameter domains.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FourOperatorGlobals {
    pub lfo_speed: u8,
    pub lfo_delay: u8,
    pub pitch_modulation_depth: u8,
    pub amplitude_modulation_depth: u8,
    pub lfo_sync: bool,
    pub lfo_waveform: u8,
    pub pitch_modulation_sensitivity: u8,
    pub amplitude_modulation_sensitivity: u8,
    pub transpose: u8,
    pub mono: bool,
    pub pitch_bend_range: u8,
    pub portamento_mode: bool,
    pub portamento_time: u8,
    pub foot_volume: u8,
    pub sustain: bool,
    pub portamento: bool,
    pub chorus: bool,
    pub modulation_wheel_pitch: u8,
    pub modulation_wheel_amplitude: u8,
    pub breath_pitch: u8,
    pub breath_amplitude: u8,
    pub breath_pitch_bias: u8,
    pub breath_eg_bias: u8,
}

/// Reverb and foot-controller fields from a TX81Z-compatible ACED buffer.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FourOperatorAdditionalGlobals {
    pub reverb_rate: u8,
    pub foot_pitch: u8,
    pub foot_amplitude: u8,
}

impl FourOperatorAdditionalGlobals {
    pub fn new(data: &[u8]) -> Result<Self, String> {
        let data = buffer::<23>("TX81Z ACED", data).map_err(|error| error.to_string())?;
        for (index, (&value, maximum)) in data[20..].iter().zip([7, 99, 99]).enumerate() {
            if value > maximum {
                return Err(format!(
                    "TX81Z ACED parameter {} must be from 0 through {maximum}",
                    20 + index
                ));
            }
        }
        Ok(Self {
            reverb_rate: data[20],
            foot_pitch: data[21],
            foot_amplitude: data[22],
        })
    }
}

impl FourOperatorGlobals {
    pub fn new(patch: &[u8], model: FourOperatorModel) -> Result<Self, String> {
        let (name, bias_max) = match model {
            FourOperatorModel::Tx81z => ("TX81Z VCED", 99),
            FourOperatorModel::Wt11 => ("WT11 VCED", 100),
        };
        let data = buffer::<93>(name, patch).map_err(|error| error.to_string())?;
        let limits = [
            99, 99, 99, 99, 1, 3, 7, 3, 48, 1, 12, 1, 99, 99, 1, 1, 1, 99, 99, 99, 99, bias_max, 99,
        ];
        for (offset, (&value, maximum)) in data[54..77].iter().zip(limits).enumerate() {
            if value > maximum {
                return Err(format!(
                    "{name} parameter {} must be from 0 through {maximum}",
                    54 + offset
                ));
            }
        }
        Ok(Self {
            lfo_speed: data[54],
            lfo_delay: data[55],
            pitch_modulation_depth: data[56],
            amplitude_modulation_depth: data[57],
            lfo_sync: data[58] != 0,
            lfo_waveform: data[59],
            pitch_modulation_sensitivity: data[60],
            amplitude_modulation_sensitivity: data[61],
            transpose: data[62],
            mono: data[63] != 0,
            pitch_bend_range: data[64],
            portamento_mode: data[65] != 0,
            portamento_time: data[66],
            foot_volume: data[67],
            sustain: data[68] != 0,
            portamento: data[69] != 0,
            chorus: data[70] != 0,
            modulation_wheel_pitch: data[71],
            modulation_wheel_amplitude: data[72],
            breath_pitch: data[73],
            breath_amplitude: data[74],
            breath_pitch_bias: data[75],
            breath_eg_bias: data[76],
        })
    }
}

impl FourOperatorData {
    fn operators(&self, order: [usize; 4]) -> [FourOperator; 4] {
        std::array::from_fn(|index| {
            let block = order[index];
            let voice = &self.patch[block * 13..][..13];
            let extra = &self.additional[block * 5..][..5];
            FourOperator {
                number: index + 1,
                attack_rate: voice[0],
                decay_1_rate: voice[1],
                decay_2_rate: voice[2],
                release_rate: voice[3],
                decay_1_level: voice[4],
                level_scaling: voice[5],
                rate_scaling: voice[6],
                eg_bias_sensitivity: voice[7],
                amplitude_modulation_enable: voice[8],
                key_velocity_sensitivity: voice[9],
                output_level: voice[10],
                coarse: voice[11],
                detune: voice[12],
                fixed_frequency: extra[0],
                fixed_frequency_range: extra[1],
                fine: extra[2],
                waveform: extra[3],
                eg_shift: extra[4],
            }
        })
    }

    fn voice_diagnostic(&self, model: &str, order: [usize; 4]) -> Option<String> {
        order.into_iter().enumerate().find_map(|(index, block)| {
            let start = block * 13;
            let field = outside(&self.patch[start..start + 13], FOUR_OPERATOR)?;
            Some(format!(
                "{model} operator {} has invalid {field}",
                index + 1
            ))
        })
    }

    fn additional_diagnostic(&self, model: &str, order: [usize; 4]) -> Option<String> {
        order.into_iter().enumerate().find_map(|(index, block)| {
            let start = block * 5;
            let field = outside(&self.additional[start..start + 5], ADDITIONAL)?;
            Some(format!(
                "{model} additional operator {} has invalid {field}",
                index + 1
            ))
        })
    }
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "yamaha", rename_all = "lowercase", deny_unknown_fields)]
enum PatchWire {
    Dx7 {
        patch: String,
    },
    Tx81z {
        patch: String,
        additional: String,
    },
    Wt11 {
        patch: String,
        additional: String,
        additional2: String,
    },
}

impl TryFrom<PatchWire> for Patch {
    type Error = Error;

    fn try_from(value: PatchWire) -> Result<Self, Error> {
        match value {
            PatchWire::Dx7 { patch } => Self::dx7(&decode_hex(&patch)?),
            PatchWire::Tx81z { patch, additional } => {
                Self::tx81z(&decode_hex(&patch)?, &decode_hex(&additional)?)
            }
            PatchWire::Wt11 {
                patch,
                additional,
                additional2,
            } => Self::wt11(
                &decode_hex(&patch)?,
                &decode_hex(&additional)?,
                &decode_hex(&additional2)?,
            ),
        }
    }
}

impl From<Patch> for PatchWire {
    fn from(value: Patch) -> Self {
        match value {
            Patch::Dx7(voice) => Self::Dx7 {
                patch: hex(voice.data()),
            },
            Patch::Tx81z(voice) => Self::Tx81z {
                patch: hex(voice.data()),
                additional: hex(voice.additional()),
            },
            Patch::Wt11(voice) => Self::Wt11 {
                patch: hex(voice.data()),
                additional: hex(voice.additional()),
                additional2: hex(voice.additional2()),
            },
        }
    }
}

fn four_operator_data(
    [patch_name, additional_name]: [&str; 2],
    patch: &[u8],
    additional: &[u8],
) -> Result<FourOperatorData, Error> {
    Ok(FourOperatorData {
        patch: buffer(patch_name, patch)?,
        additional: buffer(additional_name, additional)?,
    })
}

fn buffer<const N: usize>(name: &str, data: &[u8]) -> Result<[u8; N], Error> {
    if let Ok(bytes) = data.try_into() {
        if seven_bit(data) {
            return Ok(bytes);
        }
    }
    Err(Error::Invalid(format!(
        "{name} data must contain {N} seven-bit bytes"
    )))
}

fn seven_bit(data: &[u8]) -> bool {
    data.iter().all(u8::is_ascii)
}

fn ascii(data: &[u8]) -> &str {
    std::str::from_utf8(data).expect("Yamaha bytes are seven-bit")
}

fn hex(data: &[u8]) -> String {
    let mut result = String::with_capacity(data.len() * 2);
    for byte in data {
        write!(&mut result, "{byte:02x}").expect("writing to a String succeeds");
    }
    result
}

fn decode_hex(text: &str) -> Result<Vec<u8>, Error> {
    let mut data = Vec::new();
    // Python bytes.fromhex accepts ASCII whitespace between complete bytes.
    // Vertical tab is whitespace for Python but not for u8::is_ascii_whitespace.
    for word in text.split(|c: char| c.is_ascii_whitespace() || c == '\u{b}') {
        for pair in word.as_bytes().chunks(2) {
            match pair {
                [high, low] if high.is_ascii_hexdigit() && low.is_ascii_hexdigit() => {
                    if data.len() == 155 {
                        return Err(Error::Limit("Yamaha edit buffer bytes"));
                    }
                    let high = char::from(*high).to_digit(16).expect("hex digit");
                    let low = char::from(*low).to_digit(16).expect("hex digit");
                    data.push((high * 16 + low) as u8);
                }
                _ => {
                    return Err(Error::Invalid(
                        "invalid hexadecimal Yamaha edit buffer".into(),
                    ));
                }
            }
        }
    }
    Ok(data)
}

type Bound = (usize, u8, &'static str);

fn outside(data: &[u8], ranges: &[Bound]) -> Option<&'static str> {
    ranges
        .iter()
        .find_map(|&(index, maximum, field)| (data[index] > maximum).then_some(field))
}

const DX7_PACKED: &[Bound] = &[
    (8, 99, "breakpoint"),
    (9, 99, "left_depth"),
    (10, 99, "right_depth"),
    (14, 99, "output_level"),
    (16, 99, "fine"),
];

const DX7_UNPACKED: &[Bound] = &[
    (8, 99, "breakpoint"),
    (9, 99, "left_depth"),
    (10, 99, "right_depth"),
    (11, 3, "left_curve"),
    (12, 3, "right_curve"),
    (13, 7, "rate_scaling"),
    (14, 3, "amplitude_modulation_sensitivity"),
    (15, 7, "key_velocity_sensitivity"),
    (16, 99, "output_level"),
    (18, 31, "coarse"),
    (19, 99, "fine"),
    (20, 14, "detune"),
];

const TX81Z_ORDER: [usize; 4] = [3, 2, 1, 0];
const WT11_ORDER: [usize; 4] = [3, 1, 2, 0];
const FOUR_OPERATOR: &[Bound] = &[
    (0, 31, "attack_rate"),
    (1, 31, "decay_1_rate"),
    (2, 31, "decay_2_rate"),
    (3, 15, "release_rate"),
    (4, 15, "decay_1_level"),
    (5, 99, "level_scaling"),
    (6, 3, "rate_scaling"),
    (7, 7, "eg_bias_sensitivity"),
    (9, 7, "key_velocity_sensitivity"),
    (10, 99, "output_level"),
    (11, 63, "coarse"),
    (12, 6, "detune"),
];

const ADDITIONAL: &[Bound] = &[
    (1, 7, "fixed_frequency_range"),
    (2, 15, "fine"),
    (3, 7, "waveform"),
    (4, 3, "eg_shift"),
];

const WT11_AFTERTOUCH: &[Bound] = &[
    (0, 99, "pitch"),
    (1, 99, "amplitude"),
    (2, 100, "pitch_bias"),
    (3, 99, "eg_bias"),
];
