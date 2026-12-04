//! インストーラーに埋め込むファイル（アプリ本体・アンインストーラー・ライセンス）の詰め方。
//!
//! ビルド時（build.rs）に詰め、インストール時に取り出す。名前と中身を順に並べて zstd で圧縮する。

/// 詰めたファイル（名前と中身）
pub type Files = Vec<(String, Vec<u8>)>;

use std::io::{self, Read, Write};

/// 先頭の目印（形式を変えたら数字を上げる）
const MAGIC: &[u8; 5] = b"ASPL1";

/// ファイルを詰める。zstd の最も高い圧縮率を使う（ビルド時に一度だけ行うため、時間より大きさを取る）
pub fn pack(files: &[(String, Vec<u8>)]) -> io::Result<Vec<u8>> {
    let mut raw = Vec::new();
    raw.extend_from_slice(MAGIC);
    raw.extend_from_slice(&(files.len() as u32).to_le_bytes());
    for (name, data) in files {
        let name = name.as_bytes();
        let name_len = u16::try_from(name.len())
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "名前が長すぎます"))?;
        raw.extend_from_slice(&name_len.to_le_bytes());
        raw.extend_from_slice(name);
        raw.extend_from_slice(&(data.len() as u64).to_le_bytes());
        raw.extend_from_slice(data);
    }
    let mut encoder = zstd::Encoder::new(Vec::new(), zstd::zstd_safe::max_c_level())?;
    encoder.write_all(&raw)?;
    encoder.finish()
}

/// 詰めたファイルを取り出す。何も詰めていなければ（空なら）空を返す
pub fn unpack(packed: &[u8]) -> io::Result<Files> {
    if packed.is_empty() {
        return Ok(Files::new());
    }
    let mut raw = Vec::new();
    zstd::Decoder::new(packed)?.read_to_end(&mut raw)?;
    let mut reader = raw.as_slice();
    let mut magic = [0u8; 5];
    reader.read_exact(&mut magic)?;
    if &magic != MAGIC {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "形式が違います"));
    }
    let count = u32::from_le_bytes(read_array(&mut reader)?);
    let mut files = Files::new();
    for _ in 0..count {
        let name_len = u16::from_le_bytes(read_array(&mut reader)?) as usize;
        let name = String::from_utf8(read_vec(&mut reader, name_len)?)
            .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        let len = u64::from_le_bytes(read_array(&mut reader)?) as usize;
        files.push((name, read_vec(&mut reader, len)?));
    }
    Ok(files)
}

fn read_array<const N: usize>(reader: &mut &[u8]) -> io::Result<[u8; N]> {
    let mut buf = [0u8; N];
    reader.read_exact(&mut buf)?;
    Ok(buf)
}

fn read_vec(reader: &mut &[u8], len: usize) -> io::Result<Vec<u8>> {
    if reader.len() < len {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    let (head, rest) = reader.split_at(len);
    *reader = rest;
    Ok(head.to_vec())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 詰めたファイルを名前と中身ごと同じ順で取り出せる() {
        let files = vec![
            ("audio-swapper.exe".to_string(), vec![1, 2, 3]),
            ("LICENSE.txt".to_string(), b"MIT".to_vec()),
            ("空.txt".to_string(), vec![]),
        ];

        let packed = pack(&files).unwrap();

        assert_eq!(unpack(&packed).unwrap(), files);
    }

    #[test]
    fn 同じ中身が続くファイルは小さく詰める() {
        let files = vec![("a.bin".to_string(), vec![0u8; 100_000])];

        assert!(pack(&files).unwrap().len() < 1_000);
    }

    #[test]
    fn 何も詰めていなければ空として取り出す() {
        // 開発中のビルド（本体を埋め込まずにビルドしたもの）
        assert_eq!(unpack(&[]).unwrap(), Files::new());
    }

    #[test]
    fn 壊れたデータは取り出さず失敗にする() {
        let packed = pack(&[("a.bin".to_string(), vec![7u8; 64])]).unwrap();

        assert!(unpack(&packed[..packed.len() / 2]).is_err());
    }
}
