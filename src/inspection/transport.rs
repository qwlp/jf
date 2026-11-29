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

#[derive(Clone, Debug)]
pub struct Request {
    pub epoch: u64,
    pub thread: String,
    pub frame: usize,
    pub id: String,
    pub start: usize,
    pub watches: Option<Vec<String>>,
}
pub struct Agent {
    directory: PathBuf,
    pub jar: PathBuf,
    socket: PathBuf,
}
impl Agent {
    pub fn build(jdk: &Jdk) -> Result<Self, String> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let directory = std::env::temp_dir().join(format!(
            "jf-inspect-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&directory).map_err(|e| e.to_string())?;
        fs::set_permissions(&directory, fs::Permissions::from_mode(0o700))
            .map_err(|e| e.to_string())?;
        let agent = Self {
            jar: directory.join("inspector.jar"),
            socket: directory.join("ipc"),
            directory,
        };
        let source = agent.directory.join("JfInspector.java");
        fs::write(&source, include_str!("../../inspector/JfInspector.java"))
            .map_err(|e| e.to_string())?;
        let classes = agent.directory.join("classes");
        let result = jdk
            .command("javac")
            .args(["--release", "17", "--add-modules", "jdk.jdi", "-d"])
            .arg(&classes)
            .arg(source)
            .output()
            .map_err(|e| e.to_string())?;
        if !result.status.success() {
            return Err(format!(
                "Cannot compile Java inspector: {}",
                String::from_utf8_lossy(&result.stderr)
            ));
        }
        let manifest = agent.directory.join("MANIFEST.MF");
        fs::write(
            &manifest,
            "Manifest-Version: 1.0\nPremain-Class: JfInspector\n\n",
        )
        .map_err(|e| e.to_string())?;
        let result = jdk
            .command("jar")
            .args(["--create", "--file"])
            .arg(&agent.jar)
            .arg("--manifest")
            .arg(manifest)
            .arg("-C")
            .arg(classes)
            .arg(".")
            .output()
            .map_err(|e| e.to_string())?;
        if !result.status.success() {
            return Err(format!(
                "Cannot package Java inspector: {}",
                String::from_utf8_lossy(&result.stderr)
            ));
        }
        Ok(agent)
    }
    pub fn argument(&self) -> String {
        format!(
            "-J-javaagent:{}={}",
            self.jar.display(),
            self.socket.display()
        )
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
                        let mut bytes = vec![if request.watches.is_some() { 1 } else { 2 }];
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
                    let text = result.unwrap_or_else(|error| serde_json::json!({
                        "epoch": request.epoch, "kind": if request.watches.is_some() { "snapshot" } else { "children" },
                        "id": request.id, "error": error
                    }).to_string());
                    if replies
                        .send(Reply {
                            command: "@inspect".into(),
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
