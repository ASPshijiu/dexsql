use super::source::Source;
use crate::{
    code::{walk, Atom, Needs},
    dex::Dex,
    Result as ScanResult,
};
use rusqlite::{
    fallible_streaming_iterator::FallibleStreamingIterator,
    ffi,
    types::Value,
    vtab::{
        Context, Filters, IndexConstraintOp, IndexInfo, Module, VTab, VTabConnection, VTabCursor,
    },
    Connection, Error, Result,
};
use std::{borrow::Cow, collections::HashSet, ffi::CStr, sync::Arc};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Relation {
    Classes,
    Interfaces,
    Methods,
    Fields,
    Parameters,
    Calls,
    Access,
    Strings,
    Numbers,
    Opcodes,
}
use Relation::*;

impl Relation {
    fn schema(self) -> &'static CStr {
        match self {
            Classes => c"CREATE TABLE x(descriptor TEXT, superclass TEXT, access_flags INTEGER, public INTEGER, dex TEXT)",
            Interfaces => c"CREATE TABLE x(class_descriptor TEXT, interface TEXT, position INTEGER)",
            Methods => c"CREATE TABLE x(descriptor TEXT, class_descriptor TEXT, name TEXT, proto TEXT, return_descriptor TEXT, param_count INTEGER, access_flags INTEGER, public INTEGER, static INTEGER, dex TEXT)",
            Fields => c"CREATE TABLE x(descriptor TEXT, class_descriptor TEXT, name TEXT, field_type TEXT, access_flags INTEGER, public INTEGER, static INTEGER, dex TEXT)",
            Parameters => c"CREATE TABLE x(method TEXT, param_index INTEGER, type TEXT)",
            Calls => c"CREATE TABLE x(method TEXT, callee TEXT, callee_class TEXT, callee_name TEXT, callee_proto TEXT, offset INTEGER, opcode INTEGER)",
            Access => c"CREATE TABLE x(method TEXT, field TEXT, access TEXT, field_class TEXT, field_name TEXT, field_type TEXT, offset INTEGER, opcode INTEGER)",
            Strings => c"CREATE TABLE x(method TEXT, value TEXT, offset INTEGER, opcode INTEGER)",
            Opcodes => c"CREATE TABLE x(method TEXT, offset INTEGER, opcode INTEGER)",
            Numbers => c"CREATE TABLE x(method TEXT, value INTEGER, offset INTEGER, opcode INTEGER)",
        }
    }
}

pub(super) fn register(db: &Connection, source: &Arc<Source>) -> Result<()> {
    const MODULE: Module<Table> = Module::eponymous_only_module();
    for (name, relation) in [
        ("classes", Classes),
        ("class_interfaces", Interfaces),
        ("methods", Methods),
        ("fields", Fields),
        ("method_parameters", Parameters),
        ("method_calls", Calls),
        ("method_fields", Access),
        ("method_strings", Strings),
        ("method_numbers", Numbers),
        ("method_opcodes", Opcodes),
    ] {
        db.create_module(name, &MODULE, Some((relation, source.clone())))?;
    }
    Ok(())
}

#[repr(C)]
struct Table {
    base: ffi::sqlite3_vtab,
    relation: Relation,
    source: Arc<Source>,
}

// SAFETY: the SQLite header is first, SQLite owns it, and the only shared Rust
// state is a synchronized source. SQLite serializes access to each connection.
unsafe impl Send for Table {}

// Equality terms supplied by SQLite. SQLite rechecks them, including NULL semantics.
const PRIMARY: i32 = 1;
const OWNER: i32 = 2;
const TARGET: i32 = 4;
const NAME: i32 = 8;
const TEXT_SET: i32 = 16;

// SAFETY: repr(C), base at offset zero, no pointers into temporary query data.
unsafe impl VTab for Table {
    type Aux = (Relation, Arc<Source>);
    type Cursor<'a> = Cursor;
    fn connect(
        _: &mut VTabConnection,
        aux: Option<&Self::Aux>,
        _: &str,
        _: &str,
        _: &str,
        _: &[&str],
    ) -> Result<(Cow<'static, CStr>, Self)> {
        let (relation, source) = aux.ok_or(Error::InvalidQuery)?.clone();
        Ok((
            Cow::Borrowed(relation.schema()),
            Self {
                base: Default::default(),
                relation,
                source,
            },
        ))
    }
    fn best_index(&self, info: &mut IndexInfo) -> Result<bool> {
        let mut indexes = [None; 4];
        for (i, c) in info.constraints().enumerate() {
            if !c.is_usable()
                || c.operator() != IndexConstraintOp::SQLITE_INDEX_CONSTRAINT_EQ
                || info.collation(i)? != "BINARY"
            {
                continue;
            }
            let slot = match (self.relation, c.column()) {
                (_, 0) => 0,
                (Methods | Fields, 1) => 1,
                (Strings | Calls | Access, 1) => 2,
                (Methods | Fields, 2) => 3,
                _ => continue,
            };
            // A non-keyed IN must not restart a full scan for each alternative.
            if slot >= 2 && self.relation != Strings && info.is_in_constraint(i)? {
                continue;
            }
            indexes[slot] = Some(i);
        }
        let mut mask = 0i32;
        for (bit, i) in indexes.into_iter().enumerate() {
            if let Some(i) = i {
                mask |= 1 << bit;
                info.constraint_usage(i)
                    .set_argv_index(mask.count_ones() as i32);
            }
        }
        if let Some(i) = indexes[2] {
            if self.relation == Strings
                && info.is_in_constraint(i)?
                && info.set_in_constraint(i, true)?
            {
                mask |= TEXT_SET;
            }
        }
        let (cost, rows) = if mask & PRIMARY != 0 {
            (15., 8)
        } else if mask & OWNER != 0 {
            (80., 32)
        } else if mask & TARGET != 0 {
            (500_000., 20)
        } else if mask & NAME != 0 {
            (600_000., 150)
        } else {
            (3_000_000., 1_000_000)
        };
        info.set_estimated_cost(cost);
        info.set_estimated_rows(rows);
        info.set_idx_num(mask);
        Ok(true)
    }
    fn open(&self) -> Result<Cursor> {
        Ok(Cursor {
            base: Default::default(),
            source: self.source.clone(),
            relation: self.relation,
            state: State::default(),
        })
    }
}

#[derive(Default)]
struct Filter {
    owner: Option<String>,
    member: Option<String>,
    target: Option<String>,
    text: Option<Vec<u8>>,
    texts: Option<HashSet<Vec<u8>>>,
    name: Option<String>,
}

#[derive(Clone, Copy, Default)]
struct Row {
    id: u32,
    flags: u32,
    offset: u32,
    opcode: u8,
    value: i64,
    write: bool,
}

#[derive(Default)]
struct State {
    filter: Filter,
    file: usize,
    bytes: Option<Arc<Vec<u8>>>,
    class_ids: Vec<u32>,
    next_class: u32,
    rows: Vec<Row>,
    position: usize,
}

#[repr(C)]
struct Cursor {
    base: ffi::sqlite3_vtab_cursor,
    source: Arc<Source>,
    relation: Relation,
    state: State,
}

// SAFETY: repr(C) with SQLite's cursor header first. This cursor owns its
// buffers, and passes copied scalar values to SQLite through Context.
unsafe impl VTabCursor for Cursor {
    fn filter(&mut self, mask: i32, _: Option<&CStr>, args: &Filters<'_>) -> Result<()> {
        self.state = State::default();
        let mut f = Filter::default();
        let mut i = 0;
        for bit in [PRIMARY, OWNER, TARGET, NAME] {
            if mask & bit == 0 {
                continue;
            }
            if bit == TARGET && mask & TEXT_SET != 0 {
                let mut values = args.in_values(i)?;
                let mut texts = HashSet::new();
                let mut remaining = 8usize << 20;
                while let Some(value) = values.next()? {
                    match value.get::<Option<String>>(i) {
                        Ok(Some(v)) if !v.contains(char::REPLACEMENT_CHARACTER) => {
                            let bytes = cesu8::to_java_cesu8(&v);
                            let Some(left) = remaining.checked_sub(bytes.len() + 64) else {
                                // SQLite will recheck the IN itself.
                                texts.clear();
                                break;
                            };
                            remaining = left;
                            texts.insert(bytes.into_owned());
                        }
                        Ok(None) => (),
                        Ok(Some(_)) | Err(_) => {
                            texts.clear();
                            break;
                        }
                    }
                }
                f.texts = (!texts.is_empty()).then_some(texts);
                i += 1;
                continue;
            }
            let arg = args.get::<Option<String>>(i);
            i += 1;
            // Non-text values are handled by SQLite using the declared affinity.
            let Ok(v) = arg else { continue };
            let Some(s) = v else { return Ok(()) };
            match bit {
                PRIMARY if matches!(self.relation, Classes | Interfaces) => f.owner = Some(s),
                PRIMARY => {
                    let Some((owner, _)) = s.split_once("->") else {
                        return Ok(());
                    };
                    f.owner = Some(owner.to_owned());
                    f.member = Some(s);
                }
                OWNER => f.owner = Some(s),
                TARGET if self.relation == Strings => {
                    // Replacement characters may also match a repaired Java
                    // literal. Let SQLite compare decoded text in that case.
                    if !s.contains(char::REPLACEMENT_CHARACTER) {
                        f.text = Some(cesu8::to_java_cesu8(&s).into_owned())
                    }
                }
                TARGET => f.target = Some(s),
                NAME => f.name = Some(s),
                _ => unreachable!(),
            }
        }
        self.state.filter = f;
        self.advance().map_err(Error::ModuleError)
    }
    fn next(&mut self) -> Result<()> {
        self.state.position += 1;
        self.advance().map_err(Error::ModuleError)
    }
    fn eof(&self) -> bool {
        self.state.position >= self.state.rows.len()
    }
    fn rowid(&self) -> Result<i64> {
        let r = self
            .state
            .rows
            .get(self.state.position)
            .ok_or(Error::InvalidQuery)?;
        Ok(((self.state.file as i64) << 48) | ((r.id as i64) << 32) | i64::from(r.offset))
    }
    fn column(&self, ctx: &mut Context, col: i32) -> Result<()> {
        let s = &self.state;
        let row = s.rows.get(s.position).ok_or(Error::InvalidQuery)?;
        let b = s.bytes.as_deref().ok_or(Error::InvalidQuery)?;
        let dex = Dex::parse(b).map_err(Error::ModuleError)?;
        let value = cell(self.relation, &dex, row, col, self.source.label(s.file))
            .map_err(Error::ModuleError)?;
        ctx.set_result(value)
    }
}

impl Cursor {
    fn advance(&mut self) -> ScanResult<()> {
        let s = &mut self.state;
        while s.position >= s.rows.len() {
            if s.file >= self.source.len() {
                break;
            }
            if s.bytes.is_none() {
                if let Some(owner) = &s.filter.owner {
                    s.class_ids = self.source.classes(s.file, owner)?;
                    if s.class_ids.is_empty() {
                        s.file += 1;
                        continue;
                    }
                }
                s.bytes = Some(self.source.load(s.file)?);
                s.next_class = 0;
            }
            let bytes = s.bytes.as_ref().ok_or("missing DEX buffer")?;
            let dex = Dex::parse(bytes)?;
            let id = if s.filter.owner.is_some() {
                s.class_ids.get(s.next_class as usize).copied()
            } else {
                (s.next_class < dex.class_count()).then_some(s.next_class)
            };
            if let Some(id) = id {
                s.next_class += 1;
                s.position = 0;
                s.rows.clear();
                read_class(self.relation, &dex, id, &s.filter, &mut s.rows)?;
            } else {
                s.file += 1;
                s.bytes = None;
            }
        }
        Ok(())
    }
}

fn read_class(t: Relation, d: &Dex, id: u32, f: &Filter, out: &mut Vec<Row>) -> ScanResult<()> {
    let class = d.class(id)?;
    if let Some(owner) = &f.owner {
        if d.ty(class.ty)?.as_ref() != owner {
            return Ok(());
        }
    }
    if t == Classes {
        out.push(Row {
            id,
            flags: class.flags,
            ..Default::default()
        });
        return Ok(());
    }
    if t == Interfaces {
        for (i, ty) in d.interfaces(id)?.into_iter().enumerate() {
            out.push(Row {
                id,
                value: ty.into(),
                offset: i as u32,
                ..Default::default()
            });
        }
        return Ok(());
    }
    let need = Needs {
        strings: t == Strings,
        calls: t == Calls,
        fields: t == Access,
        numbers: t == Numbers,
        ops: t == Opcodes,
    };
    d.declarations(&class, |method, id, flags, code| {
        if method == (t == Fields) {
            return Ok(());
        }
        if let Some(name) = &f.name {
            if d.string(d.member(id, method)?.name)?.as_ref() != name {
                return Ok(());
            }
        }
        if let Some(desc) = &f.member {
            if d.descriptor(id, method)? != *desc {
                return Ok(());
            }
        }
        let row = Row {
            id,
            flags,
            ..Default::default()
        };
        match t {
            Methods | Fields => out.push(row),
            Parameters => {
                for (i, ty) in d
                    .parameters(d.member(id, true)?.ty)?
                    .into_iter()
                    .enumerate()
                {
                    out.push(Row {
                        value: ty.into(),
                        offset: i as u32,
                        ..row
                    });
                }
            }
            _ if code != 0 => {
                walk(d.instructions(code)?, &need, |offset, opcode, atom| {
                    let mut r = Row {
                        offset,
                        opcode,
                        ..row
                    };
                    r.value = match atom {
                        Atom::Text(k) => {
                            if let Some(s) = &f.text {
                                if d.raw_string(k)? != s {
                                    return Ok(());
                                }
                            }
                            if let Some(texts) = &f.texts {
                                if !texts.contains(d.raw_string(k)?) {
                                    return Ok(());
                                }
                            }
                            k.into()
                        }
                        Atom::Call(k) | Atom::Read(k) | Atom::Write(k) => {
                            if let Some(target) = &f.target {
                                let m = d.member(k, t == Calls)?;
                                if !target.starts_with(d.ty(m.owner)?.as_ref())
                                    || d.descriptor(k, t == Calls)? != *target
                                {
                                    return Ok(());
                                }
                            }
                            r.write = matches!(atom, Atom::Write(_));
                            k.into()
                        }
                        Atom::Number(n) => n,
                        Atom::Other if t == Opcodes => 0,
                        Atom::Other => return Ok(()),
                    };
                    if out.len() >= 262_144 {
                        return Err("too many matching instructions in one class".into());
                    }
                    out.push(r);
                    Ok(())
                })?;
            }
            _ => {}
        }
        Ok(())
    })
}

fn cell(t: Relation, d: &Dex, r: &Row, col: i32, label: &str) -> ScanResult<Value> {
    let text = |s: Cow<'_, str>| Value::Text(s.into_owned());
    let id = r.id;
    let target = r.value as u32;
    let method = || d.descriptor(id, true).map(Value::Text);
    let owner = |id, method| d.ty(d.member(id, method)?.owner).map(text);
    let name = |id, method| d.string(d.member(id, method)?.name).map(text);
    let proto = |id| {
        d.signature(d.member(id, true)?.ty)
            .map(|p| Value::Text(p.0))
    };
    let field_type = |id| d.ty(d.member(id, false)?.ty).map(text);
    let int = |n: u32| Value::Integer(n.into());
    let class = || d.ty(d.class(id)?.ty).map(text);
    match (t, col) {
        (Classes | Interfaces, 0) => class(),
        (Classes, 1) => match d.class(id)?.parent {
            Some(p) => d.ty(p).map(text),
            None => Ok(Value::Null),
        },
        (Interfaces, 1) | (Parameters, 2) => d.ty(target).map(text),
        (Classes, 2) | (Methods, 6) | (Fields, 4) => Ok(int(r.flags)),
        (Classes, 3) | (Methods, 7) | (Fields, 5) => Ok(int(r.flags & 1)),
        (Methods, 8) | (Fields, 6) => Ok(int((r.flags >> 3) & 1)),
        (Classes, 4) | (Methods, 9) | (Fields, 7) => Ok(Value::Text(label.into())),
        (Fields, 0) => d.descriptor(id, false).map(Value::Text),
        (_, 0) => method(),
        (Methods | Fields, 1) => owner(id, t == Methods),
        (Methods | Fields, 2) => name(id, t == Methods),
        (Fields, 3) => field_type(id),
        (Methods, 3) => proto(id),
        (Methods, 4) => d.ty(d.returns(d.member(id, true)?.ty)?).map(text),
        (Methods, 5) => Ok(int(d.parameters(d.member(id, true)?.ty)?.len() as u32)),
        (Calls, 1) => d.descriptor(target, true).map(Value::Text),
        (Calls, 2) => owner(target, true),
        (Calls, 3) => name(target, true),
        (Calls, 4) => proto(target),
        (Access, 1) => d.descriptor(target, false).map(Value::Text),
        (Access, 2) => Ok(Value::Text(if r.write { "write" } else { "read" }.into())),
        (Access, 3) => owner(target, false),
        (Access, 4) => name(target, false),
        (Access, 5) => field_type(target),
        (Strings, 1) => d.literal(target).map(text),
        (Opcodes, 1) => Ok(int(r.offset)),
        (Opcodes, 2) => Ok(int(r.opcode.into())),
        (Numbers, 1) => Ok(Value::Integer(r.value)),
        (Calls, 5) | (Access, 6) | (Strings | Numbers, 2) | (Parameters, 1) | (Interfaces, 2) => {
            Ok(int(r.offset))
        }
        (Calls, 6) | (Access, 7) | (Strings | Numbers, 3) => Ok(int(r.opcode.into())),
        _ => Err("unknown column".into()),
    }
}
