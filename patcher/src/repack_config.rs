use crate::rap::{Class, Config, Entry, Item};
use std::collections::{BTreeMap, HashMap, HashSet};

const ITEM_KEYS: [&[u8]; 6] = [
    b"name",
    b"weapon",
    b"magazine",
    b"item",
    b"backpack",
    b"vehicle",
];

type Key = (Vec<u8>, Vec<u8>);

pub struct DropPlan {
    pub sections: HashMap<Vec<u8>, HashSet<Vec<u8>>>,
    pub names: HashSet<Vec<u8>>,
    pub listed: Vec<String>,
    pub descendants: BTreeMap<String, String>,
}

#[derive(Default)]
pub struct EditReport {
    pub pruned_values: usize,
    pub removed_nested: Vec<String>,
    pub warnings: Vec<String>,
    pub dropped_strings: Vec<Vec<u8>>,
}

fn text(bytes: &[u8]) -> String {
    bytes.iter().map(|b| char::from(*b)).collect()
}

fn classes(config: &Config) -> impl Iterator<Item = (&Vec<u8>, &Vec<u8>, &Class)> {
    config
        .root
        .entries
        .iter()
        .flat_map(|section| match section {
            Entry::Class {
                name: section,
                body,
            } => body
                .entries
                .iter()
                .filter_map(|entry| match entry {
                    Entry::Class { name, body } => Some((section, name, body)),
                    _ => None,
                })
                .collect::<Vec<_>>(),
            _ => Vec::new(),
        })
}

pub fn plan(configs: &[&Config], listed: &[String]) -> Result<DropPlan, String> {
    let mut parents: HashMap<Key, Vec<u8>> = HashMap::new();
    let mut shown: HashMap<Key, String> = HashMap::new();
    for config in configs {
        for (section, name, body) in classes(config) {
            let key = (section.to_ascii_lowercase(), name.to_ascii_lowercase());
            shown.insert(key.clone(), format!("{}>{}", text(section), text(name)));
            let parent = body.parent.to_ascii_lowercase();
            if !parent.is_empty() || !parents.contains_key(&key) {
                parents.insert(key, parent);
            }
        }
    }
    let mut dropped: HashSet<Key> = HashSet::new();
    let mut missing = Vec::new();
    for name in listed {
        let lower = name.to_ascii_lowercase().into_bytes();
        let hits: Vec<_> = parents.keys().filter(|k| k.1 == lower).cloned().collect();
        if hits.is_empty() {
            missing.push(name.clone());
        }
        dropped.extend(hits);
    }
    if !missing.is_empty() {
        return Err(format!(
            "drop classes not defined in the sources: {}",
            missing.join(", ")
        ));
    }
    let mut descendants = BTreeMap::new();
    loop {
        let found: Vec<_> = parents
            .iter()
            .filter(|(key, parent)| {
                !dropped.contains(*key)
                    && !parent.is_empty()
                    && dropped.contains(&(key.0.clone(), (*parent).clone()))
            })
            .map(|(key, parent)| (key.clone(), parent.clone()))
            .collect();
        if found.is_empty() {
            break;
        }
        for (key, parent) in found {
            descendants.insert(shown[&key].clone(), text(&parent));
            dropped.insert(key);
        }
    }
    let mut sections: HashMap<Vec<u8>, HashSet<Vec<u8>>> = HashMap::new();
    for (section, name) in &dropped {
        sections
            .entry(section.clone())
            .or_default()
            .insert(name.clone());
    }
    let names = dropped.into_iter().map(|(_, name)| name).collect();
    Ok(DropPlan {
        sections,
        names,
        listed: listed.to_vec(),
        descendants,
    })
}

fn strings(class: &Class, out: &mut Vec<Vec<u8>>) {
    fn items(list: &[Item], out: &mut Vec<Vec<u8>>) {
        for item in list {
            match item {
                Item::Str(s) | Item::Variable(s) => out.push(s.clone()),
                Item::Array(inner) => items(inner, out),
                _ => {}
            }
        }
    }
    out.push(class.parent.clone());
    for entry in &class.entries {
        match entry {
            Entry::Class { body, .. } => strings(body, out),
            Entry::Value { value, .. } => items(std::slice::from_ref(value), out),
            Entry::Array { items: list, .. } => items(list, out),
            _ => {}
        }
    }
}

fn prune(list: &mut Vec<Item>, names: &HashSet<Vec<u8>>) -> usize {
    let before = list.len();
    list.retain(|item| !matches!(item, Item::Str(s) if names.contains(&s.to_ascii_lowercase())));
    let mut pruned = before - list.len();
    for item in list.iter_mut() {
        if let Item::Array(inner) = item {
            pruned += prune(inner, names);
        }
    }
    pruned
}

fn names_dropped_item(body: &Class, names: &HashSet<Vec<u8>>) -> bool {
    body.entries.iter().any(|entry| {
        matches!(entry, Entry::Value { name, value: Item::Str(s) }
            if ITEM_KEYS.iter().any(|k| name.eq_ignore_ascii_case(k))
                && names.contains(&s.to_ascii_lowercase()))
    })
}

fn walk(class: &mut Class, path: &str, depth: usize, plan: &DropPlan, report: &mut EditReport) {
    let names = &plan.names;
    class.entries.retain(|entry| match entry {
        Entry::Class { name, body } if depth >= 2 && names_dropped_item(body, names) => {
            report.removed_nested.push(format!("{path}>{}", text(name)));
            false
        }
        _ => true,
    });
    for entry in &mut class.entries {
        match entry {
            Entry::Class { name, body } => {
                let inner = format!("{path}>{}", text(name));
                walk(body, &inner, depth + 1, plan, report);
            }
            Entry::Array { items, .. } => report.pruned_values += prune(items, names),
            Entry::Value {
                name,
                value: Item::Str(s),
            } if names.contains(&s.to_ascii_lowercase()) => {
                report
                    .warnings
                    .push(format!("{path}>{} = \"{}\"", text(name), text(s)));
            }
            _ => {}
        }
    }
}

pub fn edit(config: &mut Config, plan: &DropPlan, label: &str, report: &mut EditReport) {
    for section in &mut config.root.entries {
        let Entry::Class {
            name: section_name,
            body,
        } = section
        else {
            continue;
        };
        let Some(dropped) = plan.sections.get(&section_name.to_ascii_lowercase()) else {
            continue;
        };
        body.entries.retain(|entry| {
            let gone = !matches!(entry, Entry::Value { .. } | Entry::Array { .. })
                && dropped.contains(&entry.name().to_ascii_lowercase());
            if let (true, Entry::Class { body, .. }) = (gone, entry) {
                strings(body, &mut report.dropped_strings);
            }
            !gone
        });
    }
    walk(&mut config.root, label, 0, plan, report);
}
