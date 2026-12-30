use bytes::Bytes;
use lyris::fec::{Congestion, Custom, Decoder, Encoder, Mode, Settings};
use rand::{Rng, SeedableRng, rngs::StdRng, seq::SliceRandom};

fn fixed(k: u8, p: u8) -> Encoder {
    Encoder::new(
        Settings::new(
            "custom",
            Some(Custom {
                mode: Mode::Fixed,
                data_shards: k,
                parity_shards: p,
                max_extra_percent: 50,
                ..Default::default()
            }),
        )
        .unwrap(),
    )
}

fn send(enc: &mut Encoder, n: usize) -> Vec<Bytes> {
    (0..n)
        .flat_map(|i| enc.encode(&[i as u8; 64], 1200).unwrap())
        .collect()
}

fn decode(decoder: &mut Decoder, frames: &[Bytes]) -> Vec<Bytes> {
    frames
        .iter()
        .flat_map(|x| decoder.decode(x).unwrap())
        .collect()
}

#[test]
fn all_profiles_and_custom_validation() {
    for name in [
        "auto",
        "BALANCED",
        "performance",
        "Low Latency",
        "Weak-Network",
        "power_saving",
        "weak",
        "power",
        "latency",
    ] {
        let s = Settings::new(name, None).unwrap();
        s.apply(&mut quinn::TransportConfig::default());
        let decoded: Settings = serde_json::from_value(serde_json::to_value(&s).unwrap()).unwrap();
        assert_eq!(s, decoded);
    }
    for (preset, window) in [("auto", 24), ("performance", 32)] {
        let s = Settings::new(preset, None).unwrap();
        assert_eq!(s.cc, Congestion::Bbr);
        assert_eq!(s.window_mib, window);
    }
    for preset in ["balanced", "weak", "latency", "power"] {
        assert_eq!(Settings::new(preset, None).unwrap().cc, Congestion::Cubic);
    }
    for cc in [Congestion::Cubic, Congestion::Bbr, Congestion::NewReno] {
        let config = Settings::new(
            "custom",
            Some(Custom {
                cc,
                ..Default::default()
            }),
        )
        .unwrap();
        config.apply(&mut quinn::TransportConfig::default());
        assert_eq!(config.cc, cc);
    }
    assert_eq!(Settings::new("power", None).unwrap().keepalive_secs, 0);
    assert_eq!(Settings::new("power", None).unwrap().mode, Mode::Off);
    assert!(Settings::new("custom", None).is_err());
    assert!(Settings::new("auto", Some(Custom::default())).is_err());
    assert!(Settings::new("unknown", None).is_err());
    for fields in [
        r#"{"data_shards":0}"#,
        r#"{"parity_shards":9}"#,
        r#"{"max_extra_percent":51}"#,
        r#"{"window_mib":100}"#,
        r#"{"datagram_buffer_kib":1}"#,
        r#"{"keepalive_secs":200}"#,
        r#"{"mode":"wrong"}"#,
        r#"{"cc":"bogus"}"#,
        r#"{"unused":false}"#,
    ] {
        assert!(
            serde_json::from_str::<Settings>(fields).is_err(),
            "{fields}"
        );
    }
}

#[test]
fn independent_vandermonde_vector() {
    // For k=2, repair row 2 of the systematic GF(256) matrix is [3, 2].
    let mut enc = fixed(2, 1);
    let mut dec = Decoder::new();
    let first = enc.encode(&[0xaa], 1200).unwrap().remove(0);
    assert_eq!(
        &first[..],
        &[
            1, 0, 0, 0, 0, 0, 0, 0, 1, 2, 1, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 1, 0, 1, 0xaa
        ]
    );
    let second = enc.encode(&[0x11], 1200).unwrap();
    assert_eq!(
        &second[1][..],
        &[
            2, 0, 0, 0, 0, 0, 0, 0, 1, 2, 1, 2, 0, 0, 0, 0, 0, 0, 0, 7, 0, 1, 0, 1, 0xc1
        ]
    );
    assert!(dec.decode(&second[1]).unwrap().is_empty());
    assert_eq!(
        dec.decode(&first).unwrap(),
        vec![Bytes::from_static(&[0xaa]), Bytes::from_static(&[0x11])]
    );
    assert_eq!(dec.recovered(), 1);
    assert!(decode(&mut dec, &second).is_empty());
}

#[test]
fn original_delivery_is_immediate_even_after_unrecoverable_loss() {
    let mut dec = Decoder::new();
    let frames = send(&mut fixed(8, 2), 8);
    assert_eq!(frames.len(), 10);
    for (i, packet) in frames[3..8].iter().enumerate() {
        assert_eq!(
            dec.decode(packet).unwrap(),
            vec![Bytes::from(vec![(i + 3) as u8; 64])]
        );
    }
    assert!(decode(&mut dec, &frames[8..]).is_empty());
    assert_eq!(dec.recovered(), 0);
    assert_eq!(dec.decode(&frames[0]).unwrap().len(), 3);
    assert_eq!(dec.recovered(), 2);
    assert!(decode(&mut dec, &frames).is_empty());
}

#[test]
fn burst_loss_permutation_and_duplicate_repairs() {
    let mut rng = StdRng::seed_from_u64(47);
    for k in 2..=16 {
        for p in 1..=k / 2 {
            let mut enc = fixed(k, p);
            let mut frames = send(&mut enc, usize::from(k));
            let start = rng.random_range(0..=usize::from(k - p));
            frames.drain(start..start + p as usize);
            frames.shuffle(&mut rng);
            let mut dec = Decoder::new();
            let mut got = decode(&mut dec, &frames);
            got.sort();
            assert_eq!(
                got,
                (0..k).map(|i| Bytes::from(vec![i; 64])).collect::<Vec<_>>()
            );
            assert_eq!(dec.recovered(), u64::from(p));
            assert!(decode(&mut dec, &frames).is_empty());
        }
    }
}

#[test]
fn mtu_fragmentation_and_message_order() {
    for mtu in [300, 576, 1170, 1250, 1400, 20000] {
        for mut enc in [
            fixed(8, 2),
            Encoder::new(Settings::new("power", None).unwrap()),
        ] {
            let mut dec = Decoder::new();
            for len in [0, 1, 289, 1180, 1500, 3500, 65535] {
                let input: Vec<u8> = (0..len).map(|x| (x % 251) as u8).collect();
                let mut frames = enc.encode(&input, mtu).unwrap();
                assert!(frames.iter().all(|f| f.len() <= mtu && f.len() <= 2048));
                frames.reverse();
                assert_eq!(decode(&mut dec, &frames), vec![Bytes::from(input)]);
                assert!(decode(&mut dec, &frames).is_empty());
            }
        }
    }
    assert!(fixed(8, 2).encode(&[1; 65536], 1200).is_err());
    assert!(fixed(8, 2).encode(&[1; 65535], 32).is_err());
    assert!(fixed(8, 2).encode(&[0], 24).is_err());
}

#[test]
fn adaptive_hysteresis_pressure_and_repair_accounting() {
    let mut enc = Encoder::new(Settings::new("weak", None).unwrap());
    assert!(send(&mut enc, 8).iter().all(|f| f[0] == 0));
    enc.feedback(0.001, 30, false);
    assert!(send(&mut enc, 8).iter().all(|f| f[0] == 0));
    for _ in 0..4 {
        enc.feedback(0.13, 300, false);
    }
    assert_eq!(send(&mut enc, 8).len(), 11);
    assert_eq!(enc.repairs_sent(), 3);
    enc.feedback(0.20, 300, true);
    assert_eq!(send(&mut enc, 8).len(), 8);
    enc.feedback(f64::NAN, 0, false);
    assert!(send(&mut enc, 8).iter().all(|f| f[0] == 0));
    enc.feedback(0.04, 80, false);
    assert_eq!(send(&mut enc, 8).len(), 9);
    for _ in 0..20 {
        enc.feedback(0.0, 5, false);
    }
    assert!(send(&mut enc, 8).iter().all(|f| f[0] == 0));
    assert_eq!(enc.repair_bytes(), 4 * 88);
}

#[test]
fn unequal_packets_obey_wire_byte_budget_and_recover_exact_lengths() {
    let mut enc = fixed(4, 2);
    let mut frames = Vec::new();
    for len in [230, 290, 330, 350] {
        frames.extend(enc.encode(&vec![14; len], 1200).unwrap());
    }
    assert_eq!(frames.len(), 5);
    assert!(enc.repair_bytes() * 2 <= frames[..4].iter().map(|f| f.len() as u64).sum::<u64>());
    let mut dec = Decoder::new();
    let got = decode(&mut dec, &frames[1..]);
    assert_eq!(got.last().unwrap(), &vec![14; 230]);
    assert_eq!(dec.recovered(), 1);
    for len in [1, 1, 1, 1100] {
        enc.encode(&vec![14; len], 1200).unwrap();
    }
    assert_eq!(enc.repairs_sent(), 1);
}

#[test]
fn truncated_corrupt_or_conflicting_inputs_are_rejected() {
    let mut dec = Decoder::new();
    let frames = send(&mut fixed(8, 2), 8);
    for n in 0..frames[0].len() {
        assert!(dec.decode(&frames[0][..n]).is_err());
    }
    for (pos, value) in [
        (0, 3),
        (8, 0),
        (9, 255),
        (10, 200),
        (11, 8),
        (19, 0),
        (20, 1),
        (21, 0),
        (23, 0),
    ] {
        let mut f = frames[0].to_vec();
        f[pos] = value;
        assert!(dec.decode(&f).is_err());
    }
    assert_eq!(dec.decode(&frames[0]).unwrap().len(), 1);
    let mut bad = frames[0].to_vec();
    bad[28] ^= 4;
    assert!(dec.decode(&bad).is_err());
    assert!(dec.decode(&frames[8][..32]).is_err());
    assert!(dec.decode(&vec![0; 4096]).is_err());
    assert_eq!(decode(&mut dec, &frames[1..]).len(), 7);
}

#[test]
fn arbitrary_input_smoke_and_old_replay() {
    let mut dec = Decoder::new();
    let mut rng = StdRng::seed_from_u64(1847);
    let mut buf = [0u8; 2050];
    for _ in 0..5000 {
        let n = rng.random_range(0..=buf.len());
        rng.fill(&mut buf[..n]);
        buf[0] = rng.random_range(0..3);
        let _ = dec.decode(&buf[..n]);
    }
    let mut dec = Decoder::new();
    let frames = send(
        &mut Encoder::new(Settings::new("auto", None).unwrap()),
        4100,
    );
    assert_eq!(decode(&mut dec, &frames).len(), 4100);
    assert!(decode(&mut dec, &frames).is_empty());
}

#[test]
fn invalid_reconstruction_never_swallows_a_valid_source() {
    let frames = send(&mut fixed(2, 1), 2);
    let mut dec = Decoder::new();
    // A nonzero error in the index of a parity symbol yields an out-of-range
    // index in the second source reconstructed from row [3,2].
    let mut bad = frames[2].to_vec();
    bad[20] ^= 2;
    assert!(dec.decode(&bad).unwrap().is_empty());
    assert_eq!(dec.decode(&frames[0]).unwrap()[0], vec![0; 64]);
    assert_eq!(dec.invalid_repairs(), 1);
    assert_eq!(dec.recovered(), 0);
    assert_eq!(dec.decode(&frames[1]).unwrap()[0], vec![1; 64]);
}

#[test]
fn v1_all_dimensions_compatibility() {
    // Digest of all v1.0 wire vectors measured with the original 0.1.0 codec.
    use sha2::{Digest, Sha256};
    let mut digest = Sha256::new();
    for k in 2..=16 {
        for p in 1..=k / 2 {
            let mut enc = fixed(k, p);
            let mut dec = Decoder::new();
            let mut got = Vec::new();
            for i in 0..k {
                let message: Vec<u8> = (0..997u16)
                    .map(|x| ((x * 39 + i as u16 * 241) % 251) as u8)
                    .collect();
                for bytes in enc.encode(&message, 1200).unwrap() {
                    digest.update(&bytes);
                    if bytes[0] == 2 || i >= p {
                        got.extend(dec.decode(&bytes).unwrap());
                    }
                }
            }
            assert_eq!(got.len(), k as usize);
            assert_eq!(dec.recovered(), p as u64);
            for msg in got {
                digest.update(msg);
            }
        }
    }
    assert_eq!(
        format!("{:x}", digest.finalize()),
        "2d60b48f20ea5871429b4b380906a1aecdd13fb5d89ff69738fa8167bc5683be"
    );
}
