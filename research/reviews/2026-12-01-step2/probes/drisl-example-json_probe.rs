//! Review probe: reads hex-encoded JSON inputs, one per line, and prints for
//! each either `E <kind>` or `O <canonical JSON of the value>`.
use std::io::{BufRead, Write};

fn main() {
    let stdin = std::io::stdin();
    let mut out = std::io::BufWriter::new(std::io::stdout());
    for line in stdin.lock().lines() {
        let line = line.unwrap();
        let bytes: Vec<u8> = (0..line.len() / 2)
            .map(|i| u8::from_str_radix(&line[2 * i..2 * i + 2], 16).unwrap())
            .collect();
        match solarpds_drisl::from_json(&bytes) {
            Err(e) => writeln!(out, "E {:?}", e.kind).unwrap(),
            Ok(v) => {
                let mut cbor = Vec::new();
                if !v.encode(&mut cbor) {
                    writeln!(out, "X encode-failed").unwrap();
                    continue;
                }
                let mut json = Vec::new();
                match solarpds_drisl::to_json(&cbor, &mut json) {
                    Ok(()) => {
                        out.write_all(b"O ").unwrap();
                        out.write_all(&json).unwrap();
                        out.write_all(b"\n").unwrap();
                    }
                    Err(e) => writeln!(out, "X to_json {e:?}").unwrap(),
                }
            }
        }
    }
}
