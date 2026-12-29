use crate::Result;
use std::{
    fs::File,
    io::{BufReader, Read, Seek, SeekFrom},
    path::PathBuf,
};
use zip::{CompressionMethod, ZipArchive};

pub struct Input {
    path: PathBuf,
    offset: u64,
    compressed: u64,
    pub size: usize,
    deflated: bool,
    crc: Option<u32>,
    pub label: String,
}
fn dex_name(name: &str) -> bool {
    name.strip_prefix("classes")
        .and_then(|s| s.strip_suffix(".dex"))
        .is_some_and(|s| s.bytes().all(|b| b.is_ascii_digit()))
}
fn message(e: impl std::fmt::Display) -> String {
    e.to_string()
}
fn checked_size(size: u64, limit: usize) -> Result<usize> {
    if size > limit as u64 {
        return Err("DEX exceeds active byte budget".into());
    }
    Ok(size as usize)
}
pub fn list(paths: &[PathBuf], limit: usize) -> Result<Vec<Input>> {
    let mut inputs = Vec::new();
    for path in paths {
        let mut file = File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let mut magic = [0u8; 4];
        file.read_exact(&mut magic).map_err(message)?;
        if magic == *b"dex\n" {
            let len = file.metadata().map_err(message)?.len();
            inputs.push(Input {
                path: path.clone(),
                offset: 0,
                compressed: len,
                size: checked_size(len, limit)?,
                deflated: false,
                crc: None,
                label: path.display().to_string(),
            });
            continue;
        }
        let mut zip = ZipArchive::new(BufReader::new(file)).map_err(message)?;
        let names: Vec<_> = zip
            .file_names()
            .filter(|s| dex_name(s))
            .map(str::to_owned)
            .collect();
        for name in names {
            let index = zip.index_for_name(&name).ok_or("missing ZIP entry")?;
            let entry = zip.by_index_raw(index).map_err(message)?;
            if entry.encrypted() {
                return Err("encrypted ZIP members unsupported".into());
            }
            let deflated = match entry.compression() {
                CompressionMethod::Stored => false,
                CompressionMethod::Deflated => true,
                _ => return Err("unsupported DEX compression".into()),
            };
            inputs.push(Input {
                path: path.clone(),
                offset: entry.data_start(),
                compressed: entry.compressed_size(),
                size: checked_size(entry.size(), limit)?,
                deflated,
                crc: Some(entry.crc32()),
                label: format!("{}!{name}", path.display()),
            });
        }
    }
    if inputs.is_empty() {
        return Err("no DEX entries".into());
    }
    Ok(inputs)
}
impl Input {
    pub fn load(&self) -> Result<Vec<u8>> {
        let mut file = File::open(&self.path).map_err(message)?;
        file.seek(SeekFrom::Start(self.offset)).map_err(message)?;
        let input = file.take(self.compressed);
        let mut reader: Box<dyn Read> = if self.deflated {
            Box::new(flate2::read::DeflateDecoder::new(input))
        } else {
            Box::new(input)
        };
        let mut bytes = Vec::new();
        bytes.try_reserve_exact(self.size).map_err(message)?;
        bytes.resize(self.size, 0);
        reader.read_exact(&mut bytes).map_err(message)?;
        if reader.read(&mut [0]).map_err(message)? != 0
            || self.crc.is_some_and(|c| c != crc32fast::hash(&bytes))
        {
            return Err("DEX size or CRC mismatch".into());
        }
        Ok(bytes)
    }
}
