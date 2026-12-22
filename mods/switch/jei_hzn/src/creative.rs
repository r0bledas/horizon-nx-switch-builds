use std::{
    collections::HashMap,
    fs,
    io::Read,
    path::{Path, PathBuf},
};

use mod_api::{ClientHost, Identifier, ItemKey, ItemStack, serde_json::Value};

pub struct CreativeItems {
    pub ordered: Vec<ItemStack>,
    pub tabs: HashMap<ItemKey, Vec<String>>,
    pub tags: HashMap<ItemKey, Vec<String>>,
}

impl CreativeItems {
    pub fn load(host: &dyn ClientHost) -> Self {
        let mut items = Self {
            ordered: Vec::new(),
            tabs: HashMap::new(),
            tags: HashMap::new(),
        };
        let Some(root) = prepared_resources() else {
            return items;
        };
        items.tags = item_tags(host, &root.join("data"));
        let Ok(file) = fs::File::open(root.join("creative-inventory.json")) else {
            return items;
        };
        let Ok(document) = mod_api::serde_json::from_reader::<_, Value>(file.take(8 * 1024 * 1024))
        else {
            return items;
        };
        let Some(tabs) = document.get("tabs").and_then(Value::as_array) else {
            return items;
        };
        for tab in tabs {
            let Some(id) = tab.get("id").and_then(Value::as_str) else {
                continue;
            };
            if tab.get("type").and_then(Value::as_str) != Some("CATEGORY")
                || id == "minecraft:op_blocks"
            {
                continue;
            }
            let Some(entries) = tab.get("items").and_then(Value::as_array) else {
                continue;
            };
            let title = tab
                .get("title")
                .and_then(|title| title.get("translate"))
                .and_then(Value::as_str)
                .and_then(|key| host.translate(key))
                .unwrap_or_else(|| id.to_owned())
                .to_lowercase();
            for entry in entries.iter().filter_map(Value::as_str) {
                let Some(stack) = host.item_from_snbt(entry) else {
                    continue;
                };
                let titles = items.tabs.entry(stack.item()).or_default();
                if titles.last() != Some(&title) {
                    titles.push(title.clone());
                }
                items.ordered.push(stack);
            }
        }
        items
    }
}

pub(crate) fn prepared_resources() -> Option<PathBuf> {
    let mut args = std::env::args_os().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--resources" {
            return args.next().map(PathBuf::from);
        }
    }
    None
}

/// Find tag names in the prepared game and ask the running world for their merged membership.
fn item_tags(host: &dyn ClientHost, root: &Path) -> HashMap<ItemKey, Vec<String>> {
    let mut result = HashMap::<ItemKey, Vec<String>>::new();
    let Ok(namespaces) = fs::read_dir(root) else {
        return result;
    };
    let tags = host.tags();
    for namespace in namespaces.flatten() {
        if !namespace.file_type().is_ok_and(|kind| kind.is_dir()) {
            continue;
        }
        let path = namespace.path().join("tags/item");
        let namespace = namespace.file_name();
        let Some(namespace) = namespace.to_str() else {
            continue;
        };
        let mut pending = vec![path.clone()];
        while let Some(folder) = pending.pop() {
            let Ok(entries) = fs::read_dir(&folder) else {
                continue;
            };
            for entry in entries.flatten() {
                let Ok(kind) = entry.file_type() else {
                    continue;
                };
                if kind.is_dir() {
                    pending.push(entry.path());
                } else if kind.is_file() {
                    let file = entry.path();
                    let Some(name) = file
                        .strip_prefix(&path)
                        .ok()
                        .and_then(Path::to_str)
                        .and_then(|name| name.strip_suffix(".json"))
                    else {
                        continue;
                    };
                    let id = format!("{namespace}:{}", name.replace('\\', "/"));
                    let Ok(key) = Identifier::parse(&id) else {
                        continue;
                    };
                    let Some(key) = tags.key(&key) else { continue };
                    for item in tags.items(key).unwrap_or_default() {
                        result.entry(item).or_default().push(id.clone());
                    }
                }
            }
        }
    }
    result
}
