use sha2::{Digest, Sha256};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};
use uksf_patcher::{
    pbo::Pbo,
    pbo_write::{File, write},
    rap::{Class, Config, Entry, Item, parse},
    rap_write,
};

fn s(text: &str) -> Vec<u8> {
    text.as_bytes().to_vec()
}

fn class(name: &str, parent: &str, entries: Vec<Entry>) -> Entry {
    Entry::Class {
        name: s(name),
        body: Class {
            parent: s(parent),
            entries,
        },
    }
}

fn value(name: &str, text: &str) -> Entry {
    Entry::Value {
        name: s(name),
        value: Item::Str(s(text)),
    }
}

fn config(sections: Vec<Entry>) -> Vec<u8> {
    rap_write::write(&Config {
        root: Class {
            parent: Vec::new(),
            entries: sections,
        },
        enums: Vec::new(),
    })
    .unwrap()
}

fn pbo(prefix: &str, files: &[(&str, Vec<u8>)]) -> Vec<u8> {
    let files: Vec<File> = files
        .iter()
        .map(|(n, d)| File {
            name: n.as_bytes(),
            timestamp: 7,
            data: d,
        })
        .collect();
    write(&[(s("prefix"), s(prefix)), (s("version"), s("1"))], &files).unwrap()
}

fn source_a() -> Vec<u8> {
    let weapons = Entry::Array {
        name: s("weapons"),
        flags: None,
        items: ["Gun", "GunChild", "Other"]
            .iter()
            .map(|n| Item::Str(s(n)))
            .collect(),
    };
    let cfg = config(vec![
        class("CfgPatches", "", vec![class("a_patch", "", vec![weapons])]),
        class(
            "CfgWeapons",
            "",
            vec![
                class("Gun", "", vec![value("model", "\\mod\\addons\\a\\gun.p3d")]),
                class("GunChild", "Gun", vec![]),
                class("Other", "", vec![value("model", "\\mod\\addons\\a\\other")]),
            ],
        ),
        class(
            "CfgVehicles",
            "",
            vec![class(
                "Box",
                "",
                vec![class(
                    "TransportWeapons",
                    "",
                    vec![
                        class("_xx_Gun", "", vec![value("weapon", "Gun")]),
                        class("_xx_Other", "", vec![value("weapon", "Other")]),
                    ],
                )],
            )],
        ),
    ]);
    pbo(
        "mod\\addons\\a",
        &[
            ("config.bin", cfg),
            (
                "gun.p3d",
                s("ODOL\0mod\\addons\\a\\gun_co.paa\0mod\\addons\\a\\shared.paa\0"),
            ),
            ("gun_co.paa", s("gun texture")),
            ("other.p3d", s("ODOL\0\\mod\\addons\\a\\shared.paa\0")),
            ("shared.paa", s("shared texture")),
        ],
    )
}

fn source_b() -> Vec<u8> {
    let cfg = config(vec![class(
        "CfgWeapons",
        "",
        vec![
            Entry::Extern(s("Gun")),
            class("BThing", "Gun", vec![]),
            class("BKept", "", vec![]),
        ],
    )]);
    pbo(
        "mod\\addons\\b",
        &[("config.bin", cfg), ("data.txt", s("notes"))],
    )
}

fn setup(tag: &str, drop: &[&str], pin_b: Option<&str>) -> (PathBuf, PathBuf) {
    let dir = std::env::temp_dir().join(format!("uksf-repack-{tag}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let (a, b) = (source_a(), source_b());
    fs::write(dir.join("a.pbo"), &a).unwrap();
    fs::write(dir.join("b.pbo"), &b).unwrap();
    let pin = |bytes: &[u8]| format!("{:x}", Sha256::digest(bytes));
    let recipe = serde_json::json!({
        "output": "out.pbo",
        "prefix": "mod\\addons",
        "sources": [
            {"pbo": "a.pbo", "sha256": pin(&a)},
            {"pbo": "b.pbo", "sha256": pin_b.map_or_else(|| pin(&b), str::to_owned)},
        ],
        "dropClasses": drop,
    });
    let path = dir.join("recipe.json");
    fs::write(&path, recipe.to_string()).unwrap();
    (dir, path)
}

fn repack(dir: &Path, recipe: &Path) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_uksf-patcher"))
        .args([
            "repack",
            "--recipe",
            recipe.to_str().unwrap(),
            "--source",
            dir.to_str().unwrap(),
            "--out",
            dir.join("out").to_str().unwrap(),
        ])
        .output()
        .unwrap()
}

fn section<'a>(config: &'a Config, name: &str) -> &'a Class {
    config
        .root
        .entries
        .iter()
        .find_map(|e| match e {
            Entry::Class { name: n, body } if n == name.as_bytes() => Some(body),
            _ => None,
        })
        .unwrap()
}

fn names(class: &Class) -> Vec<String> {
    class
        .entries
        .iter()
        .map(|e| String::from_utf8_lossy(e.name()).into_owned())
        .collect()
}

#[test]
fn drops_listed_classes_their_descendants_and_their_own_assets() {
    let (dir, recipe) = setup("drop", &["Gun"], None);
    let result = repack(&dir, &recipe);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let out = Pbo::parse(fs::read(dir.join("out").join("out.pbo")).unwrap()).unwrap();
    assert!(out.trailer_valid());
    assert_eq!(out.prefix, b"mod\\addons");
    let entries: Vec<String> = out
        .entries
        .iter()
        .map(|e| String::from_utf8_lossy(&e.name).into_owned())
        .collect();
    assert_eq!(
        entries,
        [
            "a\\config.bin",
            "a\\other.p3d",
            "a\\shared.paa",
            "b\\config.bin",
            "b\\data.txt"
        ]
    );
    let a = parse(&out.data(0).unwrap()).unwrap();
    assert_eq!(names(section(&a, "CfgWeapons")), ["Other"]);
    let patch = &section(&a, "CfgPatches").entries[0];
    let Entry::Class { body, .. } = patch else {
        panic!()
    };
    assert_eq!(
        body.entries[0],
        Entry::Array {
            name: s("weapons"),
            flags: None,
            items: vec![Item::Str(s("Other"))]
        }
    );
    let Entry::Class { body: boxed, .. } = &section(&a, "CfgVehicles").entries[0] else {
        panic!()
    };
    let Entry::Class {
        body: transport, ..
    } = &boxed.entries[0]
    else {
        panic!()
    };
    assert_eq!(names(transport), ["_xx_Other"]);
    let b = parse(&out.data(3).unwrap()).unwrap();
    assert_eq!(names(section(&b, "CfgWeapons")), ["BKept"]);
    let log = String::from_utf8_lossy(&result.stdout);
    assert!(log.contains("descendant CfgWeapons>BThing : gun"), "{log}");
    assert!(
        log.contains("descendant CfgWeapons>GunChild : gun"),
        "{log}"
    );
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn refuses_a_class_the_sources_do_not_define() {
    let (dir, recipe) = setup("missing", &["Gun", "Nope"], None);
    let result = repack(&dir, &recipe);
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("not defined in the sources: Nope"));
    assert!(!dir.join("out").join("out.pbo").exists());
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn refuses_a_source_that_does_not_match_its_pin() {
    let (dir, recipe) = setup("pin", &["Gun"], Some("00"));
    let result = repack(&dir, &recipe);
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("b.pbo: sha256"));
    fs::remove_dir_all(dir).unwrap();
}
