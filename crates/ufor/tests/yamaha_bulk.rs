use ufor::yamaha::Patch;
use ufor::yamaha::bulk::{Kind, Message, Model, parse};
use ufor::yamaha::dx7;
use ufor::yamaha::performance::{self, Instrument, Performance};
use ufor::yamaha::wt11::{Bank, DecodedRecord, PerformanceEdit2, PerformanceSettings};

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
fn dx7_bulk_voices_preserve_bank_order_and_original_edit_buffers() {
    let mut edit = [0; 155];
    edit[145..].copy_from_slice(b"EDIT VOICE");
    let mut bank = [0; 4096];
    for (index, data) in bank.chunks_exact_mut(128).enumerate() {
        data[118] = b'A' + index as u8;
    }
    bank[128 + 110] = 127;
    let dump = [
        message([0, 1, 27], b"", &edit),
        message([9, 32, 0], b"", &bank),
    ]
    .concat();
    let entries = parse(&dump, Model::Dx7);
    let mut single = dx7::voices(entries[0].message.unwrap()).unwrap();
    assert_eq!(single.len(), 1);
    let voice = single.next().unwrap();
    assert!(!voice.packed());
    assert_eq!(voice.title(), "EDIT VOICE");
    assert_eq!(voice.data(), &edit);
    let voices = dx7::voices(entries[1].message.unwrap()).unwrap();
    assert_eq!(voices.len(), 32);
    for (voice, data) in voices.zip(bank.chunks_exact(128)) {
        assert!(voice.packed());
        assert_eq!(voice.data(), data);
    }
    let mut voices = dx7::voices(entries[1].message.unwrap()).unwrap();
    assert_eq!(voices.nth(1).unwrap().algorithm(), 128);
    assert_eq!(voices.next_back().unwrap().data(), &bank[31 * 128..]);
}

#[test]
fn dx7_bulk_voice_access_rejects_invalid_message_payloads() {
    for (kind, payload) in [
        (Kind::Voice, &[0; 155][..]),
        (Kind::Dx7VoiceBank, &[0; 128][..]),
        (Kind::Dx7Voice, &[128; 155][..]),
    ] {
        assert!(dx7::voices(Message { kind, payload }).is_err());
    }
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

#[test]
fn unpacks_wt11_voice_slots_and_retains_unmapped_bytes() {
    let mut packed = [0; 128];
    packed[..10].copy_from_slice(&[127, 126, 125, 124, 123, 54, 99, 127, 84, 29]);
    packed[40..57].copy_from_slice(&[
        109, 9, 8, 7, 6, 107, 24, 12, 21, 64, 25, 11, 22, 33, 44, 100, 55,
    ]);
    packed[57..73].copy_from_slice(b"WT11 VMEM \x03\x28\x63\x00\x32\x63");
    packed[73..75].copy_from_slice(&[107, 71]);
    packed[81..88].copy_from_slice(&[127, 23, 45, 99, 88, 50, 77]);
    packed[127] = 23;
    let mut payload = packed.repeat(32);
    payload[128 + 86] = 51;
    payload[256 + 86] = 101;
    let dump = message([4, 32, 0], b"", &payload);
    let bank = Bank::new(parse(&dump, Model::Wt11)[0].message.unwrap()).unwrap();
    assert_eq!(bank.data(), payload);
    let mut slots = bank.records();
    assert_eq!(slots.len(), 32);
    let first = slots.next().unwrap();
    assert_eq!(first.number(), 1);
    assert_eq!(first.data(), packed);
    let DecodedRecord::Voice(patch) = first.decode().unwrap() else {
        panic!("expected a voice");
    };
    assert!(patch.parameter_diagnostic().is_some());
    let Patch::Wt11(voice) = patch else {
        panic!("expected WT11 edit buffers");
    };
    assert_eq!(
        &voice.data()[..13],
        &[31, 30, 29, 12, 11, 54, 3, 4, 1, 3, 127, 20, 5]
    );
    assert_eq!(
        &voice.data()[52..77],
        &[
            5, 5, 9, 8, 7, 6, 1, 3, 6, 2, 24, 0, 12, 1, 64, 25, 1, 0, 1, 11, 22, 33, 44, 100, 55
        ]
    );
    assert_eq!(&voice.data()[77..], &packed[57..73]);
    assert_eq!(&voice.additional()[..5], &[1, 3, 7, 4, 2]);
    assert_eq!(&voice.additional()[20..], &[7, 23, 45]);
    assert_eq!(voice.additional2(), &[99, 88, 100, 77, 0, 0, 0, 0, 0, 0]);
    let DecodedRecord::Voice(Patch::Wt11(second)) = slots.next().unwrap().decode().unwrap() else {
        panic!("expected WT11 edit buffers");
    };
    assert_eq!(second.additional2()[2], 0);
    let invalid = slots.next().unwrap();
    assert_eq!(invalid.data()[86], 101);
    assert!(invalid.decode().is_err());
    assert_eq!(slots.last().unwrap().number(), 32);
}

#[test]
fn unpacks_wt11_performance_and_preserves_pmem2_dsp_enable_bits() {
    let mut packed = [0; 76];
    packed[..8].copy_from_slice(&[113, 72, 112, 0, 127, 7, 88, 99]);
    packed[64..66].copy_from_slice(&[60, 89]);
    packed[66..].copy_from_slice(b"WT11 PMEM ");
    let dump = message([0x7e, 19, 10], b"LM  8976PM", &packed.repeat(32));
    let bank = Bank::new(parse(&dump, Model::Wt11)[0].message.unwrap()).unwrap();
    let slot = bank.records().last().unwrap();
    assert_eq!(slot.data(), packed);
    let DecodedRecord::Performance(pced) = slot.decode().unwrap() else {
        panic!("expected a PCED performance");
    };
    assert_eq!(
        &pced.data()[..12],
        &[1, 1, 72, 16, 0, 127, 7, 24, 99, 3, 3, 1]
    );
    assert_eq!(&pced.data()[96..100], &[12, 1, 12, 11]);
    assert_eq!(pced.title(), "WT11 PMEM ");
    assert_eq!(pced.instrument(1).unwrap().voice_number, 200);
    assert_eq!(pced.parameter_diagnostic(), None);

    let mut packed = [0; 25];
    packed[..8].copy_from_slice(&[1, 66, 3, 68, 5, 70, 7, 72]);
    packed[8] = 10;
    packed[9] = 99;
    packed[12] = 36;
    packed[15] = 2;
    packed[24] = 127;
    let mut payload = packed.repeat(32);
    payload[25 + 12] = 37;
    let dump = message([0x7e, 6, 42], b"LM  8073PM", &payload);
    let bank = Bank::new(parse(&dump, Model::Wt11)[0].message.unwrap()).unwrap();
    let slot = bank.records().next().unwrap();
    assert_eq!(slot.data(), packed);
    let DecodedRecord::Performance2(pmem2) = slot.decode().unwrap() else {
        panic!("expected a PMEM2 performance");
    };
    assert_eq!(
        pmem2.dsp_enables(),
        [false, true, false, true, false, true, false, true]
    );
    assert_eq!(
        pmem2.settings().unwrap(),
        PerformanceSettings {
            dsp_select: 10,
            balance: 99,
            time: 36,
            lfo_control: 2
        }
    );
    let DecodedRecord::Performance2(invalid) = bank.records().nth(1).unwrap().decode().unwrap()
    else {
        panic!("expected a PMEM2 performance");
    };
    assert_eq!(invalid.dsp_enables(), pmem2.dsp_enables());
    assert!(invalid.settings().is_err());
}

#[test]
fn rejects_unsupported_wt11_banks_and_malformed_raw_payloads() {
    for (kind, payload) in [
        (Kind::Dx7VoiceBank, [0; 4096].as_slice()),
        (Kind::VoiceBank, [0; 4095].as_slice()),
        (Kind::PerformanceBank, [128; 2432].as_slice()),
    ] {
        assert!(Bank::new(Message { kind, payload }).is_err());
    }
}

#[test]
fn diagnoses_pced_using_the_instruments_model_and_slot_order() {
    let mut data = [0; 110];
    data[84..96].copy_from_slice(&[8, 1, 31, 16, 60, 72, 14, 48, 99, 3, 2, 1]);
    data[96..100].copy_from_slice(&[12, 1, 3, 11]);
    data[100..].copy_from_slice(b"YAMAHA    ");
    let dump = message([0x7e, 0, 120], b"LM  8976PE", &data);
    let bulk = parse(&dump, Model::Tx81z)[0].message.unwrap();
    let tx81z = Performance::new(performance::Model::Tx81z, bulk.payload).unwrap();
    assert_eq!(tx81z.data(), &data);
    assert_eq!(tx81z.title(), "YAMAHA    ");
    assert_eq!(tx81z.parameter_diagnostic(), None);
    assert!(tx81z.instrument(0).is_err());
    assert!(tx81z.instrument(9).is_err());
    assert_eq!(
        tx81z.instrument(8).unwrap(),
        Instrument {
            number: 8,
            maximum_notes: 8,
            voice_number: 159,
            receive_channel: 16,
            low_note: 60,
            high_note: 72,
            detune: 14,
            note_shift: 48,
            volume: 99,
            output_assign: 3,
            lfo_select: 2,
            micro_tune_enable: 1,
        }
    );

    data[86] = 32;
    data[98] = 12;
    let tx81z = Performance::new(performance::Model::Tx81z, &data).unwrap();
    let wt11 = Performance::new(performance::Model::Wt11, &data).unwrap();
    assert_eq!(
        tx81z.parameter_diagnostic().as_deref(),
        Some("TX81Z instrument 8 has invalid voice_number")
    );
    assert_eq!(wt11.instrument(8).unwrap().voice_number, 160);
    assert_eq!(wt11.parameter_diagnostic(), None);
    data[86] = 31;
    let tx81z = Performance::new(performance::Model::Tx81z, &data).unwrap();
    assert_eq!(
        tx81z.parameter_diagnostic().as_deref(),
        Some("TX81Z performance has invalid effect select")
    );
    data[109] = 31;
    let wt11 = Performance::new(performance::Model::Wt11, &data).unwrap();
    assert_eq!(
        wt11.parameter_diagnostic().as_deref(),
        Some("WT11 performance has invalid title")
    );
    data[0] = 128;
    assert!(Performance::new(performance::Model::Wt11, &data).is_err());
}

#[test]
fn checks_fixed_pced2_enables_before_dsp_settings() {
    let mut data = [1; 33];
    data[16] = 10;
    data[17] = 99;
    data[20] = 36;
    data[23] = 2;
    data[32] = 127;
    let dump = message([0x7e, 0, 43], b"LM  8073PE", &data);
    let bulk = parse(&dump, Model::Wt11)[0].message.unwrap();
    let edit = PerformanceEdit2::new(bulk.payload).unwrap();
    assert_eq!(edit.data(), &data);
    assert_eq!(
        edit.settings().unwrap(),
        PerformanceSettings {
            dsp_select: 10,
            balance: 99,
            time: 36,
            lfo_control: 2
        }
    );
    assert_eq!(edit.parameter_diagnostic(), None);
    data[13] = 0;
    data[20] = 37;
    let edit = PerformanceEdit2::new(&data).unwrap();
    assert_eq!(
        edit.parameter_diagnostic().as_deref(),
        Some("WT11 instrument 7 DSP enable must be 1")
    );
    assert!(edit.settings().is_err());
    data[13] = 1;
    let edit = PerformanceEdit2::new(&data).unwrap();
    assert_eq!(
        edit.parameter_diagnostic().as_deref(),
        Some("WT11 performance has invalid time")
    );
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
