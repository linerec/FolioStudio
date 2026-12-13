use folio_collab_proto::frame::{Frame, MAX_FRAME, VERSION};

#[test]
fn golden_bytes_and_reordered_extension_fields() {
    let expected = Frame {
        kind: 24,
        payload: b"abc",
    };
    let bytes = [1, 0xa2, 0, 0x18, 24, 1, 0x43, 97, 98, 99];
    assert_eq!(expected.encode().unwrap(), bytes);
    assert_eq!(Frame::decode(&bytes).unwrap(), expected);
    let extended = [
        1, 0xa3, 2, 0x82, 0xc0, 0x62, 65, 66, 0xa1, 0, 0xf5, 1, 0x43, 97, 98, 99, 0, 0x18, 24,
    ];
    assert_eq!(Frame::decode(&extended).unwrap(), expected);
    for i in 0..extended.len() {
        assert!(Frame::decode(&extended[..i]).is_err());
    }
}

#[test]
fn rejects_wrong_version_ambiguous_trailing_oversized_and_deep_frames() {
    for bad in [
        vec![2, 0xa2, 0, 1, 1, 0x40],
        vec![1, 0xa3, 0, 1, 1, 0x40, 0, 9],
        vec![1, 0xa2, 0, 1, 1, 0x40, 0],
        vec![1, 0xa1, 1, 0x40],
        vec![
            1, 0xa2, 0, 1, 1, 0x5b, 255, 255, 255, 255, 255, 255, 255, 255,
        ],
    ] {
        assert!(Frame::decode(&bad).is_err());
    }
    let mut deep = vec![1, 0xa3, 0, 1, 1, 0x40, 2];
    deep.extend([0x81; 17]);
    deep.push(0xf6);
    assert!(Frame::decode(&deep).is_err());
    let max = vec![0; MAX_FRAME - 10];
    let bytes = Frame {
        kind: 0,
        payload: &max,
    }
    .encode()
    .unwrap();
    assert_eq!(bytes.len(), MAX_FRAME);
    assert_eq!(Frame::decode(&bytes).unwrap().payload, max);
    assert!(
        Frame {
            kind: 256,
            payload: &max
        }
        .encode()
        .is_err()
    );
}

#[test]
fn decoder_handles_50000_deterministic_inputs() {
    let mut state = 17u32;
    let mut byte = || {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        state as u8
    };
    for i in 0..50_000 {
        let mut v = if i % 2 == 0 {
            vec![VERSION, 0xa3, 0, 1, 1, 0x40, 2]
        } else {
            vec![VERSION]
        };
        let len = usize::from(byte());
        v.extend((0..len).map(|_| byte()));
        if let Ok(parsed) = Frame::decode(&v) {
            let encoded = parsed.encode().unwrap();
            assert_eq!(Frame::decode(&encoded).unwrap(), parsed);
        }
    }
}
