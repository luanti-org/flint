//! Luanti's `.mts` format

use std::collections::BTreeMap;

use crate::deflate::{CompressionLvl, Compressor, DecompressionError, Decompressor};

use super::{ALWAYS, Node, Schematic, node_count};

const SIGNATURE: &[u8; 4] = b"MTSM";
const VERSION: u16 = 4;
const FORCE_PLACE: u8 = 0x80;
const PROB_MASK: u8 = 0x7f;
const PROB_ALWAYS_OLD: u8 = 0xff;

struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn bytes(&mut self, n: usize) -> Result<&'a [u8], String> {
        let bytes = self.data.get(self.pos..self.pos + n).ok_or("the file ends early")?;
        self.pos += n;
        Ok(bytes)
    }

    fn u8(&mut self) -> Result<u8, String> {
        Ok(self.bytes(1)?[0])
    }

    fn u16(&mut self) -> Result<u16, String> {
        let b = self.bytes(2)?;
        Ok(u16::from_be_bytes([b[0], b[1]]))
    }
}

pub fn read(data: &[u8]) -> Result<Schematic, String> {
    let mut r = Reader { data, pos: 0 };
    if r.bytes(4).ok() != Some(SIGNATURE) {
        return Err("not a schematic, it doesn't start with `MTSM`".to_string());
    }
    let version = r.u16()?;
    if version > VERSION {
        return Err(format!("schematic version {version} is newer than the supported {VERSION}"));
    }
    let mut size = [0; 3];
    for side in &mut size {
        let s = r.u16()? as i16;
        *side = usize::try_from(s).map_err(|_| format!("the size is negative: {s}"))?;
    }
    let count = node_count(size)?;

    let mut slice_probs = Vec::with_capacity(size[1]);
    for _ in 0..size[1] {
        slice_probs.push(if version >= 3 { r.u8()? } else { PROB_ALWAYS_OLD });
    }

    let mut names = Vec::new();
    let mut ignore = None;
    for i in 0..r.u16()? {
        let length = r.u16()? as usize;
        let mut name = String::from_utf8_lossy(r.bytes(length)?).into_owned();
        if name == "ignore" {
            name = "air".to_string();
            ignore = Some(i);
        }
        names.push(name);
    }

    let mut bulk = vec![0; count * 4];
    let written = Decompressor::new().zlib_decompress(&data[r.pos..], &mut bulk).map_err(|e| match e {
        DecompressionError::BadData => "the node data is corrupt".to_string(),
        DecompressionError::InsufficientSpace => "the node data is corrupt, or more than the size has room for".to_string(),
    })?;
    if written != bulk.len() {
        return Err(format!("there's node data for {} nodes, but the size has {count}", written / 4));
    }

    let (ids, params) = bulk.split_at(count * 2);
    let (param1s, param2s) = params.split_at(count);
    let mut nodes = Vec::with_capacity(count);
    for i in 0..count {
        let id = u16::from_be_bytes([ids[i * 2], ids[i * 2 + 1]]);
        if id as usize >= names.len() {
            return Err(format!("a node has name id {id}, but there are only {} names", names.len()));
        }
        let mut param1 = param1s[i];
        if version < 2 {
            if param1 == 0 {
                param1 = PROB_ALWAYS_OLD;
            }
            if ignore == Some(id) {
                param1 = 0;
            }
        }
        if version < 4 {
            param1 >>= 1;
        }
        nodes.push(Node { name: id, prob: param1 & PROB_MASK, force: param1 & FORCE_PLACE != 0, param2: param2s[i] });
    }
    for p in &mut slice_probs {
        if version < 4 {
            *p >>= 1;
        }
        *p = (*p).min(ALWAYS);
    }

    if names.is_empty() {
        names.push("air".to_string());
    }
    Ok(Schematic { size, names, nodes, slice_probs, meta: BTreeMap::new() })
}

pub fn write(schematic: &Schematic) -> Result<(Vec<u8>, Vec<String>), String> {
    let mut out = Vec::new();
    out.extend_from_slice(SIGNATURE);
    out.extend_from_slice(&VERSION.to_be_bytes());
    for side in schematic.size {
        out.extend_from_slice(&(side as u16).to_be_bytes());
    }
    out.extend_from_slice(&schematic.slice_probs);
    out.extend_from_slice(&(schematic.names.len() as u16).to_be_bytes());
    for name in &schematic.names {
        let length = u16::try_from(name.len()).map_err(|_| format!("the node name `{name}` is too long"))?;
        out.extend_from_slice(&length.to_be_bytes());
        out.extend_from_slice(name.as_bytes());
    }

    let nodes = &schematic.nodes;
    let mut bulk = Vec::with_capacity(nodes.len() * 4);
    bulk.extend(nodes.iter().flat_map(|n| n.name.to_be_bytes()));
    bulk.extend(nodes.iter().map(|n| n.prob | if n.force { FORCE_PLACE } else { 0 }));
    bulk.extend(nodes.iter().map(|n| n.param2));
    let mut compressor = Compressor::new(CompressionLvl::best());
    let start = out.len();
    out.resize(start + compressor.zlib_compress_bound(bulk.len()), 0);
    let length = compressor.zlib_compress(&bulk, &mut out[start..]).map_err(|e| e.to_string())?;
    out.truncate(start + length);

    Ok((out, schematic.dropped_meta("`.mts`").into_iter().collect()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mts(version: u16, size: [u16; 3], slice_probs: &[u8], names: &[&str], ids: &[u16], param1: &[u8], param2: &[u8]) -> Vec<u8> {
        let mut out = b"MTSM".to_vec();
        out.extend_from_slice(&version.to_be_bytes());
        size.iter().for_each(|s| out.extend_from_slice(&s.to_be_bytes()));
        out.extend_from_slice(slice_probs);
        out.extend_from_slice(&(names.len() as u16).to_be_bytes());
        for name in names {
            out.extend_from_slice(&(name.len() as u16).to_be_bytes());
            out.extend_from_slice(name.as_bytes());
        }
        let mut bulk: Vec<u8> = ids.iter().flat_map(|i| i.to_be_bytes()).collect();
        bulk.extend_from_slice(param1);
        bulk.extend_from_slice(param2);
        let mut compressor = Compressor::new(CompressionLvl::default());
        let mut zlib = vec![0; compressor.zlib_compress_bound(bulk.len())];
        let n = compressor.zlib_compress(&bulk, &mut zlib).unwrap();
        out.extend_from_slice(&zlib[..n]);
        out
    }

    fn nodes(s: &Schematic) -> Vec<(&str, u8, bool, u8)> {
        s.nodes.iter().map(|n| (s.name(n), n.prob, n.force, n.param2)).collect()
    }

    #[test]
    fn version_4() {
        let data = mts(4, [2, 1, 1], &[100], &["air", "default:dirt"], &[1, 0], &[0x80 | 60, 127], &[3, 0]);
        let s = read(&data).unwrap();
        assert_eq!(s.size, [2, 1, 1]);
        assert_eq!(s.slice_probs, vec![100]);
        assert_eq!(nodes(&s), vec![("default:dirt", 60, true, 3), ("air", 127, false, 0)]);
        let (written, _) = write(&s).unwrap();
        assert_eq!(read(&written).unwrap(), s);
    }

    #[test]
    fn version_3_probabilities_are_halved() {
        let data = mts(3, [2, 1, 1], &[200], &["default:dirt"], &[0, 0], &[0xff, 0x81], &[0, 0]);
        let s = read(&data).unwrap();
        assert_eq!(s.slice_probs, vec![100]);
        assert_eq!(nodes(&s), vec![("default:dirt", 127, false, 0), ("default:dirt", 64, false, 0)]);
    }

    #[test]
    fn version_1_ignore_and_zero() {
        let data = mts(1, [3, 1, 1], &[], &["ignore", "default:dirt"], &[0, 1, 1], &[0xff, 0, 100], &[0, 0, 0]);
        let s = read(&data).unwrap();
        assert_eq!(s.slice_probs, vec![127]);
        assert_eq!(nodes(&s), vec![("air", 0, false, 0), ("default:dirt", 127, false, 0), ("default:dirt", 50, false, 0)]);
    }

    #[test]
    fn errors() {
        assert_eq!(read(b"PNG").unwrap_err(), "not a schematic, it doesn't start with `MTSM`");
        assert_eq!(read(b"MTSM\x00\x05").unwrap_err(), "schematic version 5 is newer than the supported 4");
        assert_eq!(read(b"MTSM\x00\x04\x00\x01").unwrap_err(), "the file ends early");
        assert_eq!(read(b"MTSM\x00\x04\xff\xff\x00\x01\x00\x01").unwrap_err(), "the size is negative: -1");
        let mut data = mts(4, [2, 1, 1], &[127], &["a"], &[0, 1], &[127, 127], &[0, 0]);
        assert_eq!(read(&data).unwrap_err(), "a node has name id 1, but there are only 1 names");
        data = mts(4, [2, 1, 1], &[127], &["a"], &[0], &[127], &[0]);
        assert_eq!(read(&data).unwrap_err(), "there's node data for 1 nodes, but the size has 2");
        data = mts(4, [1, 1, 1], &[127], &["a"], &[0, 0], &[127, 127], &[0, 0]);
        assert_eq!(read(&data).unwrap_err(), "the node data is corrupt, or more than the size has room for");
        data.truncate(data.len() - 4);
        assert!(read(&data).unwrap_err().starts_with("the node data is corrupt"));
        let last = data.len() - 1;
        data[last - 2] ^= 0xff;
        assert!(read(&data).unwrap_err().starts_with("the node data is corrupt"));
    }
}
