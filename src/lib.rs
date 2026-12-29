//! Bounded, read-only Android DEX queries. Each scan owns and drops its working set.
mod bridge;
mod code;
mod dex;
mod engine;
mod input;
mod query;
mod sql;
pub use sql::{select, SqlResult};
use std::path::PathBuf;
type Result<T> = std::result::Result<T, String>;

/// Limits for a single batch. The DEX budget covers uncompressed input buffers, not process RSS.
#[derive(Debug, Clone, Copy)]
pub struct Options {
    pub threads: usize,
    pub max_dex_bytes: usize,
    pub max_hits: usize,
}
impl Default for Options {
    fn default() -> Self {
        Self {
            threads: 2,
            max_dex_bytes: 64 << 20,
            max_hits: 100_000,
        }
    }
}

/// Return one sorted descriptor set per statement. Errors discard the entire batch.
pub fn scan(paths: &[PathBuf], sql: &[&str], options: Options) -> Result<Vec<Vec<String>>> {
    if !(1..=8).contains(&options.threads) || options.max_hits == 0 || options.max_dex_bytes == 0 {
        return Err("invalid scan options".into());
    }
    if sql.is_empty() || sql.len() > 8192 {
        return Err("expected 1–8192 queries".into());
    }
    let queries = sql
        .iter()
        .enumerate()
        .map(|(i, s)| query::parse(s).map_err(|e| format!("query {}: {e}", i + 1)))
        .collect::<Result<Vec<_>>>()?;
    let inputs = input::list(paths, options.max_dex_bytes)?;
    Ok(
        engine::run(&inputs, &queries.iter().collect::<Vec<_>>(), options)?
            .into_iter()
            .map(|set| set.into_iter().collect())
            .collect(),
    )
}
