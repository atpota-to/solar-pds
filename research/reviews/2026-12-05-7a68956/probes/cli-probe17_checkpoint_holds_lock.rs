//! Probe, not a test: while `wind-down` waits on a reader, how long does a
//! write from another connection (the server's sign-ins and refreshes,
//! which are taken while winding down) wait, and does it fail?

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

#[path = "../../store/tests/common/mod.rs"]
mod common;

use common::TempDir;
use solarpds_repo::{Curve, SigningKey};
use solarpds_store::Store;
use std::process::Command;
use std::sync::mpsc;
use std::time::{Duration, Instant};

const DID: &str = "did:plc:pppppppppppppppppppppppp";

#[test]
fn probe_writes_during_a_waiting_wind_down() {
    let dir = TempDir::new("probe17-lock");
    let owner = Store::open(&dir.file("s.db")).unwrap();
    let key = SigningKey::from_bytes(Curve::K256, &[0x63; 32]).unwrap();
    let now = u64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_micros(),
    )
    .unwrap();
    owner.create_account(DID, &key, now).unwrap();
    let (held, hold) = mpsc::channel();
    let (done, finished) = mpsc::channel::<()>();
    let path = dir.file("s.db");
    let reader = std::thread::spawn(move || {
        let reader = Store::open_existing(&path).unwrap();
        reader
            .snapshot(|s| -> Result<(), solarpds_store::Error> {
                s.account(DID)?;
                held.send(()).unwrap();
                let _ = finished.recv_timeout(Duration::from_secs(150));
                Ok(())
            })
            .unwrap();
    });
    hold.recv().unwrap();
    let at = dir.0.clone();
    let winding = std::thread::spawn(move || {
        Command::new(env!("CARGO_BIN_EXE_solarpds"))
            .current_dir(at)
            .args(["wind-down", "s.db"])
            .output()
            .unwrap()
    });
    std::thread::sleep(Duration::from_millis(300));
    let began = Instant::now();
    let mut i = 0u8;
    while began.elapsed() < Duration::from_secs(30) {
        let t = Instant::now();
        let result = owner.set_battery(i % 100);
        println!(
            "at {:5.1}s a write took {:5.2}s: {:?}",
            began.elapsed().as_secs_f64(),
            t.elapsed().as_secs_f64(),
            result.err().map(|e| e.to_string())
        );
        i = i.wrapping_add(1);
        std::thread::sleep(Duration::from_millis(700));
    }
    done.send(()).unwrap();
    reader.join().unwrap();
    let out = winding.join().unwrap();
    println!(
        "wind-down: {}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}
