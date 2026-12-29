//! A deliberately narrow SELECT dialect. Reject unknown or trailing clauses.
use crate::Result;

#[derive(Debug, Eq, PartialEq, Clone, Copy, Default)]
pub enum Kind {
    #[default]
    Method,
    Field,
    Class,
}

#[derive(Default, Debug)]
pub struct Query {
    pub kind: Kind,
    pub descriptor: Option<String>,
    pub owner: Option<String>,
    pub name: Option<String>,
    pub proto: Option<String>,
    pub return_type: Option<String>,
    pub params: Option<usize>,
    pub param_descriptors: Option<String>,
    pub field_type: Option<String>,
    pub ancestor: Option<String>,
    pub public: Option<bool>,
    pub is_static: Option<bool>,
    pub strings: Vec<(String, bool)>,
    pub calls: Vec<String>,
    pub inner: Option<Box<Query>>,
    pub reads: Vec<String>,
    pub writes: Vec<String>,
    pub numbers: Vec<i64>,
    pub opcodes: Vec<u8>,
    pub delegates: bool,
}
impl Query {
    pub fn body(&self) -> bool {
        !self.strings.is_empty()
            || !self.calls.is_empty()
            || self.inner.is_some()
            || !self.reads.is_empty()
            || !self.writes.is_empty()
            || !self.numbers.is_empty()
            || !self.opcodes.is_empty()
            || self.delegates
    }
    pub fn flags(&self, f: u32) -> bool {
        self.public.is_none_or(|v| (f & 1 != 0) == v)
            && self.is_static.is_none_or(|v| (f & 8 != 0) == v)
    }
}
struct Parser<'a>(&'a str);
impl Parser<'_> {
    fn punct(&mut self, c: char) -> bool {
        if let Some(rem) = self.0.trim_start().strip_prefix(c) {
            self.0 = rem;
            true
        } else {
            false
        }
    }
    fn word(&mut self) -> Result<String> {
        let s = self.0.trim_start();
        let n = s
            .bytes()
            .take_while(|b| b.is_ascii_alphanumeric() || *b == b'_')
            .count();
        if n == 0 {
            return Err("expected identifier".into());
        }
        self.0 = &s[n..];
        Ok(s[..n].to_ascii_lowercase())
    }
    fn keyword(&mut self, k: &str) -> bool {
        let saved = self.0;
        if self.word().as_deref() == Ok(k) {
            true
        } else {
            self.0 = saved;
            false
        }
    }
    fn string(&mut self) -> Result<String> {
        if !self.punct('\'') {
            return Err("expected single-quoted value".into());
        }
        let mut value = String::new();
        loop {
            let (s, rest) = self.0.split_once('\'').ok_or("unterminated string")?;
            value.push_str(s);
            if let Some(r) = rest.strip_prefix('\'') {
                value.push('\'');
                self.0 = r
            } else {
                self.0 = rest;
                break;
            }
        }
        Ok(value)
    }
    fn select(&mut self, depth: usize) -> Result<Query> {
        if depth > 4 || !self.keyword("select") {
            return Err("expected SELECT (maximum nested depth 4)".into());
        }
        self.keyword("distinct");
        let col = self.word()?;
        if !self.keyword("from") {
            return Err("expected FROM".into());
        }
        let table = self.word()?;
        let kind = match (table.as_str(), col.as_str()) {
            ("methods", "descriptor") | ("method_strings" | "method_calls", "method") => {
                Kind::Method
            }
            ("fields", "descriptor") => Kind::Field,
            ("classes", "descriptor") => Kind::Class,
            _ => return Err("unsupported projection or table".into()),
        };
        let mut q = Query {
            kind,
            ..Default::default()
        };
        if !self.keyword("where") {
            if table.starts_with("method_") {
                return Err("reference views require a predicate".into());
            }
            return Ok(q);
        }
        let mut seen = std::collections::HashSet::new();
        loop {
            let key = self.word()?;
            let k = key.as_str();
            if !matches!(
                k,
                "uses_string" | "contains_string" | "calls" | "reads" | "writes" | "number"
            ) && !seen.insert(key.clone())
            {
                return Err(format!("duplicate filter: {key}"));
            }
            if table == "method_strings" && k != "value" || table == "method_calls" && k != "callee"
            {
                return Err(format!("unsupported {table} filter: {key}"));
            }
            if (table == "method_calls" && k == "callee" || table == "methods" && k == "calls")
                && self.keyword("in")
            {
                if q.inner.is_some() || !self.punct('(') {
                    return Err("expected one IN (SELECT ...)".into());
                }
                let inner = self.select(depth + 1)?;
                if inner.kind != Kind::Method || !self.punct(')') {
                    return Err("expected method subquery".into());
                }
                q.inner = Some(Box::new(inner));
            } else {
                if !self.punct('=') {
                    return Err("expected =".into());
                }
                let member = kind != Kind::Class;
                let method = kind == Kind::Method;
                match k {
                    "descriptor" => q.descriptor = Some(self.string()?),
                    "class_descriptor" if member => q.owner = Some(self.string()?),
                    "name" if member => q.name = Some(self.string()?),
                    "proto" if method => q.proto = Some(self.string()?),
                    "return_descriptor" if method => q.return_type = Some(self.string()?),
                    "param_descriptors" if method => q.param_descriptors = Some(self.string()?),
                    "param_count" if method => {
                        q.params = Some(self.word()?.parse().map_err(|_| "bad param_count")?)
                    }
                    "field_type" if kind == Kind::Field => q.field_type = Some(self.string()?),
                    "extends" => q.ancestor = Some(self.string()?),
                    "public" => q.public = Some(self.boolean()?),
                    "static" if member => q.is_static = Some(self.boolean()?),
                    "delegates" if method && self.keyword("true") => q.delegates = true,
                    "value" if table == "method_strings" => q.strings.push((self.string()?, true)),
                    "uses_string" | "contains_string" if method => {
                        q.strings.push((self.string()?, k == "uses_string"))
                    }
                    "callee" if table == "method_calls" => q.calls.push(self.string()?),
                    "calls" if method => q.calls.push(self.string()?),
                    "reads" if method => q.reads.push(self.string()?),
                    "writes" if method => q.writes.push(self.string()?),
                    "number" if method => {
                        let sign = if self.punct('-') { "-" } else { "" };
                        q.numbers.push(
                            format!("{}{}", sign, self.word()?)
                                .parse()
                                .map_err(|_| "invalid integer")?,
                        )
                    }
                    "opcodes" if method => {
                        for op in self.string()?.split_ascii_whitespace() {
                            q.opcodes
                                .push(u8::from_str_radix(op, 16).map_err(|_| "invalid opcode")?);
                        }
                        if q.opcodes.is_empty() {
                            return Err("empty opcodes".into());
                        }
                    }
                    _ => return Err(format!("unsupported {table} predicate: {key}")),
                }
            }
            if !self.keyword("and") {
                break;
            }
        }
        if q.strings.iter().any(|(s, _)| s.is_empty()) {
            return Err("empty string pattern".into());
        }
        Ok(q)
    }
    fn boolean(&mut self) -> Result<bool> {
        match self.word()?.as_str() {
            "true" | "1" => Ok(true),
            "false" | "0" => Ok(false),
            _ => Err("expected boolean".into()),
        }
    }
}
pub fn parse(sql: &str) -> Result<Query> {
    let mut parser = Parser(sql);
    let query = parser.select(0)?;
    parser.punct(';');
    if !parser.0.trim().is_empty() {
        return Err("unexpected trailing SQL".into());
    }
    Ok(query)
}
