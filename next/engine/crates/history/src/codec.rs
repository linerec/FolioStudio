use std::io::Result;
use zstd::bulk::{Compressor, Decompressor};

pub(crate) fn encode(bytes: &[u8], dict: &[u8]) -> Result<Vec<u8>> {
    Compressor::with_dictionary(3, dict)?.compress(bytes)
}

pub(crate) fn decode(compressed: &[u8], dict: &[u8], size: usize) -> Result<Vec<u8>> {
    let bytes = Decompressor::with_dictionary(dict)?.decompress(compressed, size)?;
    if bytes.len() != size {
        return Err(crate::invalid("기록의 원래 길이가 일치하지 않습니다."));
    }
    Ok(bytes)
}
