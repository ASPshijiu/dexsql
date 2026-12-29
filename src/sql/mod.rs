//! SQLite executes SELECTs over virtual tables. Only the current DEX files and
//! cursor positions are held while a statement runs. No APK-sized database is built.
mod source;
mod table;

use crate::{input, Options, Result};
use rusqlite::{
    hooks::{AuthAction, AuthContext, Authorization},
    limits::Limit,
    params_from_iter,
    types::ValueRef,
    Connection,
};
use std::{path::PathBuf, sync::Arc, time::Instant};

/// SQLite columns in projection order. NULL is distinct from empty text.
#[derive(Debug, PartialEq, Eq)]
pub struct SqlResult {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<Option<String>>>,
}

fn authorize(ctx: AuthContext<'_>) -> Authorization {
    match ctx.action {
        AuthAction::Select | AuthAction::Recursive | AuthAction::Read { .. } => {
            Authorization::Allow
        }
        AuthAction::Function { function_name }
            if !function_name.eq_ignore_ascii_case("load_extension") =>
        {
            Authorization::Allow
        }
        _ => Authorization::Deny,
    }
}

/// Run one read-only SQL statement. Parameters are bound as text, without substitution.
pub fn select(paths: &[PathBuf], sql: &str, args: &[&str], options: Options) -> Result<SqlResult> {
    if options.max_hits == 0 || options.max_dex_bytes == 0 {
        return Err("invalid SQL limits".into());
    }
    let inputs = input::list(paths, options.max_dex_bytes)?;
    let source = Arc::new(source::Source::new(inputs, options.max_dex_bytes));
    execute(source, sql, args, options.max_hits).map_err(|e| e.to_string())
}

fn execute(
    source: Arc<source::Source>,
    sql: &str,
    args: &[&str],
    max_rows: usize,
) -> rusqlite::Result<SqlResult> {
    let mut db = Connection::open_in_memory()?;
    table::register(&db, &source)?;
    db.execute_batch("PRAGMA query_only=ON; PRAGMA trusted_schema=OFF; PRAGMA cache_size=-2048;")?;
    db.set_limit(Limit::SQLITE_LIMIT_ATTACHED, 0)?;
    db.set_limit(Limit::SQLITE_LIMIT_LENGTH, 8 << 20)?;
    db.set_limit(Limit::SQLITE_LIMIT_SQL_LENGTH, 1 << 20)?;
    db.set_limit(Limit::SQLITE_LIMIT_COLUMN, 256)?;
    db.authorizer(Some(authorize))?;
    let deadline = source.deadline;
    db.progress_handler(50_000, Some(move || Instant::now() > deadline))?;
    let mut stmt = db.prepare(sql)?;
    if !stmt.readonly() || stmt.column_count() == 0 {
        return Err(rusqlite::Error::InvalidQuery);
    }
    let columns = stmt.column_names().map(str::to_owned).collect::<Vec<_>>();
    let mut rows = Vec::new();
    let mut budget = 16usize << 20;
    let mut cursor = stmt.query(params_from_iter(args.iter().copied()))?;
    while let Some(row) = cursor.next()? {
        if rows.len() >= max_rows {
            return Err(rusqlite::Error::ModuleError(
                "result row limit exceeded, narrow the query or add LIMIT".into(),
            ));
        }
        let mut values = Vec::with_capacity(columns.len());
        for i in 0..columns.len() {
            let value = match row.get_ref(i)? {
                ValueRef::Null => None,
                ValueRef::Integer(x) => Some(x.to_string()),
                ValueRef::Real(x) => Some(x.to_string()),
                ValueRef::Text(x) => Some(
                    std::str::from_utf8(x)
                        .map_err(|_| rusqlite::Error::ModuleError("expected UTF-8 result".into()))?
                        .to_owned(),
                ),
                ValueRef::Blob(_) => {
                    return Err(rusqlite::Error::ModuleError(
                        "use hex() for BLOB results".into(),
                    ))
                }
            };
            budget = budget
                .checked_sub(32 + value.as_ref().map_or(0, String::len))
                .ok_or_else(|| rusqlite::Error::ModuleError("result byte limit exceeded".into()))?;
            values.push(value);
        }
        rows.push(values);
    }
    Ok(SqlResult { columns, rows })
}
