//! Checked views over one DEX. A file-local index never escapes this module's caller.
use crate::Result;
use std::borrow::Cow;

#[derive(Clone, Copy)]
pub struct Bytes<'a>(pub &'a [u8]);
impl<'a> Bytes<'a> {
    pub fn slice(self, pos: usize, len: usize) -> Result<&'a [u8]> {
        self.0
            .get(pos..pos.checked_add(len).ok_or("offset overflow")?)
            .ok_or_else(|| "truncated DEX".into())
    }
    pub fn u16(self, pos: usize) -> Result<u16> {
        Ok(u16::from_le_bytes(self.slice(pos, 2)?.try_into().unwrap()))
    }
    pub fn u32(self, pos: usize) -> Result<u32> {
        Ok(u32::from_le_bytes(self.slice(pos, 4)?.try_into().unwrap()))
    }
    fn leb(self, pos: &mut usize) -> Result<u32> {
        let mut value = 0;
        for shift in (0..=28).step_by(7) {
            let b = *self.0.get(*pos).ok_or("truncated ULEB128")?;
            *pos += 1;
            if shift == 28 && b > 15 {
                return Err("overflowing ULEB128".into());
            }
            value |= u32::from(b & 127) << shift;
            if b < 128 {
                return Ok(value);
            }
        }
        Err("unterminated ULEB128".into())
    }
}

#[derive(Clone, Copy)]
struct Table {
    start: usize,
    count: u32,
    width: usize,
}
impl Table {
    fn new(b: Bytes, at: usize, width: usize) -> Result<Self> {
        let count = b.u32(at)?;
        let start = b.u32(at + 4)? as usize;
        b.slice(
            start,
            (count as usize)
                .checked_mul(width)
                .ok_or("oversize table")?,
        )?;
        Ok(Self {
            start,
            count,
            width,
        })
    }
    fn at(self, i: u32) -> Result<usize> {
        if i >= self.count {
            return Err("invalid DEX index".into());
        }
        Ok(self.start + i as usize * self.width)
    }
}

pub struct Dex<'a> {
    bytes: Bytes<'a>,
    strings: Table,
    types: Table,
    protos: Table,
    fields: Table,
    methods: Table,
    classes: Table,
}
#[derive(Clone, Copy)]
pub struct Member {
    pub owner: u32,
    pub name: u32,
    pub ty: u32,
}
pub struct Class {
    pub ty: u32,
    pub flags: u32,
    pub parent: Option<u32>,
    data: usize,
}

impl<'a> Dex<'a> {
    pub fn parse(raw: &'a [u8]) -> Result<Self> {
        let b = Bytes(raw);
        if b.slice(0, 4)? != b"dex\n"
            || !matches!(
                b.slice(4, 4)?,
                b"035\0" | b"037\0" | b"038\0" | b"039\0" | b"040\0"
            )
        {
            return Err("expected standard DEX 035, 037–040".into());
        }
        if b.u32(32)? as usize != raw.len() || b.u32(36)? != 112 || b.u32(40)? != 0x12345678 {
            return Err("invalid DEX header".into());
        }
        Ok(Self {
            bytes: b,
            strings: Table::new(b, 56, 4)?,
            types: Table::new(b, 64, 4)?,
            protos: Table::new(b, 72, 12)?,
            fields: Table::new(b, 80, 8)?,
            methods: Table::new(b, 88, 8)?,
            classes: Table::new(b, 96, 32)?,
        })
    }
    pub fn raw_string(&self, id: u32) -> Result<&'a [u8]> {
        let mut start = self.bytes.u32(self.strings.at(id)?)? as usize;
        self.bytes.leb(&mut start)?;
        let tail = self.bytes.0.get(start..).ok_or("missing string")?;
        let n = tail
            .iter()
            .position(|&c| c == 0)
            .ok_or("unterminated string")?;
        Ok(&tail[..n])
    }
    pub fn string(&self, id: u32) -> Result<Cow<'a, str>> {
        cesu8::from_java_cesu8(self.raw_string(id)?).map_err(|_| "invalid MUTF-8 descriptor".into())
    }
    /// Java literals can contain unpaired UTF-16 surrogates. SQLite TEXT
    /// cannot represent those. Repair only those code units, leaving paired
    /// surrogates, encoded NULs and all identifiers alone.
    pub fn literal(&self, id: u32) -> Result<Cow<'a, str>> {
        let raw = self.raw_string(id)?;
        if let Ok(s) = cesu8::from_java_cesu8(raw) {
            return Ok(s);
        }
        let mut fixed = raw.to_vec();
        let mut i = 0;
        while i < fixed.len() {
            match &fixed[i..] {
                [0xed, 0xa0..=0xaf, 0x80..=0xbf, 0xed, 0xb0..=0xbf, 0x80..=0xbf, ..] => i += 6,
                [0xed, 0xa0..=0xbf, 0x80..=0xbf, ..] => {
                    fixed[i..i + 3].copy_from_slice("�".as_bytes());
                    i += 3;
                }
                _ => i += 1,
            }
        }
        cesu8::from_java_cesu8(&fixed)
            .map(|s| Cow::Owned(s.into_owned()))
            .map_err(|_| "invalid MUTF-8 literal".into())
    }
    pub fn ty(&self, id: u32) -> Result<Cow<'a, str>> {
        self.string(self.bytes.u32(self.types.at(id)?)?)
    }
    pub fn class_count(&self) -> u32 {
        self.classes.count
    }
    pub fn string_count(&self) -> u32 {
        self.strings.count
    }
    pub fn member_count(&self, method: bool) -> u32 {
        if method {
            self.methods.count
        } else {
            self.fields.count
        }
    }
    pub fn proto_count(&self) -> u32 {
        self.protos.count
    }
    pub fn class(&self, id: u32) -> Result<Class> {
        let offset = self.classes.at(id)?;
        let parent = self.bytes.u32(offset + 8)?;
        Ok(Class {
            ty: self.bytes.u32(offset)?,
            flags: self.bytes.u32(offset + 4)?,
            parent: (parent != u32::MAX).then_some(parent),
            data: self.bytes.u32(offset + 24)? as usize,
        })
    }
    pub fn interfaces(&self, class: u32) -> Result<Vec<u32>> {
        self.type_list(self.bytes.u32(self.classes.at(class)? + 12)? as usize)
    }
    pub fn parameters(&self, proto: u32) -> Result<Vec<u32>> {
        self.type_list(self.bytes.u32(self.protos.at(proto)? + 8)? as usize)
    }
    pub fn returns(&self, proto: u32) -> Result<u32> {
        self.bytes.u32(self.protos.at(proto)? + 4)
    }
    fn type_list(&self, start: usize) -> Result<Vec<u32>> {
        if start == 0 {
            return Ok(Vec::new());
        }
        let n = self.bytes.u32(start)? as usize;
        if n > 65535 {
            return Err("excessive type count".into());
        }
        (0..n)
            .map(|i| self.bytes.u16(start + 4 + i * 2).map(u32::from))
            .collect()
    }
    pub fn member(&self, id: u32, method: bool) -> Result<Member> {
        let off = if method { self.methods } else { self.fields }.at(id)?;
        Ok(Member {
            owner: self.bytes.u16(off)?.into(),
            ty: self.bytes.u16(off + 2)?.into(),
            name: self.bytes.u32(off + 4)?,
        })
    }
    pub fn signature(&self, id: u32) -> Result<(String, usize)> {
        let offset = self.protos.at(id)?;
        let params = self.bytes.u32(offset + 8)? as usize;
        let count = if params == 0 {
            0
        } else {
            self.bytes.u32(params)? as usize
        };
        if count > 65535 {
            return Err("excessive parameter count".into());
        }
        let mut proto = String::from("(");
        for i in 0..count {
            proto.push_str(&self.ty(self.bytes.u16(params + 4 + i * 2)?.into())?);
            if proto.len() > 1 << 20 {
                return Err("excessive prototype length".into());
            }
        }
        proto.push(')');
        proto.push_str(&self.ty(self.bytes.u32(offset + 4)?)?);
        Ok((proto, count))
    }
    pub fn descriptor(&self, id: u32, method: bool) -> Result<String> {
        let m = self.member(id, method)?;
        let owner = self.ty(m.owner)?;
        let name = self.string(m.name)?;
        if method {
            Ok(format!("{owner}->{name}{}", self.signature(m.ty)?.0))
        } else {
            Ok(format!("{owner}->{name}:{}", self.ty(m.ty)?))
        }
    }
    /// The four encoded arrays each restart their delta sequence at zero.
    pub fn declarations(
        &self,
        class: &Class,
        mut visit: impl FnMut(bool, u32, u32, u32) -> Result<()>,
    ) -> Result<()> {
        let mut pos = class.data;
        if pos == 0 {
            return Ok(());
        }
        let mut sizes = [0u32; 4];
        for count in &mut sizes {
            *count = self.bytes.leb(&mut pos)?;
        }
        for (kind, count) in sizes.into_iter().enumerate() {
            let mut id = 0u32;
            let method = kind >= 2;
            for _ in 0..count {
                id = id
                    .checked_add(self.bytes.leb(&mut pos)?)
                    .ok_or("member overflow")?;
                let flags = self.bytes.leb(&mut pos)?;
                let code = if method { self.bytes.leb(&mut pos)? } else { 0 };
                if self.member(id, method)?.owner != class.ty {
                    return Err("member declared by different class".into());
                }
                visit(method, id, flags, code)?;
            }
        }
        Ok(())
    }
    pub fn instructions(&self, off: u32) -> Result<Bytes<'a>> {
        let start = off as usize;
        let count = self.bytes.u32(start + 12)? as usize;
        Ok(Bytes(self.bytes.slice(
            start + 16,
            count.checked_mul(2).ok_or("oversized code")?,
        )?))
    }
}
