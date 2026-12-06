//! WorldEdit's `.we` format
//!
//! 1. a flat list of tables made by an old `minetest.serialize`
//! 2. above plus node fields and meta
//! 3. a line per node: `x y z name param1 param2`
//! 4. a table of nodes, each with `x`, `y`, `z`, `name`, `param1`, `param2` and `meta`
//! 5. `5:`, see above, with `param1`, `param2` and `meta` left out when empty

use std::fmt::Write;

use super::lua::{self, Key, Value};
use super::{ALWAYS, Meta, Node, Palette, Schematic};

struct Entry {
    pos: [i64; 3],
    name: String,
    param2: u8,
    meta: Option<Meta>,
}

pub fn read(data: &[u8]) -> Result<Schematic, String> {
    let (version, content) = header(data)?;
    let entries = match version {
        1 | 2 => flat(content)?,
        3 => list(content)?,
        4 | 5 => nested(content)?,
        _ => return Err(format!("WorldEdit version {version} isn't supported, only 1 to 5")),
    };
    build(entries)
}

fn header(data: &[u8]) -> Result<(u32, &[u8]), String> {
    let digits = data.iter().take_while(|b| b.is_ascii_digit()).count();
    if digits > 0 && matches!(data.get(digits), Some(b',' | b':')) {
        let colon = data.iter().position(|&b| b == b':').ok_or("the header doesn't end with `:`")?;
        let version = std::str::from_utf8(&data[..digits]).ok().and_then(|v| v.parse().ok()).ok_or("the version is too large")?;
        return Ok((version, &data[colon + 1..]));
    }
    let has_brace = data.contains(&b'{');
    let version = if !has_brace && has_three_numbers(data) {
        3
    } else if flat_reference(data) {
        if contains(data, b"[\"meta\"]") { 2 } else { 1 }
    } else if has_brace {
        4
    } else {
        return Err("not a WorldEdit schematic".to_string());
    };
    Ok((version, data))
}

fn has_three_numbers(data: &[u8]) -> bool {
    let run = |from: usize, f: fn(&u8) -> bool| data[from..].iter().take_while(|b| f(b)).count();
    (0..data.len()).filter(|&i| data[i].is_ascii_digit()).any(|i| {
        let mut j = i + run(i, u8::is_ascii_digit);
        for _ in 0..2 {
            let space = run(j, u8::is_ascii_whitespace);
            if space == 0 {
                return false;
            }
            j += space;
            if matches!(data.get(j), Some(b'+' | b'-')) {
                j += 1;
            }
            let digits = run(j, u8::is_ascii_digit);
            if digits == 0 {
                return false;
            }
            j += digits;
        }
        true
    })
}

fn is_integer(word: &str) -> bool {
    let digits = word.strip_prefix(['+', '-']).unwrap_or(word);
    !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())
}

fn flat_reference(data: &[u8]) -> bool {
    let end = data.iter().position(|&b| b == b'"' || b == b'\'').unwrap_or(data.len());
    (1..end).any(|i| {
        data[i] == b'{' && {
            let digits = data[i + 1..].iter().take_while(|b| b.is_ascii_digit()).count();
            digits > 0 && data.get(i + 1 + digits) == Some(&b'}')
        }
    })
}

fn contains(data: &[u8], needle: &[u8]) -> bool {
    data.windows(needle.len()).any(|w| w == needle)
}

fn flat(content: &[u8]) -> Result<Vec<Entry>, String> {
    let tables = lua::eval(content)?;
    let tables = tables.as_table().ok_or("the schematic isn't a table")?.borrow().sequence();
    for table in &tables {
        let Some(table) = table.as_table() else { continue };
        let references: Vec<(Key, Value)> = table
            .borrow()
            .entries()
            .filter_map(|(k, v)| v.as_table().map(|r| (k.clone(), r.borrow().get(&Key::Int(1)))))
            .collect();
        for (key, index) in references {
            let target = index.as_number().filter(|n| *n >= 1.0).and_then(|n| tables.get(n as usize - 1)).cloned();
            table.borrow_mut().set(key, target.unwrap_or(Value::Nil));
        }
    }
    let nodes = tables.first().and_then(|t| t.as_table()).ok_or("there's no list of nodes")?;
    let nodes = nodes.borrow().sequence();
    nodes.iter().map(entry).collect()
}

fn list(content: &[u8]) -> Result<Vec<Entry>, String> {
    let text = String::from_utf8_lossy(content);
    let mut entries = Vec::new();
    for line in text.lines() {
        let words: Vec<&str> = line.split_whitespace().collect();
        let [x, y, z, name, param1, param2, ..] = words[..] else { continue };
        let number = |word: &str| is_integer(word).then(|| word.parse::<i64>().ok()).flatten();
        let (Some(x), Some(y), Some(z)) = (number(x), number(y), number(z)) else { continue };
        if !(param1.bytes().all(|b| b.is_ascii_digit()) && param2.bytes().all(|b| b.is_ascii_digit())) {
            continue;
        }
        let param2 = param2.parse::<u64>().map_err(|_| format!("param2 {param2} isn't a number"))?;
        entries.push(Entry { pos: [x, y, z], name: name.to_string(), param2: param2_of(param2 as f64)?, meta: None });
    }
    Ok(entries)
}

fn nested(content: &[u8]) -> Result<Vec<Entry>, String> {
    let nodes = lua::eval(content)?;
    let nodes = nodes.as_table().ok_or("the schematic isn't a table")?.borrow().sequence();
    nodes.iter().map(entry).collect()
}

fn entry(value: &Value) -> Result<Entry, String> {
    let table = value.as_table().ok_or_else(|| format!("a node is {}, not a table", value.type_name()))?;
    let (pos_table, node) = match (table.borrow().get(&Key::Int(1)), table.borrow().get(&Key::Int(2))) {
        (Value::Table(pos), Value::Table(node)) => (pos, node),
        _ => (table.clone(), table.clone()),
    };
    let coordinate = |axis: &str| -> Result<i64, String> {
        let v = pos_table.borrow().field(axis);
        match v.as_number() {
            Some(n) if n.fract() == 0.0 && n.abs() < 1e15 => Ok(n as i64),
            _ => Err(format!("a node's {axis} is {v:?}, not a whole number")),
        }
    };
    let pos = [coordinate("x")?, coordinate("y")?, coordinate("z")?];
    let node = node.borrow();
    let name = node.field("name").as_str().ok_or_else(|| format!("the node at {pos:?} has no name"))?;
    let param2 = match node.field("param2") {
        Value::Nil => 0,
        Value::Number(n) => param2_of(n)?,
        other => return Err(format!("the node at {pos:?} has a param2 of {other:?}")),
    };
    let meta = match node.field("meta") {
        Value::Table(meta) => Some(read_meta(&meta.borrow())).filter(|m| !m.is_empty()),
        _ => None,
    };
    Ok(Entry { pos, name, param2, meta })
}

fn param2_of(n: f64) -> Result<u8, String> {
    if n.fract() == 0.0 && (0.0..=255.0).contains(&n) { Ok(n as u8) } else { Err(format!("param2 {n} isn't 0 to 255")) }
}

fn read_meta(meta: &lua::Table) -> Meta {
    let text = |v: &Value| match v {
        Value::Number(n) => Some(n.to_string()),
        v => v.as_str(),
    };
    let mut result = Meta::default();
    if let Value::Table(fields) = meta.field("fields") {
        for (key, value) in fields.borrow().entries() {
            if let (Key::String(key), Some(value)) = (key, text(value)) {
                result.fields.insert(String::from_utf8_lossy(key).into_owned(), value);
            }
        }
    }
    if let Value::Table(inventory) = meta.field("inventory") {
        for (key, list) in inventory.borrow().entries() {
            if let (Key::String(key), Value::Table(list)) = (key, list) {
                let items = list.borrow().sequence().iter().map(|item| item.as_str().unwrap_or_default()).collect();
                result.inventory.insert(String::from_utf8_lossy(key).into_owned(), items);
            }
        }
    }
    result
}

fn build(entries: Vec<Entry>) -> Result<Schematic, String> {
    let entries: Vec<Entry> = entries.into_iter().filter(|e| e.name != "ignore").collect();
    if entries.is_empty() {
        return Schematic::new([0, 0, 0]);
    }
    let mut min = [0; 3];
    let mut max = [i64::MIN; 3];
    for e in &entries {
        for axis in 0..3 {
            min[axis] = min[axis].min(e.pos[axis]);
            max[axis] = max[axis].max(e.pos[axis]);
        }
    }
    let size = [0, 1, 2].map(|axis| usize::try_from(max[axis] - min[axis] + 1).unwrap_or(usize::MAX));
    let mut schematic = Schematic::new(size)?;
    let mut palette = Palette::new(std::mem::take(&mut schematic.names));
    for e in entries {
        let pos = [0, 1, 2].map(|axis| (e.pos[axis] - min[axis]) as usize);
        let i = schematic.index(pos);
        let force = e.name == "air";
        schematic.nodes[i] = Node { name: palette.id(&e.name)?, prob: ALWAYS, force, param2: e.param2 };
        match e.meta {
            Some(meta) => schematic.meta.insert(pos, meta),
            None => schematic.meta.remove(&pos),
        };
    }
    schematic.names = palette.names;
    Ok(schematic)
}

pub fn write(schematic: &Schematic) -> (Vec<u8>, Vec<String>) {
    let mut out = String::from("5:return {");
    let mut first = true;
    let (mut chance, mut forced) = (0, 0);
    let [sx, sy, sz] = schematic.size;
    for x in 0..sx {
        for y in 0..sy {
            for z in 0..sz {
                let node = schematic.nodes[schematic.index([x, y, z])];
                let name = schematic.name(&node);
                if node.prob == 0 || (name == "air" && !node.force) {
                    continue;
                }
                if node.prob < ALWAYS || schematic.slice_probs[y] < ALWAYS {
                    chance += 1;
                }
                if node.force && name != "air" {
                    forced += 1;
                }
                if !first {
                    out.push_str(", ");
                }
                first = false;
                write!(out, "{{[\"x\"] = {x}, [\"y\"] = {y}, [\"z\"] = {z}, [\"name\"] = {}", lua::quote(name)).unwrap();
                if node.param2 != 0 {
                    write!(out, ", [\"param2\"] = {}", node.param2).unwrap();
                }
                if let Some(meta) = schematic.meta.get(&[x, y, z]).filter(|m| !m.is_empty()) {
                    out.push_str(", [\"meta\"] = ");
                    write_meta(&mut out, meta);
                }
                out.push('}');
            }
        }
    }
    out.push('}');

    let mut warnings = Vec::new();
    if chance > 0 {
        warnings.push(format!("{chance} nodes are placed by chance, but WorldEdit always places them"));
    }
    if forced > 0 {
        warnings.push(format!(
            "{forced} nodes replace what's there even without `force_placement`, WorldEdit always replaces what's there"
        ));
    }
    (out.into_bytes(), warnings)
}

fn write_meta(out: &mut String, meta: &Meta) {
    let fields: Vec<String> = meta.fields.iter().map(|(k, v)| format!("[{}] = {}", lua::quote(k), lua::quote(v))).collect();
    let lists: Vec<String> = meta
        .inventory
        .iter()
        .map(|(k, items)| {
            let items: Vec<String> = items.iter().map(|i| lua::quote(i)).collect();
            format!("[{}] = {{{}}}", lua::quote(k), items.join(", "))
        })
        .collect();
    write!(out, "{{[\"fields\"] = {{{}}}, [\"inventory\"] = {{{}}}}}", fields.join(", "), lists.join(", ")).unwrap();
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;

    fn nodes(s: &Schematic) -> BTreeMap<[usize; 3], (String, u8, bool)> {
        s.positions()
            .filter(|&p| s.nodes[s.index(p)].prob > 0)
            .map(|p| {
                let n = s.nodes[s.index(p)];
                (p, (s.name(&n).to_string(), n.param2, s.meta.contains_key(&p)))
            })
            .collect()
    }

    fn expected() -> BTreeMap<[usize; 3], (String, u8, bool)> {
        BTreeMap::from([
            ([0, 0, 0], ("default:stone".to_string(), 0, false)),
            ([1, 0, 0], ("default:chest".to_string(), 2, true)),
            ([0, 2, 1], ("default:stone".to_string(), 0, false)),
        ])
    }

    fn chest_meta() -> Meta {
        Meta {
            fields: BTreeMap::from([("infotext".to_string(), "Chest".to_string())]),
            inventory: BTreeMap::from([("main".to_string(), vec!["default:dirt 5".to_string(), String::new()])]),
        }
    }

    #[test]
    fn version_5() {
        // nodes below where it's placed move the corner down
        let we = r#"5:return {{["x"] = 0, ["y"] = -1, ["z"] = 0, ["name"] = "default:stone"}, {["x"] = 1, ["y"] = -1, ["z"] = 0, ["name"] = "default:chest", ["param1"] = 15, ["param2"] = 2, ["meta"] = {["fields"] = {["infotext"] = "Chest"}, ["inventory"] = {["main"] = {"default:dirt 5", ""}}}}, {["x"] = 0, ["y"] = 1, ["z"] = 1, ["name"] = "default:stone", ["meta"] = {["fields"] = {}, ["inventory"] = {}}}}"#;
        let s = read(we.as_bytes()).unwrap();
        assert_eq!(s.size, [2, 3, 2]);
        assert_eq!(nodes(&s), expected());
        assert_eq!(s.meta[&[1, 0, 0]], chest_meta());
        // empty spots aren't placed
        assert_eq!(s.nodes[s.index([1, 1, 0])].prob, 0);
    }

    #[test]
    fn version_5_with_shared_strings() {
        // the newer `core.serialize` puts repeated strings in variables
        let we = r#"5:r1="default:stone";return {{x=0,y=-1,z=0,name=r1},{x=1,y=-1,z=0,name="default:chest",param2=2,meta={fields={infotext="Chest"},inventory={main={"default:dirt 5",""}}}},{x=0,y=1,z=1,name=r1}}"#;
        let s = read(we.as_bytes()).unwrap();
        assert_eq!(nodes(&s), expected());
        assert_eq!(s.meta[&[1, 0, 0]], chest_meta());
    }

    #[test]
    fn version_4() {
        let we = r#"return {{["x"] = 0, ["y"] = 0, ["z"] = 0, ["name"] = "default:stone", ["param1"] = 0, ["param2"] = 0, ["meta"] = {["fields"] = {}, ["inventory"] = {}}}, {["x"] = 1, ["y"] = 0, ["z"] = 0, ["name"] = "default:chest", ["param1"] = 0, ["param2"] = 2, ["meta"] = {["fields"] = {["infotext"] = "Chest"}, ["inventory"] = {["main"] = {"default:dirt 5", ""}}}}, {["x"] = 0, ["y"] = 2, ["z"] = 1, ["name"] = "default:stone", ["param1"] = 0, ["param2"] = 0, ["meta"] = {["fields"] = {}, ["inventory"] = {}}}}"#;
        assert_eq!(header(we.as_bytes()).unwrap().0, 4);
        let s = read(we.as_bytes()).unwrap();
        assert_eq!(nodes(&s), expected());
        assert_eq!(s.meta[&[1, 0, 0]], chest_meta());
    }

    #[test]
    fn version_3() {
        let we = "0 0 0 default:stone 0 0\n1 0 0 default:chest 15 2\n0 2 1 default:stone 0 0\n";
        assert_eq!(header(we.as_bytes()).unwrap().0, 3);
        assert_eq!(nodes(&read(we.as_bytes()).unwrap()), expected().into_iter().map(|(p, (n, p2, _))| (p, (n, p2, false))).collect());
    }

    #[test]
    fn version_2() {
        let we = r#"return {{{2}, {3}, {4}}, {["x"] = 0, ["y"] = 0, ["z"] = 0, ["name"] = "default:stone", ["param1"] = 0, ["param2"] = 0, ["meta"] = {5}}, {["x"] = 1, ["y"] = 0, ["z"] = 0, ["name"] = "default:chest", ["param1"] = 0, ["param2"] = 2, ["meta"] = {6}}, {["x"] = 0, ["y"] = 2, ["z"] = 1, ["name"] = "default:stone", ["param1"] = 0, ["param2"] = 0, ["meta"] = {5}}, {["fields"] = {7}, ["inventory"] = {7}}, {["fields"] = {8}, ["inventory"] = {9}}, {}, {["infotext"] = "Chest"}, {["main"] = {10}}, {"default:dirt 5", ""}}"#;
        assert_eq!(header(we.as_bytes()).unwrap().0, 2);
        let s = read(we.as_bytes()).unwrap();
        assert_eq!(nodes(&s), expected());
        assert_eq!(s.meta[&[1, 0, 0]], chest_meta());
    }

    #[test]
    fn version_1() {
        let we = r#"return {{{2}, {5}, {8}}, {{3}, {4}}, {["x"] = 0, ["y"] = 0, ["z"] = 0}, {["name"] = "default:stone", ["param1"] = 0, ["param2"] = 0}, {{6}, {7}}, {["x"] = 1, ["y"] = 0, ["z"] = 0}, {["name"] = "default:chest", ["param1"] = 0, ["param2"] = 2}, {{9}, {4}}, {["x"] = 0, ["y"] = 2, ["z"] = 1}}"#;
        assert_eq!(header(we.as_bytes()).unwrap().0, 1);
        let s = read(we.as_bytes()).unwrap();
        assert_eq!(nodes(&s), expected().into_iter().map(|(p, (n, p2, _))| (p, (n, p2, false))).collect());
    }

    #[test]
    fn written_like_worldedit() {
        let s = read(b"5:return {{x=0,y=0,z=0,name=\"default:chest\",param2=2,meta={fields={infotext=\"Chest\"},inventory={main={\"default:dirt 5\",\"\"}}}},{x=0,y=1,z=0,name=\"air\"}}").unwrap();
        let (we, warnings) = write(&s);
        assert_eq!(
            String::from_utf8(we).unwrap(),
            r#"5:return {{["x"] = 0, ["y"] = 0, ["z"] = 0, ["name"] = "default:chest", ["param2"] = 2, ["meta"] = {["fields"] = {["infotext"] = "Chest"}, ["inventory"] = {["main"] = {"default:dirt 5", ""}}}}, {["x"] = 0, ["y"] = 1, ["z"] = 0, ["name"] = "air"}}"#
        );
        assert!(warnings.is_empty());
    }

    #[test]
    fn warnings() {
        let mut s = Schematic::new([2, 1, 1]).unwrap();
        s.names.push("default:stone".to_string());
        s.nodes = vec![Node { name: 1, prob: 50, force: false, param2: 0 }, Node { name: 1, prob: ALWAYS, force: true, param2: 0 }];
        let (_, warnings) = write(&s);
        assert_eq!(
            warnings,
            vec![
                "1 nodes are placed by chance, but WorldEdit always places them",
                "1 nodes replace what's there even without `force_placement`, WorldEdit always replaces what's there",
            ]
        );
    }

    #[test]
    fn space_before_the_first_node_is_kept() {
        // `//load` places this 2 nodes east and 1 up from where it's loaded
        let s = read(b"5:return {{x=2,y=1,z=0,name=\"default:stone\"}}").unwrap();
        assert_eq!(s.size, [3, 2, 1]);
        assert_eq!(s.name(&s.nodes[s.index([2, 1, 0])]), "default:stone");
        assert_eq!(write(&s).0, b"5:return {{[\"x\"] = 2, [\"y\"] = 1, [\"z\"] = 0, [\"name\"] = \"default:stone\"}}");
    }

    #[test]
    fn empty() {
        let s = read(b"5:return {}").unwrap();
        assert_eq!(s.size, [0, 0, 0]);
        assert_eq!(write(&s).0, b"5:return {}");
    }

    #[test]
    fn errors() {
        assert_eq!(read(b"6:return {}").unwrap_err(), "WorldEdit version 6 isn't supported, only 1 to 5");
        assert_eq!(read(b"5,abc").unwrap_err(), "the header doesn't end with `:`");
        assert_eq!(read(b"hello").unwrap_err(), "not a WorldEdit schematic");
        assert_eq!(read(b"5:return {{x=0,y=0,z=0}}").unwrap_err(), "the node at [0, 0, 0] has no name");
        assert_eq!(read(b"5:return {{x=0.5,y=0,z=0,name=\"a\"}}").unwrap_err(), "a node's x is 0.5, not a whole number");
        assert_eq!(read(b"5:return {{x=0,y=0,z=0,name=\"a\",param2=300}}").unwrap_err(), "param2 300 isn't 0 to 255");
        assert_eq!(read(b"5:return {{x=0,y=0,z=0,name=\"a\"},{x=99999,y=0,z=0,name=\"a\"}}").unwrap_err(), "the schematic is 100000 nodes long, more than Luanti's 32767");
    }
}
