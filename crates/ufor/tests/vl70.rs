use serde_json::Value;
use sha2::{Digest, Sha256};
use ufor::vl70::{Vl70Patch, parse_vl70};

#[test]
fn relocation_matches_the_shared_vector_and_preserves_the_original() {
    let (fixture, data) = fixture();
    let patch = Vl70Patch::new(&data).unwrap();
    let relocation = &fixture["relocation"];
    let slot = relocation["slot"].as_u64().unwrap() as u8;
    let device = relocation["device_number"].as_u64().unwrap() as u8;
    let moved = patch.relocate(slot, Some(device)).unwrap();
    assert_eq!(moved.slot(), slot);
    assert_eq!(moved.device_number(), device);
    assert_eq!(moved.title(), fixture["title_ascii"].as_str().unwrap());
    assert_eq!(
        u64::from(moved.data()[172]),
        relocation["checksum"].as_u64().unwrap()
    );
    assert_eq!(
        format!("{:x}", Sha256::digest(moved.data())),
        relocation["sha256"]
    );
    let changed: Vec<_> = data
        .iter()
        .zip(moved.data())
        .enumerate()
        .filter_map(|(index, (before, after))| (before != after).then_some(index))
        .collect();
    assert_eq!(serde_json::json!(changed), relocation["changed_offsets"]);
    assert_eq!(moved.relocate(0, Some(0)).unwrap(), patch);
    assert_eq!(patch.data(), data);
    assert_eq!(moved.relocate(63, None).unwrap().device_number(), device);
    assert!(moved.relocate(64, None).is_err());
    assert!(moved.relocate(0, Some(16)).is_err());
}

#[test]
fn repeated_messages_and_opaque_spans_keep_their_bytes_and_offsets() {
    let (_, patch) = fixture();
    let spans: [&[u8]; 7] = [
        b"padding",
        &patch,
        b"\xf0\x01\xf7",
        &patch,
        b"\xf0broken",
        &patch,
        b"tail\xf7",
    ];
    let dump = spans.concat();
    let entries = parse_vl70(&dump);
    assert_eq!(
        entries.iter().map(|entry| entry.data).collect::<Vec<_>>(),
        spans
    );
    assert_eq!(
        entries
            .iter()
            .map(|entry| entry.patch().is_some())
            .collect::<Vec<_>>(),
        [false, true, false, true, false, true, false]
    );
    let mut offset = 0;
    for entry in entries {
        assert_eq!(entry.offset, offset);
        offset += entry.data.len();
    }
    assert_eq!(offset, dump.len());
    assert!(parse_vl70(&[]).is_empty());
}

#[test]
fn malformed_messages_remain_available_with_diagnostics() {
    let (_, data) = fixture();
    for (offset, value, problem) in [
        (0, 0, "framing"),
        (173, 0, "framing"),
        (20, 128, "seven-bit"),
        (1, 1, "header"),
        (2, 16, "header"),
        (3, 0, "header"),
        (4, 0, "count"),
        (6, 0, "address"),
        (8, 64, "source slot"),
        (172, 0, "checksum"),
    ] {
        let mut raw = data.clone();
        raw[offset] = value;
        assert!(
            Vl70Patch::new(&raw)
                .unwrap_err()
                .to_string()
                .contains(problem)
        );
        let entries = parse_vl70(&raw);
        assert_eq!(
            entries
                .iter()
                .flat_map(|entry| entry.data.iter().copied())
                .collect::<Vec<_>>(),
            raw
        );
        assert!(entries.iter().all(|entry| entry.patch().is_none()));
        assert!(entries.iter().any(|entry| {
            entry
                .diagnostic()
                .is_some_and(|diagnostic| diagnostic.contains(problem))
        }));
    }
}

fn fixture() -> (Value, Vec<u8>) {
    let case: Value = serde_json::from_str(include_str!("../../../conformance/vl70.json")).unwrap();
    let mut data = hex(case["prefix_hex"].as_str().unwrap());
    data.extend_from_slice(case["title_ascii"].as_str().unwrap().as_bytes());
    data.resize(
        data.len() + case["zero_payload_bytes"].as_u64().unwrap() as usize,
        0,
    );
    data.extend(hex(case["suffix_hex"].as_str().unwrap()));
    assert_eq!(format!("{:x}", Sha256::digest(&data)), case["sha256"]);
    (case, data)
}

fn hex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|start| u8::from_str_radix(&text[start..start + 2], 16).unwrap())
        .collect()
}
