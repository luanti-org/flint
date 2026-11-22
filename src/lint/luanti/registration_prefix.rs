//! `luanti_registration_prefix`: an item, entity or LBM name the engine refuses, as it doesn't start with the mod's name
//! and `:`, or a leading `:` to skip that, or has characters other than letters, digits and `_` after the prefix.

use full_moon::ast::{self, Call, Expression, Field, FunctionArgs, Index, Prefix, Suffix};
use full_moon::tokenizer::TokenReference;
use full_moon::visitors::Visitor;
use selene_lib::lints::{AstContext, Context, Diagnostic, Label, Severity};
use selene_lib::CheckerConfig;

use super::{Found, ModInfo, Rule};

pub const NAME: &str = "luanti_registration_prefix";

const NAMED: &[&str] = &["register_node", "register_craftitem", "register_tool", "register_item", "register_entity"];

pub fn rule(config: &mut CheckerConfig<toml::Value>) -> Result<Box<dyn Rule>, String> {
    if config.config.remove(NAME).is_some() {
        return Err(format!("[linter.config] {NAME}: takes no options"));
    }
    let severity = config.lints.get(NAME).map_or(Severity::Error, |v| v.to_severity());
    Ok(Box::new(RegistrationPrefixRule { severity }))
}

struct RegistrationPrefixRule {
    severity: Severity,
}

impl Rule for RegistrationPrefixRule {
    fn name(&self) -> &'static str {
        NAME
    }

    fn severity(&self) -> Severity {
        self.severity
    }

    fn pass(&self, ast: &ast::Ast, _: &Context, ast_context: &AstContext, owner: Option<&ModInfo>) -> Vec<Found> {
        let Some(owner) = owner else { return Vec::new() };
        let mut visitor = NameVisitor { ast_context, names: Vec::new() };
        visitor.visit_ast(ast);
        visitor
            .names
            .into_iter()
            .filter_map(|(function, name, token)| {
                let problem = problem(&owner.name, &name)?;
                let label = super::byte_range(&token);
                Some(Found::from(Diagnostic::new_complete(
                    NAME,
                    format!("`{function}` name \"{name}\" {problem}"),
                    Label::new((label.start, label.end)),
                    vec![format!(
                        "the engine errors on load. use \"{}:...\", or \":{name}\" to register or override it under another mod's name",
                        owner.name
                    )],
                    Vec::new(),
                )))
            })
            .collect()
    }
}

fn problem(modname: &str, name: &str) -> Option<String> {
    if name.starts_with(':') {
        return None;
    }
    let prefix = format!("{modname}:");
    let Some(subname) = name.strip_prefix(&prefix) else {
        return Some(format!("doesn't start with \"{prefix}\" or \":\""));
    };
    if subname.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return None;
    }
    Some(format!("has characters other than letters, digits and `_` after \"{prefix}\""))
}

struct NameVisitor<'a> {
    ast_context: &'a AstContext,
    names: Vec<(String, String, TokenReference)>,
}

impl Visitor for NameVisitor<'_> {
    fn visit_function_call(&mut self, call: &ast::FunctionCall) {
        let Prefix::Name(namespace) = call.prefix() else { return };
        let suffixes: Vec<_> = call.suffixes().collect();
        let [Suffix::Index(Index::Dot { name, .. }), Suffix::Call(Call::AnonymousCall(args))] = suffixes.as_slice() else {
            return;
        };
        let Some(namespace) = super::luanti_namespace(namespace, self.ast_context) else { return };
        let function = name.token().to_string();
        let first = match &**args {
            FunctionArgs::Parentheses { arguments, .. } => arguments.iter().next(),
            _ => None,
        };
        let token = if NAMED.contains(&function.as_str()) {
            match first {
                Some(Expression::String(token)) => token,
                _ => return,
            }
        } else if function == "register_lbm" {
            let table = match (&**args, first) {
                (FunctionArgs::TableConstructor(table), _) => table,
                (_, Some(Expression::TableConstructor(table))) => &**table,
                _ => return,
            };
            let name = table.fields().iter().find_map(|f| match f {
                Field::NameKey { key, value, .. } if key.token().to_string() == "name" => Some(value),
                _ => None,
            });
            match name.map(|v| &**v) {
                Some(Expression::String(token)) => token,
                _ => return,
            }
        } else {
            return;
        };
        let Some(text) = crate::generate::strings::lua_string(token) else { return };
        self.names.push((format!("{namespace}.{function}"), text, token.clone()));
    }
}

#[cfg(test)]
mod tests {
    use selene_lib::lints::{AstContext, Context};
    use selene_lib::standard_library::StandardLibrary;
    use selene_lib::CheckerConfig;

    use super::super::ModInfo;

    fn lint(code: &str) -> Vec<String> {
        let ast = crate::lint::parse(code).unwrap();
        let context = Context { standard_library: StandardLibrary::from_name("lua51").unwrap(), user_set_standard_library: None };
        let ast_context = AstContext::from_ast(&ast);
        let owner = ModInfo { name: "mymod".to_owned(), ..ModInfo::default() };
        super::rule(&mut CheckerConfig::default())
            .unwrap()
            .pass(&ast, &context, &ast_context, Some(&owner))
            .into_iter()
            .map(|f| f.diagnostic.message)
            .collect()
    }

    #[test]
    fn own_and_overridden_names_are_fine() {
        let code = r#"
            core.register_node("mymod:stone", {})
            minetest.register_craftitem(":default:stick", {})
            core.register_entity("mymod:mob_2", {})
            core.register_lbm({ name = "mymod:fix", action = f })
            core.register_tool(name, {})
            core.register_alias("old", "mymod:stone")
        "#;
        assert_eq!(lint(code), Vec::<String>::new());
    }

    #[test]
    fn other_prefixes_are_flagged() {
        assert_eq!(
            lint("core.register_node(\"default:stone\", {})\ncore.register_lbm{ name = \"other:fix\" }\ncore.register_item(\"stone\", {})"),
            [
                "`core.register_node` name \"default:stone\" doesn't start with \"mymod:\" or \":\"",
                "`core.register_lbm` name \"other:fix\" doesn't start with \"mymod:\" or \":\"",
                "`core.register_item` name \"stone\" doesn't start with \"mymod:\" or \":\"",
            ]
        );
    }

    #[test]
    fn invalid_characters_are_flagged() {
        assert_eq!(
            lint("core.register_tool(\"mymod:pick-axe\", {})"),
            ["`core.register_tool` name \"mymod:pick-axe\" has characters other than letters, digits and `_` after \"mymod:\""]
        );
    }

    #[test]
    fn needs_a_mod() {
        let ast = crate::lint::parse("core.register_node(\"x:y\", {})").unwrap();
        let context = Context { standard_library: StandardLibrary::from_name("lua51").unwrap(), user_set_standard_library: None };
        let rule = super::rule(&mut CheckerConfig::default()).unwrap();
        assert!(rule.pass(&ast, &context, &AstContext::from_ast(&ast), None).is_empty());
    }
}
