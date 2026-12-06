//! schematics: `.mts`, WorldEdit `.we`, [aaschems](https://content.luanti.org/packages/Warr1024/aaschems/) `.lua` and
//! [blockexchange](https://content.luanti.org/packages/BuckarooBanzay/blockexchange/) `.zip`
//!
//! Schematic IR for input and output

use std::collections::{BTreeMap, HashMap};

mod aaschem;
mod blockexchange;
mod lua;
mod mts;
mod we;
pub(crate) mod zip;

const MAX_SIDE: usize = i16::MAX as usize;
const MAX_NODES: usize = 1 << 27;

/// `.mts`+schematic+WorldEdit features
#[derive(Clone, PartialEq, Debug)]
pub struct Schematic {
    /// x, y, z
    pub size: [usize; 3],
    pub names: Vec<String>,
    pub nodes: Vec<Node>,
    pub slice_probs: Vec<u8>,
    pub meta: BTreeMap<[usize; 3], Meta>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Node {
    pub name: u16,
    pub prob: u8,
    pub force: bool,
    pub param2: u8,
}

pub const ALWAYS: u8 = 127;

#[derive(Clone, PartialEq, Default, Debug)]
pub struct Meta {
    pub fields: BTreeMap<String, String>,
    /// list name to item strings
    pub inventory: BTreeMap<String, Vec<String>>,
}

impl Meta {
    pub fn is_empty(&self) -> bool {
        self.fields.is_empty() && self.inventory.is_empty()
    }
}

impl Schematic {
    pub fn new(size: [usize; 3]) -> Result<Schematic, String> {
        let count = node_count(size)?;
        Ok(Schematic {
            size,
            names: vec!["air".to_string()],
            nodes: vec![Node { name: 0, prob: 0, force: false, param2: 0 }; count],
            slice_probs: vec![ALWAYS; size[1]],
            meta: BTreeMap::new(),
        })
    }

    pub fn index(&self, [x, y, z]: [usize; 3]) -> usize {
        (z * self.size[1] + y) * self.size[0] + x
    }

    pub fn name(&self, node: &Node) -> &str {
        &self.names[node.name as usize]
    }

    pub fn positions(&self) -> impl Iterator<Item = [usize; 3]> + use<> {
        let [sx, sy, sz] = self.size;
        (0..sz).flat_map(move |z| (0..sy).flat_map(move |y| (0..sx).map(move |x| [x, y, z])))
    }

    /// warn if no metadata support in the format
    fn dropped_meta(&self, format: &str) -> Option<String> {
        let count = self.meta.values().filter(|m| !m.is_empty()).count();
        (count > 0).then(|| format!("{count} nodes have metadata (e.g. inventories or text), which {format} can't store"))
    }
}

pub fn node_count(size: [usize; 3]) -> Result<usize, String> {
    if let Some(side) = size.iter().find(|&&s| s > MAX_SIDE) {
        return Err(format!("the schematic is {side} nodes long, more than Luanti's {MAX_SIDE}"));
    }
    match size.iter().try_fold(1usize, |n, &s| n.checked_mul(s)) {
        Some(n) if n <= MAX_NODES => Ok(n),
        _ => Err(format!("the schematic is {}x{}x{} nodes, more than the {MAX_NODES} supported", size[0], size[1], size[2])),
    }
}

#[derive(Default)]
pub struct Palette {
    pub names: Vec<String>,
    ids: HashMap<String, u16>,
}

impl Palette {
    pub fn new(names: Vec<String>) -> Palette {
        let ids = names.iter().enumerate().map(|(i, n)| (n.clone(), i as u16)).collect();
        Palette { names, ids }
    }

    pub fn id(&mut self, name: &str) -> Result<u16, String> {
        if let Some(&id) = self.ids.get(name) {
            return Ok(id);
        }
        let id = u16::try_from(self.names.len()).ok().filter(|&id| id < u16::MAX).ok_or("more than 65535 different nodes")?;
        self.names.push(name.to_string());
        self.ids.insert(name.to_string(), id);
        Ok(id)
    }
}

pub const EXTENSIONS: [&str; 4] = ["mts", "we", "lua", "zip"];

pub fn read(extension: &str, data: &[u8]) -> Result<Schematic, String> {
    match extension {
        "mts" => mts::read(data),
        "we" => we::read(data),
        "zip" => blockexchange::read(data),
        _ => aaschem::read(data),
    }
}

pub fn write(extension: &str, schematic: &Schematic, name: &str) -> Result<(Vec<u8>, Vec<String>), String> {
    match extension {
        "mts" => mts::write(schematic),
        "we" => Ok(we::write(schematic)),
        "zip" => blockexchange::write(schematic, &blockexchange::schema_name(name)),
        _ => aaschem::write(schematic),
    }
}

pub fn convert(from: &str, to: &str, data: &[u8], name: &str) -> Result<(Vec<u8>, Vec<String>), String> {
    write(to, &read(from, data)?, name)
}

#[cfg(test)]
mod tests {
    use super::*;

    pub fn sample() -> Schematic {
        let mut s = Schematic::new([3, 2, 2]).unwrap();
        s.names = vec!["air".into(), "default:stone".into(), "stairs:stair_wood".into()];
        let stone = Node { name: 1, prob: ALWAYS, force: false, param2: 0 };
        for p in s.positions().collect::<Vec<_>>() {
            let i = s.index(p);
            s.nodes[i] = if p[1] == 0 { stone } else { Node { name: 0, prob: ALWAYS, force: false, param2: 0 } };
        }
        let i = s.index([2, 1, 1]);
        s.nodes[i] = Node { name: 2, prob: ALWAYS, force: true, param2: 3 };
        let i = s.index([0, 1, 0]);
        s.nodes[i] = Node { name: 1, prob: 64, force: false, param2: 0 };
        let i = s.index([1, 1, 1]);
        s.nodes[i] = Node { name: 0, prob: 0, force: false, param2: 0 };
        s.slice_probs[1] = 100;
        s
    }

    pub fn placed(s: &Schematic) -> Vec<([usize; 3], String, u8, bool, u8)> {
        s.positions()
            .map(|p| (p, s.nodes[s.index(p)]))
            .filter(|(_, n)| n.prob > 0)
            .map(|(p, n)| (p, s.name(&n).to_string(), n.prob, n.force, n.param2))
            .collect()
    }

    #[test]
    fn every_format_converts_to_every_other() {
        let original = sample();
        for from in EXTENSIONS {
            let (data, _) = write(from, &original, "test").unwrap();
            for to in EXTENSIONS {
                let (converted, _) = convert(from, to, &data, "test").unwrap();
                let back = read(to, &converted).unwrap();
                assert_eq!(back.size, original.size, "{from} to {to}");
                if [from, to].contains(&"zip") {
                    let zip: Vec<_> = original
                        .positions()
                        .map(|p| {
                            let n = original.nodes[original.index(p)];
                            match original.name(&n) {
                                name if n.prob > 0 && name != "air" => (p, name.to_string(), ALWAYS, false, n.param2),
                                _ => (p, "air".to_string(), ALWAYS, true, 0),
                            }
                        })
                        .collect();
                    assert_eq!(placed(&back), zip, "{from} to {to}");
                } else if from != "we" && to != "we" {
                    assert_eq!(placed(&back), placed(&original), "{from} to {to}");
                    assert_eq!(back.slice_probs, original.slice_probs, "{from} to {to}");
                } else {
                    let we: Vec<_> = placed(&original)
                        .into_iter()
                        .filter(|(_, name, _, force, _)| name != "air" || *force)
                        .map(|(p, name, _, _, param2)| (p, name.clone(), ALWAYS, name == "air", param2))
                        .collect();
                    assert_eq!(placed(&back), we, "{from} to {to}");
                }
            }
        }
    }

    #[test]
    fn mts_keeps_everything() {
        let original = sample();
        let (data, warnings) = write("mts", &original, "test").unwrap();
        assert!(warnings.is_empty());
        assert_eq!(read("mts", &data).unwrap(), original);
    }

    #[test]
    fn too_large() {
        assert_eq!(node_count([40000, 1, 1]).unwrap_err(), "the schematic is 40000 nodes long, more than Luanti's 32767");
        assert_eq!(
            node_count([32767, 32767, 32767]).unwrap_err(),
            "the schematic is 32767x32767x32767 nodes, more than the 134217728 supported"
        );
    }
}
