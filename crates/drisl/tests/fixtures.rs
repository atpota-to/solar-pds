//! The official data model fixtures: the same value as JSON, as bytes and as
//! a CID.

#![allow(clippy::unwrap_used, clippy::panic)]

use solarpds_drisl::{Cid, Value, validate};
use solarpds_testkit::{b64, json_to_value, read_json_vector};

#[test]
fn data_model_fixtures() {
    let fixtures = read_json_vector("data-model/data-model-fixtures.json");
    let fixtures = fixtures.as_array().unwrap();
    assert_eq!(fixtures.len(), 3);
    for (i, f) in fixtures.iter().enumerate() {
        let bytes = b64(f["cbor_base64"].as_str().unwrap());
        let want_cid = f["cid"].as_str().unwrap();

        // The published bytes are canonical, and hash to the published CID.
        validate(&bytes).unwrap_or_else(|e| panic!("fixture {i}: {e}"));
        assert_eq!(Cid::of_drisl(&bytes).to_string(), want_cid, "fixture {i}");
        assert_eq!(Cid::parse(want_cid).unwrap(), Cid::of_drisl(&bytes));

        // Decoding and encoding again gives the same bytes.
        let decoded = Value::decode(&bytes).unwrap();
        let mut again = Vec::new();
        assert!(decoded.encode(&mut again));
        assert_eq!(again, bytes, "fixture {i}: re-encoding changed the bytes");

        // The JSON form is the same value, and encodes to the same bytes even
        // though its keys are in a different order.
        let from_json = json_to_value(&f["json"]).unwrap();
        assert_eq!(from_json, decoded, "fixture {i}");
        let mut from_json_bytes = Vec::new();
        assert!(from_json.encode(&mut from_json_bytes));
        assert_eq!(
            from_json_bytes, bytes,
            "fixture {i}: encoding from JSON differs"
        );
    }
}
