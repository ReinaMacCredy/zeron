//! What a visual keeps across a restart, one file each, laid out as the desktop's
//! (apps/zgx/src/visuals.rs `Stored`): its `ui.keep` tables, and what the app holds for it.

use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};
use zeron_visual::Kept;

#[derive(Default)]
pub(crate) struct Stored {
    pub keep: Vec<(String, Kept)>,
    pub keep_json: Option<String>,
    pub app: Map<String, Value>,
}

fn path(dir: &Path, id: &str) -> PathBuf {
    let name: String = id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    dir.join(format!("{name}.json"))
}

fn kept_of(value: &Value) -> Option<Kept> {
    Some(match value {
        Value::Bool(b) => Kept::Bool(*b),
        Value::Number(n) => Kept::Number(n.as_f64()?),
        Value::String(t) => Kept::Text(t.clone()),
        Value::Array(items) => Kept::List(items.iter().filter_map(kept_of).collect()),
        Value::Object(fields) => Kept::Map(kept_fields(fields)),
        Value::Null => return None,
    })
}

fn kept_fields(fields: &Map<String, Value>) -> Vec<(String, Kept)> {
    fields
        .iter()
        .filter_map(|(k, v)| Some((k.clone(), kept_of(v)?)))
        .collect()
}

impl Stored {
    pub fn read(dir: Option<&Path>, id: &str) -> Self {
        let file = dir
            .and_then(|dir| std::fs::read(path(dir, id)).ok())
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok());
        let Some(Value::Object(mut file)) = file else {
            return Self::default();
        };
        let mut take = |name: &str| match file.remove(name) {
            Some(Value::Object(fields)) => fields,
            _ => Map::new(),
        };
        let (keep, app) = (take("keep"), take("app"));
        Self {
            keep: kept_fields(&keep),
            keep_json: (!keep.is_empty()).then(|| Value::Object(keep).to_string()),
            app,
        }
    }

    pub fn write(&self, dir: Option<&Path>, id: &str) {
        let Some(dir) = dir else { return };
        let path = path(dir, id);
        if self.keep_json.is_none() && self.app.is_empty() {
            let _ = std::fs::remove_file(&path);
            return;
        }
        let keep: Value = self
            .keep_json
            .as_deref()
            .and_then(|json| serde_json::from_str(json).ok())
            .unwrap_or_else(|| json!({}));
        let file = json!({ "keep": keep, "app": self.app });
        let part = path.with_extension("json.part");
        let written = std::fs::create_dir_all(dir)
            .and_then(|()| std::fs::write(&part, file.to_string()))
            .and_then(|()| std::fs::rename(&part, &path));
        if let Err(why) = written {
            eprintln!("zeron-mobile: visual {id}: couldn't keep its state: {why}");
        }
    }

    /// The script's own tables, when they changed.
    pub fn keep(&mut self, json: Option<String>) -> bool {
        if json == self.keep_json {
            return false;
        }
        self.keep = json
            .as_deref()
            .and_then(|json| serde_json::from_str::<Map<String, Value>>(json).ok())
            .map(|fields| kept_fields(&fields))
            .unwrap_or_default();
        self.keep_json = json;
        true
    }
}
