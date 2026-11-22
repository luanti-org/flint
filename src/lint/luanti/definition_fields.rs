//! deprecated or removed fields in definition tables:
//!
//! * `luanti_deprecated_hud_elem_type`: `hud_elem_type` in any table, renamed `type` in 5.9
//! * `luanti_removed_tile_images`: `tile_images` and `special_materials` in any table, ignored since 5.6
//! * `luanti_deprecated_texture_alpha`: `alpha`, or a boolean `use_texture_alpha`, in a node definition
//! * `luanti_deprecated_entity_properties`: object properties outside `initial_properties` in an entity definition
//! * `luanti_deprecated_particle_fields`: `vel` and `acc` in a particle definition, renamed `velocity` and
//!   `acceleration` in 0.4.14
//! * `luanti_deprecated_tile_image`: `image` in a tile of a node definition, use `name`
//!
//! node, entity and particle definitions are only recognized when written straight into `core.register_node`,
//! `core.override_item`, `core.register_entity` or `core.add_particle`.

use full_moon::ast::{self, Call, Expression, Field, FunctionArgs, Index, Prefix, Suffix, TableConstructor};
use full_moon::node::Node;
use full_moon::tokenizer::{Symbol, TokenType};
use full_moon::visitors::Visitor;
use selene_lib::lints::{AstContext, Context, Diagnostic, Label, Severity};
use selene_lib::CheckerConfig;

use super::{Found, ModInfo, Rule, Version};
use crate::lint::fix::Edit;

pub const HUD_ELEM_TYPE: &str = "luanti_deprecated_hud_elem_type";
pub const TILE_IMAGES: &str = "luanti_removed_tile_images";
pub const TEXTURE_ALPHA: &str = "luanti_deprecated_texture_alpha";
pub const ENTITY_PROPERTIES: &str = "luanti_deprecated_entity_properties";
pub const PARTICLE_FIELDS: &str = "luanti_deprecated_particle_fields";
pub const TILE_IMAGE: &str = "luanti_deprecated_tile_image";

/// tile fields
const TILE_FIELDS: &[&str] = &["tiles", "overlay_tiles", "special_tiles"];

const HUD_TYPE_SINCE: Version = Version(5, 9);
const TEXTURE_ALPHA_SINCE: Version = Version(5, 4);

const OBJECT_PROPERTIES: &[&str] = &[
    "hp_max",
    "breath_max",
    "physical",
    "collide_with_objects",
    "collisionbox",
    "selectionbox",
    "pointable",
    "visual",
    "mesh",
    "visual_size",
    "textures",
    "colors",
    "spritediv",
    "initial_sprite_basepos",
    "is_visible",
    "makes_footstep_sound",
    "stepheight",
    "eye_height",
    "automatic_rotate",
    "automatic_face_movement_dir",
    "backface_culling",
    "glow",
    "nametag",
    "nametag_color",
    "automatic_face_movement_max_rotation_per_sec",
    "infotext",
    "static_save",
    "wield_item",
    "zoom_fov",
    "use_texture_alpha",
    "shaded",
    "damage_texture_modifier",
    "show_on_minimap",
    "nametag_fontsize",
    "nametag_scale_z",
    "step_up_mode",
];

#[derive(Clone, Copy, PartialEq)]
enum Check {
    HudElemType,
    TileImages,
    TextureAlpha,
    EntityProperties,
    ParticleFields,
    TileImage,
}

const CHECKS: &[(&str, Check, Severity)] = &[
    (HUD_ELEM_TYPE, Check::HudElemType, Severity::Warning),
    (TILE_IMAGES, Check::TileImages, Severity::Error),
    (TEXTURE_ALPHA, Check::TextureAlpha, Severity::Warning),
    (ENTITY_PROPERTIES, Check::EntityProperties, Severity::Warning),
    (PARTICLE_FIELDS, Check::ParticleFields, Severity::Warning),
    (TILE_IMAGE, Check::TileImage, Severity::Warning),
];

pub fn rules(config: &mut CheckerConfig<toml::Value>) -> Result<Vec<Box<dyn Rule>>, String> {
    CHECKS
        .iter()
        .map(|&(name, check, default)| {
            if config.config.remove(name).is_some() {
                return Err(format!("[linter.config] {name}: takes no options"));
            }
            let severity = config.lints.get(name).map_or(default, |v| v.to_severity());
            Ok(Box::new(FieldRule { name, check, severity }) as Box<dyn Rule>)
        })
        .collect()
}

struct FieldRule {
    name: &'static str,
    check: Check,
    severity: Severity,
}

impl Rule for FieldRule {
    fn name(&self) -> &'static str {
        self.name
    }

    fn severity(&self) -> Severity {
        self.severity
    }

    fn pass(&self, ast: &ast::Ast, _: &Context, ast_context: &AstContext, owner: Option<&ModInfo>) -> Vec<Found> {
        let min_version = owner.and_then(|owner| owner.min_version);
        let mut visitor = TableVisitor { ast_context, tables: Vec::new() };
        visitor.visit_ast(ast);
        let context = CheckContext { name: self.name, min_version };
        let mut found = Vec::new();
        for (table, kind) in &visitor.tables {
            match (self.check, kind) {
                (Check::HudElemType, _) => context.hud_elem_type(table, &mut found),
                (Check::TileImages, _) => context.tile_images(table, &mut found),
                (Check::TextureAlpha, Definition::Node) => context.texture_alpha(table, &mut found),
                (Check::EntityProperties, Definition::Entity) => context.entity_properties(table, &mut found),
                (Check::ParticleFields, Definition::Particle) => {
                    context.rename(table, "vel", "velocity", "`vel` is deprecated, use `velocity`", &mut found);
                    context.rename(table, "acc", "acceleration", "`acc` is deprecated, use `acceleration`", &mut found);
                }
                (Check::TileImage, Definition::Tile) => {
                    context.rename(table, "image", "name", "`image` in a tile is deprecated, use `name`", &mut found);
                }
                _ => {}
            }
        }
        found.sort_by_key(|f| f.diagnostic.primary_label.range);
        found
    }
}

struct CheckContext {
    name: &'static str,
    min_version: Option<Version>,
}

impl CheckContext {
    /// whether something added in `since` can be used, and so reported
    fn reportable(&self, since: Version) -> bool {
        self.min_version.is_none_or(|min| min >= since)
    }

    fn version_note(&self, since: Version) -> Option<String> {
        self.min_version.is_none().then(|| {
            format!(
                "the replacement needs {since} or later, set `min_minetest_version = {since}` in the mod's conf to fix this with `flint lint --write`"
            )
        })
    }

    fn push(&self, found: &mut Vec<Found>, message: String, label: (usize, usize), notes: Vec<String>, fix: Option<Edit>) {
        let diagnostic = Diagnostic::new_complete(self.name, message, Label::new(label), notes, Vec::new());
        found.push(Found { diagnostic, fix: fix.map(|edit| vec![edit]) });
    }

    fn hud_elem_type(&self, table: &TableConstructor, found: &mut Vec<Found>) {
        let Some((key, _)) = field(table, "hud_elem_type") else { return };
        if !self.reportable(HUD_TYPE_SINCE) {
            return;
        }
        let has_type = field(table, "type").is_some();
        let mut notes: Vec<String> = self.version_note(HUD_TYPE_SINCE).into_iter().collect();
        if has_type {
            notes.push("remove `hud_elem_type`, `type` is already set".to_owned());
        }
        let fix = (!has_type && self.min_version.is_some())
            .then(|| Edit { range: super::byte_range(key), text: "type".to_owned() });
        self.push(found, "`hud_elem_type` is deprecated, use `type`".to_owned(), range(key), notes, fix);
    }

    fn tile_images(&self, table: &TableConstructor, found: &mut Vec<Found>) {
        for (old, new) in [("tile_images", "tiles"), ("special_materials", "special_tiles")] {
            let message = format!("`{old}` was removed in 5.6 and is ignored, use `{new}`");
            self.rename(table, old, new, &message, found);
        }
    }

    /// the field `old`, fixed by renaming it `new` unless the table has that too
    fn rename(&self, table: &TableConstructor, old: &str, new: &str, message: &str, found: &mut Vec<Found>) {
        let Some((key, _)) = field(table, old) else { return };
        let has_new = field(table, new).is_some();
        let notes = match has_new {
            true => vec![format!("remove `{old}`, `{new}` is already set")],
            false => Vec::new(),
        };
        let fix = (!has_new).then(|| Edit { range: super::byte_range(key), text: new.to_owned() });
        self.push(found, message.to_owned(), range(key), notes, fix);
    }

    fn texture_alpha(&self, table: &TableConstructor, found: &mut Vec<Found>) {
        if !self.reportable(TEXTURE_ALPHA_SINCE) {
            return;
        }
        let can_fix = self.min_version.is_some();
        let use_texture_alpha = field(table, "use_texture_alpha");

        if let Some((key, value)) = field(table, "alpha") {
            let mut notes: Vec<String> = self.version_note(TEXTURE_ALPHA_SINCE).into_iter().collect();
            let mut fix = None;
            match number(value) {
                Some(255.0) => notes.push("remove it, `alpha = 255` does nothing".to_owned()),
                Some(_) if use_texture_alpha.is_none() && can_fix => {
                    let start = key.start_position().map_or(0, |p| p.bytes());
                    let end = value.end_position().map_or(start, |p| p.bytes());
                    fix = Some(Edit { range: start..end, text: "use_texture_alpha = \"blend\"".to_owned() });
                }
                _ => notes.push("any `alpha` other than 255 is the same as `use_texture_alpha = \"blend\"`".to_owned()),
            }
            self.push(found, "`alpha` is deprecated, use `use_texture_alpha`".to_owned(), range(key), notes, fix);
        }

        let Some((key, value)) = use_texture_alpha else { return };
        let Some(enabled) = boolean(value) else { return };
        let mut notes: Vec<String> = self.version_note(TEXTURE_ALPHA_SINCE).into_iter().collect();
        let mut fix = None;
        if !enabled {
            notes.push("remove it, `false` is the same as leaving it out".to_owned());
        } else {
            // `true` meant "clip" for normal nodes and "blend" for everything else
            let drawtype = match field(table, "drawtype") {
                None => Some("normal".to_owned()),
                Some((_, value)) => string(value),
            };
            match drawtype {
                Some(drawtype) => {
                    let mode = if drawtype == "normal" { "clip" } else { "blend" };
                    notes.push(format!("try: use_texture_alpha = \"{mode}\""));
                    fix = can_fix.then(|| Edit { range: super::byte_range(value), text: format!("\"{mode}\"") });
                }
                None => notes.push("`true` means \"clip\" for the normal drawtype and \"blend\" for others".to_owned()),
            }
        }
        let message = "a boolean `use_texture_alpha` is deprecated, use \"opaque\", \"clip\" or \"blend\"".to_owned();
        self.push(found, message, range(key), notes, fix);
    }

    fn entity_properties(&self, table: &TableConstructor, found: &mut Vec<Found>) {
        let keys: Vec<_> = table
            .fields()
            .iter()
            .filter_map(|f| match f {
                Field::NameKey { key, .. } if OBJECT_PROPERTIES.contains(&key.token().to_string().as_str()) => Some(key),
                _ => None,
            })
            .collect();
        let Some(first) = keys.first() else { return };
        let names: Vec<String> = keys.iter().map(|k| format!("`{}`", k.token())).collect();
        let message = format!(
            "object propert{} {} outside `initial_properties` {} deprecated",
            if names.len() == 1 { "y" } else { "ies" },
            names.join(", "),
            if names.len() == 1 { "is" } else { "are" },
        );
        let notes = vec!["move them into `initial_properties = { ... }`, and read them with `self.object:get_properties()`".to_owned()];
        self.push(found, message, range(first), notes, None);
    }
}

#[derive(Clone, Copy)]
enum Definition {
    Other,
    Node,
    Entity,
    Particle,
    Tile,
}

struct TableVisitor<'a> {
    ast_context: &'a AstContext,
    tables: Vec<(TableConstructor, Definition)>,
}

impl Visitor for TableVisitor<'_> {
    fn visit_table_constructor(&mut self, table: &TableConstructor) {
        let start = table.start_position().map(|p| p.bytes());
        if self.tables.iter().any(|(t, _)| t.start_position().map(|p| p.bytes()) == start) {
            return;
        }
        self.tables.push((table.clone(), Definition::Other));
    }

    fn visit_function_call(&mut self, call: &ast::FunctionCall) {
        let Prefix::Name(namespace) = call.prefix() else { return };
        let suffixes: Vec<_> = call.suffixes().collect();
        let [Suffix::Index(Index::Dot { name, .. }), Suffix::Call(Call::AnonymousCall(args))] = suffixes.as_slice() else {
            return;
        };
        if super::luanti_namespace(namespace, self.ast_context).is_none() {
            return;
        }
        let (kind, index) = match name.token().to_string().as_str() {
            "register_node" | "override_item" => (Definition::Node, 1),
            "register_entity" => (Definition::Entity, 1),
            "add_particle" => (Definition::Particle, 0),
            _ => return,
        };
        let table = match (&**args, index) {
            (FunctionArgs::TableConstructor(table), 0) => table,
            (FunctionArgs::Parentheses { arguments, .. }, _) => match arguments.iter().nth(index) {
                Some(Expression::TableConstructor(table)) => &**table,
                _ => return,
            },
            _ => return,
        };
        self.tables.push((table.clone(), kind));
        if let Definition::Node = kind {
            for name in TILE_FIELDS {
                let Some((_, Expression::TableConstructor(tiles))) = field(table, name) else { continue };
                for tile in tiles.fields() {
                    if let Field::NoKey(Expression::TableConstructor(tile)) = tile {
                        self.tables.push(((**tile).clone(), Definition::Tile));
                    }
                }
            }
        }
    }
}

fn field<'a>(table: &'a TableConstructor, name: &str) -> Option<(&'a full_moon::tokenizer::TokenReference, &'a Expression)> {
    table.fields().iter().find_map(|f| match f {
        Field::NameKey { key, value, .. } if key.token().to_string() == name => Some((key, &**value)),
        _ => None,
    })
}

fn range(node: &impl Node) -> (usize, usize) {
    let r = super::byte_range(node);
    (r.start, r.end)
}

fn number(expression: &Expression) -> Option<f64> {
    match expression {
        Expression::Number(token) => {
            let text = token.token().to_string();
            match text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
                Some(hex) => i64::from_str_radix(hex, 16).ok().map(|n| n as f64),
                None => text.parse().ok(),
            }
        }
        _ => None,
    }
}

fn boolean(expression: &Expression) -> Option<bool> {
    let Expression::Symbol(token) = expression else { return None };
    match token.token().token_type() {
        TokenType::Symbol { symbol: Symbol::True } => Some(true),
        TokenType::Symbol { symbol: Symbol::False } => Some(false),
        _ => None,
    }
}

fn string(expression: &Expression) -> Option<String> {
    match expression {
        Expression::String(token) => crate::generate::strings::lua_string(token),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use selene_lib::lints::{AstContext, Context};
    use selene_lib::standard_library::StandardLibrary;
    use selene_lib::CheckerConfig;

    use super::super::{ModInfo, Version};
    use crate::lint::fix;

    fn lint(code: &str, min_version: Option<Version>) -> Vec<(&'static str, String, Option<String>)> {
        let ast = crate::lint::parse(code).unwrap();
        let context = Context { standard_library: StandardLibrary::from_name("lua51").unwrap(), user_set_standard_library: None };
        let ast_context = AstContext::from_ast(&ast);
        let owner = ModInfo { name: "a".to_owned(), min_version, ..ModInfo::default() };
        super::rules(&mut CheckerConfig::default())
            .unwrap()
            .iter()
            .flat_map(|rule| rule.pass(&ast, &context, &ast_context, Some(&owner)))
            .map(|f| {
                let (start, end) = f.diagnostic.primary_label.range;
                let fixed = f.fix.map(|edits| fix::apply(code, edits).0);
                (f.diagnostic.code, code[start as usize..end as usize].to_owned(), fixed)
            })
            .collect()
    }

    const NEW: Option<Version> = Some(Version(5, 9));

    #[test]
    fn hud_elem_type_is_renamed() {
        assert_eq!(
            lint("p:hud_add({ hud_elem_type = \"text\", text = \"a\" })", NEW),
            [("luanti_deprecated_hud_elem_type", "hud_elem_type".to_owned(), Some("p:hud_add({ type = \"text\", text = \"a\" })".to_owned()))]
        );
        assert_eq!(lint("local d = { hud_elem_type = \"text\", type = \"text\" }", NEW)[0].2, None);
        assert_eq!(lint("local d = { hud_elem_type = \"text\" }", None)[0].2, None);
        assert!(lint("local d = { hud_elem_type = \"text\" }", Some(Version(5, 8))).is_empty());
        assert!(lint("local d = { type = \"text\" }", NEW).is_empty());
    }

    #[test]
    fn tile_images_are_renamed() {
        assert_eq!(
            lint("core.register_node(\"a:b\", { tile_images = { \"a.png\" }, special_materials = {} })", None),
            [
                ("luanti_removed_tile_images", "tile_images".to_owned(), Some("core.register_node(\"a:b\", { tiles = { \"a.png\" }, special_materials = {} })".to_owned())),
                ("luanti_removed_tile_images", "special_materials".to_owned(), Some("core.register_node(\"a:b\", { tile_images = { \"a.png\" }, special_tiles = {} })".to_owned())),
            ]
        );
        assert_eq!(lint("local d = { tile_images = {}, tiles = {} }", None)[0].2, None);
    }

    #[test]
    fn texture_alpha_is_fixed() {
        let fixed = |code: &str| lint(code, NEW).into_iter().map(|(_, _, fixed)| fixed).collect::<Vec<_>>();
        assert_eq!(
            fixed("core.register_node(\"a:b\", { alpha = 160 })"),
            [Some("core.register_node(\"a:b\", { use_texture_alpha = \"blend\" })".to_owned())]
        );
        assert_eq!(fixed("core.register_node(\"a:b\", { alpha = 255 })"), [None]);
        assert_eq!(
            fixed("core.register_node(\"a:b\", { use_texture_alpha = true })"),
            [Some("core.register_node(\"a:b\", { use_texture_alpha = \"clip\" })".to_owned())]
        );
        assert_eq!(
            fixed("core.override_item(\"a:b\", { drawtype = \"glasslike\", use_texture_alpha = true })"),
            [Some("core.override_item(\"a:b\", { drawtype = \"glasslike\", use_texture_alpha = \"blend\" })".to_owned())]
        );
        assert_eq!(fixed("core.register_node(\"a:b\", { drawtype = d, use_texture_alpha = true })"), [None]);
        assert_eq!(fixed("core.register_node(\"a:b\", { use_texture_alpha = false })"), [None]);
        assert!(lint("core.register_node(\"a:b\", { use_texture_alpha = \"clip\" })", NEW).is_empty());
        assert!(lint("core.register_node(\"a:b\", { alpha = 160 })", Some(Version(5, 3))).is_empty());
        assert!(lint("local p = { use_texture_alpha = true, alpha = 1 }", NEW).is_empty());
    }

    #[test]
    fn particle_fields_are_renamed() {
        assert_eq!(
            lint("core.add_particle({ pos = p, vel = v, acc = a })", None),
            [
                ("luanti_deprecated_particle_fields", "vel".to_owned(), Some("core.add_particle({ pos = p, velocity = v, acc = a })".to_owned())),
                ("luanti_deprecated_particle_fields", "acc".to_owned(), Some("core.add_particle({ pos = p, vel = v, acceleration = a })".to_owned())),
            ]
        );
        assert_eq!(lint("core.add_particle{ vel = v, velocity = v }", None)[0].2, None);
        assert!(lint("local t = { vel = v }\ncore.add_particle({ velocity = v })", None).is_empty());
    }

    #[test]
    fn tile_image_is_renamed() {
        assert_eq!(
            lint("core.register_node(\"a:b\", { tiles = { \"a.png\", { image = \"b.png\", backface_culling = false } } })", None),
            [(
                "luanti_deprecated_tile_image",
                "image".to_owned(),
                Some("core.register_node(\"a:b\", { tiles = { \"a.png\", { name = \"b.png\", backface_culling = false } } })".to_owned())
            )]
        );
        assert!(lint("local t = { image = \"a.png\" }\ncore.register_node(\"a:b\", { tiles = { { name = \"b.png\" } } })", None).is_empty());
    }

    #[test]
    fn entity_properties_outside_initial_properties() {
        assert_eq!(
            lint("core.register_entity(\"a:b\", { visual = \"mesh\", mesh = \"a.glb\", on_step = f })", None),
            [("luanti_deprecated_entity_properties", "visual".to_owned(), None)]
        );
        assert!(lint("core.register_entity(\"a:b\", { initial_properties = { visual = \"mesh\" }, on_step = f })", None).is_empty());
        assert!(lint("local def = { visual = \"mesh\" }", None).is_empty());
    }
}
