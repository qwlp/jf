//! Match explicitly opened playground sources to their generated launch settings.
use serde::Deserialize;
use std::{collections::BTreeMap, path::Path};

#[derive(Deserialize)]
pub struct Target {
    pub classpath: String,
    pub source_path: String,
    pub main_class: String,
    pub open_source: String,
    pub native_method: String,
}

pub fn for_source(path: &Path) -> Result<Option<Target>, String> {
    let source = path.canonicalize().map_err(|e| e.to_string())?;
    let Some(parent) = source.parent() else {
        return Ok(None);
    };
    let manifest = parent.join(".build/targets.json");
    let text = match std::fs::read_to_string(&manifest) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("Cannot read example targets: {e}")),
    };
    let targets: BTreeMap<String, Target> =
        serde_json::from_str(&text).map_err(|e| format!("Invalid example target settings: {e}"))?;
    Ok(targets.into_values().find(|target| {
        Path::new(&target.open_source)
            .canonicalize()
            .is_ok_and(|path| path == source)
    }))
}
