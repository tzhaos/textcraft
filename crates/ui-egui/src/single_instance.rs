//! Safe, pure-Rust single-instance IPC over authenticated loopback sockets.
//!
//! When a second `textcraft` process starts (e.g., double-clicking a `.txt` file in Windows Explorer),
//! it forwards the file paths to the already-running instance in milliseconds and exits without
//! spawning a duplicate GPU window.

use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};
use std::io::{BufRead, BufReader, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::storage::app_config_dir;

const INSTANCE_FILE: &str = "instance.json";
const IPC_TIMEOUT: Duration = Duration::from_millis(250);
const MAX_IPC_LINE_BYTES: usize = 64 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize)]
struct InstanceInfo {
    port: u16,
    token: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct ForwardRequest {
    token: String,
    files: Vec<PathBuf>,
}

/// Returns the default path for the per-user single-instance rendezvous file.
#[must_use]
pub fn default_instance_path() -> Option<PathBuf> {
    app_config_dir().map(|dir| dir.join(INSTANCE_FILE))
}

fn generate_token() -> String {
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let pid = std::process::id();
    let mut h1 = RandomState::new().build_hasher();
    h1.write_u128(nanos);
    h1.write_u32(pid);
    let mut h2 = RandomState::new().build_hasher();
    h2.write_u64(h1.finish());
    h2.write_u32(pid.rotate_left(13));
    format!("{:016x}{:016x}", h1.finish(), h2.finish())
}

/// Attempts to forward `files` (or a focus ping when empty) to an already-running TextCraft window.
///
/// Returns `true` if a live instance accepted the request (so the caller should exit immediately).
#[must_use]
pub fn try_forward_to_running(files: &[PathBuf]) -> bool {
    let Some(path) = default_instance_path() else {
        return false;
    };
    try_forward_at(&path, files)
}

/// Same as [`try_forward_to_running`] using an explicit rendezvous file path (used in tests).
#[must_use]
pub fn try_forward_at(instance_path: &Path, files: &[PathBuf]) -> bool {
    let Ok(bytes) = std::fs::read(instance_path) else {
        return false;
    };
    let Ok(info) = serde_json::from_slice::<InstanceInfo>(&bytes) else {
        return false;
    };
    let addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), info.port);
    let Ok(mut stream) = TcpStream::connect_timeout(&addr, IPC_TIMEOUT) else {
        return false;
    };
    let _ = stream.set_read_timeout(Some(IPC_TIMEOUT));
    let _ = stream.set_write_timeout(Some(IPC_TIMEOUT));

    let abs_files: Vec<PathBuf> = files
        .iter()
        .map(|p| if p.is_absolute() { p.clone() } else { std::env::current_dir().map_or_else(|_| p.clone(), |cwd| cwd.join(p)) })
        .collect();
    let req = ForwardRequest { token: info.token, files: abs_files };
    let Ok(mut line) = serde_json::to_string(&req) else {
        return false;
    };
    line.push('\n');
    if stream.write_all(line.as_bytes()).is_err() {
        return false;
    }
    let _ = stream.flush();

    let mut reply = String::new();
    let mut reader = BufReader::new(stream);
    reader.read_line(&mut reply).is_ok() && reply.trim() == "OK"
}

/// Background authenticated IPC listener owned by the primary TextCraft instance.
pub struct SingleInstanceServer {
    instance_path: PathBuf,
    token: String,
    rx: Receiver<Vec<PathBuf>>,
    repaint_ctx: Arc<Mutex<Option<egui::Context>>>,
    stop: Arc<AtomicBool>,
    port: u16,
}

impl SingleInstanceServer {
    /// Starts the single-instance listener at the default per-user path.
    #[must_use]
    pub fn start_default() -> Option<Self> {
        let path = default_instance_path()?;
        Self::start_at(path)
    }

    /// Starts the single-instance listener using `instance_path` as its rendezvous file.
    #[must_use]
    pub fn start_at(instance_path: PathBuf) -> Option<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).ok()?;
        let port = listener.local_addr().ok()?.port();
        let token = generate_token();

        if let Some(parent) = instance_path.parent()
            && !parent.as_os_str().is_empty()
        {
            let _ = std::fs::create_dir_all(parent);
        }
        let info = InstanceInfo { port, token: token.clone() };
        let bytes = serde_json::to_vec(&info).ok()?;
        craft_atomic::atomic_write(&instance_path, &bytes).ok()?;

        let (tx, rx) = mpsc::channel::<Vec<PathBuf>>();
        let repaint_ctx: Arc<Mutex<Option<egui::Context>>> = Arc::new(Mutex::new(None));
        let stop = Arc::new(AtomicBool::new(false));

        let expected_token = token.clone();
        let ctx_slot = Arc::clone(&repaint_ctx);
        let stop_flag = Arc::clone(&stop);

        std::thread::spawn(move || {
            for incoming in listener.incoming() {
                if stop_flag.load(Ordering::Relaxed) {
                    break;
                }
                let Ok(mut stream) = incoming else {
                    continue;
                };
                let _ = stream.set_read_timeout(Some(IPC_TIMEOUT));
                let _ = stream.set_write_timeout(Some(IPC_TIMEOUT));

                let mut buf = String::new();
                let mut reader = BufReader::new(&stream);
                if reader.read_line(&mut buf).is_err() || buf.len() > MAX_IPC_LINE_BYTES {
                    continue;
                }
                let Ok(req) = serde_json::from_str::<ForwardRequest>(buf.trim()) else {
                    continue;
                };
                if req.token != expected_token {
                    let _ = stream.write_all(b"ERR\n");
                    continue;
                }
                let _ = stream.write_all(b"OK\n");
                let _ = stream.flush();
                let _ = tx.send(req.files);
                if let Ok(guard) = ctx_slot.lock()
                    && let Some(ctx) = guard.as_ref()
                {
                    ctx.request_repaint();
                }
            }
        });

        Some(Self { instance_path, token, rx, repaint_ctx, stop, port })
    }

    /// Binds `egui::Context` once so incoming IPC requests wake the UI immediately.
    pub fn bind_context(&self, ctx: &egui::Context) {
        if let Ok(mut guard) = self.repaint_ctx.lock()
            && guard.is_none()
        {
            *guard = Some(ctx.clone());
        }
    }

    /// Drains any file-open / focus batches received from secondary launches.
    #[must_use]
    pub fn drain_requests(&self) -> Vec<Vec<PathBuf>> {
        let mut out = Vec::new();
        while let Ok(batch) = self.rx.try_recv() {
            out.push(batch);
        }
        out
    }
}

impl Drop for SingleInstanceServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        // Unblock `listener.incoming()` cleanly with a short loopback connect.
        let addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), self.port);
        let _ = TcpStream::connect_timeout(&addr, Duration::from_millis(50));

        if let Ok(bytes) = std::fs::read(&self.instance_path)
            && let Ok(info) = serde_json::from_slice::<InstanceInfo>(&bytes)
            && info.token == self.token
        {
            let _ = std::fs::remove_file(&self.instance_path);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader, Write};
    use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream};
    use std::path::PathBuf;
    use std::time::Duration;

    use tempfile::tempdir;

    use super::{ForwardRequest, InstanceInfo, SingleInstanceServer, try_forward_at};

    #[test]
    fn single_instance_forwards_files_and_rejects_bad_token() {
        let dir = tempdir().unwrap();
        let rendezvous = dir.path().join("instance.json");
        let server = SingleInstanceServer::start_at(rendezvous.clone()).unwrap();

        let target = dir.path().join("hello.txt");
        assert!(try_forward_at(&rendezvous, std::slice::from_ref(&target)));

        let batches = server.drain_requests();
        assert_eq!(batches.len(), 1);
        assert_eq!(batches[0], vec![target]);

        // Forged token must be rejected.
        let info: InstanceInfo = serde_json::from_slice(&std::fs::read(&rendezvous).unwrap()).unwrap();
        let addr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), info.port);
        let mut stream = TcpStream::connect_timeout(&addr, Duration::from_millis(200)).unwrap();
        let forged = serde_json::to_string(&ForwardRequest { token: "wrong".to_owned(), files: vec![PathBuf::from("evil.txt")] }).unwrap();
        stream.write_all(format!("{forged}\n").as_bytes()).unwrap();
        let mut reply = String::new();
        BufReader::new(stream).read_line(&mut reply).unwrap();
        assert_eq!(reply.trim(), "ERR");
        assert!(server.drain_requests().is_empty());

        drop(server);
        assert!(!rendezvous.exists());
    }
}
