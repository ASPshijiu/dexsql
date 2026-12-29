//! Walk DEX code units without confusing payload data with instructions.
use crate::{dex::Bytes, Result};

/// One end offset per DEX string. Most strings match no rules.
#[derive(Default)]
pub struct StringHits {
    pub ends: Vec<u32>,
    pub tokens: Vec<u32>,
}
impl StringHits {
    fn get(&self, id: usize) -> Result<&[u32]> {
        let end = *self.ends.get(id).ok_or("bad const-string index")?;
        let start = if id == 0 { 0 } else { self.ends[id - 1] };
        Ok(&self.tokens[start as usize..end as usize])
    }
}

#[derive(Default)]
pub struct Facts {
    pub tokens: Vec<u32>,
    pub calls: Vec<u32>,
    pub reads: Vec<u32>,
    pub writes: Vec<u32>,
    pub numbers: Vec<i64>,
    pub ops: Vec<u8>,
}
#[derive(Default)]
pub struct Needs {
    pub strings: bool,
    pub calls: bool,
    pub fields: bool,
    pub numbers: bool,
    pub ops: bool,
}
impl Facts {
    pub fn clear(&mut self) {
        self.tokens.clear();
        self.calls.clear();
        self.reads.clear();
        self.writes.clear();
        self.numbers.clear();
        self.ops.clear();
    }
    pub fn decode(&mut self, b: Bytes, n: &Needs, pattern_ids: &StringHits) -> Result<()> {
        walk(b, n, |_, op, atom| {
            if n.ops {
                self.ops.push(op)
            }
            match atom {
                Atom::Text(id) => self.tokens.extend_from_slice(pattern_ids.get(id as usize)?),
                Atom::Call(id) => self.calls.push(id),
                Atom::Read(id) => self.reads.push(id),
                Atom::Write(id) => self.writes.push(id),
                Atom::Number(v) => self.numbers.push(v),
                Atom::Other => {}
            }
            Ok(())
        })
    }
}

#[derive(Clone, Copy)]
pub enum Atom {
    Text(u32),
    Call(u32),
    Read(u32),
    Write(u32),
    Number(i64),
    Other,
}

/// Visit real instructions, reporting offsets in 16-bit DEX code units.
pub fn walk(b: Bytes, n: &Needs, mut visit: impl FnMut(u32, u8, Atom) -> Result<()>) -> Result<()> {
    let mut pos = 0;
    while pos < b.0.len() {
        let unit = b.u16(pos)?;
        let op = unit as u8;
        let width = match op {
            0 if unit != 0 => match unit {
                0x100 => 4 + 2 * usize::from(b.u16(pos + 2)?),
                0x200 => 2 + 4 * usize::from(b.u16(pos + 2)?),
                0x300 => {
                    let len = (b.u32(pos + 4)? as usize)
                        .checked_mul(b.u16(pos + 2)? as usize)
                        .ok_or("bad array payload")?;
                    4 + len.div_ceil(2)
                }
                _ => return Err("unknown payload".into()),
            },
            0x18 => 5,
            0xfa | 0xfb => 4,
            0x03
            | 0x06
            | 0x09
            | 0x14
            | 0x17
            | 0x1b
            | 0x24..=0x26
            | 0x2a..=0x2c
            | 0x6e..=0x72
            | 0x74..=0x78
            | 0xfc
            | 0xfd => 3,
            0x02
            | 0x05
            | 0x08
            | 0x13
            | 0x15
            | 0x16
            | 0x19
            | 0x1a
            | 0x1c
            | 0x1f
            | 0x20
            | 0x22
            | 0x23
            | 0x29
            | 0x2d..=0x3d
            | 0x44..=0x6d
            | 0x90..=0xaf
            | 0xd0..=0xe2
            | 0xfe
            | 0xff => 2,
            0x3e..=0x43 | 0x73 | 0x79..=0x7a | 0xe3..=0xf9 => {
                return Err(format!("unsupported opcode {op:02x}"))
            }
            _ => 1,
        };
        if width > (b.0.len() - pos) / 2 {
            return Err("truncated instruction".into());
        }
        if op != 0 || unit == 0 {
            let arg = || b.u16(pos + 2);
            let atom = match op {
                0x1a if n.strings => Atom::Text(arg()?.into()),
                0x1b if n.strings => Atom::Text(b.u32(pos + 2)?),
                0x6e..=0x72 | 0x74..=0x78 | 0xfa | 0xfb if n.calls => Atom::Call(arg()?.into()),
                0x52..=0x58 | 0x60..=0x66 if n.fields => Atom::Read(arg()?.into()),
                0x59..=0x5f | 0x67..=0x6d if n.fields => Atom::Write(arg()?.into()),
                0x12..=0x19 if n.numbers => Atom::Number(match op {
                    0x12 => (unit as i16 >> 12) as i64,
                    0x13 | 0x16 => arg()? as i16 as i64,
                    0x14 | 0x17 => b.u32(pos + 2)? as i32 as i64,
                    0x15 => (arg()? as i16 as i64) << 16,
                    0x18 => i64::from_le_bytes(b.slice(pos + 2, 8)?.try_into().unwrap()),
                    _ => (arg()? as i64) << 48,
                }),
                _ => Atom::Other,
            };
            visit((pos / 2) as u32, op, atom)?;
        }
        pos += width * 2;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn payload_is_data_and_truncated_operands_are_rejected() {
        let needs = Needs {
            calls: true,
            ops: true,
            ..Default::default()
        };
        let mut facts = Facts::default();
        // Three 16-bit elements that resemble an invoke-static.
        let data = [0, 3, 2, 0, 3, 0, 0, 0, 0x71, 0, 0x10, 0, 0, 0, 0x0e, 0];
        facts
            .decode(Bytes(&data), &needs, &StringHits::default())
            .unwrap();
        assert!(facts.calls.is_empty());
        assert_eq!(facts.ops, [0x0e]);
        for raw in [&data[..10], &[0x71, 0, 1, 0], &[0, 1, 0, 0], &[0, 2, 3, 0]] {
            assert!(facts
                .decode(Bytes(raw), &needs, &StringHits::default())
                .is_err());
        }
    }
}
