//! [aaschems](https://gitlab.com/sztest/aaschems)' ASCII art `.lua` schematics

use std::collections::HashMap;

use super::lua::{self, Key, Value};
use super::{ALWAYS, Node, Palette, Schematic, node_count};

const ALPHABET: &[u8] = b" .abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789,/;'[]`-=<>?:{}|~!@#$%^&*()_+";
const VOID: u8 = b' ';
const AIR: u8 = b'.';

pub fn read(data: &[u8]) -> Result<Schematic, String> {
    let value = lua::eval(data)?;
    let root = value.as_table().ok_or("the file doesn't return a table")?.borrow();
    let layers = match root.field("layers") {
        Value::Table(t) => t.borrow().sequence(),
        _ => return Err("there's no `layers`, so it isn't an aaschems schematic".to_string()),
    };

    let mut rows: Vec<Vec<Vec<u8>>> = Vec::with_capacity(layers.len());
    for (y, layer) in layers.iter().enumerate() {
        let layer = layer.as_table().ok_or_else(|| format!("layer {} is {}, not a table", y + 1, layer.type_name()))?;
        let layer_rows = layer.borrow().sequence();
        let mut strings = Vec::with_capacity(layer_rows.len());
        for (z, row) in layer_rows.iter().enumerate() {
            match row {
                Value::String(s) => strings.push(s.to_vec()),
                other => return Err(format!("layer {} row {} is {}, not a string", y + 1, z + 1, other.type_name())),
            }
        }
        rows.push(strings);
    }
    let size_z = rows.first().map_or(0, Vec::len);
    let size_x = rows.first().and_then(|l| l.first()).map_or(0, Vec::len);
    for (y, layer) in rows.iter().enumerate() {
        if layer.len() != size_z {
            return Err(format!("layer {} has {} rows, but layer 1 has {size_z}", y + 1, layer.len()));
        }
        if let Some(z) = layer.iter().position(|row| row.len() != size_x) {
            return Err(format!("layer {} row {} is {} long, but the first row is {size_x}", y + 1, z + 1, layer[z].len()));
        }
    }
    let size = [size_x, rows.len(), size_z];
    node_count(size)?;

    let mut schematic = Schematic::new(size)?;
    let mut palette = Palette::new(std::mem::take(&mut schematic.names));
    let mut nodes = HashMap::new();
    if let Value::Table(table) = root.field("nodes") {
        for (key, definition) in table.borrow().entries() {
            let Key::String(key) = key else { continue };
            let &[c] = &key[..] else {
                return Err(format!("`{}` in `nodes` isn't one character", String::from_utf8_lossy(key)));
            };
            let node = definition_node(c, definition, &mut palette)?;
            nodes.insert(c, node);
        }
    }
    for (y, layer) in rows.iter().enumerate() {
        for (row, chars) in layer.iter().enumerate() {
            let z = size_z - 1 - row;
            for (x, c) in chars.iter().enumerate() {
                let node = nodes
                    .get(c)
                    .ok_or_else(|| format!("layer {} row {} has `{}`, which isn't in `nodes`", y + 1, row + 1, *c as char))?;
                let i = schematic.index([x, y, z]);
                schematic.nodes[i] = *node;
            }
        }
    }
    schematic.names = palette.names;

    if let Value::Table(table) = root.field("sliceprob") {
        for (key, prob) in table.borrow().entries() {
            let y = match key {
                Key::Int(y) => usize::try_from(*y).ok().filter(|&y| y < size[1]),
                _ => None,
            };
            let y = y.ok_or_else(|| format!("`sliceprob` has a layer that isn't one of 0 to {}", size[1] as i64 - 1))?;
            schematic.slice_probs[y] = prob_of(prob).ok_or_else(|| format!("`sliceprob[{y}]` is {prob:?}, not a number"))?;
        }
    }
    Ok(schematic)
}

fn definition_node(c: u8, definition: &Value, palette: &mut Palette) -> Result<Node, String> {
    let c = c as char;
    let definition = definition.as_table().ok_or_else(|| format!("node `{c}` is {}, not a table", definition.type_name()))?;
    let definition = definition.borrow();
    let prob = match definition.field("prob") {
        Value::Nil => ALWAYS,
        p => prob_of(&p).ok_or_else(|| format!("node `{c}`'s prob is {p:?}, not a number"))?,
    };
    let name = match definition.field("name") {
        Value::String(s) => String::from_utf8_lossy(&s).into_owned(),
        Value::Nil if prob == 0 => "air".to_string(),
        Value::Nil => return Err(format!("node `{c}` has no name")),
        other => return Err(format!("node `{c}`'s name is {other:?}")),
    };
    let param2 = match definition.field("param2") {
        Value::Nil => 0,
        Value::Number(n) if (0.0..256.0).contains(&n) => n as u8,
        other => return Err(format!("node `{c}`'s param2 is {other:?}, not 0 to 255")),
    };
    // `force_place` is what Luanti's schematic tables call it
    let force = [definition.field("force"), definition.field("force_place")].iter().any(|v| matches!(v, Value::Bool(true)));
    Ok(Node { name: palette.id(&name)?, prob, force, param2 })
}

/// Luanti's 0 to 255 to `.mts`' 0 to 127
fn prob_of(value: &Value) -> Option<u8> {
    value.as_number().map(|p| (p.clamp(0.0, 255.0) as u8) >> 1)
}

/// written like aaschems' `asciiart_to_lua`
pub fn write(schematic: &Schematic) -> Result<(Vec<u8>, Vec<String>), String> {
    let [size_x, size_y, size_z] = schematic.size;
    let void = Node { name: 0, prob: 0, force: false, param2: 0 };
    // aaschems keeps its first two characters for nothing and air
    let key = |node: &Node| -> Option<(&str, u8, bool, u8)> {
        (node.prob > 0).then(|| (schematic.name(node), node.prob, node.force, node.param2))
    };
    let mut chars: HashMap<Option<(&str, u8, bool, u8)>, u8> =
        HashMap::from([(key(&void), VOID), (Some(("air", ALWAYS, false, 0)), AIR)]);
    let mut definitions: Vec<(u8, Node)> = Vec::new();
    let mut next = 2;
    let mut layers = vec![vec![vec![VOID; size_x]; size_z]; size_y];
    for p @ [x, y, z] in schematic.positions() {
        let node = schematic.nodes[schematic.index(p)];
        let c = match chars.get(&key(&node)) {
            Some(&c) => c,
            None => {
                let &c = ALPHABET.get(next).ok_or_else(|| {
                    format!("there are more than the {} different nodes aaschems has characters for", ALPHABET.len() - 2)
                })?;
                next += 1;
                chars.insert(key(&node), c);
                c
            }
        };
        if !definitions.iter().any(|(d, _)| *d == c) {
            definitions.push((c, node));
        }
        layers[y][size_z - 1 - z][x] = c;
    }
    definitions.sort_by_key(|(c, _)| ALPHABET.iter().position(|a| a == c));

    let mut lua = String::from("return {\n\tnodes = {\n");
    for (c, node) in &definitions {
        let mut fields = Vec::new();
        if node.prob > 0 {
            fields.push(format!("name = {}", lua::quote(schematic.name(node))));
        }
        if node.param2 != 0 && node.prob > 0 {
            fields.push(format!("param2 = {}", node.param2));
        }
        if node.prob < ALWAYS {
            fields.push(format!("prob = {}", node.prob as u16 * 2));
        }
        if node.force && node.prob > 0 {
            fields.push("force = true".to_string());
        }
        lua.push_str(&format!("\t\t[{}] = {{{}}},\n", lua::quote(&(*c as char).to_string()), fields.join(", ")));
    }
    lua.push_str("\t},\n");
    if schematic.slice_probs.iter().any(|&p| p < ALWAYS) {
        lua.push_str("\tsliceprob = {\n");
        for (y, p) in schematic.slice_probs.iter().enumerate().filter(|&(_, &p)| p < ALWAYS) {
            lua.push_str(&format!("\t\t[{y}] = {},\n", *p as u16 * 2));
        }
        lua.push_str("\t},\n");
    }
    lua.push_str("\tlayers = {\n");
    for layer in &layers {
        lua.push_str("\t\t{\n");
        for row in layer {
            lua.push_str(&format!("\t\t\t{},\n", lua::quote(&String::from_utf8_lossy(row))));
        }
        lua.push_str("\t\t},\n");
    }
    lua.push_str("\t},\n}\n");

    Ok((lua.into_bytes(), schematic.dropped_meta("aaschems").into_iter().collect()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::convert::schematic::Meta;

    const SAMPLE: &str = r#"return {
	nodes = {
		[" "] = {prob = 0},
		["."] = {name = "air"},
		["a"] = {name = "default:stone"},
		["b"] = {name = "stairs:stair_wood", param2 = 3, force = true},
		["c"] = {name = "default:stone", prob = 128},
	},
	sliceprob = {
		[1] = 200,
	},
	layers = {
		{
			"aaa",
			"aaa",
		},
		{
			". b",
			"c..",
		},
	},
}
"#;

    #[test]
    fn layout() {
        let s = read(SAMPLE.as_bytes()).unwrap();
        assert_eq!(s.size, [3, 2, 2]);
        let at = |p| {
            let n = s.nodes[s.index(p)];
            (s.name(&n), n.prob, n.force, n.param2)
        };
        // the first row is the largest z
        assert_eq!(at([0, 1, 0]), ("default:stone", 64, false, 0));
        assert_eq!(at([2, 1, 1]), ("stairs:stair_wood", 127, true, 3));
        assert_eq!(at([0, 1, 1]), ("air", 127, false, 0));
        assert_eq!(at([1, 1, 1]).1, 0);
        assert_eq!(at([2, 0, 1]), ("default:stone", 127, false, 0));
        assert_eq!(s.slice_probs, vec![127, 100]);
    }

    #[test]
    fn written_like_aaschems() {
        let (lua, warnings) = write(&read(SAMPLE.as_bytes()).unwrap()).unwrap();
        assert!(warnings.is_empty());
        // characters are given out in `.mts` order: z, then y, then x
        assert_eq!(
            String::from_utf8(lua).unwrap(),
            r#"return {
	nodes = {
		[" "] = {prob = 0},
		["."] = {name = "air"},
		["a"] = {name = "default:stone"},
		["b"] = {name = "default:stone", prob = 128},
		["c"] = {name = "stairs:stair_wood", param2 = 3, force = true},
	},
	sliceprob = {
		[1] = 200,
	},
	layers = {
		{
			"aaa",
			"aaa",
		},
		{
			". c",
			"b..",
		},
	},
}
"#
        );
    }

    #[test]
    fn nodes_differing_only_by_probability_stay_apart() {
        let mut s = Schematic::new([2, 1, 1]).unwrap();
        s.names.push("default:stone".to_string());
        s.nodes = vec![Node { name: 1, prob: 10, force: false, param2: 0 }, Node { name: 1, prob: 20, force: false, param2: 0 }];
        let (lua, _) = write(&s).unwrap();
        let back = read(&lua).unwrap();
        assert_eq!(back.nodes.iter().map(|n| n.prob).collect::<Vec<_>>(), vec![10, 20]);
    }

    #[test]
    fn metadata_is_dropped() {
        let mut s = read(SAMPLE.as_bytes()).unwrap();
        s.meta.insert([0, 0, 0], Meta { fields: [("a".to_string(), "b".to_string())].into(), ..Default::default() });
        let (_, warnings) = write(&s).unwrap();
        assert_eq!(warnings, vec!["1 nodes have metadata (e.g. inventories or text), which aaschems can't store"]);
    }

    #[test]
    fn too_many_nodes() {
        let mut s = Schematic::new([100, 1, 1]).unwrap();
        s.names = (0..100).map(|i| format!("mod:node{i}")).collect();
        s.nodes = (0..100).map(|i| Node { name: i, prob: ALWAYS, force: false, param2: 0 }).collect();
        assert_eq!(write(&s).unwrap_err(), "there are more than the 91 different nodes aaschems has characters for");
    }

    #[test]
    fn errors() {
        let err = |lua: &str| read(lua.as_bytes()).unwrap_err();
        assert_eq!(err("return {nodes = {}}"), "there's no `layers`, so it isn't an aaschems schematic");
        assert_eq!(err(r#"return {nodes = {}, layers = {{"a"}}}"#), "layer 1 row 1 has `a`, which isn't in `nodes`");
        assert_eq!(err(r#"return {nodes = {}, layers = {{"aa", "a"}}}"#), "layer 1 row 2 is 1 long, but the first row is 2");
        assert_eq!(err(r#"return {nodes = {}, layers = {{"a"}, {}}}"#), "layer 2 has 0 rows, but layer 1 has 1");
        assert_eq!(err(r#"return {nodes = {a = {}}, layers = {{"a"}}}"#), "node `a` has no name");
        assert_eq!(err(r#"return {nodes = {ab = {}}, layers = {}}"#), "`ab` in `nodes` isn't one character");
        assert_eq!(err(r#"return {nodes = {a = {name = "x"}}, sliceprob = {[1] = 3}, layers = {{"a"}}}"#), "`sliceprob` has a layer that isn't one of 0 to 0");
        assert_eq!(err("return dofile('x.lua')"), "line 1: function calls aren't allowed");
    }
}
