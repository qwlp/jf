//! Select a compatible, complete JDK rather than resolving Java tools independently.
use std::{
    collections::HashSet,
    fs,
    io::Read,
    path::{Path, PathBuf},
    process::Command,
    sync::OnceLock,
};

#[derive(Clone, Debug)]
pub struct Jdk {
    pub home: PathBuf,
    pub version: u32,
}
impl Jdk {
    fn from_home(home: &Path) -> Option<Self> {
        let home = fs::canonicalize(home).ok()?;
        if !["java", "javac", "javap", "jar"]
            .iter()
            .all(|tool| home.join("bin").join(tool).is_file())
        {
            return None;
        }
        let release = fs::read_to_string(home.join("release")).ok()?;
        let version = release
            .lines()
            .find_map(|line| line.strip_prefix("JAVA_VERSION="))?;
        let version = version.trim_matches('"');
        let version = version
            .strip_prefix("1.")
            .unwrap_or(version)
            .split(|c: char| !c.is_ascii_digit())
            .next()?
            .parse()
            .ok()?;
        Some(Self { home, version })
    }
    pub fn tool(&self, name: &str) -> PathBuf {
        self.home.join("bin").join(name)
    }
    pub fn command(&self, name: &str) -> Command {
        let mut command = Command::new(self.tool(name));
        command.env("JAVA_HOME", &self.home);
        command
    }
}

fn discover_candidates() -> Vec<Jdk> {
    let mut raw_homes = Vec::new();
    // Canonicalize each tool: /usr/bin and version-manager paths can point at different JDKs.
    for tool in ["java", "javac", "javap"] {
        for dir in std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()) {
            if let Ok(binary) = fs::canonicalize(dir.join(tool)) {
                if let Some(home) = binary.parent().and_then(Path::parent) {
                    raw_homes.push(home.to_path_buf());
                }
            }
        }
    }
    if let Some(home) = std::env::var_os("JAVA_HOME") {
        raw_homes.push(PathBuf::from(home));
    }
    if let Ok(entries) = fs::read_dir("/usr/lib/jvm") {
        raw_homes.extend(entries.flatten().map(|entry| entry.path()));
    }
    let mut seen = HashSet::new();
    let mut result = Vec::new();
    for home in raw_homes {
        let Ok(canon) = fs::canonicalize(&home) else {
            continue;
        };
        if !seen.insert(canon.clone()) {
            continue;
        }
        if let Some(jdk) = Jdk::from_home(&canon) {
            result.push(jdk);
        }
    }
    result
}

fn candidates() -> &'static [Jdk] {
    static CACHED: OnceLock<Vec<Jdk>> = OnceLock::new();
    CACHED.get_or_init(discover_candidates)
}

fn class_version(classpath: &str, class: &str) -> Option<u32> {
    let relative = format!("{}.class", class.replace('.', "/"));
    for entry in std::env::split_paths(classpath) {
        let mut bytes = [0; 8];
        if fs::File::open(entry.join(&relative))
            .and_then(|mut file| file.read_exact(&mut bytes))
            .is_ok()
            && bytes[..4] == [0xca, 0xfe, 0xba, 0xbe]
        {
            return Some(u16::from_be_bytes([bytes[6], bytes[7]]) as u32);
        }
    }
    None
}

fn choose(
    jdks: &[Jdk],
    class: &str,
    class_major: Option<u32>,
    minimum: u32,
) -> Result<Jdk, String> {
    let required = class_major
        .map(|major| major.saturating_sub(44))
        .unwrap_or(0)
        .max(minimum);
    // A single newest compatible JDK keeps all tools consistent, even when
    // PATH contains older Java shims or classes come from different releases.
    let selected = jdks
        .iter()
        .filter(|jdk| jdk.version >= required)
        .max_by_key(|jdk| jdk.version);
    if let Some(jdk) = selected {
        return Ok(jdk.clone());
    }
    let found = jdks
        .iter()
        .map(|jdk| jdk.version)
        .max()
        .map(|v| format!("newest installed JDK is Java {v}"))
        .unwrap_or_else(|| "no complete JDK was found".into());
    Err(if let Some(major) = class_major {
        format!(
            "{class} requires Java {} (class file version {major}); {found}. Install a compatible JDK or recompile for an older Java release.",
            major.saturating_sub(44)
        )
    } else {
        format!(
            "Java {required}+ is required; {found}. Install a complete JDK with java, javac, javap, and jar."
        )
    })
}

pub fn select(classpath: &str, class: &str, minimum: u32) -> Result<Jdk, String> {
    let major = class_version(classpath, class);
    if let Some(home) = std::env::var_os("JF_JAVA_HOME") {
        let jdk =
            Jdk::from_home(Path::new(&home)).ok_or("JF_JAVA_HOME must point to a complete JDK")?;
        return choose(&[jdk], class, major, minimum);
    }
    choose(candidates(), class, major, minimum)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn jdk(version: u32) -> Jdk {
        Jdk {
            home: PathBuf::from(format!("/jdk-{version}")),
            version,
        }
    }
    #[test]
    fn newer_class_uses_compatible_tools_despite_older_launcher() {
        let selected = choose(&[jdk(25), jdk(27)], "Demo", Some(71), 0).unwrap();
        assert_eq!(selected.version, 27);
        assert_eq!(selected.tool("javap"), PathBuf::from("/jdk-27/bin/javap"));
        assert_eq!(selected.tool("java"), PathBuf::from("/jdk-27/bin/java"));
        assert_eq!(
            choose(&[jdk(25), jdk(27)], "Older", Some(69), 0)
                .unwrap()
                .version,
            27
        );
        assert_eq!(
            choose(&[jdk(25), jdk(27)], "InJar", None, 24)
                .unwrap()
                .version,
            27
        );
    }
    #[test]
    fn incompatible_jdk_reports_required_version() {
        let error = choose(&[jdk(25)], "Demo", Some(71), 0).unwrap_err();
        assert!(error.contains("requires Java 27"));
        assert!(error.contains("Java 25"));
        assert!(
            choose(&[jdk(21)], "Native", None, 24)
                .unwrap_err()
                .contains("Java 24+")
        );
    }
    #[test]
    fn jdk_discovery_does_not_require_jdb() {
        let path = std::env::temp_dir().join(format!("jf-jdk-no-jdb-{}", std::process::id()));
        fs::create_dir_all(path.join("bin")).unwrap();
        fs::write(path.join("release"), "JAVA_VERSION=\"27\"\n").unwrap();
        for tool in ["java", "javac", "javap", "jar"] {
            fs::write(path.join("bin").join(tool), "").unwrap();
        }
        assert_eq!(Jdk::from_home(&path).unwrap().version, 27);
        fs::remove_dir_all(path).unwrap();
    }
    #[test]
    fn reads_target_header_without_running_a_java_tool() {
        let dir = std::env::temp_dir().join(format!("jf-jdk-header-{}", std::process::id()));
        fs::create_dir_all(dir.join("pkg")).unwrap();
        fs::write(
            dir.join("pkg/Demo.class"),
            [0xca, 0xfe, 0xba, 0xbe, 0, 0, 0, 71],
        )
        .unwrap();
        assert_eq!(class_version(dir.to_str().unwrap(), "pkg.Demo"), Some(71));
        fs::remove_dir_all(dir).unwrap();
    }
}
