//! [blockexchange](https://github.com/blockexchange/blockexchange)'s `.zip` support

use std::collections::BTreeSet;

use crate::deflate::{CompressionLvl, Compressor, DecompressionError, Decompressor};
use serde_json::{Map, Value, json};

use super::{ALWAYS, Meta, Node, Palette, Schematic, zip};

const PART: usize = 16;
const MAX_METADATA: usize = 1 << 28;

pub fn read(data: &[u8]) -> Result<Schematic, String> {
    let files = zip::read(data)?;
    let file = |name: &str| files.iter().find(|(n, _)| n == name).map(|(_, data)| data);
    let schema = file("schema.json").ok_or("there's no schema.json, so it isn't a blockexchange schematic")?;
    let schema: Value = serde_json::from_slice(schema).map_err(|e| format!("schema.json: {e}"))?;
    let side = |key: &str| {
        whole(&schema[key]).and_then(|n| usize::try_from(n).ok()).ok_or_else(|| format!("schema.json: `{key}` isn't a size"))
    };
    let mut schematic = Schematic::new([side("size_x")?, side("size_y")?, side("size_z")?])?;
    let mut palette = Palette::new(std::mem::take(&mut schematic.names));

    for (name, part) in &files {
        if name.starts_with("schemapart_") && name.ends_with(".json") {
            read_part(&mut schematic, &mut palette, part).map_err(|e| format!("{name}: {e}"))?;
        }
    }
    schematic.names = palette.names;
    Ok(schematic)
}

fn read_part(schematic: &mut Schematic, palette: &mut Palette, part: &[u8]) -> Result<(), String> {
    let part: Value = serde_json::from_slice(part).map_err(|e| e.to_string())?;
    let field = |key: &str| part[key].as_str().ok_or_else(|| format!("`{key}` isn't a string"));
    let offset = ["offset_x", "offset_y", "offset_z"].map(|key| whole(&part[key]));
    let [Some(ox), Some(oy), Some(oz)] = offset else { return Err("the offset isn't whole numbers".to_string()) };

    let metadata = inflate(&base64_decode(field("metadata")?)?, None)?;
    let metadata: Value = serde_json::from_slice(&metadata).map_err(|e| format!("metadata: {e}"))?;
    let size = ["x", "y", "z"].map(|axis| whole(&metadata["size"][axis]).and_then(|n| usize::try_from(n).ok()));
    let [Some(sx), Some(sy), Some(sz)] = size else { return Err("the metadata has no size".to_string()) };
    let origin = [ox, oy, oz];
    let fits = (0..3).all(|axis| {
        usize::try_from(origin[axis]).is_ok_and(|o| o + [sx, sy, sz][axis] <= schematic.size[axis])
    });
    if !fits {
        return Err(format!("the part at {origin:?} goes outside the schematic's size {:?}", schematic.size));
    }
    let origin = origin.map(|o| o as usize);

    let mut ids = std::collections::HashMap::new();
    for (name, id) in metadata["node_mapping"].as_object().ok_or("the metadata has no node_mapping")? {
        let id = whole(id).ok_or_else(|| format!("`{name}`'s id isn't a number"))?;
        ids.insert(id + 32768, palette.id(name)?);
    }

    let count = sx * sy * sz;
    let data = inflate(&base64_decode(field("data")?)?, Some(count * 4))?;
    let mut i = 0;
    for x in 0..sx {
        for y in 0..sy {
            for z in 0..sz {
                let id = u16::from_be_bytes([data[i * 2], data[i * 2 + 1]]) as i64;
                let &name = ids.get(&id).ok_or_else(|| format!("node id {} isn't in node_mapping", id - 32768))?;
                let param2 = data[count * 3 + i];
                let pos = [origin[0] + x, origin[1] + y, origin[2] + z];
                let index = schematic.index(pos);
                let force = palette.names[name as usize] == "air";
                schematic.nodes[index] = Node { name, prob: ALWAYS, force, param2 };
                i += 1;
            }
        }
    }

    if let Some(meta) = metadata["metadata"]["meta"].as_object() {
        for (pos, meta) in meta {
            let local = parse_pos(pos).ok_or_else(|| format!("`{pos}` in the metadata isn't a position"))?;
            if (0..3).any(|axis| local[axis] >= [sx, sy, sz][axis]) {
                return Err(format!("`{pos}` in the metadata is outside the part"));
            }
            let pos = [0, 1, 2].map(|axis| origin[axis] + local[axis]);
            let meta = read_meta(meta);
            if !meta.is_empty() {
                schematic.meta.insert(pos, meta);
            }
        }
    }
    Ok(())
}

/// a whole number, which luanti's `write_json` writes as a float like `16.0`
fn whole(value: &Value) -> Option<i64> {
    value.as_i64().or_else(|| value.as_f64().filter(|n| n.fract() == 0.0 && n.abs() < 1e15).map(|n| n as i64))
}

fn parse_pos(pos: &str) -> Option<[usize; 3]> {
    let inner = pos.trim().strip_prefix('(')?.strip_suffix(')')?;
    let numbers: Vec<usize> = inner.split(',').map(|n| n.trim().parse().ok()).collect::<Option<_>>()?;
    numbers.try_into().ok()
}

fn read_meta(meta: &Value) -> Meta {
    let text = |v: &Value| match v {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(whole(v).map_or_else(|| n.to_string(), |n| n.to_string())),
        _ => None,
    };
    let mut result = Meta::default();
    if let Some(fields) = meta["fields"].as_object() {
        result.fields = fields.iter().filter_map(|(k, v)| Some((k.clone(), text(v)?))).collect();
    }
    if let Some(inventory) = meta["inventory"].as_object() {
        for (list, items) in inventory {
            let items = items.as_array().map(|items| items.iter().map(|i| text(i).unwrap_or_default()).collect());
            result.inventory.insert(list.clone(), items.unwrap_or_default());
        }
    }
    result
}

pub fn write(schematic: &Schematic, name: &str) -> Result<(Vec<u8>, Vec<String>), String> {
    let [size_x, size_y, size_z] = schematic.size;
    let mut files = Vec::new();
    let mut mods = BTreeSet::new();
    let (mut total_size, mut chance, mut forced, mut cleared) = (0, 0, 0, 0);

    for oy in (0..size_y).step_by(PART) {
        for oz in (0..size_z).step_by(PART) {
            for ox in (0..size_x).step_by(PART) {
                let origin = [ox, oy, oz];
                let [sx, sy, sz] = [0, 1, 2].map(|axis| PART.min(schematic.size[axis] - origin[axis]));
                let positions: Vec<[usize; 3]> = (0..sx)
                    .flat_map(|x| (0..sy).flat_map(move |y| (0..sz).map(move |z| [ox + x, oy + y, oz + z])))
                    .collect();
                let nodes: Vec<Node> = positions.iter().map(|&p| schematic.nodes[schematic.index(p)]).collect();
                if nodes.iter().all(|n| n.prob == 0 || schematic.name(n) == "air") {
                    continue;
                }

                let mut mapping = Map::new();
                let mut ids = Vec::with_capacity(nodes.len());
                for (node, p) in nodes.iter().zip(&positions) {
                    let name = if node.prob == 0 { "air" } else { schematic.name(node) };
                    if node.prob == 0 || (name == "air" && !node.force) {
                        cleared += 1;
                    } else if node.prob < ALWAYS || schematic.slice_probs[p[1]] < ALWAYS {
                        chance += 1;
                    }
                    if node.force && name != "air" {
                        forced += 1;
                    }
                    let next = mapping.len() as i64;
                    let id = mapping.entry(name.to_string()).or_insert(json!(next)).as_i64().unwrap_or(0);
                    ids.push(id);
                    if let Some((m, _)) = name.split_once(':') {
                        mods.insert(m.to_string());
                    }
                }
                let mut data = Vec::with_capacity(nodes.len() * 4);
                data.extend(ids.iter().flat_map(|id| ((id + 32768) as u16).to_be_bytes()));
                data.extend(std::iter::repeat_n(0, nodes.len()));
                data.extend(nodes.iter().map(|n| if n.prob == 0 { 0 } else { n.param2 }));

                let mut meta = Map::new();
                for p in &positions {
                    if let Some(m) = schematic.meta.get(p).filter(|m| !m.is_empty()) {
                        meta.insert(format!("({},{},{})", p[0] - ox, p[1] - oy, p[2] - oz), write_meta(m));
                    }
                }
                let mut part_metadata = Map::new();
                if !meta.is_empty() {
                    part_metadata.insert("meta".to_string(), Value::Object(meta));
                }
                let metadata = json!({
                    "node_mapping": mapping,
                    "size": {"x": sx, "y": sy, "z": sz},
                    "metadata": part_metadata,
                });

                let data = base64_encode(&deflate(&data)?);
                let metadata = base64_encode(&deflate(metadata.to_string().as_bytes())?);
                total_size += data.len() + metadata.len();
                let part = json!({"offset_x": ox, "offset_y": oy, "offset_z": oz, "data": data, "metadata": metadata});
                files.push((format!("schemapart_{ox}_{oy}_{oz}.json"), part.to_string().into_bytes()));
            }
        }
    }

    let total_parts = files.len();
    let mods: Vec<String> = mods.into_iter().collect();
    files.push(("mods.json".to_string(), serde_json::to_string(&mods).unwrap_or_default().into_bytes()));
    let schema = json!({
        "size_x": size_x,
        "size_y": size_y,
        "size_z": size_z,
        "description": "",
        "license": "CC0",
        "name": name,
        "total_parts": total_parts,
        "total_size": total_size,
    });
    files.push(("schema.json".to_string(), schema.to_string().into_bytes()));

    let mut warnings = Vec::new();
    if chance > 0 {
        warnings.push(format!("{chance} nodes are placed by chance, but blockexchange always places them"));
    }
    if forced > 0 {
        warnings.push(format!(
            "{forced} nodes replace what's there even without `force_placement`, blockexchange always replaces what's there"
        ));
    }
    if cleared > 0 {
        warnings.push(format!(
            "{cleared} spots that leave what's there are air instead, as blockexchange places whole 16x16x16 parts"
        ));
    }
    Ok((zip::write(&files)?, warnings))
}

fn write_meta(meta: &Meta) -> Value {
    json!({"fields": meta.fields, "inventory": meta.inventory})
}

pub fn schema_name(file_stem: &str) -> String {
    let name: String =
        file_stem.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-')).collect();
    if name.is_empty() { "schematic".to_string() } else { name }
}

fn deflate(data: &[u8]) -> Result<Vec<u8>, String> {
    let mut compressor = Compressor::new(CompressionLvl::best());
    let mut out = vec![0; compressor.zlib_compress_bound(data.len())];
    let length = compressor.zlib_compress(data, &mut out).map_err(|e| e.to_string())?;
    out.truncate(length);
    Ok(out)
}

fn inflate(data: &[u8], size: Option<usize>) -> Result<Vec<u8>, String> {
    let mut decompressor = Decompressor::new();
    let mut capacity = size.unwrap_or(data.len() * 4 + 1024);
    loop {
        let mut out = vec![0; capacity];
        match decompressor.zlib_decompress(data, &mut out) {
            Ok(n) if size.is_none_or(|s| s == n) => {
                out.truncate(n);
                return Ok(out);
            }
            Ok(n) => return Err(format!("there's data for {} nodes, but the size has {}", n / 4, capacity / 4)),
            Err(DecompressionError::InsufficientSpace) if size.is_none() && capacity < MAX_METADATA => {
                capacity = (capacity * 4).min(MAX_METADATA);
            }
            Err(DecompressionError::InsufficientSpace) if size.is_some() => {
                return Err("the data is corrupt, or more than the size has room for".to_string());
            }
            Err(_) => return Err("the data is corrupt".to_string()),
        }
    }
}

const BASE64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

fn base64_encode(data: &[u8]) -> String {
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let n = chunk.iter().enumerate().fold(0u32, |n, (i, &b)| n | (b as u32) << (16 - 8 * i));
        for i in 0..4 {
            out.push(if i <= chunk.len() { BASE64[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
        }
    }
    out
}

fn base64_decode(text: &str) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    let (mut bits, mut count) = (0u32, 0);
    for c in text.bytes().filter(|c| !c.is_ascii_whitespace() && *c != b'=') {
        let value = BASE64.iter().position(|&b| b == c).ok_or("the base64 has a character that isn't base64")?;
        bits = bits << 6 | value as u32;
        count += 6;
        if count >= 8 {
            count -= 8;
            out.push((bits >> count) as u8);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[test]
    fn base64() {
        for (data, text) in [(&b""[..], ""), (b"f", "Zg=="), (b"fo", "Zm8="), (b"foo", "Zm9v"), (b"foob", "Zm9vYg==")] {
            assert_eq!(base64_encode(data), text);
            assert_eq!(base64_decode(text).unwrap(), data);
        }
        let all: Vec<u8> = (0..=255).collect();
        assert_eq!(base64_decode(&base64_encode(&all)).unwrap(), all);
    }

    fn part(offset: [i64; 3], size: [usize; 3], mapping: Value, ids: &[i64], param2: &[u8], meta: Value) -> (String, Vec<u8>) {
        let mut data: Vec<u8> = ids.iter().flat_map(|id| ((id + 32768) as u16).to_be_bytes()).collect();
        data.extend(std::iter::repeat_n(15, ids.len()));
        data.extend_from_slice(param2);
        let metadata = json!({"node_mapping": mapping, "size": {"x": size[0], "y": size[1], "z": size[2]}, "metadata": meta});
        let part = json!({
            "offset_x": offset[0], "offset_y": offset[1], "offset_z": offset[2],
            "data": base64_encode(&deflate(&data).unwrap()),
            "metadata": base64_encode(&deflate(metadata.to_string().as_bytes()).unwrap()),
        });
        (format!("schemapart_{}_{}_{}.json", offset[0], offset[1], offset[2]), part.to_string().into_bytes())
    }

    fn sample() -> Vec<u8> {
        let schema = json!({"size_x": 18, "size_y": 2, "size_z": 1, "name": "test", "license": "CC0", "description": ""});
        let first = part(
            [0, 0, 0],
            [16, 2, 1],
            json!({"air": 126, "default:chest": -1}),
            &[[-1, 126]; 16].concat(),
            &[[2, 0]; 16].concat(),
            json!({"meta": {"(0,0,0)": {"fields": {"infotext": "Chest"}, "inventory": {"main": ["default:dirt 5", ""]}}, "(1,0,0)": {"fields": [], "inventory": []}}, "timers": {}}),
        );
        let second = part([16, 0, 0], [2, 2, 1], json!({"default:stone": 5, "air": 126}), &[5, 126, 126, 5], &[0, 0, 0, 3], json!([]));
        zip::write(&[first, second, ("mods.json".into(), b"[\"default\"]".to_vec()), ("schema.json".into(), schema.to_string().into_bytes())]).unwrap()
    }

    #[test]
    fn reads() {
        let s = read(&sample()).unwrap();
        assert_eq!(s.size, [18, 2, 1]);
        let at = |p| {
            let n = s.nodes[s.index(p)];
            (s.name(&n), n.prob, n.force, n.param2)
        };
        assert_eq!(at([0, 0, 0]), ("default:chest", 127, false, 2));
        assert_eq!(at([15, 1, 0]), ("air", 127, true, 0));
        assert_eq!(at([16, 0, 0]), ("default:stone", 127, false, 0));
        assert_eq!(at([17, 1, 0]), ("default:stone", 127, false, 3));
        assert_eq!(s.meta.len(), 1);
        assert_eq!(s.meta[&[0, 0, 0]].inventory["main"], vec!["default:dirt 5", ""]);
        assert_eq!(s.meta[&[0, 0, 0]].fields, BTreeMap::from([("infotext".to_string(), "Chest".to_string())]));
    }

    #[test]
    fn writes_what_it_reads() {
        let s = read(&sample()).unwrap();
        let (zip, warnings) = write(&s, "test").unwrap();
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(read(&zip).unwrap(), s);
        let files = zip::read(&zip).unwrap();
        let names: Vec<&str> = files.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(names, vec!["schemapart_0_0_0.json", "schemapart_16_0_0.json", "mods.json", "schema.json"]);
        let schema: Value = serde_json::from_slice(&files[3].1).unwrap();
        assert_eq!(schema["name"], "test");
        assert_eq!(schema["total_parts"], 2);
        assert_eq!(files[2].1, b"[\"default\"]");
    }

    #[test]
    fn parts_of_only_air_are_left_out() {
        let mut s = Schematic::new([20, 1, 1]).unwrap();
        s.names.push("default:stone".to_string());
        s.nodes[17] = Node { name: 1, prob: ALWAYS, force: false, param2: 0 };
        let (zip, warnings) = write(&s, "x").unwrap();
        let names: Vec<String> = zip::read(&zip).unwrap().into_iter().map(|(n, _)| n).collect();
        assert_eq!(names, vec!["schemapart_16_0_0.json", "mods.json", "schema.json"]);
        // the rest of that part becomes air
        assert_eq!(warnings, vec!["3 spots that leave what's there are air instead, as blockexchange places whole 16x16x16 parts"]);
        let back = read(&zip).unwrap();
        assert_eq!(back.nodes[0].prob, 0);
        assert_eq!(back.name(&back.nodes[16]), "air");
        assert_eq!(back.name(&back.nodes[17]), "default:stone");
    }

    #[test]
    fn reads_whole_numbers_written_as_floats() {
        let schema = json!({"size_x": 1.0, "size_y": 1.0, "size_z": 2.0});
        let mut data: Vec<u8> = [545i64, 126].iter().flat_map(|id| ((id + 32768) as u16).to_be_bytes()).collect();
        data.extend([15, 15, 0, 4]);
        let metadata = json!({"metadata": {"timers": null}, "node_mapping": {"air": 126.0, "default:water": 545.0}, "size": {"x": 1.0, "y": 1.0, "z": 2.0}});
        let part = json!({
            "offset_x": 0, "offset_y": 0, "offset_z": 0,
            "data": base64_encode(&deflate(&data).unwrap()).trim_end_matches('='),
            "metadata": base64_encode(&deflate(metadata.to_string().as_bytes()).unwrap()).trim_end_matches('='),
        });
        let zip = zip::write(&[
            ("schema.json".into(), schema.to_string().into_bytes()),
            ("schemapart_0_0_0.json".into(), part.to_string().into_bytes()),
        ])
        .unwrap();
        let s = read(&zip).unwrap();
        assert_eq!(s.size, [1, 1, 2]);
        assert_eq!(s.name(&s.nodes[s.index([0, 0, 0])]), "default:water");
        assert_eq!(s.nodes[s.index([0, 0, 1])].param2, 4);
        assert!(s.nodes[s.index([0, 0, 1])].force);
    }

    #[test]
    fn names() {
        assert_eq!(schema_name("my house (2)"), "myhouse2");
        assert_eq!(schema_name("é"), "schematic");
    }

    #[test]
    fn errors() {
        let only = |name: &str, data: &[u8]| zip::write(&[(name.to_string(), data.to_vec())]).unwrap();
        assert_eq!(read(&only("a.txt", b"")).unwrap_err(), "there's no schema.json, so it isn't a blockexchange schematic");
        assert_eq!(read(&only("schema.json", b"{}")).unwrap_err(), "schema.json: `size_x` isn't a size");
        let schema = ("schema.json".to_string(), br#"{"size_x": 1, "size_y": 1, "size_z": 1}"#.to_vec());
        let outside = part([16, 0, 0], [1, 1, 1], json!({"air": 0}), &[0], &[0], json!({}));
        assert_eq!(
            read(&zip::write(&[schema.clone(), outside]).unwrap()).unwrap_err(),
            "schemapart_16_0_0.json: the part at [16, 0, 0] goes outside the schematic's size [1, 1, 1]"
        );
        let unmapped = part([0, 0, 0], [1, 1, 1], json!({"air": 0}), &[7], &[0], json!({}));
        assert_eq!(read(&zip::write(&[schema, unmapped]).unwrap()).unwrap_err(), "schemapart_0_0_0.json: node id 7 isn't in node_mapping");
    }
}
