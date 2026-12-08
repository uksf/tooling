use crate::rap::{Class, Config, Entry, Item, MAGIC, parse};

fn compressed(out: &mut Vec<u8>, mut value: usize) {
    loop {
        let byte = u8::try_from(value & 0x7f).unwrap_or(0);
        value >>= 7;
        if value == 0 {
            out.push(byte);
            return;
        }
        out.push(byte | 0x80);
    }
}

fn asciiz(out: &mut Vec<u8>, text: &[u8]) {
    out.extend_from_slice(text);
    out.push(0);
}

fn kind(item: &Item) -> u8 {
    match item {
        Item::Str(_) => 0,
        Item::Float(_) => 1,
        Item::Int(_) => 2,
        Item::Array(_) => 3,
        Item::Variable(_) => 4,
        Item::Int64(_) => 6,
    }
}

fn item(out: &mut Vec<u8>, value: &Item) {
    match value {
        Item::Str(text) | Item::Variable(text) => asciiz(out, text),
        Item::Float(raw) | Item::Int(raw) => out.extend_from_slice(raw),
        Item::Int64(raw) => out.extend_from_slice(raw),
        Item::Array(items) => array(out, items),
    }
}

fn array(out: &mut Vec<u8>, items: &[Item]) {
    compressed(out, items.len());
    for value in items {
        out.push(kind(value));
        item(out, value);
    }
}

fn offset(out: &mut [u8], at: usize, value: usize) -> Result<(), String> {
    let value = u32::try_from(value).map_err(|_| "config larger than 4 GiB")?;
    out[at..at + 4].copy_from_slice(&value.to_le_bytes());
    Ok(())
}

fn class(out: &mut Vec<u8>, body: &Class) -> Result<(), String> {
    asciiz(out, &body.parent);
    compressed(out, body.entries.len());
    let mut children = Vec::new();
    for entry in &body.entries {
        match entry {
            Entry::Class { name, body } => {
                out.push(0);
                asciiz(out, name);
                children.push((out.len(), body));
                out.extend_from_slice(&[0; 4]);
            }
            Entry::Value { name, value } => {
                out.push(1);
                out.push(kind(value));
                asciiz(out, name);
                item(out, value);
            }
            Entry::Array {
                name,
                flags: None,
                items,
            } => {
                out.push(2);
                asciiz(out, name);
                array(out, items);
            }
            Entry::Array {
                name,
                flags: Some(flags),
                items,
            } => {
                out.push(5);
                out.extend_from_slice(&flags.to_le_bytes());
                asciiz(out, name);
                array(out, items);
            }
            Entry::Extern(name) => {
                out.push(3);
                asciiz(out, name);
            }
            Entry::Delete(name) => {
                out.push(4);
                asciiz(out, name);
            }
        }
    }
    for (at, body) in children {
        let start = out.len();
        offset(out, at, start)?;
        class(out, body)?;
    }
    Ok(())
}

pub fn write(config: &Config) -> Result<Vec<u8>, String> {
    let mut out = MAGIC.to_vec();
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&8u32.to_le_bytes());
    out.extend_from_slice(&[0; 4]);
    class(&mut out, &config.root)?;
    let enums = out.len();
    offset(&mut out, 12, enums)?;
    let count = u32::try_from(config.enums.len()).map_err(|_| "too many enums")?;
    out.extend_from_slice(&count.to_le_bytes());
    for (name, value) in &config.enums {
        asciiz(&mut out, name);
        out.extend_from_slice(value);
    }
    Ok(out)
}

pub fn parse_checked(bytes: &[u8], label: &str) -> Result<Config, String> {
    let config = parse(bytes).map_err(|e| format!("{label}: {e}"))?;
    let again = parse(&write(&config)?).map_err(|e| format!("{label}: rewrite unreadable: {e}"))?;
    if again != config {
        return Err(format!(
            "{label}: the config does not re-serialise to the same tree"
        ));
    }
    Ok(config)
}
