use super::*;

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
}
impl Catalog {
    pub fn read(path: &Path) -> Result<Self, String> {
        let text = fs::read_to_string(path).map_err(|e| e.to_string())?;
        let mut catalog = Self::default();
        for line in text.split_inclusive('\n').filter(|l| l.ends_with('\n')) {
            let value: serde_json::Value =
                serde_json::from_str(line).map_err(|e| format!("Invalid JIT map: {e}"))?;
            if value["event"] == "gate" {
                if let (Some(tid), Some(sequence)) =
                    (value["tid"].as_i64(), value["sequence"].as_u64())
                {
                    catalog.gates.insert(tid as i32, sequence);
                }
                continue;
            }
            let address = value["address"].as_u64().ok_or("Missing JIT address")?;
            if value["event"] == "unload" {
                for version in &mut catalog.versions {
                    if version.method.address == address
                        && value["id"].as_u64().is_none_or(|id| id == version.id)
                    {
                        version.live = false;
                    }
                }
            } else if value["event"] == "load" {
                let mut method: CompiledMethod =
                    serde_json::from_value(value.clone()).map_err(|e| e.to_string())?;
                method.mappings.sort_by_key(|m| m.address);
                let id = value["id"]
                    .as_u64()
                    .unwrap_or(catalog.versions.len() as u64 + 1);
                if catalog.versions.iter().any(|v| v.id == id) {
                    continue;
                }
                // Old agents can send GenerateEvents duplicates without an id.
                if value["id"].is_null()
                    && catalog
                        .versions
                        .iter()
                        .any(|v| v.live && v.method.address == address)
                {
                    continue;
                }
                for v in &mut catalog.versions {
                    if v.method.address == address {
                        v.live = false;
                    }
                    if v.method.class == method.class
                        && v.method.method == method.method
                        && v.method.signature == method.signature
                    {
                        v.latest = false;
                    }
                }
                let revision = catalog
                    .versions
                    .iter()
                    .filter(|v| {
                        v.method.class == method.class
                            && v.method.method == method.method
                            && v.method.signature == method.signature
                    })
                    .count()
                    + 1;
                catalog.versions.push(Version {
                    id,
                    revision,
                    method,
                    live: true,
                    latest: true,
                });
            }
        }
        Ok(catalog)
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
