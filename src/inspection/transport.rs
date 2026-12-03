use crate::{backend::Reply, jdk::Jdk};
use std::{
    fs,
    io::{Read, Write},
    os::unix::{fs::PermissionsExt, net::UnixStream},
    path::PathBuf,
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

#[derive(Clone, Debug, Default)]
pub struct Request {
    pub epoch: u64,
    pub thread: String,
    pub frame: usize,
    pub id: String,
    pub start: usize,
    pub watches: Option<Vec<String>>,
    pub visualize: bool,
}
pub struct Agent {
    directory: PathBuf,
    pub classes: PathBuf,
    socket: PathBuf,
}
fn fnv1a_parts(parts: &[&[u8]]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for part in parts {
        for &b in *part {
            h ^= b as u64;
            h = h.wrapping_mul(0x100000001b3);
        }
        h ^= 0xff;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

fn cache_base_dir() -> PathBuf {
    if let Some(xdg) = std::env::var_os("XDG_CACHE_HOME").filter(|v| !v.is_empty()) {
        return PathBuf::from(xdg).join("jf");
    }
    if let Some(home) = std::env::var_os("HOME").filter(|v| !v.is_empty()) {
        return PathBuf::from(home).join(".cache/jf");
    }
    std::env::temp_dir().join("jf-cache")
}

fn cached_inspector_classes(jdk: &Jdk) -> Result<PathBuf, String> {
    const INSPECTOR_SRC: &str = include_str!("../../inspector/JfInspector.java");
    const DEBUGGER_SRC: &str = include_str!("../../inspector/JfDebugger.java");
    let key = fnv1a_parts(&[
        jdk.home.to_string_lossy().as_bytes(),
        INSPECTOR_SRC.as_bytes(),
        DEBUGGER_SRC.as_bytes(),
    ]);
    let target_dir = cache_base_dir()
        .join("inspector")
        .join(format!("{key:016x}"));
    let ready_marker = target_dir.join(".ready");
    if ready_marker.is_file() {
        return Ok(target_dir);
    }
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let parent = target_dir.parent().unwrap();
    fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    let staging = parent.join(format!(
        "tmp-{}-{}-{}",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed),
        key
    ));
    let src_dir = staging.join("src");
    let classes_dir = staging.join("classes");
    fs::create_dir_all(&src_dir).map_err(|e| e.to_string())?;
    fs::create_dir_all(&classes_dir).map_err(|e| e.to_string())?;
    let inspector = src_dir.join("JfInspector.java");
    let debugger = src_dir.join("JfDebugger.java");
    fs::write(&inspector, INSPECTOR_SRC).map_err(|e| e.to_string())?;
    fs::write(&debugger, DEBUGGER_SRC).map_err(|e| e.to_string())?;
    let result = jdk
        .command("javac")
        .args(["--release", "17", "--add-modules", "jdk.jdi", "-d"])
        .arg(&classes_dir)
        .arg(&inspector)
        .arg(&debugger)
        .output()
        .map_err(|e| {
            let _ = fs::remove_dir_all(&staging);
            e.to_string()
        })?;
    if !result.status.success() {
        let _ = fs::remove_dir_all(&staging);
        return Err(format!(
            "Cannot compile JDI backend: {}",
            String::from_utf8_lossy(&result.stderr)
        ));
    }
    let _ = fs::write(classes_dir.join(".ready"), b"ok");
    if fs::rename(&classes_dir, &target_dir).is_err() && !ready_marker.is_file() {
        // Fallback: if rename raced or crossed filesystems, keep staging classes.
        let _ = fs::remove_dir_all(&src_dir);
        return Ok(classes_dir);
    }
    let _ = fs::remove_dir_all(&staging);
    Ok(target_dir)
}

impl Agent {
    pub fn build(jdk: &Jdk) -> Result<Self, String> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let classes = cached_inspector_classes(jdk)?;
        let directory = std::env::temp_dir().join(format!(
            "jf-inspect-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&directory).map_err(|e| e.to_string())?;
        fs::set_permissions(&directory, fs::Permissions::from_mode(0o700))
            .map_err(|e| e.to_string())?;
        Ok(Self {
            classes,
            socket: directory.join("ipc"),
            directory,
        })
    }
    pub fn socket(&self) -> &std::path::Path {
        &self.socket
    }
    pub fn connect(&self, replies: mpsc::Sender<Reply>) -> mpsc::Sender<Request> {
        let (tx, rx) = mpsc::channel::<Request>();
        let path = self.socket.clone();
        std::thread::spawn(move || {
            let mut stream = None;
            let mut queue = std::collections::VecDeque::new();
            while let Ok(first) = rx.recv() {
                queue.push_back(first);
                queue.extend(rx.try_iter());
                while !queue.is_empty() {
                    queue.extend(rx.try_iter());
                    let epoch = queue.iter().map(|r| r.epoch).max().unwrap();
                    queue.retain(|r| r.epoch == epoch);
                    let request = queue.pop_front().unwrap();
                    let result = (|| -> Result<String, String> {
                        if stream.is_none() {
                            let deadline = Instant::now() + Duration::from_secs(5);
                            loop {
                                match UnixStream::connect(&path) {
                                    Ok(socket) => {
                                        socket
                                            .set_read_timeout(Some(Duration::from_secs(5)))
                                            .map_err(|e| e.to_string())?;
                                        socket
                                            .set_write_timeout(Some(Duration::from_secs(5)))
                                            .map_err(|e| e.to_string())?;
                                        stream = Some(socket);
                                        break;
                                    }
                                    Err(e) if Instant::now() >= deadline => {
                                        return Err(format!("Java inspector unavailable: {e}"));
                                    }
                                    Err(_) => std::thread::sleep(Duration::from_millis(10)),
                                }
                            }
                        }
                        let socket = stream.as_mut().unwrap();
                        let action: u8 = if request.visualize {
                            3
                        } else if request.watches.is_some() {
                            1
                        } else {
                            2
                        };
                        let mut bytes = vec![action];
                        bytes.extend_from_slice(&request.epoch.to_be_bytes());
                        bytes.extend_from_slice(&(request.frame as u32).to_be_bytes());
                        bytes.extend_from_slice(&(request.start as u32).to_be_bytes());
                        for text in [&request.thread, &request.id] {
                            put_string(&mut bytes, text);
                        }
                        let watches = request.watches.as_deref().unwrap_or(&[]);
                        bytes.extend_from_slice(&(watches.len() as u32).to_be_bytes());
                        for watch in watches {
                            put_string(&mut bytes, watch);
                        }
                        socket.write_all(&bytes).map_err(|e| e.to_string())?;
                        let mut size = [0; 4];
                        socket.read_exact(&mut size).map_err(|e| e.to_string())?;
                        let size = u32::from_be_bytes(size) as usize;
                        if size > 8 * 1024 * 1024 {
                            return Err("Inspector response exceeded 8 MB".into());
                        }
                        let mut data = vec![0; size];
                        socket.read_exact(&mut data).map_err(|e| e.to_string())?;
                        String::from_utf8(data).map_err(|e| e.to_string())
                    })();
                    if result.is_err() {
                        // Drop broken/timed-out stream so the next request reconnects cleanly.
                        stream = None;
                    }
                    let kind = if request.visualize {
                        "visualize"
                    } else if request.watches.is_some() {
                        "snapshot"
                    } else {
                        "children"
                    };
                    let text = result.unwrap_or_else(|error| serde_json::json!({
                        "epoch": request.epoch, "kind": kind,
                        "id": request.id, "error": error
                    }).to_string());
                    if replies
                        .send(Reply {
                            command: if request.visualize {
                                "@visualize".into()
                            } else {
                                "@inspect".into()
                            },
                            text,
                        })
                        .is_err()
                    {
                        return;
                    }
                }
            }
        });
        tx
    }
}
fn put_string(bytes: &mut Vec<u8>, text: &str) {
    bytes.extend_from_slice(&(text.len() as u32).to_be_bytes());
    bytes.extend_from_slice(text.as_bytes());
}
impl Drop for Agent {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.directory);
    }
}
