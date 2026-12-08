pub(crate) const MAGIC: &[u8; 4] = b"\0raP";
const MAX_DEPTH: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Item {
    Str(Vec<u8>),
    Float([u8; 4]),
    Int([u8; 4]),
    Variable(Vec<u8>),
    Int64([u8; 8]),
    Array(Vec<Item>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Entry {
    Class {
        name: Vec<u8>,
        body: Class,
    },
    Value {
        name: Vec<u8>,
        value: Item,
    },
    Array {
        name: Vec<u8>,
        flags: Option<u32>,
        items: Vec<Item>,
    },
    Extern(Vec<u8>),
    Delete(Vec<u8>),
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Class {
    pub parent: Vec<u8>,
    pub entries: Vec<Entry>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    pub root: Class,
    pub enums: Vec<(Vec<u8>, [u8; 4])>,
}

impl Entry {
    pub fn name(&self) -> &[u8] {
        match self {
            Self::Class { name, .. } | Self::Value { name, .. } | Self::Array { name, .. } => name,
            Self::Extern(name) | Self::Delete(name) => name,
        }
    }
}

pub fn is_rapified(bytes: &[u8]) -> bool {
    bytes.starts_with(MAGIC)
}

struct Reader<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl Reader<'_> {
    fn take(&mut self, len: usize) -> Result<&[u8], String> {
        let end = self.pos.checked_add(len).ok_or("config offset overflow")?;
        let slice = self
            .bytes
            .get(self.pos..end)
            .ok_or("config runs past the end of the file")?;
        self.pos = end;
        Ok(slice)
    }

    fn byte(&mut self) -> Result<u8, String> {
        Ok(self.take(1)?[0])
    }

    fn word(&mut self) -> Result<[u8; 4], String> {
        self.take(4)?
            .try_into()
            .map_err(|_| "invalid word".to_owned())
    }

    fn u32(&mut self) -> Result<u32, String> {
        Ok(u32::from_le_bytes(self.word()?))
    }

    fn asciiz(&mut self) -> Result<Vec<u8>, String> {
        let tail = self
            .bytes
            .get(self.pos..)
            .ok_or("config runs past the end of the file")?;
        let len = tail
            .iter()
            .position(|b| *b == 0)
            .ok_or("unterminated config string")?;
        let text = tail[..len].to_vec();
        self.pos += len + 1;
        Ok(text)
    }

    fn compressed(&mut self) -> Result<usize, String> {
        let mut value = 0usize;
        for shift in (0..35).step_by(7) {
            let byte = self.byte()?;
            value |= usize::from(byte & 0x7f) << shift;
            if byte & 0x80 == 0 {
                return Ok(value);
            }
        }
        Err("compressed integer is too long".into())
    }

    fn item(&mut self, kind: u8, depth: usize) -> Result<Item, String> {
        Ok(match kind {
            0 => Item::Str(self.asciiz()?),
            1 => Item::Float(self.word()?),
            2 => Item::Int(self.word()?),
            3 => Item::Array(self.array(depth + 1)?),
            4 => Item::Variable(self.asciiz()?),
            6 => Item::Int64(self.take(8)?.try_into().map_err(|_| "invalid int64")?),
            other => return Err(format!("unknown config value type {other}")),
        })
    }

    fn array(&mut self, depth: usize) -> Result<Vec<Item>, String> {
        if depth > MAX_DEPTH {
            return Err("config arrays nest too deeply".into());
        }
        let count = self.compressed()?;
        let mut items = Vec::with_capacity(count.min(4096));
        for _ in 0..count {
            let kind = self.byte()?;
            items.push(self.item(kind, depth)?);
        }
        Ok(items)
    }

    fn entry(&mut self, depth: usize) -> Result<Entry, String> {
        Ok(match self.byte()? {
            0 => {
                let name = self.asciiz()?;
                let at = self.u32()? as usize;
                let body = self.class(at, depth + 1)?;
                Entry::Class { name, body }
            }
            1 => {
                let kind = self.byte()?;
                let name = self.asciiz()?;
                if kind == 3 {
                    return Err("config value entry with array type".into());
                }
                Entry::Value {
                    name,
                    value: self.item(kind, depth)?,
                }
            }
            2 => Entry::Array {
                name: self.asciiz()?,
                flags: None,
                items: self.array(depth)?,
            },
            3 => Entry::Extern(self.asciiz()?),
            4 => Entry::Delete(self.asciiz()?),
            5 => {
                let flags = Some(self.u32()?);
                Entry::Array {
                    name: self.asciiz()?,
                    flags,
                    items: self.array(depth)?,
                }
            }
            other => return Err(format!("unknown config entry type {other}")),
        })
    }

    fn class(&mut self, offset: usize, depth: usize) -> Result<Class, String> {
        if depth > MAX_DEPTH {
            return Err("config classes nest too deeply".into());
        }
        let back = self.pos;
        self.pos = offset;
        let parent = self.asciiz()?;
        let count = self.compressed()?;
        let mut entries = Vec::with_capacity(count.min(4096));
        for _ in 0..count {
            entries.push(self.entry(depth)?);
        }
        self.pos = back;
        Ok(Class { parent, entries })
    }
}

pub fn parse(bytes: &[u8]) -> Result<Config, String> {
    if !is_rapified(bytes) {
        return Err("not a rapified config".into());
    }
    let mut reader = Reader { bytes, pos: 4 };
    if reader.u32()? != 0 || reader.u32()? != 8 {
        return Err("unexpected rapified config header".into());
    }
    let enum_offset = reader.u32()? as usize;
    let root = reader.class(16, 0)?;
    let mut enums = Vec::new();
    if enum_offset != 0 && enum_offset < bytes.len() {
        reader.pos = enum_offset;
        for _ in 0..reader.u32()? {
            enums.push((reader.asciiz()?, reader.word()?));
        }
    }
    Ok(Config { root, enums })
}
