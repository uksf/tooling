use std::collections::HashSet;

const ASSETS: [&str; 15] = [
    "p3d", "paa", "pac", "rvmat", "wss", "ogg", "wav", "lip", "rtm", "bisurf", "jpg", "png", "tga",
    "emat", "ptc",
];
const SOURCES: [&str; 6] = ["hpp", "h", "hh", "cpp", "inc", "dep"];

#[derive(PartialEq, Eq, Clone, Copy)]
pub enum Kind {
    Asset,
    Source,
    Root,
}

pub fn kind(name: &[u8]) -> Kind {
    let lower = String::from_utf8_lossy(name).to_ascii_lowercase();
    let ext = lower.rsplit_once('.').map_or("", |(_, e)| e);
    if lower.ends_with("config.cpp") || SOURCES.contains(&ext) {
        Kind::Source
    } else if ASSETS.contains(&ext) {
        Kind::Asset
    } else {
        Kind::Root
    }
}

pub fn normalise(path: &[u8]) -> Vec<u8> {
    let mut out: Vec<u8> = path
        .iter()
        .map(|b| {
            if *b == b'/' {
                b'\\'
            } else {
                b.to_ascii_lowercase()
            }
        })
        .collect();
    let lead = out.iter().take_while(|b| **b == b'\\').count();
    out.drain(..lead);
    out
}

fn path_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.' | b'\\' | b'/' | b' ')
}

#[derive(Default)]
pub struct Refs {
    tokens: HashSet<Vec<u8>>,
    wild: Vec<Vec<u8>>,
}

impl Refs {
    pub fn add(&mut self, data: &[u8]) {
        let mut start = 0;
        while start < data.len() {
            if !path_byte(data[start]) {
                start += 1;
                continue;
            }
            let end = data[start..]
                .iter()
                .position(|b| !path_byte(*b))
                .map_or(data.len(), |n| start + n);
            let run = &data[start..end];
            if run.len() >= 5 && run.iter().any(|b| *b == b'\\' || *b == b'/') {
                for part in run.split(|b| *b == b' ').chain(std::iter::once(run)) {
                    let token = normalise(part.trim_ascii());
                    if token.len() >= 5 {
                        if data.get(end) == Some(&b'%')
                            && part.as_ptr_range().end == run.as_ptr_range().end
                        {
                            self.wild.push(token.clone());
                        }
                        self.tokens.insert(token);
                    }
                }
            }
            start = end;
        }
    }

    pub fn reaches(&self, path: &[u8]) -> bool {
        let bare = path
            .iter()
            .rposition(|b| *b == b'.')
            .filter(|dot| !path[*dot..].contains(&b'\\'))
            .map_or(path, |dot| &path[..dot]);
        self.tokens.contains(path)
            || self.tokens.contains(bare)
            || self.wild.iter().any(|w| path.starts_with(w))
    }
}

pub struct Asset<'a> {
    pub path: Vec<u8>,
    pub data: &'a [u8],
}

pub fn closure(mut refs: Refs, assets: &[Asset], exclude: &HashSet<usize>) -> HashSet<usize> {
    let mut reached = HashSet::new();
    loop {
        let found: Vec<usize> = assets
            .iter()
            .enumerate()
            .filter(|(i, a)| !reached.contains(i) && !exclude.contains(i) && refs.reaches(&a.path))
            .map(|(i, _)| i)
            .collect();
        if found.is_empty() {
            return reached;
        }
        for index in found {
            refs.add(assets[index].data);
            reached.insert(index);
        }
    }
}
