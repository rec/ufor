use ufor::yamaha::bulk::{Kind, Message, Model, parse};

#[test]
fn recognizes_dx7_voices_and_banks_without_changing_the_payload() {
    let voice = [7; 155];
    let bank = [19; 4096];
    let single = message([0, 1, 27], b"", &voice);
    let packed = message([9, 32, 0], b"", &bank);
    let dump = [single.as_slice(), packed.as_slice()].concat();
    let entries = parse(&dump, Model::Dx7);
    assert_eq!(entries.len(), 2);
    assert_eq!(
        entries[0].message,
        Ok(Message {
            kind: Kind::Dx7Voice,
            payload: &voice
        })
    );
    assert_eq!(
        entries[1].message,
        Ok(Message {
            kind: Kind::Dx7VoiceBank,
            payload: &bank
        })
    );
    assert_eq!(entries[1].offset, single.len());
}

#[test]
fn recognizes_each_tx81z_and_wt11_bulk_layout() {
    for (kind, header, identifier, length, tx81z) in [
        (Kind::Voice, [3, 0, 93], b"".as_slice(), 93, true),
        (Kind::Additional, [0x7e, 0, 33], b"LM  8976AE", 23, true),
        (Kind::Additional2, [0x7e, 0, 20], b"LM  8023AE", 10, false),
        (Kind::Performance, [0x7e, 0, 120], b"LM  8976PE", 110, true),
        (Kind::Performance2, [0x7e, 0, 43], b"LM  8073PE", 33, false),
        (Kind::VoiceBank, [4, 32, 0], b"", 4096, false),
        (
            Kind::PerformanceBank,
            [0x7e, 19, 10],
            b"LM  8976PM",
            2432,
            false,
        ),
        (
            Kind::PerformanceBank2,
            [0x7e, 6, 42],
            b"LM  8073PM",
            800,
            false,
        ),
    ] {
        let payload = vec![1; length];
        let dump = message(header, identifier, &payload);
        let expected = Ok(Message {
            kind,
            payload: &payload,
        });
        assert_eq!(parse(&dump, Model::Wt11)[0].message, expected);
        if tx81z {
            assert_eq!(parse(&dump, Model::Tx81z)[0].message, expected);
        } else {
            assert!(parse(&dump, Model::Tx81z)[0].message.is_err());
        }
    }
}

#[test]
fn preserves_malformed_and_opaque_spans_between_duplicate_messages() {
    let voice = message([3, 0, 93], b"", &[0; 93]);
    let mut bad_checksum = voice.clone();
    bad_checksum[99] = 1;
    let mut bad_identifier = message([0x7e, 0, 33], b"LM  8976AE", &[0; 23]);
    bad_identifier[6] = b'P';
    let spans: [&[u8]; 7] = [
        b"prefix",
        &voice,
        &bad_checksum,
        &bad_identifier,
        b"\xf0partial",
        &voice,
        b"tail\xf7",
    ];
    let dump = spans.concat();
    let entries = parse(&dump, Model::Tx81z);
    assert_eq!(
        entries.iter().map(|entry| entry.data).collect::<Vec<_>>(),
        spans
    );
    assert_eq!(entries[1].message, entries[5].message);
    assert_eq!(entries[2].message, Err("invalid TX81Z checksum"));
    assert_eq!(entries[3].message, Err("unsupported TX81Z ACED message"));
    assert!(entries[4].message.is_err());
    assert!(entries[6].message.is_err());
    let mut offset = 0;
    for entry in entries {
        assert_eq!(entry.offset, offset);
        offset += entry.data.len();
    }
    assert_eq!(offset, dump.len());
}

fn message(header: [u8; 3], identifier: &[u8], payload: &[u8]) -> Vec<u8> {
    let mut output = vec![0xf0, 0x43, 0];
    output.extend(header);
    output.extend(identifier);
    output.extend(payload);
    let sum: u32 = output[6..].iter().map(|&byte| u32::from(byte)).sum();
    output.extend([((128 - sum % 128) % 128) as u8, 0xf7]);
    output
}
