//! How the command line finds and talks to the running app.
//!
//! - `app.lock` in the data folder: the app holds an exclusive lock on it for as long as it
//!   runs, and the command line holds it while it changes data itself, so the two never
//!   write `data.json` at the same time. The OS releases it when the process ends, even on
//!   a crash.
//! - `control.json` in the data folder: the port of the app's local listener (127.0.0.1
//!   only) and a random token, readable by the user only. A request must carry the token.
//! - One request per connection: a JSON line `{"token":…,"request":{…}}`, answered by one
//!   JSON line (a `Reply`).

use std::fs::{File, OpenOptions, TryLockError};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use super::{Reply, Request, Source};

pub const LOCK_FILE: &str = "app.lock";
pub const ENDPOINT_FILE: &str = "control.json";
/// Requests are small; anything longer is not one.
const MAX_LINE: u64 = 64 * 1024;
const IO_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Endpoint {
    pub port: u16,
    pub token: String,
    pub pid: u32,
    pub version: String,
}

#[derive(Serialize, Deserialize)]
struct Envelope {
    token: String,
    request: Request,
    /// Missing in requests from builds before MCP: those came from the command line.
    #[serde(default)]
    source: Source,
}

pub fn endpoint_path(dir: &Path) -> PathBuf {
    dir.join(ENDPOINT_FILE)
}

fn lock_path(dir: &Path) -> PathBuf {
    dir.join(LOCK_FILE)
}

/// The exclusive lock on `app.lock`; released when dropped.
#[derive(Debug)]
pub struct InstanceLock {
    _file: File,
}

impl InstanceLock {
    /// `Ok(None)` when another process holds it. Creates the data folder and the lock file.
    pub fn try_acquire(dir: &Path) -> io::Result<Option<InstanceLock>> {
        std::fs::create_dir_all(dir)?;
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(lock_path(dir))?;
        match file.try_lock() {
            Ok(()) => Ok(Some(InstanceLock { _file: file })),
            Err(TryLockError::WouldBlock) => Ok(None),
            Err(TryLockError::Error(e)) => Err(e),
        }
    }

    /// Wait up to `timeout` for the lock (a command line holds it only for a moment).
    pub fn acquire_waiting(dir: &Path, timeout: Duration) -> io::Result<Option<InstanceLock>> {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(lock) = Self::try_acquire(dir)? {
                return Ok(Some(lock));
            }
            if Instant::now() >= deadline {
                return Ok(None);
            }
            thread::sleep(Duration::from_millis(50));
        }
    }
}

/// Whether some process holds `app.lock`, checked without creating or writing anything.
pub fn is_locked(dir: &Path) -> bool {
    let Ok(file) = File::open(lock_path(dir)) else {
        return false;
    };
    match file.try_lock_shared() {
        Ok(()) => {
            let _ = file.unlock();
            false
        }
        Err(TryLockError::WouldBlock) => true,
        Err(TryLockError::Error(_)) => false,
    }
}

fn new_token() -> String {
    format!(
        "{}{}",
        uuid::Uuid::new_v4().simple(),
        uuid::Uuid::new_v4().simple()
    )
}

/// Write `control.json` so that only the user can read it, replacing an old one in one step.
fn write_endpoint(dir: &Path, ep: &Endpoint) -> io::Result<()> {
    let bytes = serde_json::to_vec(ep).map_err(io::Error::other)?;
    crate::storage::write_private(&endpoint_path(dir), &bytes)
}

pub fn read_endpoint(dir: &Path) -> io::Result<Endpoint> {
    let bytes = std::fs::read(endpoint_path(dir))?;
    serde_json::from_slice(&bytes).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

/// The app's listener. Requests are answered one at a time, in order, on one thread.
pub struct Server {
    dir: PathBuf,
    token: String,
}

impl Server {
    /// Listen on 127.0.0.1 (a free port), write `control.json` and answer requests with
    /// `handler` on a new thread. Call while holding the instance lock.
    pub fn start(
        dir: &Path,
        handler: impl Fn(Request, Source) -> Reply + Send + 'static,
    ) -> io::Result<Server> {
        let listener = TcpListener::bind(SocketAddr::from((Ipv4Addr::LOCALHOST, 0)))?;
        let token = new_token();
        let ep = Endpoint {
            port: listener.local_addr()?.port(),
            token: token.clone(),
            pid: std::process::id(),
            version: super::VERSION.to_string(),
        };
        write_endpoint(dir, &ep)?;
        let expected = token.clone();
        thread::Builder::new()
            .name("partimer-control".into())
            .spawn(move || {
                for stream in listener.incoming() {
                    match stream {
                        Ok(s) => {
                            if let Err(e) = serve_one(s, &expected, &handler) {
                                eprintln!("partimer: control: {e}");
                            }
                        }
                        Err(e) => eprintln!("partimer: control: accept: {e}"),
                    }
                }
            })?;
        Ok(Server {
            dir: dir.to_path_buf(),
            token,
        })
    }

    /// Remove `control.json` on exit, unless another app instance has replaced it since.
    pub fn remove_endpoint(&self) {
        if read_endpoint(&self.dir).is_ok_and(|ep| ep.token == self.token) {
            let _ = std::fs::remove_file(endpoint_path(&self.dir));
        }
    }
}

fn serve_one(
    stream: TcpStream,
    token: &str,
    handler: &impl Fn(Request, Source) -> Reply,
) -> io::Result<()> {
    stream.set_read_timeout(Some(IO_TIMEOUT))?;
    stream.set_write_timeout(Some(IO_TIMEOUT))?;
    let mut line = String::new();
    BufReader::new((&stream).take(MAX_LINE)).read_line(&mut line)?;
    let reply = match serde_json::from_str::<Envelope>(&line) {
        Ok(env) if env.token == token => handler(env.request, env.source),
        Ok(_) => Reply::error(
            "unknown",
            super::ErrorKind::Unavailable,
            "token 不符，請重試",
        ),
        // Without a valid token nothing is said about the request.
        Err(_) => Reply::error("unknown", super::ErrorKind::Usage, "看不懂的請求"),
    };
    let mut out = serde_json::to_vec(&reply).map_err(io::Error::other)?;
    out.push(b'\n');
    (&stream).write_all(&out)?;
    (&stream).flush()
}

#[derive(Debug)]
pub enum ClientError {
    /// No usable `control.json` or nobody listening: the app is not (yet) reachable.
    Unreachable(String),
    /// Connected, but the conversation failed (timeout, bad reply).
    Failed(String),
}

/// Send one request to the app whose `control.json` is in `dir`.
pub fn send(
    dir: &Path,
    request: &Request,
    source: Source,
) -> Result<(Reply, Endpoint), ClientError> {
    let ep = read_endpoint(dir).map_err(|e| ClientError::Unreachable(e.to_string()))?;
    let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, ep.port));
    let stream = TcpStream::connect_timeout(&addr, Duration::from_secs(2))
        .map_err(|e| ClientError::Unreachable(e.to_string()))?;
    let fail = |e: io::Error| ClientError::Failed(e.to_string());
    stream.set_read_timeout(Some(IO_TIMEOUT)).map_err(fail)?;
    stream.set_write_timeout(Some(IO_TIMEOUT)).map_err(fail)?;
    let env = Envelope {
        token: ep.token.clone(),
        request: request.clone(),
        source,
    };
    let mut line = serde_json::to_vec(&env).map_err(|e| ClientError::Failed(e.to_string()))?;
    line.push(b'\n');
    (&stream).write_all(&line).map_err(fail)?;
    let mut answer = String::new();
    BufReader::new((&stream).take(16 * 1024 * 1024))
        .read_line(&mut answer)
        .map_err(fail)?;
    let reply: Reply = serde_json::from_str(&answer)
        .map_err(|e| ClientError::Failed(format!("app 的回覆看不懂：{e}")))?;
    Ok((reply, ep))
}
