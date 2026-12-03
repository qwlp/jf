use super::*;
use std::io::{Read, Seek, SeekFrom};

#[derive(Clone, Debug)]
pub struct Version {
    pub id: u64,
    pub revision: usize,
    pub method: CompiledMethod,
    pub live: bool,
    pub latest: bool,
}
#[derive(Clone, Debug, Default)]
pub struct Catalog {
    pub versions: Vec<Version>,
    pub gates: BTreeMap<i32, u64>,
    file_offset: u64,
}

#[derive(Deserialize)]
#[serde(tag = "event")]
enum JitRecord {
    #[serde(rename = "gate")]
    Gate {
        tid: Option<i64>,
        sequence: Option<u64>,
    },
    #[serde(rename = "unload")]
    Unload { address: u64, id: Option<u64> },
    #[serde(rename = "load")]
    Load {
        id: Option<u64>,
        #[serde(flatten)]
        method: CompiledMethod,
    },
}

impl Catalog {
    #[cfg(test)]
    pub fn read(path: &Path) -> Result<Self, String> {
        let mut catalog = Self::default();
        catalog.refresh(path)?;
        Ok(catalog)
    }
    /// Incrementally read newly appended JSONL lines from `path`.
    /// Returns `true` if any compilation version state changed.
    pub fn refresh(&mut self, path: &Path) -> Result<bool, String> {
        let mut file = match fs::File::open(path) {
            Ok(f) => f,
            Err(_) => return Ok(false),
        };
        let len = file.metadata().map_err(|e| e.to_string())?.len();
        if len < self.file_offset {
            self.versions.clear();
            self.gates.clear();
            self.file_offset = 0;
        }
        if len == self.file_offset {
            return Ok(false);
        }
        file.seek(SeekFrom::Start(self.file_offset))
            .map_err(|e| e.to_string())?;
        let mut text = String::new();
        file.read_to_string(&mut text).map_err(|e| e.to_string())?;
        let mut consumed = 0usize;
        let mut versions_changed = false;
        for line in text.split_inclusive('\n') {
            if !line.ends_with('\n') {
                break;
            }
            consumed += line.len();
            let record: JitRecord =
                serde_json::from_str(line).map_err(|e| format!("Invalid JIT map: {e}"))?;
            match record {
                JitRecord::Gate { tid, sequence } => {
                    if let (Some(tid), Some(sequence)) = (tid, sequence) {
                        self.gates.insert(tid as i32, sequence);
                    }
                }
                JitRecord::Unload { address, id } => {
                    for version in &mut self.versions {
                        if version.method.address == address
                            && id.is_none_or(|id| id == version.id)
                            && version.live
                        {
                            version.live = false;
                            versions_changed = true;
                        }
                    }
                }
                JitRecord::Load {
                    id: raw_id,
                    mut method,
                } => {
                    method.mappings.sort_by_key(|m| m.address);
                    let id = raw_id.unwrap_or(self.versions.len() as u64 + 1);
                    if self.versions.iter().any(|v| v.id == id) {
                        continue;
                    }
                    // Old agents can send GenerateEvents duplicates without an id.
                    if raw_id.is_none()
                        && self
                            .versions
                            .iter()
                            .any(|v| v.live && v.method.address == method.address)
                    {
                        continue;
                    }
                    let mut revision = 1usize;
                    for v in &mut self.versions {
                        if v.method.address == method.address {
                            v.live = false;
                        }
                        if v.method.class == method.class
                            && v.method.method == method.method
                            && v.method.signature == method.signature
                        {
                            v.latest = false;
                            revision += 1;
                        }
                    }
                    self.versions.push(Version {
                        id,
                        revision,
                        method,
                        live: true,
                        latest: true,
                    });
                    versions_changed = true;
                }
            }
        }
        self.file_offset += consumed as u64;
        Ok(versions_changed)
    }
    pub fn live_methods(&self) -> Vec<CompiledMethod> {
        self.versions
            .iter()
            .filter(|v| v.live)
            .map(|v| v.method.clone())
            .collect()
    }
    pub fn at(&self, address: u64) -> Option<&Version> {
        self.versions
            .iter()
            .rev()
            .find(|v| v.live && v.method.contains(address))
    }
    pub fn mapped_addresses(&self, predicate: impl Fn(&Mapping) -> bool) -> Vec<u64> {
        let mut addresses = self
            .versions
            .iter()
            .filter(|v| v.live)
            .flat_map(|v| {
                v.method
                    .mappings
                    .iter()
                    .filter(|m| m.bci >= 0 && predicate(m))
                    .map(|m| m.address)
            })
            .collect::<Vec<_>>();
        addresses.sort_unstable();
        addresses.dedup();
        addresses
    }
}

/// Decode captured bytes, so inspecting an unloaded version never reads recycled process memory.
pub(super) fn saved_instructions(
    method: &CompiledMethod,
    _workspace: &Path,
) -> Result<Vec<Instruction>, String> {
    if method.code.is_empty() {
        return Err("No saved bytes for this compilation".into());
    }
    let bytes = (0..method.code.len())
        .step_by(2)
        .map(|i| {
            u8::from_str_radix(method.code.get(i..i + 2).ok_or("Invalid code bytes")?, 16)
                .map_err(|_| "Invalid code bytes")
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(super::engine::decode(&bytes, method.address, Some(method)))
}
