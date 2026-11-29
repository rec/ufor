//! Shared lossless framing for Yamaha dump formats.

pub(crate) fn split<'a, T>(data: &'a [u8], mut entry: impl FnMut(usize, &'a [u8]) -> T) -> Vec<T> {
    let mut entries = Vec::new();
    let mut start = 0;
    for (index, value) in data.iter().copied().enumerate() {
        let end = match value {
            0xf0 if index > start => index,
            0xf7 => index + 1,
            _ => continue,
        };
        entries.push(entry(start, &data[start..end]));
        start = end;
    }
    if start < data.len() {
        entries.push(entry(start, &data[start..]));
    }
    entries
}

pub(crate) fn framed(data: &[u8]) -> bool {
    data.first() == Some(&0xf0) && data.last() == Some(&0xf7)
}

pub(crate) fn seven_bit_interior(data: &[u8]) -> bool {
    data[1..data.len() - 1].iter().all(|byte| *byte < 128)
}

pub(crate) fn checksum(payload: &[u8]) -> u8 {
    0_u8.wrapping_sub(payload.iter().copied().fold(0, u8::wrapping_add)) & 0x7f
}
