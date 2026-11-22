//! `luanti_unclosed_voxelmanip`: a VoxelManip made in a local that's never `:close()`d.
//!
//! only checks whether `close()` is called anywhere, not on every location. a VoxelManip that escapes the local, by being
//! passed, returned, stored or reassigned, is skipped since something else may close it.

use std::collections::HashMap;

use full_moon::ast::{self, Call, Expression, Index, Prefix, Suffix};
use full_moon::node::Node;
use full_moon::tokenizer::TokenReference;
use full_moon::visitors::Visitor;
use selene_lib::lints::{AstContext, Context, Diagnostic, Label, Severity};
use selene_lib::CheckerConfig;

use super::{Found, ModInfo, Rule, Version};

pub const NAME: &str = "luanti_unclosed_voxelmanip";

const SINCE: Version = Version(5, 13);

pub fn rule(config: &mut CheckerConfig<toml::Value>) -> Result<Box<dyn Rule>, String> {
    if config.config.remove(NAME).is_some() {
        return Err(format!("[linter.config] {NAME}: takes no options"));
    }
    let severity = config.lints.get(NAME).map_or(Severity::Warning, |v| v.to_severity());
    Ok(Box::new(UnclosedVoxelManipRule { severity }))
}

struct UnclosedVoxelManipRule {
    severity: Severity,
}

impl Rule for UnclosedVoxelManipRule {
    fn name(&self) -> &'static str {
        NAME
    }

    fn severity(&self) -> Severity {
        self.severity
    }

    fn pass(&self, ast: &ast::Ast, _: &Context, ast_context: &AstContext, owner: Option<&ModInfo>) -> Vec<Found> {
        let min_version = owner.and_then(|owner| owner.min_version);
        if min_version.is_some_and(|version| version < SINCE) {
            return Vec::new();
        }
        unclosed(ast, ast_context)
            .into_iter()
            .map(|(name, range)| {
                let mut notes = vec![
                    "the garbage collector doesn't see the memory behind a VoxelManip, call `close()` once done with it"
                        .to_owned(),
                    format!("try: {name}:close()"),
                ];
                if min_version.is_none() {
                    notes.push(format!(
                        "`close()` needs {SINCE} or later, set `min_minetest_version = {SINCE}` in the mod's conf if it doesn't support older engines"
                    ));
                }
                Found::from(Diagnostic::new_complete(
                    NAME,
                    format!("VoxelManip `{name}` is never closed"),
                    Label::new(range),
                    notes,
                    Vec::new(),
                ))
            })
            .collect()
    }
}

fn unclosed(ast: &ast::Ast, ast_context: &AstContext) -> Vec<(String, (usize, usize))> {
    let mut visitor = VoxelManipVisitor { ast_context, created: Vec::new(), method_calls: HashMap::new() };
    visitor.visit_ast(ast);

    let scopes = &ast_context.scope_manager;
    visitor
        .created
        .into_iter()
        .filter(|(_, (declared, _))| {
            let Some(variable) = scopes.reference_at_byte(*declared).and_then(|r| r.resolved) else { return false };
            let mut closed = false;
            for &id in &scopes.variables[variable].references {
                let reference = &scopes.references[id];
                if reference.identifier.0 == *declared {
                    continue;
                }
                if reference.write.is_some() {
                    return false;
                }
                match visitor.method_calls.get(&reference.identifier.0) {
                    Some(is_close) => closed |= is_close,
                    None => return false,
                }
            }
            !closed
        })
        .collect()
}

struct VoxelManipVisitor<'a> {
    ast_context: &'a AstContext,
    created: Vec<(String, (usize, usize))>,
    method_calls: HashMap<usize, bool>,
}

impl VoxelManipVisitor<'_> {
    /// `core.get_voxel_manip(...)` or `VoxelManip(...)` only. the mapgen VoxelManip is the core engine, so skip it
    fn is_new_voxelmanip(&self, expression: &Expression) -> bool {
        let call = match expression {
            Expression::Parentheses { expression, .. } => return self.is_new_voxelmanip(expression),
            Expression::FunctionCall(call) => call,
            _ => return false,
        };
        let Prefix::Name(name) = call.prefix() else { return false };
        match call.suffixes().collect::<Vec<_>>().as_slice() {
            [Suffix::Call(Call::AnonymousCall(_))] => {
                name.token().to_string() == "VoxelManip" && super::is_global(name, self.ast_context)
            }
            [Suffix::Index(Index::Dot { name: function, .. }), Suffix::Call(Call::AnonymousCall(_))] => {
                function.token().to_string() == "get_voxel_manip"
                    && super::luanti_namespace(name, self.ast_context).is_some()
            }
            _ => false,
        }
    }
}

impl Visitor for VoxelManipVisitor<'_> {
    fn visit_local_assignment(&mut self, local: &ast::LocalAssignment) {
        for (name, expression) in local.names().iter().zip(local.expressions().iter()) {
            if self.is_new_voxelmanip(expression) {
                self.created.push((name.token().to_string(), token_range(name)));
            }
        }
    }

    fn visit_function_call(&mut self, call: &ast::FunctionCall) {
        let Prefix::Name(name) = call.prefix() else { return };
        if let Some(Suffix::Call(Call::MethodCall(method))) = call.suffixes().next() {
            self.method_calls.insert(token_range(name).0, method.name().token().to_string() == "close");
        }
    }
}

fn token_range(token: &TokenReference) -> (usize, usize) {
    let start = token.start_position().map_or(0, |p| p.bytes());
    (start, token.end_position().map_or(start, |p| p.bytes()))
}

#[cfg(test)]
mod tests {
    use super::super::{ModInfo, Version};
    use super::NAME;
    use selene_lib::lints::{AstContext, Context, Diagnostic};
    use selene_lib::standard_library::StandardLibrary;
    use selene_lib::CheckerConfig;

    fn diagnostics(code: &str, min_version: Option<Version>) -> Vec<Diagnostic> {
        let ast = crate::lint::parse(code).unwrap();
        let context = Context {
            standard_library: StandardLibrary::from_name("lua51").unwrap(),
            user_set_standard_library: None,
        };
        let owner = ModInfo { name: "mymod".to_owned(), min_version, ..ModInfo::default() };
        super::rule(&mut CheckerConfig::default())
            .unwrap()
            .pass(&ast, &context, &AstContext::from_ast(&ast), Some(&owner))
            .into_iter()
            .map(|f| f.diagnostic)
            .inspect(|d| assert_eq!(d.code, NAME))
            .collect()
    }

    fn lint(code: &str) -> Vec<String> {
        diagnostics(code, Some(Version(5, 13)))
            .into_iter()
            .map(|d| {
                let (start, end) = d.primary_label.range;
                code[start as usize..end as usize].to_owned()
            })
            .collect()
    }

    #[test]
    fn unclosed_is_flagged() {
        assert_eq!(lint("local vm = core.get_voxel_manip(p1, p2)\nvm:read_from_map(p1, p2)"), ["vm"]);
        assert_eq!(lint("local vm = minetest.get_voxel_manip()\nlocal d = vm:get_data()"), ["vm"]);
        assert_eq!(lint("local manip = VoxelManip()\nmanip:write_to_map()"), ["manip"]);
        assert_eq!(lint("local vm = (core.get_voxel_manip())"), ["vm"]);
        assert_eq!(lint("local a, vm = 1, core.get_voxel_manip()\nvm:get_data()"), ["vm"]);
        assert_eq!(lint("local function f()\n\tlocal vm = core.get_voxel_manip()\n\tvm:get_data()\nend"), ["vm"]);
    }

    #[test]
    fn closed_is_fine() {
        assert!(lint("local vm = core.get_voxel_manip()\nvm:read_from_map(a, b)\nvm:close()").is_empty());
        assert!(lint("local vm = VoxelManip()\nif x then vm:close() end").is_empty());
        assert!(lint("local vm = core.get_voxel_manip()\ncore.after(1, function() vm:close() end)").is_empty());
    }

    #[test]
    fn escaping_is_skipped() {
        assert!(lint("local vm = core.get_voxel_manip()\nreturn vm").is_empty());
        assert!(lint("local vm = core.get_voxel_manip()\nuse(vm)").is_empty());
        assert!(lint("local vm = core.get_voxel_manip()\nt.vm = vm").is_empty());
        assert!(lint("local vm = core.get_voxel_manip()\nlocal t = { vm }").is_empty());
        assert!(lint("local vm = core.get_voxel_manip()\nvm = nil").is_empty());
        assert!(lint("local vm = core.get_voxel_manip()\nvm.close(vm)").is_empty());
    }

    #[test]
    fn others_are_ignored() {
        assert!(lint("local vm, emin, emax = core.get_mapgen_object('voxelmanip')\nvm:get_data()").is_empty());
        assert!(lint("local core = {}\nlocal vm = core.get_voxel_manip()").is_empty());
        assert!(lint("local VoxelManip = f\nlocal vm = VoxelManip()").is_empty());
        assert!(lint("vm = core.get_voxel_manip()\nvm:get_data()").is_empty());
        assert!(lint("core.get_voxel_manip():read_from_map(a, b)").is_empty());
    }

    #[test]
    fn shadowed_locals_are_separate() {
        assert_eq!(
            lint("local vm = core.get_voxel_manip()\ndo local vm = VoxelManip() vm:close() end\nvm:get_data()"),
            ["vm"]
        );
    }

    #[test]
    fn min_version_is_respected() {
        let code = "local vm = core.get_voxel_manip()";
        assert!(diagnostics(code, Some(Version(5, 12))).is_empty());
        assert_eq!(diagnostics(code, Some(Version(5, 13)))[0].notes.len(), 2);
        let unset = diagnostics(code, None);
        assert!(unset[0].notes.last().unwrap().contains("min_minetest_version = 5.13"));
    }
}
