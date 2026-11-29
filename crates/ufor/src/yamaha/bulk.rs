//! Lossless inspection of Yamaha DX7, TX81Z and WT11 bulk messages.

use crate::sysex::{checksum, framed, seven_bit_interior, split};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Model {
    Dx7,
    Tx81z,
    Wt11,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Kind {
    Dx7Voice,
    Dx7VoiceBank,
    Voice,
    Additional,
    Additional2,
    Performance,
    Performance2,
    VoiceBank,
    PerformanceBank,
    PerformanceBank2,
}

/// A supported message's payload, excluding the Yamaha bulk identifier.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Message<'a> {
    pub kind: Kind,
    pub payload: &'a [u8],
}

/// One original span, including opaque or malformed data.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Entry<'a> {
    pub offset: usize,
    pub data: &'a [u8],
    pub message: Result<Message<'a>, &'static str>,
}

/// Retain every span in occurrence order. A diagnostic describes message
/// structure and checksum independently of decoded instrument parameters.
pub fn parse(data: &[u8], model: Model) -> Vec<Entry<'_>> {
    split(data, |offset, data| Entry {
        offset,
        data,
        message: inspect(data, model),
    })
}

fn inspect(data: &[u8], model: Model) -> Result<Message<'_>, &'static str> {
    match model {
        Model::Wt11 => {
            if data.len() < 8 || !framed(data) || data[1] != 0x43 {
                return Err("missing WT11 SysEx framing or Yamaha identifier");
            }
            if data[2] > 15 || !seven_bit_interior(data) {
                return Err("unsupported WT11 bulk header or non-seven-bit data");
            }
        }
        Model::Dx7 | Model::Tx81z => {
            if !framed(data) {
                return Err("missing SysEx framing (F0 ... F7)");
            }
            if !seven_bit_interior(data) {
                return Err("SysEx interior contains non-seven-bit data");
            }
            if data.len() < 8 || data[1] != 0x43 || data[2] > 15 {
                return Err(match model {
                    Model::Dx7 => "unsupported Yamaha DX7 bulk header",
                    _ => "unsupported Yamaha TX81Z bulk header",
                });
            }
        }
    }
    let header = [data[3], data[4], data[5]];
    let (kind, offset) = match model {
        Model::Dx7 => dx7_payload(header, data.len())?,
        Model::Tx81z => tx81z_payload(header, data)?,
        Model::Wt11 => wt11_payload(header, data)?,
    };
    let end = data.len() - 2;
    if data[end] != checksum(&data[6..end]) {
        return Err(match model {
            Model::Dx7 => "invalid DX7 checksum",
            Model::Tx81z => "invalid TX81Z checksum",
            Model::Wt11 => "invalid WT11 checksum",
        });
    }
    Ok(Message {
        kind,
        payload: &data[offset..end],
    })
}

fn dx7_payload(header: [u8; 3], length: usize) -> Result<(Kind, usize), &'static str> {
    let count = (usize::from(header[1]) << 7) | usize::from(header[2]);
    let kind = match (header[0], count) {
        (0, 155) => Kind::Dx7Voice,
        (9, 4096) => Kind::Dx7VoiceBank,
        _ => return Err("unsupported DX7 bulk format"),
    };
    if length != count + 8 {
        return Err("DX7 message length does not match its byte count");
    }
    Ok((kind, 6))
}

fn tx81z_payload(header: [u8; 3], data: &[u8]) -> Result<(Kind, usize), &'static str> {
    match header {
        [3, 0, 93] if data.len() == 101 => Ok((Kind::Voice, 6)),
        [3, 0, 93] => Err("TX81Z VCED message length does not match its byte count"),
        [0x7e, 0, 33] if data.len() == 41 && &data[6..16] == b"LM  8976AE" => {
            Ok((Kind::Additional, 16))
        }
        [0x7e, 0, 33] => Err("unsupported TX81Z ACED message"),
        [0x7e, 0, 120] if data.len() == 128 && &data[6..16] == b"LM  8976PE" => {
            Ok((Kind::Performance, 16))
        }
        [0x7e, 0, 120] => Err("unsupported TX81Z PCED message"),
        _ => Err("unsupported TX81Z voice message"),
    }
}

fn wt11_payload(header: [u8; 3], data: &[u8]) -> Result<(Kind, usize), &'static str> {
    let (kind, length, identifier) = match header {
        [3, 0, 93] => (Kind::Voice, 101, None),
        [0x7e, 0, 33] => (Kind::Additional, 41, Some(b"LM  8976AE")),
        [0x7e, 0, 20] => (Kind::Additional2, 28, Some(b"LM  8023AE")),
        [0x7e, 0, 120] => (Kind::Performance, 128, Some(b"LM  8976PE")),
        [0x7e, 0, 43] => (Kind::Performance2, 51, Some(b"LM  8073PE")),
        [4, 32, 0] => (Kind::VoiceBank, 4104, None),
        [0x7e, 19, 10] => (Kind::PerformanceBank, 2450, Some(b"LM  8976PM")),
        [0x7e, 6, 42] => (Kind::PerformanceBank2, 818, Some(b"LM  8073PM")),
        _ => return Err("unsupported WT11 bulk format or byte count"),
    };
    if data.len() != length || identifier.is_some_and(|identifier| &data[6..16] != identifier) {
        return Err("unsupported WT11 message length or identifier");
    }
    Ok((kind, if identifier.is_some() { 16 } else { 6 }))
}
