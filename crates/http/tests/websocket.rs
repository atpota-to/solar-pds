//! WebSocket frames and the handshake.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]

use solarpds_http::websocket::{
    BINARY, CLOSE, Frame, FrameError, PING, PONG, TEXT, accept_key, read_frame, write_close,
    write_frame,
};

#[test]
fn the_handshake_example_from_rfc_6455() {
    assert_eq!(
        accept_key("dGhlIHNhbXBsZSBub25jZQ==").as_deref(),
        Some("s3pPLMBiTxaQ9kYGzzhZRbK+xOo=")
    );
    for bad in [
        "",
        "short==",
        "dGhlIHNhbXBsZSBub25jZQ",
        "dGhlIHNhbXBsZSBub25jZQ!=",
        "dGhlIHNhbXBsZSBub25jZ?==",
    ] {
        assert_eq!(accept_key(bad), None, "{bad:?}");
    }
}

/// A frame as a client sends it: masked.
fn client_frame(first: u8, payload: &[u8], mask: [u8; 4]) -> Vec<u8> {
    let mut out = vec![first];
    match payload.len() {
        n if n < 126 => out.push(0x80 | n as u8),
        n if n <= 0xffff => {
            out.push(0x80 | 126);
            out.extend_from_slice(&(n as u16).to_be_bytes());
        }
        n => {
            out.push(0x80 | 127);
            out.extend_from_slice(&(n as u64).to_be_bytes());
        }
    }
    out.extend_from_slice(&mask);
    out.extend(payload.iter().zip(mask.iter().cycle()).map(|(b, m)| b ^ m));
    out
}

/// Reads a frame as a client would: the server's are not masked.
fn server_frame(bytes: &[u8]) -> (u8, u8, Vec<u8>) {
    let (len, at) = match bytes[1] & 0x7f {
        126 => (u16::from_be_bytes([bytes[2], bytes[3]]) as usize, 4),
        127 => (
            u64::from_be_bytes(bytes[2..10].try_into().unwrap()) as usize,
            10,
        ),
        n => (n as usize, 2),
    };
    assert_eq!(bytes[1] & 0x80, 0, "a server's frame is not masked");
    assert_eq!(bytes.len(), at + len);
    (bytes[0] & 0xf0, bytes[0] & 0x0f, bytes[at..].to_vec())
}

#[test]
fn frames_of_every_length_form() {
    for len in [0, 1, 125, 126, 127, 65_535, 65_536, 200_000] {
        let payload: Vec<u8> = (0..len).map(|i| (i * 7) as u8).collect();
        let mut out = Vec::new();
        write_frame(&mut out, BINARY, &payload);
        assert_eq!(server_frame(&out), (0x80, BINARY, payload.clone()), "{len}");

        let bytes = client_frame(0x80 | BINARY, &payload, [1, 2, 3, 4]);
        // Every prefix asks for more.
        for cut in [0, 1, bytes.len() / 2, bytes.len() - 1] {
            assert_eq!(
                read_frame(&bytes[..cut], 1 << 20),
                Ok(None),
                "{len} cut at {cut}"
            );
        }
        let mut with_more = bytes.clone();
        with_more.extend_from_slice(b"next");
        let (frame, used) = read_frame(&with_more, 1 << 20).unwrap().unwrap();
        assert_eq!(used, bytes.len());
        assert_eq!(
            frame,
            Frame {
                fin: true,
                opcode: BINARY,
                payload
            }
        );
    }
}

#[test]
fn frames_a_client_may_not_send() {
    let ok = client_frame(0x80 | PING, b"hi", [9, 9, 9, 9]);
    assert_eq!(read_frame(&ok, 10).unwrap().unwrap().0.opcode, PING);
    // Unmasked.
    let mut unmasked = Vec::new();
    write_frame(&mut unmasked, TEXT, b"x");
    assert_eq!(read_frame(&unmasked, 10), Err(FrameError::Unmasked));
    // Reserved bits, and opcodes nobody defined.
    assert_eq!(
        read_frame(&client_frame(0xc0 | TEXT, b"", [0; 4]), 10),
        Err(FrameError::Reserved)
    );
    assert_eq!(
        read_frame(&client_frame(0x80 | 0x3, b"", [0; 4]), 10),
        Err(FrameError::Reserved)
    );
    assert_eq!(
        read_frame(&client_frame(0x80 | 0xb, b"", [0; 4]), 10),
        Err(FrameError::Reserved)
    );
    // A control frame that is split, or long.
    assert_eq!(
        read_frame(&client_frame(PONG, b"", [0; 4]), 10),
        Err(FrameError::BadControl)
    );
    assert_eq!(
        read_frame(&client_frame(0x80 | PING, &[0; 126], [0; 4]), 1000),
        Err(FrameError::BadControl)
    );
    // Longer than allowed, said in any of the length forms, before the
    // payload has even arrived.
    for len in [11, 300, 70_000] {
        let frame = client_frame(0x80 | BINARY, &vec![0; len], [0; 4]);
        assert_eq!(
            read_frame(&frame[..10.min(frame.len())], 10),
            Err(FrameError::TooLong)
        );
    }
    let mut huge = vec![0x80 | BINARY, 0x80 | 127];
    huge.extend_from_slice(&u64::MAX.to_be_bytes());
    assert_eq!(read_frame(&huge, 1 << 20), Err(FrameError::TooLong));
}

#[test]
fn a_close_with_a_reason() {
    let mut out = Vec::new();
    write_close(&mut out, 1008, "ConsumerTooSlow");
    let (_, opcode, payload) = server_frame(&out);
    assert_eq!(opcode, CLOSE);
    assert_eq!(&payload[..2], &1008u16.to_be_bytes());
    assert_eq!(&payload[2..], b"ConsumerTooSlow");
    // A reason too long for a control frame is cut, on a character.
    let mut out = Vec::new();
    write_close(&mut out, 1000, &"é".repeat(100));
    let (_, _, payload) = server_frame(&out);
    assert!(payload.len() <= 125);
    assert!(std::str::from_utf8(&payload[2..]).is_ok());
}
