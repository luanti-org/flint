//! blockexchange support

use crate::deflate::{CompressionLvl, Compressor, Decompressor, crc32};

const LOCAL_HEADER: &[u8; 4] = b"PK\x03\x04";
const CENTRAL_HEADER: &[u8; 4] = b"PK\x01\x02";
const END: &[u8; 4] = b"PK\x05\x06";
const STORED: u16 = 0;
const DEFLATED: u16 = 8;
const MAX_UNZIPPED: usize = 1 << 30;
const DOS_DATE: u16 = (1 << 5) | 1;

fn u16_at(data: &[u8], at: usize) -> Result<u16, String> {
    let b = data.get(at..at + 2).ok_or("the zip file ends early")?;
    Ok(u16::from_le_bytes([b[0], b[1]]))
}

fn u32_at(data: &[u8], at: usize) -> Result<u32, String> {
    let b = data.get(at..at + 4).ok_or("the zip file ends early")?;
    Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

pub fn read(data: &[u8]) -> Result<Vec<(String, Vec<u8>)>, String> {
    let lowest = data.len().saturating_sub(22 + 0xffff);
    let end = (lowest..=data.len().saturating_sub(22))
        .rev()
        .find(|&i| data[i..].starts_with(END))
        .ok_or("not a zip file")?;
    let count = u16_at(data, end + 10)? as usize;
    let mut at = u32_at(data, end + 16)? as usize;

    let mut files = Vec::with_capacity(count);
    let mut total = 0usize;
    let mut decompressor = Decompressor::new();
    for _ in 0..count {
        if data.get(at..at + 4) != Some(CENTRAL_HEADER) {
            return Err("the zip's list of files is broken".to_string());
        }
        let flags = u16_at(data, at + 8)?;
        let method = u16_at(data, at + 10)?;
        let crc = u32_at(data, at + 16)?;
        let compressed = u32_at(data, at + 20)? as usize;
        let size = u32_at(data, at + 24)? as usize;
        let name_length = u16_at(data, at + 28)? as usize;
        let extra_length = u16_at(data, at + 30)? as usize + u16_at(data, at + 32)? as usize;
        let header = u32_at(data, at + 42)? as usize;
        let name = data.get(at + 46..at + 46 + name_length).ok_or("the zip file ends early")?;
        let name = String::from_utf8_lossy(name).into_owned();
        at += 46 + name_length + extra_length;

        if flags & 1 != 0 {
            return Err(format!("`{name}` in the zip is encrypted"));
        }
        total = total.saturating_add(size);
        if total > MAX_UNZIPPED {
            return Err(format!("the zip unzips to more than {MAX_UNZIPPED} bytes"));
        }
        if data.get(header..header + 4) != Some(LOCAL_HEADER) {
            return Err(format!("`{name}` in the zip is broken"));
        }
        let start = header + 30 + u16_at(data, header + 26)? as usize + u16_at(data, header + 28)? as usize;
        let packed = data.get(start..start + compressed).ok_or_else(|| format!("`{name}` in the zip is cut off"))?;
        let unpacked = match method {
            STORED if compressed == size => packed.to_vec(),
            DEFLATED => {
                let mut out = vec![0; size];
                match decompressor.deflate_decompress(packed, &mut out) {
                    Ok(n) if n == size => out,
                    _ => return Err(format!("`{name}` in the zip is broken")),
                }
            }
            STORED => return Err(format!("`{name}` in the zip is broken")),
            _ => return Err(format!("`{name}` in the zip is compressed with method {method}, only deflate is supported")),
        };
        if crc32(&unpacked) != crc {
            return Err(format!("`{name}` in the zip is broken, its checksum doesn't match"));
        }
        files.push((name, unpacked));
    }
    Ok(files)
}

pub fn write(files: &[(String, Vec<u8>)]) -> Result<Vec<u8>, String> {
    if files.len() > 0xffff {
        return Err("more than 65535 files, which needs zip64".to_string());
    }
    let mut out = Vec::new();
    let mut central = Vec::new();
    let mut compressor = Compressor::new(CompressionLvl::best());
    for (name, data) in files {
        let offset = out.len();
        let mut packed = vec![0; compressor.deflate_compress_bound(data.len())];
        let length = compressor.deflate_compress(data, &mut packed).map_err(|e| e.to_string())?;
        packed.truncate(length);
        let (method, packed) = if packed.len() < data.len() { (DEFLATED, &packed[..]) } else { (STORED, &data[..]) };
        if out.len() + packed.len() > u32::MAX as usize || data.len() > u32::MAX as usize {
            return Err("the zip would be larger than 4 GB, which needs zip64".to_string());
        }

        let mut fields = Vec::new();
        fields.extend_from_slice(&20u16.to_le_bytes());
        fields.extend_from_slice(&0u16.to_le_bytes());
        fields.extend_from_slice(&method.to_le_bytes());
        fields.extend_from_slice(&0u16.to_le_bytes());
        fields.extend_from_slice(&DOS_DATE.to_le_bytes());
        fields.extend_from_slice(&crc32(data).to_le_bytes());
        fields.extend_from_slice(&(packed.len() as u32).to_le_bytes());
        fields.extend_from_slice(&(data.len() as u32).to_le_bytes());
        fields.extend_from_slice(&(name.len() as u16).to_le_bytes());

        out.extend_from_slice(LOCAL_HEADER);
        out.extend_from_slice(&fields);
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(packed);

        central.extend_from_slice(CENTRAL_HEADER);
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&fields);
        central.extend_from_slice(&[0; 12]);
        central.extend_from_slice(&(offset as u32).to_le_bytes());
        central.extend_from_slice(name.as_bytes());
    }
    let central_offset = out.len() as u32;
    out.extend_from_slice(&central);
    out.extend_from_slice(END);
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(&(files.len() as u16).to_le_bytes());
    out.extend_from_slice(&(files.len() as u16).to_le_bytes());
    out.extend_from_slice(&(central.len() as u32).to_le_bytes());
    out.extend_from_slice(&central_offset.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let files = vec![
            ("a.json".to_string(), b"{\"x\": 1}".to_vec()),
            ("big.txt".to_string(), "abc".repeat(1000).into_bytes()),
            ("empty".to_string(), Vec::new()),
        ];
        let zip = write(&files).unwrap();
        assert_eq!(read(&zip).unwrap(), files);
        assert!(zip.len() < 1000);
    }

    #[test]
    fn written_like_mtzip_reads() {
        let zip = write(&[("schema.json".to_string(), b"{}".to_vec())]).unwrap();
        assert!(zip.starts_with(LOCAL_HEADER));
        assert_eq!(u16::from_le_bytes([zip[8], zip[9]]), STORED);
        let end = zip.len() - 22;
        assert_eq!(&zip[end..end + 4], END);
        assert_eq!(u16::from_le_bytes([zip[end + 10], zip[end + 11]]), 1);
    }

    #[test]
    fn errors() {
        assert_eq!(read(b"PK\x03\x04 not really").unwrap_err(), "not a zip file");
        let mut zip = write(&[("a".to_string(), "hello hello hello hello hello".repeat(9).into_bytes())]).unwrap();
        zip[40] ^= 0xff;
        assert!(read(&zip).unwrap_err().starts_with("`a` in the zip is broken"));
    }
}
