//! `luanti_missing_file`: a file loaded from the mod's own folder that doesn't exist, or only exists with different
//! upper and lower case, which only works on windows

use std::collections::HashMap;
use std::fs;
use std::path::{Component, Path};

use full_moon::ast::{self, BinOp, Call, Expression, FunctionArgs, Index, Prefix, Suffix, Var};
use full_moon::node::Node;
use full_moon::visitors::Visitor;
use selene_lib::lints::{AstContext, Context, Diagnostic, Label, Severity};
use selene_lib::CheckerConfig;

use super::{Found, ModInfo, Rule};

pub const NAME: &str = "luanti_missing_file";

const MODPATH: char = '\0';

const MAX_DEPTH: usize = 8;

pub fn rule(config: &mut CheckerConfig<toml::Value>) -> Result<Box<dyn Rule>, String> {
    if config.config.remove(NAME).is_some() {
        return Err(format!("[linter.config] {NAME}: takes no options"));
    }
    let severity = config.lints.get(NAME).map_or(Severity::Error, |v| v.to_severity());
    Ok(Box::new(MissingFileRule { severity }))
}

struct MissingFileRule {
    severity: Severity,
}

impl Rule for MissingFileRule {
    fn name(&self) -> &'static str {
        NAME
    }

    fn severity(&self) -> Severity {
        self.severity
    }

    fn pass(&self, ast: &ast::Ast, _: &Context, ast_context: &AstContext, owner: Option<&ModInfo>) -> Vec<Found> {
        let Some(owner) = owner else { return Vec::new() };
        let mut visitor =
            LoadVisitor { ast_context, loads: Vec::new(), opened: Vec::new(), locals: HashMap::new(), fields: HashMap::new() };
        visitor.visit_ast(ast);
        let resolver = Resolver { visitor: &visitor, owner };
        let opened: Vec<String> = visitor.opened.iter().filter_map(|path| resolver.string(path, 0)).collect();

        let mut found = Vec::new();
        for (function, path) in &visitor.loads {
            let Some(resolved) = resolver.string(path, 0).filter(|p| !opened.contains(p)) else { continue };
            let Some(relative) = resolved.strip_prefix(MODPATH) else { continue };
            let relative = relative.trim_start_matches(['/', '\\']);
            if relative.is_empty() || relative.contains(MODPATH) {
                continue;
            }
            let problem = match lookup(&owner.dir, relative) {
                Lookup::Found => continue,
                Lookup::Missing => format!("`{function}` loads \"{relative}\", which doesn't exist in the mod"),
                Lookup::Case(actual) => format!(
                    "`{function}` loads \"{relative}\", but it's \"{actual}\" on disk, which only works where file names ignore case"
                ),
            };
            let range = super::byte_range(path);
            found.push(Found::from(Diagnostic::new_complete(
                NAME,
                problem,
                Label::new((range.start, range.end)),
                vec!["paths are relative to the mod's folder".to_owned()],
                Vec::new(),
            )));
        }
        found
    }
}

enum Lookup {
    Found,
    Missing,
    Case(String),
}

fn lookup(dir: &Path, relative: &str) -> Lookup {
    let mut current = dir.to_path_buf();
    let mut actual = Vec::new();
    let mut case_differs = false;
    for component in Path::new(&relative.replace('\\', "/")).components() {
        match component {
            Component::CurDir => continue,
            Component::ParentDir => {
                current.pop();
                actual.push("..".to_owned());
                continue;
            }
            Component::Normal(name) => {
                let name = name.to_string_lossy();
                let Ok(entries) = fs::read_dir(&current) else { return Lookup::Missing };
                let names: Vec<String> = entries.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
                let entry = match names.iter().find(|n| **n == name) {
                    Some(n) => n.clone(),
                    None => match names.iter().find(|n| n.eq_ignore_ascii_case(&name)) {
                        Some(n) => {
                            case_differs = true;
                            n.clone()
                        }
                        None => return Lookup::Missing,
                    },
                };
                current.push(&entry);
                actual.push(entry);
            }
            _ => return Lookup::Found,
        }
    }
    if !current.is_file() {
        return Lookup::Missing;
    }
    if case_differs { Lookup::Case(actual.join("/")) } else { Lookup::Found }
}

struct LoadVisitor<'a> {
    ast_context: &'a AstContext,
    loads: Vec<(String, Expression)>,
    opened: Vec<Expression>,
    locals: HashMap<usize, Expression>,
    fields: HashMap<String, Option<Expression>>,
}

impl Visitor for LoadVisitor<'_> {
    fn visit_function_call(&mut self, call: &ast::FunctionCall) {
        let suffixes: Vec<_> = call.suffixes().collect();
        let Prefix::Name(name) = call.prefix() else { return };
        if let [Suffix::Index(Index::Dot { name: function, .. }), Suffix::Call(Call::AnonymousCall(args))] = suffixes.as_slice()
            && name.token().to_string() == "io"
            && function.token().to_string() == "open"
            && let FunctionArgs::Parentheses { arguments, .. } = &**args
            && let Some(path) = arguments.iter().next()
        {
            self.opened.push(path.clone());
            return;
        }
        let (function, args) = match suffixes.as_slice() {
            [Suffix::Call(Call::AnonymousCall(args))] if name.token().to_string() == "dofile" => {
                if !super::is_global(name, self.ast_context) {
                    return;
                }
                ("dofile".to_owned(), args)
            }
            [Suffix::Index(Index::Dot { name: function, .. }), Suffix::Call(Call::AnonymousCall(args))] => {
                let function = function.token().to_string();
                if !matches!(function.as_str(), "register_async_dofile" | "register_mapgen_script") {
                    return;
                }
                let Some(namespace) = super::luanti_namespace(name, self.ast_context) else { return };
                (format!("{namespace}.{function}"), args)
            }
            _ => return,
        };
        if let FunctionArgs::Parentheses { arguments, .. } = &**args
            && let Some(path) = arguments.iter().next()
        {
            self.loads.push((function, path.clone()));
        }
    }

    fn visit_local_assignment(&mut self, assignment: &ast::LocalAssignment) {
        for (name, value) in assignment.names().iter().zip(assignment.expressions().iter()) {
            if let Some(position) = name.start_position() {
                self.locals.insert(position.bytes(), value.clone());
            }
        }
    }

    fn visit_assignment(&mut self, assignment: &ast::Assignment) {
        let values: Vec<_> = assignment.expressions().iter().collect();
        for (i, var) in assignment.variables().iter().enumerate() {
            let Some(path) = field_path(var) else { continue };
            let value = values.get(i).map(|v| (*v).clone());
            self.fields
                .entry(path)
                .and_modify(|existing| *existing = None)
                .or_insert(value);
        }
    }
}

fn field_path(var: &Var) -> Option<String> {
    let Var::Expression(var) = var else { return None };
    let Prefix::Name(table) = var.prefix() else { return None };
    let suffixes: Vec<_> = var.suffixes().collect();
    let [Suffix::Index(Index::Dot { name, .. })] = suffixes.as_slice() else { return None };
    Some(format!("{}.{}", table.token(), name.token()))
}

struct Resolver<'a> {
    visitor: &'a LoadVisitor<'a>,
    owner: &'a ModInfo,
}

impl Resolver<'_> {
    fn string(&self, expression: &Expression, depth: usize) -> Option<String> {
        if depth > MAX_DEPTH {
            return None;
        }
        match expression {
            Expression::String(token) => crate::generate::strings::lua_string(token),
            Expression::Parentheses { expression, .. } => self.string(expression, depth + 1),
            Expression::BinaryOperator { lhs, binop: BinOp::TwoDots(_), rhs } => {
                Some(self.string(lhs, depth + 1)? + &self.string(rhs, depth + 1)?)
            }
            Expression::Var(Var::Name(name)) => {
                let text = name.token().to_string();
                if text == "DIR_DELIM" && super::is_global(name, self.visitor.ast_context) {
                    return Some("/".to_owned());
                }
                self.string(self.local(name)?, depth + 1)
            }
            Expression::Var(var) => {
                let path = field_path(var)?;
                self.string(self.visitor.fields.get(&path)?.as_ref()?, depth + 1)
            }
            Expression::FunctionCall(call) => self.call(call, depth),
            _ => None,
        }
    }

    /// `core.get_modpath(...)` or `core.get_current_modname()`
    fn call(&self, call: &ast::FunctionCall, depth: usize) -> Option<String> {
        let Prefix::Name(namespace) = call.prefix() else { return None };
        super::luanti_namespace(namespace, self.visitor.ast_context)?;
        let suffixes: Vec<_> = call.suffixes().collect();
        let [Suffix::Index(Index::Dot { name, .. }), Suffix::Call(Call::AnonymousCall(args))] = suffixes.as_slice() else {
            return None;
        };
        let arguments: Vec<&Expression> = match &**args {
            FunctionArgs::Parentheses { arguments, .. } => arguments.iter().collect(),
            _ => return None,
        };
        match (name.token().to_string().as_str(), arguments.as_slice()) {
            ("get_current_modname", []) => Some(self.owner.name.clone()),
            ("get_modpath", [modname]) => (self.string(modname, depth + 1)? == self.owner.name).then(|| MODPATH.to_string()),
            _ => None,
        }
    }

    /// the value of the local `name` refers to, if it's never assigned again
    fn local(&self, name: &full_moon::tokenizer::TokenReference) -> Option<&Expression> {
        let scopes = &self.visitor.ast_context.scope_manager;
        let start = name.start_position()?.bytes();
        let variable = &scopes.variables[scopes.reference_at_byte(start)?.resolved?];
        let declared = variable.identifiers.first()?.0;
        let reassigned = variable
            .references
            .iter()
            .map(|&id| &scopes.references[id])
            .any(|reference| reference.identifier.0 != declared && reference.write.is_some());
        if reassigned {
            return None;
        }
        self.visitor.locals.get(&declared)
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;

    use selene_lib::lints::{AstContext, Context};
    use selene_lib::standard_library::StandardLibrary;
    use selene_lib::CheckerConfig;

    use super::super::ModInfo;

    fn mod_with(name: &str, files: &[&str]) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("flint-missing-file-{name}"));
        let _ = fs::remove_dir_all(&dir);
        for path in files {
            let path = dir.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, "").unwrap();
        }
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn lint(dir: &std::path::Path, code: &str) -> Vec<String> {
        let ast = crate::lint::parse(code).unwrap();
        let context = Context { standard_library: StandardLibrary::from_name("lua51").unwrap(), user_set_standard_library: None };
        let ast_context = AstContext::from_ast(&ast);
        let owner = ModInfo { name: "mymod".to_owned(), dir: dir.to_path_buf(), ..ModInfo::default() };
        super::rule(&mut CheckerConfig::default())
            .unwrap()
            .pass(&ast, &context, &ast_context, Some(&owner))
            .into_iter()
            .map(|f| f.diagnostic.message)
            .collect()
    }

    #[test]
    fn existing_files_are_fine() {
        let dir = mod_with("existing", &["init.lua", "src/items.lua", "mapgen.lua"]);
        let code = r#"
            local modpath = core.get_modpath(core.get_current_modname())
            dofile(modpath .. "/src/items.lua")
            dofile(core.get_modpath("mymod") .. DIR_DELIM .. "src" .. DIR_DELIM .. "items.lua")
            core.register_mapgen_script(modpath .. "/mapgen.lua")
            dofile(core.get_modpath("other") .. "/nope.lua")
            dofile(path .. "/nope.lua")
            dofile(modpath .. "/" .. name .. ".lua")
        "#;
        assert_eq!(lint(&dir, code), Vec::<String>::new());
    }

    #[test]
    fn missing_files_are_flagged() {
        let dir = mod_with("missing", &["init.lua"]);
        let code = r#"
            local name = minetest.get_current_modname()
            local mp = minetest.get_modpath(name)
            dofile(mp .. "/src/items.lua")
            mymod = {}
            mymod.path = core.get_modpath("mymod")
            core.register_async_dofile(mymod.path .. "/async.lua")
        "#;
        assert_eq!(
            lint(&dir, code),
            [
                "`dofile` loads \"src/items.lua\", which doesn't exist in the mod",
                "`core.register_async_dofile` loads \"async.lua\", which doesn't exist in the mod",
            ]
        );
    }

    #[test]
    fn case_differences_are_flagged() {
        let dir = mod_with("case", &["init.lua", "Src/Items.lua"]);
        assert_eq!(
            lint(&dir, "dofile(core.get_modpath(\"mymod\") .. \"/src/items.lua\")"),
            ["`dofile` loads \"src/items.lua\", but it's \"Src/Items.lua\" on disk, which only works where file names ignore case"]
        );
    }

    #[test]
    fn paths_checked_with_io_open_are_skipped() {
        let dir = mod_with("io-open", &["init.lua"]);
        let code = "local mp = core.get_modpath(\"mymod\")
local f = io.open(mp .. \"/opt.conf\")
if f then f:close() dofile(mp .. \"/opt.conf\") end
dofile(mp .. \"/other.lua\")";
        assert_eq!(lint(&dir, code), ["`dofile` loads \"other.lua\", which doesn't exist in the mod"]);
    }

    #[test]
    fn reassigned_paths_are_skipped() {
        let dir = mod_with("reassigned", &["init.lua"]);
        let code = "local mp = core.get_modpath(\"mymod\")\nmp = other\ndofile(mp .. \"/a.lua\")\nlocal function dofile() end";
        assert_eq!(lint(&dir, code), Vec::<String>::new());
        let code = "local t = {}\nt.p = core.get_modpath(\"mymod\")\nt.p = x\ndofile(t.p .. \"/a.lua\")";
        assert_eq!(lint(&dir, code), Vec::<String>::new());
    }
}
