use sha1::{Digest, Sha1};

const VERSION: u32 = 0x5665_7273;

pub struct File<'a> {
    pub name: &'a [u8],
    pub timestamp: u32,
    pub data: &'a [u8],
}

fn zero_string(bytes: &[u8], pos: &mut usize) -> Result<Vec<u8>, String> {
    let tail = bytes.get(*pos..).ok_or("unterminated PBO header")?;
    let len = tail
        .iter()
        .position(|b| *b == 0)
        .ok_or("unterminated PBO header")?;
    *pos += len + 1;
    Ok(tail[..len].to_vec())
}

pub type Properties = Vec<(Vec<u8>, Vec<u8>)>;

pub fn properties(bytes: &[u8]) -> Result<Properties, String> {
    let mut pos = 0;
    let mut result = Vec::new();
    if zero_string(bytes, &mut pos)?.is_empty()
        && bytes.get(pos..pos + 4) == Some(&VERSION.to_le_bytes()[..])
    {
        pos += 20;
        loop {
            let key = zero_string(bytes, &mut pos)?;
            if key.is_empty() {
                break;
            }
            result.push((key, zero_string(bytes, &mut pos)?));
        }
    }
    Ok(result)
}

fn word(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_le_bytes());
}

pub fn write(properties: &[(Vec<u8>, Vec<u8>)], files: &[File]) -> Result<Vec<u8>, String> {
    let mut out = vec![0];
    for value in [VERSION, 0, 0, 0, 0] {
        word(&mut out, value);
    }
    for (key, value) in properties {
        out.extend_from_slice(key);
        out.push(0);
        out.extend_from_slice(value);
        out.push(0);
    }
    out.push(0);
    for file in files {
        if file.name.is_empty() || file.name.contains(&0) {
            return Err("PBO entry name is empty or holds a zero byte".into());
        }
        let size = u32::try_from(file.data.len()).map_err(|_| "entry too large")?;
        out.extend_from_slice(file.name);
        out.push(0);
        for value in [0, size, 0, file.timestamp, size] {
            word(&mut out, value);
        }
    }
    out.extend_from_slice(&[0; 21]);
    for file in files {
        out.extend_from_slice(file.data);
    }
    let hash = Sha1::digest(&out);
    out.push(0);
    out.extend_from_slice(&hash);
    Ok(out)
}
