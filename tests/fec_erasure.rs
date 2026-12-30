//! Deterministic codec-only erasures, independent of QUIC queueing and pacing.
use anyhow::{Result, ensure};
use lyris::fec::{Custom, Decoder, Encoder, Mode, Settings};
use rand::{Rng, SeedableRng, rngs::StdRng};

const N: usize = 4096;
const SAMPLE: usize = 256;

fn payload(n: usize) -> [u8; 1000] {
    let mut b = [(n % 251) as u8; 1000];
    b[..4].copy_from_slice(&(n as u32).to_be_bytes());
    b
}

#[test]
fn isolated_erasure_matrix() -> Result<()> {
    println!(
        "LYRIS_ERASURE profile,mode,sources,missing_sources,saved,delivered,repair_frames,repair_bytes,source_bytes"
    );
    for (id, rtt, loss) in [
        ('A', 5, 0.),
        ('B', 30, 0.001),
        ('C', 80, 0.01),
        ('D', 150, 0.03),
        ('E', 200, 0.05),
        ('F', 300, 0.10),
    ] {
        for mode in [Mode::Off, Mode::Fixed, Mode::Adaptive] {
            let mut enc = Encoder::new(Settings::new(
                "custom",
                Some(Custom {
                    mode,
                    ..Default::default()
                }),
            )?);
            let mut dec = Decoder::new();
            // Use the same input loss trace across modes. Repairs have a separate
            // independent trace so inserting a repair cannot move a source loss.
            let mut sources = StdRng::seed_from_u64(119);
            let mut repairs = StdRng::seed_from_u64(937);
            let (mut missing, mut recent, mut source_bytes) = (0, 0, 0);
            let mut delivered = [false; N];
            for n in 0..N {
                let lost = if id == 'F' {
                    n % 30 < 3
                } else {
                    sources.random_bool(loss)
                };
                for frame in enc.encode(&payload(n), 1200)? {
                    if frame[0] == 2 {
                        if repairs.random_bool(loss) {
                            continue;
                        }
                    } else {
                        source_bytes += frame.len() as u64;
                        if lost {
                            missing += 1;
                            recent += 1;
                            continue;
                        }
                    }
                    for message in dec.decode(&frame)? {
                        let seq = u32::from_be_bytes(message[..4].try_into()?) as usize;
                        ensure!(
                            seq < N && !delivered[seq] && message.as_ref() == payload(seq),
                            "invalid recovery"
                        );
                        delivered[seq] = true;
                    }
                }
                if (n + 1).is_multiple_of(SAMPLE) {
                    enc.feedback(recent as f64 / SAMPLE as f64, rtt, false);
                    recent = 0;
                }
            }
            let rx = delivered.iter().filter(|v| **v).count();
            let saved = dec.recovered();
            ensure!(
                rx == N - missing + saved as usize && rx <= N,
                "message loss accounting error"
            );
            ensure!(
                dec.limited() == 0 && dec.invalid_repairs() == 0,
                "unexpected decoder failure"
            );
            ensure!(
                enc.repair_bytes() * 100 <= source_bytes * 30,
                "budget exceeded"
            );
            if mode == Mode::Off || (id == 'A' && mode == Mode::Adaptive) {
                assert_eq!(enc.repairs_sent(), 0);
            }
            if mode == Mode::Fixed && id == 'D' {
                assert!(saved > 0);
            }
            let key = serde_json::to_value(mode)?;
            println!(
                "LYRIS_ERASURE {id},{},{N},{missing},{saved},{rx},{},{},{source_bytes}",
                key.as_str().unwrap(),
                enc.repairs_sent(),
                enc.repair_bytes()
            );
        }
    }
    Ok(())
}
