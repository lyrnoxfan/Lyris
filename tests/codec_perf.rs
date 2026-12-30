//! Fixed input and erasure pattern shared by the two codec implementations.
use lyris::fec::{Custom, Decoder, Encoder, Mode, Settings};
use std::{hint::black_box, time::Instant};

#[test]
#[ignore = "opt-in codec CPU measurement, run with --release --nocapture"]
fn codec_roundtrip() {
    const N: usize = 4096;
    let source = [0x5a; 1000];
    for mode in [Mode::Off, Mode::Fixed] {
        for lost in 0..=2 {
            if mode == Mode::Off && lost > 0 {
                continue;
            }
            for round in 0..6 {
                let mut enc = Encoder::new(
                    Settings::new(
                        "custom",
                        Some(Custom {
                            mode,
                            ..Default::default()
                        }),
                    )
                    .unwrap(),
                );
                let mut dec = Decoder::new();
                let mut delivered = 0;
                let start = Instant::now();
                for i in 0..N {
                    for packet in enc.encode(black_box(&source), 1200).unwrap() {
                        if packet[0] == 1 && i % 8 < lost {
                            continue;
                        }
                        for bytes in dec.decode(&packet).unwrap() {
                            assert_eq!(black_box(bytes.as_ref()), source);
                            delivered += 1;
                        }
                    }
                }
                let elapsed = start.elapsed();
                assert_eq!(delivered, N);
                assert_eq!(dec.recovered() as usize, N * lost / 8);
                println!(
                    "LYRIS_CODEC {mode:?},{lost},{round},{}",
                    elapsed.as_nanos() / N as u128
                );
            }
        }
    }
}
