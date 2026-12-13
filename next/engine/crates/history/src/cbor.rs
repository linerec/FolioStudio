//! Deterministic, length-first CBOR. History field and package names are text keys.
use ciborium::value::Value;
use serde::{Serialize, de::DeserializeOwned};
use std::io::{Error, ErrorKind, Result};

pub(crate) fn invalid(message: &'static str) -> Error {
    Error::new(ErrorKind::InvalidData, message)
}

fn canonicalize(value: &mut Value) -> Result<()> {
    match value {
        Value::Map(pairs) => {
            for (key, child) in pairs.iter_mut() {
                if !matches!(key, Value::Text(_)) {
                    return Err(invalid("기록 필드 이름이 잘못되었습니다."));
                }
                canonicalize(child)?;
            }
            pairs.sort_unstable_by(|(a, _), (b, _)| {
                let a = a.as_text().unwrap().as_bytes();
                let b = b.as_text().unwrap().as_bytes();
                (a.len(), a).cmp(&(b.len(), b))
            });
        }
        Value::Array(values) => {
            for child in values {
                canonicalize(child)?;
            }
        }
        _ => (),
    }
    Ok(())
}

pub(crate) fn encode<T: Serialize>(record: &T) -> Result<Vec<u8>> {
    let mut value = Value::serialized(record).map_err(Error::other)?;
    canonicalize(&mut value)?;
    let mut bytes = Vec::new();
    ciborium::into_writer(&value, &mut bytes).map_err(Error::other)?;
    Ok(bytes)
}

pub(crate) fn decode<T: DeserializeOwned + Serialize>(bytes: &[u8]) -> Result<T> {
    let mut rest = bytes;
    let record = ciborium::de::from_reader_with_recursion_limit(&mut rest, 48)
        .map_err(|_| invalid("기록 형식이 손상되었습니다."))?;
    if !rest.is_empty() || encode(&record)? != bytes {
        return Err(invalid("정규 기록 형식이 아닙니다."));
    }
    Ok(record)
}

#[test]
fn canonical_map_and_negative_integer() {
    let v = serde_json::json!({"aa":-2,"z":24});
    let b = encode(&v).unwrap();
    assert_eq!(b, [0xa2, 0x61, b'z', 0x18, 24, 0x62, b'a', b'a', 0x21]);
    assert_eq!(decode::<serde_json::Value>(&b).unwrap(), v);
    assert!(decode::<serde_json::Value>(&[24, 0]).is_err());
}
