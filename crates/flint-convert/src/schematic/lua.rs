//! `core.serialize` handling

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::fmt;
use std::rc::Rc;

const MAX_DEPTH: usize = 200;

#[derive(Clone)]
pub enum Value {
    Nil,
    Bool(bool),
    Number(f64),
    String(Rc<[u8]>),
    Table(TableRef),
}

pub type TableRef = Rc<RefCell<Table>>;

impl fmt::Debug for Value {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Value::Nil => write!(f, "nil"),
            Value::Bool(b) => write!(f, "{b}"),
            Value::Number(n) => write!(f, "{n}"),
            Value::String(s) => write!(f, "{:?}", String::from_utf8_lossy(s)),
            Value::Table(_) => write!(f, "table"),
        }
    }
}

impl Value {
    pub fn type_name(&self) -> &'static str {
        match self {
            Value::Nil => "nil",
            Value::Bool(_) => "a boolean",
            Value::Number(_) => "a number",
            Value::String(_) => "a string",
            Value::Table(_) => "a table",
        }
    }

    pub fn as_table(&self) -> Option<&TableRef> {
        match self {
            Value::Table(t) => Some(t),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<String> {
        match self {
            Value::String(s) => Some(String::from_utf8_lossy(s).into_owned()),
            _ => None,
        }
    }

    pub fn as_number(&self) -> Option<f64> {
        match self {
            Value::Number(n) => Some(*n),
            _ => None,
        }
    }

    pub fn is_nil(&self) -> bool {
        matches!(self, Value::Nil)
    }
}

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub enum Key {
    Int(i64),
    Float(u64),
    String(Rc<[u8]>),
    Bool(bool),
}

impl Key {
    pub fn str(s: &str) -> Key {
        Key::String(s.as_bytes().into())
    }

    fn from_value(value: &Value) -> Result<Key, String> {
        match value {
            Value::Number(n) if n.is_nan() => Err("a table key is NaN".to_string()),
            Value::Number(n) if n.fract() == 0.0 && n.abs() < 2f64.powi(63) => Ok(Key::Int(*n as i64)),
            Value::Number(n) => Ok(Key::Float(n.to_bits())),
            Value::String(s) => Ok(Key::String(s.clone())),
            Value::Bool(b) => Ok(Key::Bool(*b)),
            Value::Nil => Err("a table key is nil".to_string()),
            Value::Table(_) => Err("tables as table keys aren't supported".to_string()),
        }
    }
}

#[derive(Default)]
pub struct Table {
    map: HashMap<Key, Value>,
}

impl Table {
    pub fn get(&self, key: &Key) -> Value {
        self.map.get(key).cloned().unwrap_or(Value::Nil)
    }

    pub fn field(&self, name: &str) -> Value {
        self.get(&Key::str(name))
    }

    pub fn set(&mut self, key: Key, value: Value) {
        if value.is_nil() {
            self.map.remove(&key);
        } else {
            self.map.insert(key, value);
        }
    }

    pub fn sequence(&self) -> Vec<Value> {
        (1..).map_while(|i| self.map.get(&Key::Int(i)).cloned()).collect()
    }

    pub fn entries(&self) -> impl Iterator<Item = (&Key, &Value)> {
        self.map.iter()
    }
}

pub fn eval(source: &[u8]) -> Result<Value, String> {
    let mut parser = Parser { lexer: Lexer { source, pos: 0, line: 1 }, ahead: VecDeque::new(), vars: HashMap::new(), depth: 0 };
    parser.chunk().map_err(|e| format!("line {}: {e}", parser.line()))
}

#[derive(Clone, PartialEq, Debug)]
enum Token {
    Name(String),
    String(Rc<[u8]>),
    Number(f64),
    Symbol(char),
    End,
}

struct Lexer<'a> {
    source: &'a [u8],
    pos: usize,
    line: usize,
}

impl Lexer<'_> {
    fn peek_byte(&self, offset: usize) -> Option<u8> {
        self.source.get(self.pos + offset).copied()
    }

    fn bump(&mut self) -> Option<u8> {
        let byte = self.peek_byte(0)?;
        self.pos += 1;
        if byte == b'\n' {
            self.line += 1;
        }
        Some(byte)
    }

    fn next(&mut self) -> Result<Token, String> {
        self.skip_space()?;
        let Some(byte) = self.peek_byte(0) else { return Ok(Token::End) };
        match byte {
            b'"' | b'\'' => self.short_string(),
            b'[' if matches!(self.peek_byte(1), Some(b'[' | b'=')) => match self.long_bracket()? {
                Some(s) => Ok(Token::String(s.into())),
                None => {
                    self.bump();
                    Ok(Token::Symbol('['))
                }
            },
            b'0'..=b'9' => self.number(),
            b'.' if self.peek_byte(1).is_some_and(|b| b.is_ascii_digit()) => self.number(),
            b if b.is_ascii_alphabetic() || b == b'_' => {
                let start = self.pos;
                while self.peek_byte(0).is_some_and(|b| b.is_ascii_alphanumeric() || b == b'_') {
                    self.bump();
                }
                Ok(Token::Name(String::from_utf8_lossy(&self.source[start..self.pos]).into_owned()))
            }
            b'{' | b'}' | b'[' | b']' | b'(' | b')' | b'=' | b',' | b';' | b'.' | b'+' | b'-' | b'*' | b'/' | b'%' => {
                self.bump();
                Ok(Token::Symbol(byte as char))
            }
            _ => Err(format!("unexpected `{}`", String::from_utf8_lossy(&self.source[self.pos..self.pos + 1]))),
        }
    }

    fn skip_space(&mut self) -> Result<(), String> {
        loop {
            match self.peek_byte(0) {
                Some(b) if b.is_ascii_whitespace() => {
                    self.bump();
                }
                Some(b'-') if self.peek_byte(1) == Some(b'-') => {
                    self.pos += 2;
                    if self.peek_byte(0) == Some(b'[') && self.long_bracket()?.is_some() {
                        continue;
                    }
                    while self.peek_byte(0).is_some_and(|b| b != b'\n') {
                        self.bump();
                    }
                }
                _ => return Ok(()),
            }
        }
    }

    fn long_bracket(&mut self) -> Result<Option<Vec<u8>>, String> {
        let level = self.source[self.pos + 1..].iter().take_while(|&&b| b == b'=').count();
        if self.peek_byte(1 + level) != Some(b'[') {
            return Ok(None);
        }
        let start_line = self.line;
        self.pos += level + 2;
        if self.peek_byte(0) == Some(b'\r') {
            self.bump();
        }
        if self.peek_byte(0) == Some(b'\n') {
            self.bump();
        }
        let mut content = Vec::new();
        loop {
            match self.bump() {
                None => return Err(format!("the long string from line {start_line} doesn't end")),
                Some(b']')
                    if self.source[self.pos..].iter().take_while(|&&b| b == b'=').count() == level
                        && self.peek_byte(level) == Some(b']') =>
                {
                    self.pos += level + 1;
                    return Ok(Some(content));
                }
                Some(b) => content.push(b),
            }
        }
    }

    fn short_string(&mut self) -> Result<Token, String> {
        let quote = self.bump();
        let mut content = Vec::new();
        loop {
            let byte = self.bump().ok_or("a string doesn't end")?;
            match byte {
                b'\n' => return Err("a string doesn't end before the line does".to_string()),
                b'\\' => self.escape(&mut content)?,
                b if Some(b) == quote => return Ok(Token::String(content.into())),
                b => content.push(b),
            }
        }
    }

    fn escape(&mut self, content: &mut Vec<u8>) -> Result<(), String> {
        let byte = self.bump().ok_or("a string doesn't end")?;
        match byte {
            b'a' => content.push(7),
            b'b' => content.push(8),
            b'f' => content.push(12),
            b'n' => content.push(b'\n'),
            b'r' => content.push(b'\r'),
            b't' => content.push(b'\t'),
            b'v' => content.push(11),
            b'\\' | b'"' | b'\'' | b'\n' => content.push(byte),
            b'\r' => {
                content.push(b'\n');
                if self.peek_byte(0) == Some(b'\n') {
                    self.bump();
                }
            }
            b'z' => {
                while self.peek_byte(0).is_some_and(|b| b.is_ascii_whitespace()) {
                    self.bump();
                }
            }
            b'x' => {
                let hex = self.source.get(self.pos..self.pos + 2).ok_or("`\\x` needs 2 hex digits")?;
                let value = std::str::from_utf8(hex).ok().and_then(|h| u8::from_str_radix(h, 16).ok());
                content.push(value.ok_or("`\\x` needs 2 hex digits")?);
                self.pos += 2;
            }
            b'u' => {
                if self.bump() != Some(b'{') {
                    return Err("`\\u` needs `{`".to_string());
                }
                let mut code = 0u32;
                while let Some(b) = self.bump().filter(|&b| b != b'}') {
                    let digit = (b as char).to_digit(16).ok_or("`\\u{...}` needs hex digits")?;
                    code = code.checked_mul(16).and_then(|c| c.checked_add(digit)).ok_or("`\\u{...}` is too large")?;
                }
                let c = char::from_u32(code).ok_or("`\\u{...}` isn't a character")?;
                content.extend_from_slice(c.encode_utf8(&mut [0; 4]).as_bytes());
            }
            b'0'..=b'9' => {
                let mut value = (byte - b'0') as u32;
                for _ in 0..2 {
                    match self.peek_byte(0) {
                        Some(d @ b'0'..=b'9') => {
                            value = value * 10 + (d - b'0') as u32;
                            self.bump();
                        }
                        _ => break,
                    }
                }
                content.push(u8::try_from(value).map_err(|_| format!("`\\{value}` is more than 255"))?);
            }
            _ => return Err(format!("unknown escape `\\{}`", byte as char)),
        }
        Ok(())
    }

    fn number(&mut self) -> Result<Token, String> {
        let start = self.pos;
        if self.peek_byte(0) == Some(b'0') && matches!(self.peek_byte(1), Some(b'x' | b'X')) {
            self.pos += 2;
            while self.peek_byte(0).is_some_and(|b| b.is_ascii_hexdigit()) {
                self.pos += 1;
            }
            let digits = std::str::from_utf8(&self.source[start + 2..self.pos]).unwrap_or_default();
            // like LuaJIT, hex numbers wrap around
            let value = digits.bytes().fold(0u64, |n, d| n.wrapping_mul(16).wrapping_add((d as char).to_digit(16).unwrap_or(0) as u64));
            return if digits.is_empty() { Err("`0x` has no digits".to_string()) } else { Ok(Token::Number(value as f64)) };
        }
        while let Some(b) = self.peek_byte(0) {
            let exponent_sign = matches!(b, b'+' | b'-') && matches!(self.source[self.pos - 1], b'e' | b'E');
            if b.is_ascii_alphanumeric() || b == b'.' || exponent_sign {
                self.pos += 1;
            } else {
                break;
            }
        }
        let text = String::from_utf8_lossy(&self.source[start..self.pos]);
        text.parse().map(Token::Number).map_err(|_| format!("`{text}` isn't a number"))
    }
}

struct Parser<'a> {
    lexer: Lexer<'a>,
    ahead: VecDeque<(Token, usize)>,
    vars: HashMap<String, Value>,
    depth: usize,
}

impl Parser<'_> {
    fn fill(&mut self, n: usize) -> Result<(), String> {
        while self.ahead.len() <= n {
            let token = self.lexer.next()?;
            self.ahead.push_back((token, self.lexer.line));
        }
        Ok(())
    }

    fn peek(&mut self, n: usize) -> Result<&Token, String> {
        self.fill(n)?;
        Ok(&self.ahead[n].0)
    }

    fn next(&mut self) -> Result<Token, String> {
        self.fill(0)?;
        Ok(self.ahead.pop_front().map(|(t, _)| t).unwrap_or(Token::End))
    }

    /// the line of the next token, for errors
    fn line(&self) -> usize {
        self.ahead.front().map_or(self.lexer.line, |(_, line)| *line)
    }

    fn expect(&mut self, symbol: char) -> Result<(), String> {
        match self.next()? {
            Token::Symbol(s) if s == symbol => Ok(()),
            other => Err(format!("expected `{symbol}`, found {}", describe(&other))),
        }
    }

    fn eat(&mut self, symbol: char) -> Result<bool, String> {
        if *self.peek(0)? == Token::Symbol(symbol) {
            self.next()?;
            return Ok(true);
        }
        Ok(false)
    }

    fn chunk(&mut self) -> Result<Value, String> {
        loop {
            match self.next()? {
                Token::End => return Ok(Value::Nil),
                Token::Symbol(';') => {}
                Token::Name(name) if name == "return" => {
                    let value = match self.peek(0)? {
                        Token::End | Token::Symbol(';') => Value::Nil,
                        _ => self.expression()?,
                    };
                    self.eat(';')?;
                    return match self.next()? {
                        Token::End => Ok(value),
                        other => Err(format!("expected the end after `return`, found {}", describe(&other))),
                    };
                }
                Token::Name(name) if name == "local" => {
                    let mut names = vec![self.name()?];
                    while self.eat(',')? {
                        names.push(self.name()?);
                    }
                    let mut values = Vec::new();
                    if self.eat('=')? {
                        values = self.expression_list()?;
                    }
                    for (i, name) in names.into_iter().enumerate() {
                        self.vars.insert(name, values.get(i).cloned().unwrap_or(Value::Nil));
                    }
                }
                Token::Name(name) if !is_keyword(&name) => self.assignment(name)?,
                other => return Err(format!("expected a statement, found {}", describe(&other))),
            }
        }
    }

    fn assignment(&mut self, name: String) -> Result<(), String> {
        let mut keys = Vec::new();
        loop {
            match self.next()? {
                Token::Symbol('=') => break,
                Token::Symbol('[') => {
                    keys.push(self.expression()?);
                    self.expect(']')?;
                }
                Token::Symbol('.') => keys.push(Value::String(self.name()?.as_bytes().into())),
                Token::Symbol('(') | Token::String(_) | Token::Symbol('{') => {
                    return Err("function calls aren't allowed".to_string());
                }
                other => return Err(format!("expected `=`, found {}", describe(&other))),
            }
        }
        let value = self.expression()?;
        let Some(last) = keys.pop() else {
            self.vars.insert(name, value);
            return Ok(());
        };
        let mut target = self.vars.get(&name).cloned().unwrap_or(Value::Nil);
        for key in &keys {
            target = index(&target, key)?;
        }
        let table = target.as_table().ok_or_else(|| format!("cannot index {}", target.type_name()))?;
        table.borrow_mut().set(Key::from_value(&last)?, value);
        Ok(())
    }

    fn name(&mut self) -> Result<String, String> {
        match self.next()? {
            Token::Name(name) if !is_keyword(&name) => Ok(name),
            other => Err(format!("expected a name, found {}", describe(&other))),
        }
    }

    fn expression_list(&mut self) -> Result<Vec<Value>, String> {
        let mut values = vec![self.expression()?];
        while self.eat(',')? {
            values.push(self.expression()?);
        }
        Ok(values)
    }

    fn expression(&mut self) -> Result<Value, String> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err("nested too deeply".to_string());
        }
        let result = self.sum();
        self.depth -= 1;
        result
    }

    fn sum(&mut self) -> Result<Value, String> {
        let mut value = self.product()?;
        while let Token::Symbol(op @ ('+' | '-')) = *self.peek(0)? {
            self.next()?;
            let right = self.product()?;
            value = arithmetic(op, &value, &right)?;
        }
        Ok(value)
    }

    fn product(&mut self) -> Result<Value, String> {
        let mut value = self.unary()?;
        while let Token::Symbol(op @ ('*' | '/' | '%')) = *self.peek(0)? {
            self.next()?;
            let right = self.unary()?;
            value = arithmetic(op, &value, &right)?;
        }
        Ok(value)
    }

    fn unary(&mut self) -> Result<Value, String> {
        if self.eat('-')? {
            let value = self.unary()?;
            let n = value.as_number().ok_or_else(|| format!("cannot do arithmetic on {}", value.type_name()))?;
            return Ok(Value::Number(-n));
        }
        self.primary()
    }

    fn primary(&mut self) -> Result<Value, String> {
        let mut value = match self.next()? {
            Token::Number(n) => return Ok(Value::Number(n)),
            Token::String(s) => return Ok(Value::String(s)),
            Token::Symbol('{') => return self.table(),
            Token::Symbol('(') => {
                let value = self.expression()?;
                self.expect(')')?;
                value
            }
            Token::Name(name) => match name.as_str() {
                "nil" => return Ok(Value::Nil),
                "true" => return Ok(Value::Bool(true)),
                "false" => return Ok(Value::Bool(false)),
                _ if is_keyword(&name) => return Err(format!("`{name}` isn't supported")),
                _ => self.vars.get(&name).cloned().unwrap_or(Value::Nil),
            },
            other => return Err(format!("expected a value, found {}", describe(&other))),
        };
        loop {
            match self.peek(0)? {
                Token::Symbol('[') => {
                    self.next()?;
                    let key = self.expression()?;
                    self.expect(']')?;
                    value = index(&value, &key)?;
                }
                Token::Symbol('.') => {
                    self.next()?;
                    let key = Value::String(self.name()?.as_bytes().into());
                    value = index(&value, &key)?;
                }
                Token::Symbol('(' | '{') | Token::String(_) => return Err("function calls aren't allowed".to_string()),
                _ => return Ok(value),
            }
        }
    }

    fn table(&mut self) -> Result<Value, String> {
        let mut table = Table::default();
        let mut position = 1;
        loop {
            if self.eat('}')? {
                break;
            }
            let is_named = matches!(self.peek(0)?, Token::Name(n) if !is_keyword(n)) && *self.peek(1)? == Token::Symbol('=');
            if is_named {
                let name = self.name()?;
                self.expect('=')?;
                let value = self.expression()?;
                table.set(Key::str(&name), value);
            } else if self.eat('[')? {
                let key = self.expression()?;
                self.expect(']')?;
                self.expect('=')?;
                let value = self.expression()?;
                table.set(Key::from_value(&key)?, value);
            } else {
                let value = self.expression()?;
                table.set(Key::Int(position), value);
                position += 1;
            }
            if !self.eat(',')? && !self.eat(';')? {
                self.expect('}')?;
                break;
            }
        }
        Ok(Value::Table(Rc::new(RefCell::new(table))))
    }
}

fn index(value: &Value, key: &Value) -> Result<Value, String> {
    let table = value.as_table().ok_or_else(|| format!("cannot index {}", value.type_name()))?;
    Ok(table.borrow().get(&Key::from_value(key)?))
}

fn arithmetic(op: char, left: &Value, right: &Value) -> Result<Value, String> {
    let (Some(a), Some(b)) = (left.as_number(), right.as_number()) else {
        let other = if left.as_number().is_none() { left } else { right };
        return Err(format!("cannot do arithmetic on {}", other.type_name()));
    };
    Ok(Value::Number(match op {
        '+' => a + b,
        '-' => a - b,
        '*' => a * b,
        '/' => a / b,
        _ => a - (a / b).floor() * b,
    }))
}

fn is_keyword(name: &str) -> bool {
    matches!(
        name,
        "and" | "break" | "do" | "else" | "elseif" | "end" | "false" | "for" | "function" | "goto" | "if" | "in" | "local"
            | "nil" | "not" | "or" | "repeat" | "return" | "then" | "true" | "until" | "while"
    )
}

fn describe(token: &Token) -> String {
    match token {
        Token::Name(name) => format!("`{name}`"),
        Token::String(_) => "a string".to_string(),
        Token::Number(n) => format!("`{n}`"),
        Token::Symbol(s) => format!("`{s}`"),
        Token::End => "the end of the file".to_string(),
    }
}

/// a Lua string literal, like `string.format("%q")` but on one line
pub fn quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 || c == '\u{7f}' => out.push_str(&format!("\\{:03}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn eval_str(source: &str) -> Value {
        eval(source.as_bytes()).unwrap()
    }

    fn field(value: &Value, name: &str) -> Value {
        value.as_table().unwrap().borrow().field(name)
    }

    #[test]
    fn literals() {
        let value = eval_str(r#"return {1, "two", x = 3, ["y z"] = -4.5, [10] = true, nested = {false}, 0x10, 1e2, .5}"#);
        let table = value.as_table().unwrap().borrow();
        let seq = table.sequence();
        assert_eq!(format!("{seq:?}"), r#"[1, "two", 16, 100, 0.5]"#);
        assert_eq!(table.field("x").as_number(), Some(3.0));
        assert_eq!(table.field("y z").as_number(), Some(-4.5));
        assert!(matches!(table.get(&Key::Int(10)), Value::Bool(true)));
        assert_eq!(format!("{:?}", field(&value, "nested").as_table().unwrap().borrow().sequence()), "[false]");
    }

    #[test]
    fn strings() {
        let value = eval_str(r#"return {"a\"b\\c\n", 'it\'s', "\65\066\0671", "\x41\u{e9}", "a\z
              b", [[
long]], [==[a]]b]==]}"#);
        let strings: Vec<String> = value.as_table().unwrap().borrow().sequence().iter().map(|v| v.as_str().unwrap()).collect();
        assert_eq!(strings, vec!["a\"b\\c\n", "it's", "ABC1", "Aé", "ab", "long", "a]]b"]);
    }

    #[test]
    fn comments() {
        let value = eval_str("-- a comment\nreturn --[[ inline ]] { --[==[ long\n]==] 1, -- 2\n }");
        assert_eq!(value.as_table().unwrap().borrow().sequence().len(), 1);
    }

    #[test]
    fn variables() {
        let value = eval_str(r#"r1="default:dirt";local _={};_[1]={};_[1].k=r1;return {{name=r1,[r1]=2},_[1],_[1]}"#);
        let seq = value.as_table().unwrap().borrow().sequence();
        assert_eq!(field(&seq[0], "name").as_str().unwrap(), "default:dirt");
        assert_eq!(field(&seq[0], "default:dirt").as_number(), Some(2.0));
        assert_eq!(field(&seq[1], "k").as_str().unwrap(), "default:dirt");
        assert!(Rc::ptr_eq(seq[1].as_table().unwrap(), seq[2].as_table().unwrap()));
    }

    #[test]
    fn arithmetic_and_special_numbers() {
        let value = eval_str("return {1/0, -1/0, 0/0, 2 + 3 * 4, -(1 - 3), 7 % 3}");
        let n: Vec<f64> = value.as_table().unwrap().borrow().sequence().iter().map(|v| v.as_number().unwrap()).collect();
        assert_eq!(n[0], f64::INFINITY);
        assert_eq!(n[1], f64::NEG_INFINITY);
        assert!(n[2].is_nan());
        assert_eq!(&n[3..], &[14.0, 2.0, 1.0]);
    }

    #[test]
    fn nothing_runs() {
        assert_eq!(eval(b"os.exit(1)").unwrap_err(), "line 1: function calls aren't allowed");
        assert_eq!(eval(b"return dofile('x')").unwrap_err(), "line 1: function calls aren't allowed");
        assert_eq!(eval(b"return function() end").unwrap_err(), "line 1: `function` isn't supported");
        assert_eq!(eval(b"\n\nreturn {1 2}").unwrap_err(), "line 3: expected `}`, found `2`");
        assert_eq!(eval(b"return \"abc").unwrap_err(), "line 1: a string doesn't end");
        assert_eq!(eval(b"return x.y").unwrap_err(), "line 1: cannot index nil");
        assert_eq!(eval(b"return {} 1").unwrap_err(), "line 1: expected the end after `return`, found `1`");
        let deep = format!("return {}{}", "{".repeat(1000), "}".repeat(1000));
        assert_eq!(eval(deep.as_bytes()).unwrap_err(), "line 1: nested too deeply");
    }

    #[test]
    fn quoting() {
        assert_eq!(quote("a\"b\\c\nd\u{1}2é"), r#""a\"b\\c\nd\0012é""#);
        let source = format!("return {}", quote("a\"b\\c\nd\u{1}2é"));
        assert_eq!(eval(source.as_bytes()).unwrap().as_str().unwrap(), "a\"b\\c\nd\u{1}2é");
    }
}
