use crate::{dex::Dex, input::Input, Result};
use std::{
    hash::{DefaultHasher, Hash, Hasher},
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, Instant},
};

type Buffer = Arc<Vec<u8>>;

struct File {
    input: Input,
    // Hashes only narrow the search. Always compare the actual class descriptor.
    owners: OnceLock<Vec<(u64, u32)>>,
}

pub(super) struct Source {
    files: Vec<File>,
    pool: Mutex<Vec<(usize, Buffer)>>,
    budget: usize,
    pub deadline: Instant,
}

fn hash(name: &str) -> u64 {
    let mut h = DefaultHasher::new();
    name.hash(&mut h);
    h.finish()
}

impl Source {
    pub fn new(inputs: Vec<Input>, budget: usize) -> Self {
        Self {
            files: inputs
                .into_iter()
                .map(|input| File {
                    input,
                    owners: OnceLock::new(),
                })
                .collect(),
            pool: Mutex::default(),
            budget,
            deadline: Instant::now() + Duration::from_secs(90),
        }
    }

    pub fn len(&self) -> usize {
        self.files.len()
    }

    pub fn label(&self, id: usize) -> &str {
        &self.files[id].input.label
    }

    /// Cursors on the same DEX share bytes. Never evict a file pinned by another
    /// cursor or silently exceed the caller's DEX budget during a JOIN.
    pub fn load(&self, id: usize) -> Result<Buffer> {
        if Instant::now() > self.deadline {
            return Err("SQL time limit exceeded".into());
        }
        let mut pool = self.pool.lock().map_err(|_| "DEX cache unavailable")?;
        if let Some((_, bytes)) = pool.iter().find(|(index, _)| *index == id) {
            return Ok(bytes.clone());
        }
        // A sequential cursor never needs its previous DEX again. Keep only
        // buffers held by active JOIN cursors when switching to a new file.
        pool.retain(|(_, b)| Arc::strong_count(b) > 1);
        let input = &self.files[id].input;
        if pool.iter().map(|(_, b)| b.len()).sum::<usize>() + input.size > self.budget {
            return Err("active SQL cursors exceed DEX byte budget".into());
        }
        let buffer = Arc::new(input.load().map_err(|e| format!("{}: {e}", input.label))?);
        pool.push((id, buffer.clone()));
        Ok(buffer)
    }

    /// A compact, per-file directory is built only for keyed class/member lookups.
    pub fn classes(&self, id: usize, owner: &str) -> Result<Vec<u32>> {
        let file = &self.files[id];
        if file.owners.get().is_none() {
            let bytes = self.load(id)?;
            let dex = Dex::parse(&bytes)?;
            let mut entries = Vec::with_capacity(dex.class_count() as usize);
            for i in 0..dex.class_count() {
                entries.push((hash(&dex.ty(dex.class(i)?.ty)?), i));
            }
            entries.sort_unstable();
            let _ = file.owners.set(entries);
        }
        let index = file.owners.get().ok_or("class directory unavailable")?;
        let key = hash(owner);
        let start = index.partition_point(|&(v, _)| v < key);
        Ok(index[start..]
            .iter()
            .take_while(|(v, _)| *v == key)
            .map(|(_, i)| *i)
            .collect())
    }
}
