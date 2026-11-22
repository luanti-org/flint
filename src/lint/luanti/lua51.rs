//! `luanti_lua51_compat`: LuaJIT extensions that break when Luanti is built with its bundled Lua 5.1
//! (`-DENABLE_LUAJIT=0`), e.g. on platforms LuaJIT doesn't support.
//!
//! * `goto` and `::labels::`, which don't parse
//! * `\x`, `\z` and `\u{...}` escapes in strings, which Lua 5.1 reads as the plain letter
//! * `LL`, `ULL` and `i` number suffixes, which don't parse
//! * `xpcall(f, handler, ...)`, Lua 5.1 doesn't pass the extra arguments to `f`
//! * `require` of a LuaJIT module, e.g. `require("ffi")`
//!
//! library functions Lua 5.1 lacks, like `table.unpack`, are already reported by selene's
//! `incorrect_standard_library_use`. `bit` and `string.pack` are fine, Luanti provides them on both.

use full_moon::ast::{self, Call, Expression, FunctionArgs, Prefix, Suffix};
use full_moon::tokenizer::{StringLiteralQuoteType, Token, TokenType};
use full_moon::visitors::Visitor;
use selene_lib::lints::{AstContext, Context, Diagnostic, Label, Severity};
use selene_lib::CheckerConfig;

use super::{Found, ModInfo, Rule};

pub const NAME: &str = "luanti_lua51_compat";

/// bit left out as luanti provides them on both LuaJIT and Lua 5.1
const LUAJIT_MODULES: &[&str] = &["ffi", "jit", "table.new", "table.clear", "string.buffer"];

pub fn rule(config: &mut CheckerConfig<toml::Value>) -> Result<Box<dyn Rule>, String> {
    if config.config.remove(NAME).is_some() {
        return Err(format!("[linter.config] {NAME}: takes no options"));
    }
    let severity = config.lints.get(NAME).map_or(Severity::Warning, |v| v.to_severity());
    Ok(Box::new(Lua51Rule { severity }))
}

struct Lua51Rule {
    severity: Severity,
}

impl Rule for Lua51Rule {
    fn name(&self) -> &'static str {
        NAME
    }

    fn severity(&self) -> Severity {
        self.severity
    }

    fn pass(&self, ast: &ast::Ast, _: &Context, ast_context: &AstContext, _: Option<&ModInfo>) -> Vec<Found> {
        let mut visitor = Lua51Visitor { ast_context, found: Vec::new() };
        visitor.visit_ast(ast);
        visitor.found.sort_by_key(|f| f.diagnostic.primary_label.range);
        visitor.found
    }
}

struct Lua51Visitor<'a> {
    ast_context: &'a AstContext,
    found: Vec<Found>,
}

impl Lua51Visitor<'_> {
    fn push(&mut self, message: String, range: (usize, usize), note: Option<&str>) {
        let mut notes = vec!["Luanti can be built with Lua 5.1 in place of LuaJIT".to_owned()];
        notes.extend(note.map(str::to_owned));
        self.found.push(Found::from(Diagnostic::new_complete(NAME, message, Label::new(range), notes, Vec::new())));
    }
}

fn token_range(token: &Token) -> (usize, usize) {
    (token.start_position().bytes(), token.end_position().bytes())
}

impl Visitor for Lua51Visitor<'_> {
    fn visit_goto(&mut self, goto: &ast::lua52::Goto) {
        let range = super::byte_range(goto);
        self.push("`goto` isn't in Lua 5.1".to_owned(), (range.start, range.end), Some("use a flag, `break`, or a nested function"));
    }

    fn visit_label(&mut self, label: &ast::lua52::Label) {
        let range = super::byte_range(label);
        self.push("labels aren't in Lua 5.1".to_owned(), (range.start, range.end), None);
    }

    fn visit_string_literal(&mut self, token: &Token) {
        let TokenType::StringLiteral { literal, quote_type, .. } = token.token_type() else { return };
        if *quote_type == StringLiteralQuoteType::Brackets {
            return;
        }
        let mut chars = literal.chars();
        let mut escapes = Vec::new();
        while let Some(c) = chars.next() {
            if c != '\\' {
                continue;
            }
            match chars.next() {
                Some(e @ ('x' | 'z' | 'u')) if !escapes.contains(&e) => escapes.push(e),
                _ => {}
            }
        }
        for escape in escapes {
            let (shown, note) = match escape {
                'x' => ("\\x", "use a decimal escape, e.g. \\65 for \\x41"),
                'z' => ("\\z", "split the string and join the parts with `..`"),
                _ => ("\\u{...}", "write the character itself, or its UTF-8 bytes as decimal escapes"),
            };
            self.push(format!("the `{shown}` escape isn't in Lua 5.1, which reads it as a plain letter"), token_range(token), Some(note));
        }
    }

    fn visit_number(&mut self, token: &Token) {
        let TokenType::Number { text } = token.token_type() else { return };
        let upper = text.to_ascii_uppercase();
        if upper.ends_with("LL") || upper.ends_with('I') {
            self.push(format!("`{text}` is a LuaJIT FFI number, Lua 5.1 can't parse it"), token_range(token), None);
        }
    }

    fn visit_function_call(&mut self, call: &ast::FunctionCall) {
        let Prefix::Name(name) = call.prefix() else { return };
        let suffixes: Vec<_> = call.suffixes().collect();
        let [Suffix::Call(Call::AnonymousCall(args))] = suffixes.as_slice() else { return };
        let function = name.token().to_string();
        if !matches!(function.as_str(), "xpcall" | "require") || !super::is_global(name, self.ast_context) {
            return;
        }
        let arguments: Vec<&Expression> = match &**args {
            FunctionArgs::Parentheses { arguments, .. } => arguments.iter().collect(),
            _ => Vec::new(),
        };
        let range = super::byte_range(call);
        let range = (range.start, range.end);
        if function == "xpcall" && arguments.len() > 2 {
            self.push(
                "Lua 5.1's `xpcall` doesn't pass extra arguments to the function".to_owned(),
                range,
                Some("try: xpcall(function() return f(a, b) end, handler)"),
            );
        }
        if function == "require" {
            let module = match (&**args, arguments.first()) {
                (FunctionArgs::String(token), _) | (_, Some(Expression::String(token))) => {
                    crate::generate::strings::lua_string(token)
                }
                _ => None,
            };
            let Some(module) = module else { return };
            let luajit = LUAJIT_MODULES
                .iter()
                .any(|m| module == *m || module.strip_prefix(m).is_some_and(|rest| rest.starts_with('.')));
            if luajit {
                self.push(format!("`{module}` is a LuaJIT module, Lua 5.1 doesn't have it"), range, Some("check `jit` first, e.g. `if jit then ... end`"));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use selene_lib::lints::{AstContext, Context};
    use selene_lib::standard_library::StandardLibrary;
    use selene_lib::CheckerConfig;

    fn lint(code: &str) -> Vec<String> {
        let ast = crate::lint::parse(code).unwrap();
        let context = Context { standard_library: StandardLibrary::from_name("lua51").unwrap(), user_set_standard_library: None };
        let ast_context = AstContext::from_ast(&ast);
        super::rule(&mut CheckerConfig::default())
            .unwrap()
            .pass(&ast, &context, &ast_context, None)
            .into_iter()
            .map(|f| {
                let (start, end) = f.diagnostic.primary_label.range;
                code[start as usize..end as usize].to_owned()
            })
            .collect()
    }

    #[test]
    fn plain_lua51_is_fine() {
        let code = r#"
            local s = "a\65\n\\x" .. 'it\'s' .. [[\x41 \z]]
            local n = 0xFF + 1e3 + 0.5
            print(xpcall(f, handler), require("mymod.lib"), bit.band(1, 2))
            while true do break end
        "#;
        assert_eq!(lint(code), Vec::<String>::new());
    }

    #[test]
    fn goto_and_labels_are_flagged() {
        assert_eq!(lint("for i = 1, 3 do\n\tgoto continue\n\t::continue::\nend"), ["goto continue", "::continue::"]);
    }

    #[test]
    fn escapes_are_flagged() {
        assert_eq!(lint("print(\"\\x41\\x42\", '\\z\n  a', \"\\u{48}\")"), ["\"\\x41\\x42\"", "'\\z\n  a'", "\"\\u{48}\""]);
    }

    #[test]
    fn ffi_numbers_are_flagged() {
        assert_eq!(lint("local a, b, c = 0xFFULL, -5LL, 3i"), ["0xFFULL", "5LL", "3i"]);
    }

    #[test]
    fn xpcall_arguments_and_luajit_modules_are_flagged() {
        assert_eq!(
            lint("xpcall(f, h, 1)\nlocal ffi = require(\"ffi\")\nlocal p = require \"jit.profile\"\nrequire(\"table.new\")"),
            ["xpcall(f, h, 1)", "require(\"ffi\")", "require \"jit.profile\"", "require(\"table.new\")"]
        );
        assert_eq!(lint("local function xpcall() end\nxpcall(f, h, 1)"), Vec::<String>::new());
    }
}
