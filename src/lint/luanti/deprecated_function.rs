//! deprecated and removed functions and object methods, e.g. `luanti_deprecated_get_perlin`. functions replaced together
//! share a lint, e.g. `luanti_deprecated_object_alias` for `obj:setpos()`, `obj:getpos()` and the rest.

use std::collections::HashSet;

use full_moon::ast::{self, Call, Expression, Field, FunctionArgs, Index, Prefix, Suffix, Var};
use full_moon::node::Node;
use full_moon::visitors::Visitor;
use selene_lib::lints::{AstContext, Context, Diagnostic, Label, Severity};
use selene_lib::CheckerConfig;

use super::{Found, ModInfo, Rule, Version};
use crate::lint::fix::Edit;

#[derive(Clone, Copy)]
enum Namespace {
    Core,
    Vector,
}

#[derive(Clone, Copy)]
enum Args {
    Any,
    MoreThan(usize),
    Exactly(usize),
}

impl Args {
    fn matches(self, count: usize) -> bool {
        match self {
            Args::Any => true,
            Args::MoreThan(n) => count > n,
            Args::Exactly(n) => count == n,
        }
    }
}

enum Kind {
    /// `core.name`, called or not when `args` is `Any`
    Function { namespace: Namespace, args: Args },
    /// `obj:name()`
    Method { args: Args },
    /// `name()`, a global function
    Global,
}

/// what the fix puts in place of a deprecated function, only for ones that behave exactly the same
enum Replacement {
    /// the function or method with this name, called the same way
    Rename(&'static str),
    /// `core.<this>(...)` for `core.function(...)`, only where it's called
    Called(&'static str),
}

struct Deprecated {
    lint: &'static str,
    function: &'static str,
    kind: Kind,
    message: &'static str,
    note: Option<&'static str>,
    replacement: Option<Replacement>,
    since: Option<Version>,
    /// the engine version it was removed in, if it no longer exists
    removed: Option<Version>,
    severity: Severity,
}

/// a `Deprecated` with the defaults most entries share
const fn deprecated(lint: &'static str, function: &'static str, kind: Kind, message: &'static str) -> Deprecated {
    Deprecated {
        lint,
        function,
        kind,
        message,
        note: None,
        replacement: None,
        since: None,
        removed: None,
        severity: Severity::Warning,
    }
}

const CORE: Kind = Kind::Function { namespace: Namespace::Core, args: Args::Any };
const METHOD: Kind = Kind::Method { args: Args::Any };

/// `obj:old()`, an alias of `obj:new()` since 0.4.16
const fn object_alias(function: &'static str, message: &'static str, to: &'static str) -> Deprecated {
    Deprecated {
        replacement: Some(Replacement::Rename(to)),
        ..deprecated("luanti_deprecated_object_alias", function, METHOD, message)
    }
}

/// `core.setting_<old>(...)`, which calls `core.settings:<new>(...)`
const fn setting(function: &'static str, message: &'static str, to: &'static str) -> Deprecated {
    Deprecated { replacement: Some(Replacement::Called(to)), ..deprecated("luanti_deprecated_setting", function, CORE, message) }
}

/// entries sharing a lint are next to each other
const DEPRECATED: &[Deprecated] = &[
    Deprecated {
        note: Some("its callback is `function(name, ip, is_success)`, check `is_success`"),
        ..deprecated("luanti_deprecated_register_on_auth_fail", "register_on_auth_fail", CORE, "use `core.register_on_authplayer`")
    },
    Deprecated {
        replacement: Some(Replacement::Called("settings:get_pos")),
        since: Some(Version(5, 11)),
        ..deprecated("luanti_deprecated_setting_get_pos", "setting_get_pos", CORE, "use `core.settings:get_pos(name)`")
    },
    Deprecated {
        note: Some("try: core.get_value_noise({ seed = seeddiff, octaves = octaves, persistence = persistence, spread = { x = spread, y = spread, z = spread } })"),
        ..deprecated(
            "luanti_legacy_get_value_noise",
            "get_value_noise",
            Kind::Function { namespace: Namespace::Core, args: Args::MoreThan(1) },
            "pass a noiseparams table",
        )
    },
    Deprecated {
        note: Some("pass it a noiseparams table, positional arguments are deprecated too"),
        replacement: Some(Replacement::Rename("get_value_noise")),
        since: Some(Version(5, 12)),
        ..deprecated("luanti_deprecated_get_perlin", "get_perlin", CORE, "renamed to `core.get_value_noise`")
    },
    deprecated("luanti_deprecated_get_mapgen_params", "get_mapgen_params", CORE, "use `core.get_mapgen_setting(name)`"),
    deprecated(
        "luanti_deprecated_set_mapgen_params",
        "set_mapgen_params",
        CORE,
        "use `core.set_mapgen_setting(name, value, override)`",
    ),
    Deprecated {
        replacement: Some(Replacement::Rename("get_item_group")),
        ..deprecated("luanti_deprecated_get_node_group", "get_node_group", CORE, "use `core.get_item_group(name, group)`")
    },
    deprecated("luanti_deprecated_get_entity_name", "get_entity_name", METHOD, "use `obj:get_luaentity().name`"),
    Deprecated {
        replacement: Some(Replacement::Rename("get_velocity")),
        since: Some(Version(5, 4)),
        ..deprecated("luanti_deprecated_get_player_velocity", "get_player_velocity", METHOD, "use `player:get_velocity()`")
    },
    Deprecated {
        replacement: Some(Replacement::Rename("add_velocity")),
        since: Some(Version(5, 4)),
        ..deprecated("luanti_deprecated_add_player_velocity", "add_player_velocity", METHOD, "use `player:add_velocity(vel)`")
    },
    Deprecated {
        note: Some("`get_look_pitch` is inverted: it's positive looking up, `get_look_vertical` is positive looking down"),
        ..deprecated("luanti_deprecated_get_look_pitch", "get_look_pitch", METHOD, "use `player:get_look_vertical()`")
    },
    Deprecated {
        note: Some("`get_look_yaw` is offset by pi/2 from `get_look_horizontal`"),
        ..deprecated("luanti_deprecated_get_look_yaw", "get_look_yaw", METHOD, "use `player:get_look_horizontal()`")
    },
    Deprecated {
        replacement: Some(Replacement::Rename("set_look_vertical")),
        ..deprecated("luanti_deprecated_set_look_pitch", "set_look_pitch", METHOD, "use `player:set_look_vertical(radians)`")
    },
    Deprecated {
        replacement: Some(Replacement::Rename("set_look_horizontal")),
        ..deprecated("luanti_deprecated_set_look_yaw", "set_look_yaw", METHOD, "use `player:set_look_horizontal(radians)`")
    },
    object_alias("getpos", "use `obj:get_pos()`", "get_pos"),
    object_alias("setpos", "use `obj:set_pos(pos)`", "set_pos"),
    object_alias("moveto", "use `obj:move_to(pos)`", "move_to"),
    object_alias("getvelocity", "use `obj:get_velocity()`", "get_velocity"),
    object_alias("setvelocity", "use `obj:set_velocity(vel)`", "set_velocity"),
    object_alias("getacceleration", "use `obj:get_acceleration()`", "get_acceleration"),
    object_alias("setacceleration", "use `obj:set_acceleration(acc)`", "set_acceleration"),
    object_alias("getyaw", "use `obj:get_yaw()`", "get_yaw"),
    object_alias("setyaw", "use `obj:set_yaw(radians)`", "set_yaw"),
    object_alias("settexturemod", "use `obj:set_texture_mod(mod)`", "set_texture_mod"),
    object_alias("setsprite", "use `obj:set_sprite(...)`", "set_sprite"),
    Deprecated {
        note: Some("try: player:get_meta():set_string(key, value)"),
        since: Some(Version(5, 0)),
        ..deprecated("luanti_deprecated_player_attribute", "set_attribute", METHOD, "use the player's meta")
    },
    Deprecated {
        note: Some("try: player:get_meta():get_string(key), which returns \"\" rather than nil for a missing key"),
        since: Some(Version(5, 0)),
        ..deprecated("luanti_deprecated_player_attribute", "get_attribute", METHOD, "use the player's meta")
    },
    Deprecated {
        note: Some("try: stack:get_meta():get_string(\"\"), or better, keep each value under its own key"),
        ..deprecated("luanti_deprecated_itemstack_metadata", "get_metadata", METHOD, "use `stack:get_meta()`")
    },
    Deprecated {
        note: Some("try: stack:get_meta():set_string(\"\", value), or better, keep each value under its own key"),
        ..deprecated("luanti_deprecated_itemstack_metadata", "set_metadata", METHOD, "use `stack:get_meta()`")
    },
    setting("setting_get", "use `core.settings:get(name)`", "settings:get"),
    setting("setting_set", "use `core.settings:set(name, value)`", "settings:set"),
    setting("setting_getbool", "use `core.settings:get_bool(name)`", "settings:get_bool"),
    setting("setting_setbool", "use `core.settings:set_bool(name, value)`", "settings:set_bool"),
    setting("setting_save", "use `core.settings:write()`", "settings:write"),
    deprecated(
        "luanti_legacy_particle_arguments",
        "add_particle",
        Kind::Function { namespace: Namespace::Core, args: Args::MoreThan(1) },
        "pass a particle definition table",
    ),
    deprecated(
        "luanti_legacy_particle_arguments",
        "add_particlespawner",
        Kind::Function { namespace: Namespace::Core, args: Args::MoreThan(1) },
        "pass a particle spawner definition table",
    ),
    Deprecated {
        note: Some("`set_sun`, `set_moon`, `set_stars` and `set_clouds` cover what the sky parameters don't"),
        since: Some(Version(5, 2)),
        ..deprecated("luanti_legacy_set_sky", "set_sky", Kind::Method { args: Args::MoreThan(1) }, "pass a sky parameters table")
    },
    Deprecated {
        note: Some("`get_sky(true)` returns a table like the one `set_sky` takes"),
        since: Some(Version(5, 6)),
        ..deprecated("luanti_deprecated_get_sky", "get_sky", Kind::Method { args: Args::Exactly(0) }, "use `player:get_sky(true)`")
    },
    Deprecated {
        note: Some("try: player:get_sky(true).sky_color"),
        since: Some(Version(5, 6)),
        ..deprecated("luanti_deprecated_get_sky", "get_sky_color", METHOD, "use `player:get_sky(true)`")
    },
    Deprecated {
        note: Some("try: obj:set_bone_override(bone, { position = { vec = position, absolute = true }, rotation = { vec = rotation:apply(math.rad), absolute = true } })"),
        since: Some(Version(5, 9)),
        ..deprecated("luanti_deprecated_bone_position", "set_bone_position", METHOD, "use `obj:set_bone_override(bone, override)`")
    },
    Deprecated {
        note: Some("`get_bone_override(bone)` returns the rotation in radians, `get_bone_position` returned degrees"),
        since: Some(Version(5, 9)),
        ..deprecated("luanti_deprecated_bone_position", "get_bone_position", METHOD, "use `obj:get_bone_override(bone)`")
    },
    Deprecated {
        replacement: Some(Replacement::Rename("get_value_noise_map")),
        since: Some(Version(5, 12)),
        ..deprecated("luanti_deprecated_perlin_noise", "get_perlin_map", CORE, "renamed to `core.get_value_noise_map`")
    },
    Deprecated {
        replacement: Some(Replacement::Rename("ValueNoise")),
        since: Some(Version(5, 12)),
        ..deprecated("luanti_deprecated_perlin_noise", "PerlinNoise", Kind::Global, "renamed to `ValueNoise`")
    },
    Deprecated {
        replacement: Some(Replacement::Rename("ValueNoiseMap")),
        since: Some(Version(5, 12)),
        ..deprecated("luanti_deprecated_perlin_noise", "PerlinNoiseMap", Kind::Global, "renamed to `ValueNoiseMap`")
    },
    Deprecated {
        replacement: Some(Replacement::Rename("zero")),
        since: Some(Version(5, 5)),
        ..deprecated(
            "luanti_deprecated_vector_new",
            "new",
            Kind::Function { namespace: Namespace::Vector, args: Args::Exactly(0) },
            "use `vector.zero()`",
        )
    },
    Deprecated {
        note: Some("not fixed automatically, as `vector.copy(nil)` errors where `vector.new(nil)` returned a zero vector"),
        since: Some(Version(5, 5)),
        ..deprecated(
            "luanti_deprecated_vector_new",
            "new",
            Kind::Function { namespace: Namespace::Vector, args: Args::Exactly(1) },
            "use `vector.copy(v)`",
        )
    },
    Deprecated {
        replacement: Some(Replacement::Rename("core.check_for_falling")),
        removed: Some(Version(5, 0)),
        severity: Severity::Error,
        ..deprecated("luanti_removed_nodeupdate", "nodeupdate", Kind::Global, "use `core.check_for_falling(pos)`")
    },
    Deprecated {
        replacement: Some(Replacement::Rename("core.check_single_for_falling")),
        removed: Some(Version(5, 0)),
        severity: Severity::Error,
        ..deprecated(
            "luanti_removed_nodeupdate",
            "nodeupdate_single",
            Kind::Global,
            "use `core.check_single_for_falling(pos)`",
        )
    },
];

/// a lint for every group of deprecated functions, with severities from `config`
pub fn rules(config: &mut CheckerConfig<toml::Value>) -> Result<Vec<Box<dyn Rule>>, String> {
    DEPRECATED
        .chunk_by(|a, b| a.lint == b.lint)
        .map(|group| {
            let lint = group[0].lint;
            if config.config.remove(lint).is_some() {
                return Err(format!("[linter.config] {lint}: takes no options"));
            }
            let severity = config.lints.get(lint).map_or(group[0].severity, |v| v.to_severity());
            Ok(Box::new(DeprecatedRule { group, severity }) as Box<dyn Rule>)
        })
        .collect()
}

struct DeprecatedRule {
    group: &'static [Deprecated],
    severity: Severity,
}

impl Rule for DeprecatedRule {
    fn name(&self) -> &'static str {
        self.group[0].lint
    }

    fn severity(&self) -> Severity {
        self.severity
    }

    fn pass(&self, ast: &ast::Ast, _: &Context, ast_context: &AstContext, owner: Option<&ModInfo>) -> Vec<Found> {
        let min_version = owner.and_then(|owner| owner.min_version);
        let defined = defined_names(ast);
        let mut found = Vec::new();
        for deprecated in self.group {
            if let (Some(since), Some(min_version)) = (deprecated.since, min_version)
                && min_version < since
            {
                continue;
            }
            if matches!(deprecated.kind, Kind::Method { .. }) && defined.contains(deprecated.function) {
                continue;
            }
            let mut visitor = DeprecatedVisitor { deprecated, ast_context, min_version, found: Vec::new() };
            visitor.visit_ast(ast);
            found.extend(visitor.found);
        }
        found.sort_by_key(|f| f.diagnostic.primary_label.range);
        found
    }
}

struct DeprecatedVisitor<'a> {
    deprecated: &'static Deprecated,
    ast_context: &'a AstContext,
    min_version: Option<Version>,
    found: Vec<Found>,
}

impl DeprecatedVisitor<'_> {
    fn check(&mut self, prefix: &Prefix, suffixes: &[&Suffix]) {
        match self.deprecated.kind {
            Kind::Function { namespace, args } => self.check_function(prefix, suffixes, namespace, args),
            Kind::Method { args } => self.check_methods(suffixes, args),
            Kind::Global => self.check_global(prefix),
        }
    }

    fn can_replace(&self) -> bool {
        self.deprecated.since.is_none_or(|since| self.min_version >= Some(since))
    }

    fn header(&self, shown: &str, args: Args) -> String {
        let status = match self.deprecated.removed {
            Some(version) => format!("was removed in {version}"),
            None => "is deprecated".to_owned(),
        };
        match args {
            Args::Any => format!("`{shown}` {status}"),
            Args::MoreThan(_) => format!("`{shown}` with positional arguments {status}"),
            Args::Exactly(0) => format!("`{shown}()` with no arguments {status}"),
            Args::Exactly(1) => format!("`{shown}` with one argument {status}"),
            Args::Exactly(n) => format!("`{shown}` with {n} arguments {status}"),
        }
    }

    /// `core.name`, called or not
    fn check_function(&mut self, prefix: &Prefix, suffixes: &[&Suffix], namespace: Namespace, args: Args) {
        let deprecated = self.deprecated;
        let Prefix::Name(table) = prefix else { return };
        let [Suffix::Index(Index::Dot { name, .. }), rest @ ..] = suffixes else { return };
        if name.token().to_string() != deprecated.function {
            return;
        }
        if !matches!(args, Args::Any) {
            let Some(Suffix::Call(Call::AnonymousCall(call_args))) = rest.first() else { return };
            if !args.matches(argument_count(call_args)) {
                return;
            }
        }
        let table = match namespace {
            Namespace::Core => match super::luanti_namespace(table, self.ast_context) {
                Some(table) => table,
                None => return,
            },
            Namespace::Vector => {
                if table.token().to_string() != "vector" || !super::is_global(table, self.ast_context) {
                    return;
                }
                "vector".to_owned()
            }
        };

        let start = prefix.start_position().map_or(0, |p| p.bytes());
        let end = suffixes[0].end_position().map_or(start, |p| p.bytes());
        let message = format!("{}, {}", self.header(&format!("{table}.{}", deprecated.function), args), deprecated.message);
        let fix = match deprecated.replacement.as_ref().filter(|_| self.can_replace()) {
            Some(Replacement::Rename(to)) => Some(Edit { range: super::byte_range(name), text: (*to).to_owned() }),
            Some(Replacement::Called(to)) if matches!(rest.first(), Some(Suffix::Call(Call::AnonymousCall(_)))) => {
                Some(Edit { range: super::byte_range(suffixes[0]), text: format!(".{to}") })
            }
            _ => None,
        };
        self.push(message, Label::new((start, end)), fix);
    }

    /// `obj:name()` anywhere in a chain
    fn check_methods(&mut self, suffixes: &[&Suffix], args: Args) {
        for suffix in suffixes {
            let Suffix::Call(Call::MethodCall(call)) = suffix else { continue };
            if call.name().token().to_string() != self.deprecated.function || !args.matches(argument_count(call.args())) {
                continue;
            }
            let message = format!("{}, {}", self.header(self.deprecated.function, args), self.deprecated.message);
            let fix = match self.deprecated.replacement.as_ref().filter(|_| self.can_replace()) {
                Some(Replacement::Rename(to)) => Some(Edit { range: super::byte_range(call.name()), text: (*to).to_owned() }),
                _ => None,
            };
            self.push(message, Label::from_node(call.name(), None), fix);
        }
    }

    /// `name`, where `name` is the global, called or not
    fn check_global(&mut self, prefix: &Prefix) {
        let Prefix::Name(name) = prefix else { return };
        self.check_global_name(name);
    }

    fn check_global_name(&mut self, name: &full_moon::tokenizer::TokenReference) {
        if name.token().to_string() != self.deprecated.function || !super::is_global(name, self.ast_context) {
            return;
        }
        let message = format!("{}, {}", self.header(self.deprecated.function, Args::Any), self.deprecated.message);
        let fix = match self.deprecated.replacement.as_ref().filter(|_| self.can_replace()) {
            Some(Replacement::Rename(to)) => Some(Edit { range: super::byte_range(name), text: (*to).to_owned() }),
            _ => None,
        };
        self.push(message, Label::from_node(name, None), fix);
    }

    fn push(&mut self, message: String, label: Label, fix: Option<Edit>) {
        let mut notes: Vec<String> = self.deprecated.note.map(str::to_owned).into_iter().collect();
        // with no `min_version` the mod might support older engines, say how to show it doesn't
        if let (Some(since), None) = (self.deprecated.since, self.min_version) {
            notes.push(format!(
                "the replacement needs {since} or later, set `min_minetest_version = {since}` in the mod's conf to fix this with `flint lint --write`"
            ));
        }
        let diagnostic = Diagnostic::new_complete(self.deprecated.lint, message, label, notes, Vec::new());
        self.found.push(Found { diagnostic, fix: fix.map(|edit| vec![edit]) });
    }
}

impl Visitor for DeprecatedVisitor<'_> {
    fn visit_function_call(&mut self, call: &ast::FunctionCall) {
        self.check(call.prefix(), &call.suffixes().collect::<Vec<_>>());
    }

    fn visit_var_expression(&mut self, var: &ast::VarExpression) {
        // methods can't be referenced without calling them
        if let Kind::Function { args: Args::Any, .. } | Kind::Global = self.deprecated.kind {
            self.check(var.prefix(), &var.suffixes().collect::<Vec<_>>());
        }
    }

    fn visit_expression(&mut self, expression: &Expression) {
        if let (Kind::Global, Expression::Var(Var::Name(name))) = (&self.deprecated.kind, expression) {
            self.check_global_name(name);
        }
    }
}

fn argument_count(args: &FunctionArgs) -> usize {
    match args {
        FunctionArgs::Parentheses { arguments, .. } => arguments.len(),
        _ => 1,
    }
}

fn defined_names(ast: &ast::Ast) -> HashSet<String> {
    #[derive(Default)]
    struct Names(HashSet<String>);

    impl Visitor for Names {
        fn visit_function_declaration(&mut self, declaration: &ast::FunctionDeclaration) {
            let name = declaration.name();
            let last = name.method_name().or_else(|| name.names().iter().last());
            self.0.extend(last.map(|n| n.token().to_string()));
        }

        fn visit_assignment(&mut self, assignment: &ast::Assignment) {
            for var in assignment.variables() {
                if let Var::Expression(var) = var
                    && let Some(Suffix::Index(Index::Dot { name, .. })) = var.suffixes().last()
                {
                    self.0.insert(name.token().to_string());
                }
            }
        }

        fn visit_field(&mut self, field: &Field) {
            if let Field::NameKey { key, value, .. } = field
                && matches!(**value, Expression::Function(_) | Expression::Var(_))
            {
                self.0.insert(key.token().to_string());
            }
        }
    }

    let mut names = Names::default();
    names.visit_ast(ast);
    names.0
}

#[cfg(test)]
mod tests {
    use super::DEPRECATED;
    use selene_lib::lints::{AstContext, Context, Severity};
    use selene_lib::standard_library::StandardLibrary;
    use selene_lib::{CheckerConfig, LintVariation};

    /// the lint and labelled code of each diagnostic for `code`, from every deprecated function lint
    fn lint(code: &str) -> Vec<(&'static str, String)> {
        let ast = crate::lint::parse(code).unwrap();
        let context = Context {
            standard_library: StandardLibrary::from_name("lua51").unwrap(),
            user_set_standard_library: None,
        };
        let ast_context = AstContext::from_ast(&ast);
        let mut diagnostics: Vec<_> = super::rules(&mut CheckerConfig::default())
            .unwrap()
            .iter()
            .flat_map(|rule| rule.pass(&ast, &context, &ast_context, None))
            .map(|f| f.diagnostic)
            .collect();
        diagnostics.sort_by_key(|d| d.primary_label.range);
        diagnostics
            .into_iter()
            .map(|d| {
                let (start, end) = d.primary_label.range;
                (d.code, code[start as usize..end as usize].to_owned())
            })
            .collect()
    }

    #[test]
    fn entries_sharing_a_lint_are_together() {
        let groups: Vec<_> = DEPRECATED.chunk_by(|a, b| a.lint == b.lint).map(|g| g[0].lint).collect();
        let mut unique = groups.clone();
        unique.sort();
        unique.dedup();
        assert_eq!(unique.len(), groups.len());
        for group in DEPRECATED.chunk_by(|a, b| a.lint == b.lint) {
            assert!(group.iter().all(|d| d.severity == group[0].severity), "{}", group[0].lint);
        }
    }

    #[test]
    fn severity_is_configurable() {
        let mut config = CheckerConfig::<toml::Value>::default();
        config.lints.insert("luanti_deprecated_get_perlin".to_owned(), LintVariation::Deny);
        config.lints.insert("luanti_removed_nodeupdate".to_owned(), LintVariation::Warn);
        let rules = super::rules(&mut config).unwrap();
        for rule in rules {
            let expected = if rule.name() == "luanti_deprecated_get_perlin" { Severity::Error } else { Severity::Warning };
            assert_eq!(rule.severity(), expected, "{}", rule.name());
        }
        let defaults = super::rules(&mut CheckerConfig::default()).unwrap();
        let nodeupdate = defaults.iter().find(|r| r.name() == "luanti_removed_nodeupdate").unwrap();
        assert_eq!(nodeupdate.severity(), Severity::Error);
    }

    #[test]
    fn object_aliases_are_flagged() {
        let code = "o:setpos(o:getpos())\no:moveto(p)\no:setvelocity(o:getvelocity())\no:setacceleration(o:getacceleration())\no:setyaw(o:getyaw())\no:settexturemod(t)\no:setsprite(p)";
        let found = lint(code);
        assert_eq!(found.len(), 11);
        assert!(found.iter().all(|(lint, _)| *lint == "luanti_deprecated_object_alias"), "{found:?}");
    }

    #[test]
    fn methods_the_file_defines_are_fine() {
        assert!(lint("function mob:getpos() return self.pos end\nprint(mob:getpos())").is_empty());
        assert!(lint("local t = { setpos = function() end }\nt:setpos(1)").is_empty());
        assert!(lint("obj.get_metadata = f\nprint(obj:get_metadata())").is_empty());
        assert_eq!(lint("function mob.other() end\no:setpos(p)").len(), 1);
    }

    #[test]
    fn grouped_methods_are_flagged() {
        assert_eq!(
            lint("p:set_attribute(\"a\", p:get_attribute(\"b\"))"),
            [
                ("luanti_deprecated_player_attribute", "set_attribute".to_owned()),
                ("luanti_deprecated_player_attribute", "get_attribute".to_owned())
            ]
        );
        assert_eq!(
            lint("s:set_metadata(s:get_metadata())"),
            [
                ("luanti_deprecated_itemstack_metadata", "set_metadata".to_owned()),
                ("luanti_deprecated_itemstack_metadata", "get_metadata".to_owned())
            ]
        );
    }

    #[test]
    fn setting_functions_are_flagged() {
        let found = lint("core.setting_set(\"a\", core.setting_get(\"b\"))\nminetest.setting_setbool(\"c\", core.setting_getbool(\"d\"))\ncore.setting_save()");
        assert_eq!(found.len(), 5);
        assert!(found.iter().all(|(lint, _)| *lint == "luanti_deprecated_setting"), "{found:?}");
        assert!(lint("core.settings:get(\"a\")").is_empty());
    }

    #[test]
    fn positional_arguments_are_flagged() {
        assert_eq!(
            lint("core.add_particle(pos, vel, acc, 1, 2, false, \"a.png\")\ncore.add_particlespawner(1, 2, p1, p2)"),
            [
                ("luanti_legacy_particle_arguments", "core.add_particle".to_owned()),
                ("luanti_legacy_particle_arguments", "core.add_particlespawner".to_owned())
            ]
        );
        assert!(lint("core.add_particle({ pos = p })\ncore.add_particlespawner(def)").is_empty());
        assert_eq!(lint("p:set_sky(color, \"plain\", {})"), [("luanti_legacy_set_sky", "set_sky".to_owned())]);
        assert!(lint("p:set_sky({ type = \"plain\" })\np:set_sky()").is_empty());
    }

    #[test]
    fn vector_new_without_components_is_flagged() {
        assert_eq!(
            lint("print(vector.new(), vector.new(v), vector.new(1, 2, 3), vector.zero())"),
            [
                ("luanti_deprecated_vector_new", "vector.new".to_owned()),
                ("luanti_deprecated_vector_new", "vector.new".to_owned())
            ]
        );
        assert!(lint("local vector = {}\nprint(vector.new())").is_empty());
    }

    #[test]
    fn removed_nodeupdate_is_flagged() {
        assert_eq!(
            lint("nodeupdate(pos)\nnodeupdate_single(pos)"),
            [
                ("luanti_removed_nodeupdate", "nodeupdate".to_owned()),
                ("luanti_removed_nodeupdate", "nodeupdate_single".to_owned())
            ]
        );
        assert_eq!(lint("core.after(1, nodeupdate, pos)"), [("luanti_removed_nodeupdate", "nodeupdate".to_owned())]);
        assert!(lint("local function nodeupdate(p) end\nnodeupdate(pos)").is_empty());
        assert!(lint("core.check_for_falling(pos)").is_empty());
    }

    #[test]
    fn replacements_are_fine() {
        assert!(lint("core.register_on_authplayer(f)").is_empty());
        assert!(lint("core.get_value_noise({ seed = 1 })").is_empty());
        assert!(lint("core.get_value_noise(np)").is_empty());
        assert!(lint("print(player:get_velocity(), player:get_look_vertical())").is_empty());
        assert!(lint("print(other.get_perlin(1, 2, 3, 4), get_node_group(a, b))").is_empty());
    }

    #[test]
    fn core_functions_are_flagged() {
        assert_eq!(
            lint("core.register_on_auth_fail(function() end)"),
            [("luanti_deprecated_register_on_auth_fail", "core.register_on_auth_fail".to_owned())]
        );
        assert_eq!(
            lint("local p = minetest.setting_get_pos(\"static_spawnpoint\")"),
            [("luanti_deprecated_setting_get_pos", "minetest.setting_get_pos".to_owned())]
        );
        assert_eq!(lint("local n = core.get_perlin(np)"), [("luanti_deprecated_get_perlin", "core.get_perlin".to_owned())]);
        assert_eq!(
            lint("core.set_mapgen_params(core.get_mapgen_params())"),
            [
                ("luanti_deprecated_set_mapgen_params", "core.set_mapgen_params".to_owned()),
                ("luanti_deprecated_get_mapgen_params", "core.get_mapgen_params".to_owned())
            ]
        );
        assert_eq!(
            lint("print(core.get_node_group(\"a:b\", \"c\"))"),
            [("luanti_deprecated_get_node_group", "core.get_node_group".to_owned())]
        );
    }

    #[test]
    fn uncalled_function_is_flagged() {
        assert_eq!(
            lint("local get = core.get_node_group"),
            [("luanti_deprecated_get_node_group", "core.get_node_group".to_owned())]
        );
    }

    #[test]
    fn value_noise_positional_arguments_are_flagged() {
        assert_eq!(
            lint("core.get_value_noise(1, 3, 0.5, 100)"),
            [("luanti_legacy_get_value_noise", "core.get_value_noise".to_owned())]
        );
        assert!(lint("local f = core.get_value_noise").is_empty());
    }

    #[test]
    fn methods_are_flagged() {
        assert_eq!(
            lint("print(obj:get_entity_name(), player:get_player_velocity())"),
            [
                ("luanti_deprecated_get_entity_name", "get_entity_name".to_owned()),
                ("luanti_deprecated_get_player_velocity", "get_player_velocity".to_owned())
            ]
        );
        assert_eq!(
            lint("player:add_player_velocity(v)"),
            [("luanti_deprecated_add_player_velocity", "add_player_velocity".to_owned())]
        );
        assert_eq!(
            lint("core.get_player_by_name(n):set_look_pitch(core.get_player_by_name(n):get_look_pitch())"),
            [
                ("luanti_deprecated_set_look_pitch", "set_look_pitch".to_owned()),
                ("luanti_deprecated_get_look_pitch", "get_look_pitch".to_owned())
            ]
        );
        assert_eq!(
            lint("p:set_look_yaw(p:get_look_yaw())"),
            [
                ("luanti_deprecated_set_look_yaw", "set_look_yaw".to_owned()),
                ("luanti_deprecated_get_look_yaw", "get_look_yaw".to_owned())
            ]
        );
    }

    #[test]
    fn sky_and_bone_getters_are_flagged() {
        assert_eq!(
            lint("print(p:get_sky(), p:get_sky_color(), p:get_sky(true))"),
            [
                ("luanti_deprecated_get_sky", "get_sky".to_owned()),
                ("luanti_deprecated_get_sky", "get_sky_color".to_owned())
            ]
        );
        assert_eq!(
            lint("o:set_bone_position(\"Head\", o:get_bone_position(\"Head\"))"),
            [
                ("luanti_deprecated_bone_position", "set_bone_position".to_owned()),
                ("luanti_deprecated_bone_position", "get_bone_position".to_owned())
            ]
        );
        assert!(lint("o:set_bone_override(\"Head\", o:get_bone_override(\"Head\"))").is_empty());
    }

    #[test]
    fn perlin_noise_names_are_flagged() {
        assert_eq!(
            lint("local m = core.get_perlin_map(np, size)
local n = PerlinNoise(np)
local c = PerlinNoiseMap
print(ValueNoise(np))"),
            [
                ("luanti_deprecated_perlin_noise", "core.get_perlin_map".to_owned()),
                ("luanti_deprecated_perlin_noise", "PerlinNoise".to_owned()),
                ("luanti_deprecated_perlin_noise", "PerlinNoiseMap".to_owned())
            ]
        );
        assert!(lint("local PerlinNoise = f
print(PerlinNoise(np))").is_empty());
    }

    #[test]
    fn local_namespace_is_fine() {
        assert!(lint("local core = {}\ncore.get_perlin(np)").is_empty());
    }
}
