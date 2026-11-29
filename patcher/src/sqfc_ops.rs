use crate::odol::{compress, lzo};
use serde_json::Value;

const VERSION: u32 = 1;
const COMPRESSION_METHOD: u8 = 2;
const STRING_LIMIT: usize = 1 << 24;

struct Cursor<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Cursor<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        let end = self
            .pos
            .checked_add(n)
            .filter(|end| *end <= self.data.len())
            .ok_or_else(|| format!("sqfc truncated at byte {}", self.pos))?;
        let bytes = &self.data[self.pos..end];
        self.pos = end;
        Ok(bytes)
    }

    fn u8(&mut self) -> Result<u8, String> {
        Ok(self.take(1)?[0])
    }

    fn u16(&mut self) -> Result<usize, String> {
        let b = self.take(2)?;
        Ok(usize::from(u16::from_le_bytes([b[0], b[1]])))
    }

    fn u24(&mut self) -> Result<usize, String> {
        let b = self.take(3)?;
        Ok(usize::from(b[0]) | usize::from(b[1]) << 8 | usize::from(b[2]) << 16)
    }

    fn u32(&mut self) -> Result<u32, String> {
        let b = self.take(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
}

struct Replacement<'a> {
    find: &'a [u8],
    replace: &'a [u8],
    found: usize,
}

pub fn replace_string(data: &[u8], op: &Value, label: &str) -> Result<Vec<u8>, String> {
    let find = crate::op_json::string(op, "find")?;
    let replace = crate::op_json::string(op, "replace")?;
    let count = crate::op_json::int(op, "count", 1)?;
    let expected = usize::try_from(count).map_err(|e| format!("{label}: {e}"))?;
    rewrite(data, find, replace, expected).map_err(|e| format!("{label}: {e}"))
}

pub fn rewrite(data: &[u8], find: &str, replace: &str, expected: usize) -> Result<Vec<u8>, String> {
    if find.is_empty() {
        return Err("sqfc-replace-string \"find\" is empty".into());
    }
    if replace.len() >= STRING_LIMIT {
        return Err("sqfc-replace-string \"replace\" is longer than 2^24 bytes".into());
    }
    let mut edit = Replacement {
        find: find.as_bytes(),
        replace: replace.as_bytes(),
        found: 0,
    };
    let mut cursor = Cursor { data, pos: 0 };
    let version = cursor.u32()?;
    if version != VERSION {
        return Err(format!("not a compiled SQF script (version {version})"));
    }
    let mut out = data[..4].to_vec();
    while cursor.pos < data.len() {
        block(&mut cursor, &mut out, &mut edit)?;
    }
    if edit.found != expected {
        return Err(format!(
            "sqfc-replace-string expected {expected} string constant(s) equal to \"{find}\", found {}",
            edit.found
        ));
    }
    Ok(out)
}

fn block(cursor: &mut Cursor, out: &mut Vec<u8>, edit: &mut Replacement) -> Result<(), String> {
    let tag = cursor.u8()?;
    out.push(tag);
    let start = cursor.pos;
    match tag {
        0 => {
            let edited = constants(cursor, edit)?;
            out.extend(edited);
            return Ok(());
        }
        1 => return compressed_constants(cursor, out, edit),
        2 => {
            for _ in 0..cursor.u16()? {
                let len = cursor.u24()?;
                cursor.take(len)?;
            }
        }
        3 | 4 => {
            cursor.take(8)?;
        }
        5 => {
            compressed(cursor)?;
        }
        tag => {
            return Err(format!(
                "unknown sqfc block tag {tag} at byte {}",
                start - 1
            ));
        }
    }
    out.extend_from_slice(&cursor.data[start..cursor.pos]);
    Ok(())
}

fn compressed(cursor: &mut Cursor) -> Result<Vec<u8>, String> {
    let size = cursor.u32()? as usize;
    if cursor.u8()? != COMPRESSION_METHOD {
        return Err("sqfc block uses an unknown compression method".into());
    }
    let (raw, used) = lzo::decompress(&cursor.data[cursor.pos..], size)?;
    cursor.pos += used;
    Ok(raw)
}

fn compressed_constants(
    cursor: &mut Cursor,
    out: &mut Vec<u8>,
    edit: &mut Replacement,
) -> Result<(), String> {
    let start = cursor.pos;
    let raw = compressed(cursor)?;
    let mut inner = Cursor { data: &raw, pos: 0 };
    let edited = constants(&mut inner, edit)?;
    if inner.pos != raw.len() {
        return Err("sqfc constants block has trailing bytes".into());
    }
    if edited == raw {
        out.extend_from_slice(&cursor.data[start..cursor.pos]);
    } else {
        let size = u32::try_from(edited.len()).map_err(|e| e.to_string())?;
        out.extend(size.to_le_bytes());
        out.push(COMPRESSION_METHOD);
        out.extend(compress::compress(&edited));
    }
    Ok(())
}

fn constants(cursor: &mut Cursor, edit: &mut Replacement) -> Result<Vec<u8>, String> {
    let start = cursor.pos;
    let count = cursor.u16()?;
    let mut out = cursor.data[start..cursor.pos].to_vec();
    for _ in 0..count {
        constant(cursor, &mut out, edit)?;
    }
    Ok(out)
}

fn constant(cursor: &mut Cursor, out: &mut Vec<u8>, edit: &mut Replacement) -> Result<(), String> {
    let tag = cursor.u8()?;
    out.push(tag);
    let start = cursor.pos;
    match tag {
        0 => code(cursor)?,
        1 => {
            let len = cursor.u24()?;
            let text = cursor.take(len)?;
            if text == edit.find {
                edit.found += 1;
                let len = edit.replace.len();
                out.extend_from_slice(&[len as u8, (len >> 8) as u8, (len >> 16) as u8]);
                out.extend_from_slice(edit.replace);
                return Ok(());
            }
        }
        2 => {
            cursor.take(4)?;
        }
        3 => {
            cursor.take(1)?;
        }
        4 => {
            let count = cursor.u32()?;
            out.extend(count.to_le_bytes());
            for _ in 0..count {
                constant(cursor, out, edit)?;
            }
            return Ok(());
        }
        5 => {
            let len = cursor.u24()?;
            cursor.take(len)?;
        }
        tag => {
            return Err(format!(
                "unknown sqfc constant tag {tag} at byte {}",
                start - 1
            ));
        }
    }
    out.extend_from_slice(&cursor.data[start..cursor.pos]);
    Ok(())
}

fn code(cursor: &mut Cursor) -> Result<(), String> {
    cursor.take(8)?;
    for _ in 0..cursor.u32()? {
        match cursor.u8()? {
            0 => {}
            1 => {
                cursor.take(2)?;
            }
            2..=8 => {
                cursor.take(7 + 2)?;
            }
            tag => return Err(format!("unknown sqfc instruction tag {tag}")),
        }
    }
    Ok(())
}
