use crate::{
    pbo::Pbo,
    pbo_write::{self, File},
    rap,
    rap_write::{parse_checked, write},
    repack_assets::{Asset, Kind, Refs, closure, kind, normalise},
    repack_config::{EditReport, edit, plan},
};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{collections::HashSet, fmt::Write as _, fs, path::Path};

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Source {
    pub pbo: String,
    pub sha256: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Recipe {
    pub output: String,
    pub prefix: String,
    pub sources: Vec<Source>,
    pub drop_classes: Vec<String>,
}

struct Item {
    name: Vec<u8>,
    timestamp: u32,
    data: Vec<u8>,
}

fn text(bytes: &[u8]) -> String {
    bytes.iter().map(|b| char::from(*b)).collect()
}

fn subfolder(prefix: &[u8], source: &[u8]) -> Result<Vec<u8>, String> {
    let (want, have) = (normalise(prefix), normalise(source));
    if have == want {
        return Ok(Vec::new());
    }
    if have.starts_with(&want) && have.get(want.len()) == Some(&b'\\') {
        let skip = source.iter().take_while(|b| **b == b'\\').count();
        return Ok(source[skip + want.len() + 1..]
            .iter()
            .map(|b| if *b == b'/' { b'\\' } else { *b })
            .collect());
    }
    Err(format!(
        "source prefix '{}' is not under '{}'",
        text(source),
        text(prefix)
    ))
}

fn load(recipe: &Recipe, dir: &Path) -> Result<(Vec<Item>, pbo_write::Properties), String> {
    let mut items = Vec::new();
    let mut seen = HashSet::new();
    let mut properties = None;
    for source in &recipe.sources {
        let path = dir.join(&source.pbo);
        let bytes = fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        let sha = format!("{:x}", Sha256::digest(&bytes));
        if !sha.eq_ignore_ascii_case(&source.sha256) {
            return Err(format!(
                "{}: sha256 {sha} does not match the recipe pin; review the recipe against the new upstream",
                source.pbo
            ));
        }
        if properties.is_none() {
            properties = Some(pbo_write::properties(&bytes)?);
        }
        let pbo = Pbo::parse(bytes).map_err(|e| format!("{}: {e}", source.pbo))?;
        if !pbo.trailer_valid() {
            return Err(format!("{}: trailer hash is not valid", source.pbo));
        }
        let sub = subfolder(recipe.prefix.as_bytes(), &pbo.prefix)?;
        for (index, entry) in pbo.entries.iter().enumerate() {
            let mut name = sub.clone();
            if !name.is_empty() {
                name.push(b'\\');
            }
            name.extend_from_slice(&entry.name);
            if !seen.insert(normalise(&name)) {
                return Err(format!("two sources hold '{}'", text(&name)));
            }
            let data = pbo
                .data(index)
                .map_err(|e| format!("{}: {e}", text(&name)))?;
            items.push(Item {
                name,
                timestamp: entry.timestamp,
                data,
            });
        }
    }
    let mut properties = properties.ok_or("the recipe lists no sources")?;
    properties.retain(|(k, _)| !k.eq_ignore_ascii_case(b"prefix"));
    properties.insert(0, (b"prefix".to_vec(), recipe.prefix.clone().into_bytes()));
    Ok((items, properties))
}

fn is_config(item: &Item) -> bool {
    let lower = item.name.to_ascii_lowercase();
    (lower == b"config.bin" || lower.ends_with(b"\\config.bin")) && rap::is_rapified(&item.data)
}

pub fn run(recipe: &Recipe, dir: &Path, out: &Path) -> Result<String, String> {
    let (mut items, properties) = load(recipe, dir)?;
    let mut configs = Vec::new();
    for (index, item) in items.iter().enumerate().filter(|(_, i)| is_config(i)) {
        configs.push((index, parse_checked(&item.data, &text(&item.name))?));
    }
    let drop = plan(
        &configs.iter().map(|(_, c)| c).collect::<Vec<_>>(),
        &recipe.drop_classes,
    )?;
    let mut report = EditReport::default();
    for (index, config) in &mut configs {
        edit(config, &drop, &text(&items[*index].name), &mut report);
        items[*index].data = write(config)?;
    }
    let prefix = normalise(recipe.prefix.as_bytes());
    let full = |name: &[u8]| {
        let mut path = prefix.clone();
        path.push(b'\\');
        path.extend(normalise(name));
        path
    };
    let assets: Vec<(usize, Asset)> = items
        .iter()
        .enumerate()
        .filter(|(_, i)| kind(&i.name) == Kind::Asset)
        .map(|(n, i)| {
            (
                n,
                Asset {
                    path: full(&i.name),
                    data: &i.data,
                },
            )
        })
        .collect();
    let (indices, assets): (Vec<usize>, Vec<Asset>) = assets.into_iter().unzip();
    let mut roots = Refs::default();
    for item in items.iter().filter(|i| kind(&i.name) == Kind::Root) {
        roots.add(&item.data);
    }
    let kept = closure(roots, &assets, &HashSet::new());
    let mut dropped = Refs::default();
    for value in &report.dropped_strings {
        dropped.add(value);
    }
    let removed: HashSet<usize> = closure(dropped, &assets, &kept)
        .into_iter()
        .map(|a| indices[a])
        .collect();
    let files: Vec<File> = items
        .iter()
        .enumerate()
        .filter(|(n, _)| !removed.contains(n))
        .map(|(_, i)| File {
            name: &i.name,
            timestamp: i.timestamp,
            data: &i.data,
        })
        .collect();
    let bytes = pbo_write::write(&properties, &files)?;
    let check = Pbo::parse(bytes.clone()).map_err(|e| format!("output unreadable: {e}"))?;
    if !check.trailer_valid() || check.entries.len() != files.len() {
        return Err("output PBO does not read back".into());
    }
    fs::create_dir_all(out).map_err(|e| format!("{}: {e}", out.display()))?;
    let target = out.join(&recipe.output);
    fs::write(&target, &bytes).map_err(|e| format!("{}: {e}", target.display()))?;
    let mut log = String::new();
    let source_size: usize = items.iter().map(|i| i.data.len()).sum();
    let _ = writeln!(
        log,
        "{} <- {} sources, prefix {}",
        recipe.output,
        recipe.sources.len(),
        recipe.prefix
    );
    let _ = writeln!(
        log,
        "classes listed {}, descendants {}",
        drop.listed.len(),
        drop.descendants.len()
    );
    for (class, parent) in &drop.descendants {
        let _ = writeln!(log, "  descendant {class} : {parent}");
    }
    let _ = writeln!(log, "array values pruned {}", report.pruned_values);
    for nested in &report.removed_nested {
        let _ = writeln!(log, "  nested class removed {nested}");
    }
    for warning in &report.warnings {
        let _ = writeln!(log, "  kept value names a dropped class: {warning}");
    }
    let mut gone: Vec<&Item> = removed.iter().map(|n| &items[*n]).collect();
    gone.sort_by(|a, b| a.name.cmp(&b.name));
    let gone_size: usize = gone.iter().map(|i| i.data.len()).sum();
    let _ = writeln!(
        log,
        "entries {} -> {}, assets removed {} ({} KiB)",
        items.len(),
        files.len(),
        gone.len(),
        gone_size / 1024
    );
    for item in gone {
        let _ = writeln!(
            log,
            "  - {} ({} KiB)",
            text(&item.name),
            item.data.len() / 1024
        );
    }
    let _ = writeln!(
        log,
        "content {:.1} MiB -> {:.1} MiB",
        source_size as f64 / 1_048_576.0,
        (source_size - gone_size) as f64 / 1_048_576.0
    );
    let log_path = out.join(format!("{}.log", recipe.output));
    fs::write(&log_path, &log).map_err(|e| format!("{}: {e}", log_path.display()))?;
    Ok(log)
}
