//! CLI argument parsing, last-session persistence, target inference, and auto-compilation.
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CliArgs {
    pub file_or_class: Option<String>,
    pub classpath: Option<String>,
    pub source_path: Option<String>,
    pub program_args: Vec<String>,
    pub smoke_mode: Option<String>,
    pub help: bool,
}

impl CliArgs {
    pub fn parse<I, S>(args: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let mut parsed = Self::default();
        let mut iter = args.into_iter().map(|s| s.as_ref().to_owned());
        let _program = iter.next();
        let mut after_double_dash = false;

        while let Some(arg) = iter.next() {
            if after_double_dash {
                parsed.program_args.push(arg);
                continue;
            }
            match arg.as_str() {
                "--" => {
                    after_double_dash = true;
                }
                "-h" | "--help" => {
                    parsed.help = true;
                }
                "--smoke-test"
                | "--native-smoke-test"
                | "--example-smoke-test"
                | "--inspection-smoke-test" => {
                    parsed.smoke_mode = Some(arg);
                }
                "-cp" | "--cp" | "--classpath" => {
                    if let Some(val) = iter.next() {
                        parsed.classpath = Some(val);
                    }
                }
                "--sourcepath" | "--source-path" => {
                    if let Some(val) = iter.next() {
                        parsed.source_path = Some(val);
                    }
                }
                "--args" => {
                    if let Some(val) = iter.next() {
                        parsed.program_args.extend(split_program_args(&val));
                    }
                }
                _ => {
                    if parsed.file_or_class.is_none() {
                        parsed.file_or_class = Some(arg);
                    } else {
                        parsed.program_args.push(arg);
                    }
                }
            }
        }
        parsed
    }

    pub fn is_smoke_test(&self) -> bool {
        self.smoke_mode.is_some()
    }

    pub fn usage() -> &'static str {
        "Usage: jf [OPTIONS] [FILE.java | MainClass] [-- PROGRAM_ARGS...]\n\
         \n\
         Options:\n\
           -cp, --classpath <PATH>     Classpath for compiling and running\n\
           --sourcepath <PATH>         Source root directory\n\
           --args <ARGS>               Program arguments passed to main(String[] args)\n\
           -h, --help                  Show this help message\n\
         \n\
         Extra positional arguments after FILE.java or MainClass (or after --)\n\
         are passed as program arguments to the target's main method."
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedSession {
    pub last_file: String,
    pub classpath: String,
    pub source_path: String,
    pub main_class: String,
    pub program_args: String,
    pub native_method: String,
    pub launch_mode: String,
}

impl SavedSession {
    pub fn default_path() -> PathBuf {
        if let Some(state_home) = std::env::var_os("XDG_STATE_HOME").filter(|v| !v.is_empty()) {
            return PathBuf::from(state_home).join("jf/session.json");
        }
        if let Some(home) = std::env::var_os("HOME").filter(|v| !v.is_empty()) {
            return PathBuf::from(home).join(".local/state/jf/session.json");
        }
        PathBuf::from(".jf/session.json")
    }

    pub fn load(path: &Path) -> Option<Self> {
        let text = fs::read_to_string(path).ok()?;
        serde_json::from_str(&text).ok()
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let json = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        let tmp = path.with_extension(format!("json.tmp-{}", std::process::id()));
        fs::write(&tmp, json).map_err(|e| e.to_string())?;
        fs::rename(&tmp, path).map_err(|e| {
            let _ = fs::remove_file(&tmp);
            e.to_string()
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InferredTarget {
    pub classpath: String,
    pub source_path: String,
    pub main_class: String,
    pub native_method: String,
}

/// Extract package name from Java source, if any.
pub fn source_package(source: &str) -> Option<String> {
    source.lines().find_map(|line| {
        let trimmed = line.trim();
        let rest = trimmed.strip_prefix("package ")?;
        let pkg = rest.split(';').next()?.trim();
        if !pkg.is_empty()
            && pkg
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.')
        {
            Some(pkg.to_owned())
        } else {
            None
        }
    })
}

/// Infer the source root directory for a `.java` file, walking up matching package folders.
pub fn infer_source_root(path: &Path, source: &str) -> PathBuf {
    let resolved = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let Some(mut dir) = resolved.parent().map(Path::to_path_buf) else {
        return PathBuf::from(".");
    };
    if dir.as_os_str().is_empty() {
        return PathBuf::from(".");
    }
    if let Some(pkg) = source_package(source) {
        let parts: Vec<&str> = pkg.split('.').collect();
        let mut candidate = dir.clone();
        let mut matched = true;
        for part in parts.iter().rev() {
            if candidate.file_name().and_then(|n| n.to_str()) == Some(*part) {
                if let Some(parent) = candidate.parent() {
                    candidate = parent.to_path_buf();
                } else {
                    matched = false;
                    break;
                }
            } else {
                matched = false;
                break;
            }
        }
        if matched && !candidate.as_os_str().is_empty() {
            dir = candidate;
        }
    }
    dir
}

/// Check if Java source appears to define a `main` entry point.
pub fn source_has_main(source: &str) -> bool {
    let mut in_block_comment = false;
    for raw in source.lines() {
        let mut line = raw;
        if in_block_comment {
            if let Some(end) = line.find("*/") {
                line = &line[end + 2..];
                in_block_comment = false;
            } else {
                continue;
            }
        }
        if let Some(comment) = line.find("//") {
            line = &line[..comment];
        }
        if let Some(start) = line.find("/*") {
            if let Some(end) = line[start + 2..].find("*/") {
                let before = &line[..start];
                let after = &line[start + 2 + end + 2..];
                if line_declares_main(before) || line_declares_main(after) {
                    return true;
                }
                continue;
            } else {
                in_block_comment = true;
                line = &line[..start];
            }
        }
        if line_declares_main(line) {
            return true;
        }
    }
    false
}

fn line_declares_main(line: &str) -> bool {
    let Some(idx) = line.find("void") else {
        return false;
    };
    let after_void = &line[idx + 4..];
    if !after_void.starts_with(char::is_whitespace) {
        return false;
    }
    let rest = after_void.trim_start();
    if let Some(after_main) = rest.strip_prefix("main") {
        after_main.trim_start().starts_with('(')
    } else {
        false
    }
}

/// Infer launch settings for any `.java` source file, preferring `examples/.build/targets.json`
/// when present.
pub fn infer_target_for_source(path: &Path, source: &str) -> Result<InferredTarget, String> {
    if let Ok(Some(target)) = crate::example_targets::for_source(path) {
        return Ok(InferredTarget {
            classpath: target.classpath,
            source_path: target.source_path,
            main_class: target.main_class,
            native_method: target.native_method,
        });
    }
    let root = infer_source_root(path, source)
        .to_string_lossy()
        .into_owned();
    let main_class = crate::source_class(&path.to_string_lossy(), source);
    Ok(InferredTarget {
        classpath: root.clone(),
        source_path: root,
        main_class,
        native_method: "main".into(),
    })
}

/// Split a program arguments string into individual arguments, honoring single/double quotes
/// and backslash escapes.
pub fn split_program_args(input: &str) -> Vec<String> {
    let mut args = Vec::new();
    let mut current = String::new();
    let mut in_single = false;
    let mut in_double = false;
    let mut has_token = false;
    let mut chars = input.chars().peekable();

    while let Some(c) = chars.next() {
        if in_single {
            if c == '\'' {
                in_single = false;
            } else {
                current.push(c);
            }
        } else if in_double {
            if c == '"' {
                in_double = false;
            } else if c == '\\' {
                if let Some(&next) = chars.peek() {
                    if matches!(next, '"' | '\\' | '$' | '`') {
                        current.push(chars.next().unwrap());
                    } else {
                        current.push(c);
                    }
                } else {
                    current.push(c);
                }
            } else {
                current.push(c);
            }
        } else {
            match c {
                '\'' => {
                    in_single = true;
                    has_token = true;
                }
                '"' => {
                    in_double = true;
                    has_token = true;
                }
                '\\' => {
                    has_token = true;
                    if let Some(next) = chars.next() {
                        current.push(next);
                    }
                }
                c if c.is_whitespace() => {
                    if has_token {
                        args.push(std::mem::take(&mut current));
                        has_token = false;
                    }
                }
                _ => {
                    has_token = true;
                    current.push(c);
                }
            }
        }
    }
    if has_token {
        args.push(current);
    }
    args
}

/// Format a slice of arguments back into a single editable string, quoting where needed.
pub fn join_program_args(args: &[String]) -> String {
    args.iter()
        .map(|arg| {
            if arg.is_empty()
                || arg
                    .chars()
                    .any(|c| c.is_whitespace() || matches!(c, '"' | '\'' | '\\'))
            {
                let escaped = arg.replace('\\', "\\\\").replace('"', "\\\"");
                format!("\"{escaped}\"")
            } else {
                arg.clone()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CompileOutcome {
    /// No `.java` source was found for `main_class` (e.g., precompiled JAR class).
    Skipped,
    /// A `.class` file already exists and is at least as new as the `.java` source.
    UpToDate,
    /// Compiled with `javac -g`.
    Compiled {
        source: PathBuf,
        out_dir: PathBuf,
        jdk_version: u32,
    },
}

fn find_source_for_class(
    classpath: &str,
    sourcepath: &str,
    main_class: &str,
    active_source: Option<&Path>,
) -> Option<PathBuf> {
    if let Some(active) = active_source {
        if active.is_file() {
            if let Ok(content) = fs::read_to_string(active) {
                if crate::source_class(&active.to_string_lossy(), &content) == main_class {
                    return Some(active.to_path_buf());
                }
            }
        }
    }
    let rel = format!("{}.java", main_class.replace('.', "/"));
    for root in std::env::split_paths(sourcepath).chain(std::env::split_paths(classpath)) {
        if root.as_os_str().is_empty() {
            continue;
        }
        let candidate = root.join(&rel);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

fn find_existing_class(classpath: &str, main_class: &str) -> Option<PathBuf> {
    let rel = format!("{}.class", main_class.replace('.', "/"));
    for entry in std::env::split_paths(classpath) {
        if entry.as_os_str().is_empty() {
            continue;
        }
        let candidate = entry.join(&rel);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

fn pick_output_dir(classpath: &str, source_file: &Path) -> PathBuf {
    for entry in std::env::split_paths(classpath) {
        if entry.as_os_str().is_empty() {
            continue;
        }
        let is_archive = entry
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| matches!(e.to_ascii_lowercase().as_str(), "jar" | "zip"));
        if !is_archive && !entry.is_file() {
            return entry;
        }
    }
    let source = fs::read_to_string(source_file).unwrap_or_default();
    infer_source_root(source_file, &source)
}

/// Automatically compile `main_class` with `javac -g` if its `.class` file is missing or older
/// than its `.java` source file.
pub fn ensure_compiled(
    classpath: &str,
    sourcepath: &str,
    main_class: &str,
    active_source: Option<&Path>,
    minimum_jdk: u32,
) -> Result<CompileOutcome, String> {
    if main_class.is_empty() || main_class.contains(':') {
        return Ok(CompileOutcome::Skipped);
    }
    let Some(source_file) =
        find_source_for_class(classpath, sourcepath, main_class, active_source)
    else {
        return Ok(CompileOutcome::Skipped);
    };

    if let Some(class_file) = find_existing_class(classpath, main_class) {
        let src_mtime = fs::metadata(&source_file).and_then(|m| m.modified()).ok();
        let cls_mtime = fs::metadata(&class_file).and_then(|m| m.modified()).ok();
        if let (Some(src), Some(cls)) = (src_mtime, cls_mtime) {
            if cls >= src {
                return Ok(CompileOutcome::UpToDate);
            }
        }
    }

    let out_dir = pick_output_dir(classpath, &source_file);
    fs::create_dir_all(&out_dir)
        .map_err(|e| format!("Cannot create output directory {}: {e}", out_dir.display()))?;

    let jdk = crate::jdk::select("", "", minimum_jdk)?;
    let mut cmd = jdk.command("javac");
    cmd.arg("-g");
    if !classpath.trim().is_empty() {
        cmd.arg("-cp").arg(classpath);
    }
    if !sourcepath.trim().is_empty() {
        cmd.arg("-sourcepath").arg(sourcepath);
    }
    cmd.arg("-d").arg(&out_dir).arg(&source_file);

    let output = cmd
        .output()
        .map_err(|e| format!("Cannot run javac: {e}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        return Err(format!(
            "javac -g failed for {}:\n{}{}",
            source_file.display(),
            stdout,
            stderr
        ));
    }

    Ok(CompileOutcome::Compiled {
        source: source_file,
        out_dir,
        jdk_version: jdk.version,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cli_parses_file_and_program_args() {
        let parsed = CliArgs::parse([
            "jf",
            "-cp",
            "build:lib.jar",
            "src/Hello.java",
            "alpha",
            "beta",
        ]);
        assert_eq!(parsed.classpath.as_deref(), Some("build:lib.jar"));
        assert_eq!(parsed.file_or_class.as_deref(), Some("src/Hello.java"));
        assert_eq!(parsed.program_args, vec!["alpha", "beta"]);
        assert!(!parsed.is_smoke_test());
    }

    #[test]
    fn cli_parses_double_dash_and_args_flag() {
        let parsed = CliArgs::parse([
            "jf",
            "App.java",
            "--args",
            "one \"two three\"",
            "--",
            "--flag",
            "four",
        ]);
        assert_eq!(parsed.file_or_class.as_deref(), Some("App.java"));
        assert_eq!(parsed.program_args, vec!["one", "two three", "--flag", "four"]);
    }

    #[test]
    fn split_and_join_program_args_round_trip() {
        let args = split_program_args(r#"foo "bar baz" 'single quoted' plain\ space"#);
        assert_eq!(args, vec!["foo", "bar baz", "single quoted", "plain space"]);
        let joined = join_program_args(&args);
        assert_eq!(split_program_args(&joined), args);
    }

    #[test]
    fn infers_package_source_root() {
        let dir = std::env::temp_dir().join(format!("jf-pkg-root-{}", std::process::id()));
        let pkg_dir = dir.join("com/acme/app");
        fs::create_dir_all(&pkg_dir).unwrap();
        let file = pkg_dir.join("Main.java");
        let source = "package com.acme.app;\npublic class Main { public static void main(String[] args) {} }\n";
        fs::write(&file, source).unwrap();

        let target = infer_target_for_source(&file, source).unwrap();
        assert_eq!(target.main_class, "com.acme.app.Main");
        assert_eq!(
            PathBuf::from(&target.classpath),
            dir.canonicalize().unwrap()
        );
        assert!(source_has_main(source));

        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn auto_compiles_missing_and_stale_class_with_debug_info() {
        let dir = std::env::temp_dir().join(format!("jf-autocompile-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("AutoCompileProbe.java");
        fs::write(
            &file,
            "public class AutoCompileProbe {\n    public static void main(String[] args) {\n        int x = 42;\n        System.out.println(x);\n    }\n}\n",
        )
        .unwrap();

        let cp = dir.to_string_lossy().into_owned();
        let first = ensure_compiled(&cp, &cp, "AutoCompileProbe", Some(&file), 17).unwrap();
        assert!(matches!(first, CompileOutcome::Compiled { .. }));
        assert!(dir.join("AutoCompileProbe.class").is_file());

        // Second call without edits should be UpToDate.
        let second = ensure_compiled(&cp, &cp, "AutoCompileProbe", Some(&file), 17).unwrap();
        assert_eq!(second, CompileOutcome::UpToDate);

        // Verify -g debug info (LocalVariableTable) was emitted.
        let jdk = crate::jdk::select(&cp, "AutoCompileProbe", 0).unwrap();
        let out = jdk
            .command("javap")
            .args(["-cp", &cp, "-v", "AutoCompileProbe"])
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(
            text.contains("LocalVariableTable"),
            "Expected javac -g LocalVariableTable:\n{text}"
        );

        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn saved_session_round_trips() {
        let dir = std::env::temp_dir().join(format!("jf-session-rt-{}", std::process::id()));
        let path = dir.join("session.json");
        let saved = SavedSession {
            last_file: "/tmp/Foo.java".into(),
            classpath: "/tmp".into(),
            source_path: "/tmp".into(),
            main_class: "Foo".into(),
            program_args: "--count 3 \"hello world\"".into(),
            native_method: "main".into(),
            launch_mode: "java".into(),
        };
        saved.save(&path).unwrap();
        assert_eq!(SavedSession::load(&path), Some(saved));
        fs::remove_dir_all(&dir).unwrap();
    }
}
