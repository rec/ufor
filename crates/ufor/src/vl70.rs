//! Lossless VL70m dump inspection and relocation.

use crate::error::Error;

const MESSAGE_LEN: usize = 174;

/// One validated message in the observed 174-byte native bulk family.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Vl70Patch([u8; MESSAGE_LEN]);

impl Vl70Patch {
    pub fn new(data: &[u8]) -> Result<Self, Error> {
        if let Some(problem) = diagnostic(data) {
            return Err(Error::Invalid(problem.into()));
        }
        Ok(Self(data.try_into().expect("validated message length")))
    }

    pub fn data(&self) -> &[u8] {
        &self.0
    }

    /// The eight ASCII title bytes, including spaces and control characters.
    pub fn title(&self) -> &str {
        std::str::from_utf8(&self.0[9..17]).expect("validated seven-bit title")
    }

    pub fn slot(&self) -> u8 {
        self.0[8]
    }

    pub fn device_number(&self) -> u8 {
        self.0[2]
    }

    /// Return a copy at the new address, recomputing the checksum.
    pub fn relocate(&self, slot: u8, device_number: Option<u8>) -> Result<Self, Error> {
        if slot > 63 {
            return Err(Error::Invalid("slot must be an integer in 0–63".into()));
        }
        if device_number.is_some_and(|device| device > 15) {
            return Err(Error::Invalid(
                "device number must be an integer in 0–15".into(),
            ));
        }
        let mut data = self.0;
        data[8] = slot;
        if let Some(device) = device_number {
            data[2] = device;
        }
        data[172] = 0_u8.wrapping_sub(sum_seven_bit(&data[4..172])) & 0x7f;
        Ok(Self(data))
    }
}

/// A message or opaque span borrowed at its original byte offset.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Vl70Entry<'a> {
    pub offset: usize,
    pub data: &'a [u8],
}

impl Vl70Entry<'_> {
    pub fn diagnostic(&self) -> Option<&'static str> {
        diagnostic(self.data)
    }

    pub fn patch(&self) -> Option<Vl70Patch> {
        if self.diagnostic().is_some() {
            return None;
        }
        self.data.try_into().ok().map(Vl70Patch)
    }
}

/// Partition a dump in occurrence order. A new F0 resynchronizes an
/// unterminated message. Concatenating the entries reproduces the dump.
pub fn parse_vl70(data: &[u8]) -> Vec<Vl70Entry<'_>> {
    let mut entries = Vec::new();
    let mut start = 0;
    for (index, value) in data.iter().copied().enumerate() {
        let end = match value {
            0xf0 if index > start => index,
            0xf7 => index + 1,
            _ => continue,
        };
        entries.push(Vl70Entry {
            offset: start,
            data: &data[start..end],
        });
        start = end;
    }
    if start < data.len() {
        entries.push(Vl70Entry {
            offset: start,
            data: &data[start..],
        });
    }
    entries
}

fn diagnostic(data: &[u8]) -> Option<&'static str> {
    if data.first() != Some(&0xf0) || data.last() != Some(&0xf7) {
        return Some("missing SysEx framing (F0 ... F7)");
    }
    if data[1..data.len() - 1].iter().any(|byte| *byte >= 128) {
        return Some("SysEx interior contains non-seven-bit data");
    }
    if data.len() != MESSAGE_LEN {
        return Some("unsupported message length: expected 174 bytes");
    }
    if data[1] != 0x43 || data[3] != 0x57 || data[2] > 15 {
        return Some("unsupported Yamaha VL70m bulk header");
    }
    if (u16::from(data[4]) << 7) + u16::from(data[5]) != 163 {
        return Some("payload byte count must be 163");
    }
    if data[6..8] != [0x40, 0] {
        return Some("unsupported VL70m address family");
    }
    if data[8] > 63 {
        return Some("source slot is outside the supported range 0–63");
    }
    if sum_seven_bit(&data[4..173]) != 0 {
        return Some("invalid VL70m checksum");
    }
    None
}

fn sum_seven_bit(bytes: &[u8]) -> u8 {
    bytes.iter().copied().fold(0, u8::wrapping_add) & 0x7f
}
