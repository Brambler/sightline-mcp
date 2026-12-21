//! The connection to a running Sightline: discovery, hello, one request at
//! a time. Research §28.5.
//!
//! Every failure is a [`Refusal`] with a fixed message the add-on writes: no
//! OS error text, no file paths, no bytes Sightline sent that couldn't be read.
//! The token is read from the discovery file, sent in the hello, and never
//! logged or returned.

use std::path::PathBuf;
use std::time::{Duration, SystemTime};

use sightline_remote::{
    DISCOVERY_DIR, Discovery, Envelope, Guard, MAX_REQUEST, Outcome, PROTOCOL, Refusal,
    RefusalKind, Reply, Request, Response, TOKEN_HEX_LEN,
};
use tokio::io::AsyncWriteExt;
use tokio::net::TcpStream;
use tokio::time::{Instant, timeout, timeout_at};

use crate::text::is_hex;

/// Waiting for a TCP connect on loopback.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(2);
/// Waiting for the hello's reply.
const HELLO_TIMEOUT: Duration = Duration::from_secs(10);
/// Writing a request. Sightline reads them off the Bevy thread at once.
const WRITE_TIMEOUT: Duration = Duration::from_secs(10);
/// Waiting for a reply: Sightline gives a taken job 180 s (a contact sheet
/// renders many frames), plus up to 10 s before Bevy takes it.
const REPLY_TIMEOUT: Duration = Duration::from_secs(200);
/// Sightline closes a client idle for 10 minutes. Reconnect a little before
/// that, so an edit is never written to a connection that's being closed.
const IDLE_RECONNECT: Duration = Duration::from_secs(9 * 60);
/// Largest reply the add-on reads (a 16-frame contact sheet is a few MiB).
pub const MAX_REPLY: usize = 64 * 1024 * 1024;
/// Discovery files are a few hundred bytes; anything bigger isn't one.
const MAX_DISCOVERY_FILE: u64 = 4096;
/// The name the hello gives, shown in Sightline's status chip.
pub const CLIENT_NAME: &str = "sightline-mcp";

/// The fixed texts the add-on itself writes.
pub mod msg {
    pub const OFFLINE: &str = "Sightline isn't reachable. Start Sightline and turn on \"Allow add-ons to control Sightline\" (Settings > Add-ons), then try again.";
    pub const PROTOCOL: &str = "This Sightline speaks a different control protocol than this add-on. Update Sightline or sightline-mcp so they match.";
    pub const BUSY_CLIENT: &str = "Another add-on is connected to Sightline. Disconnect it from Sightline's status bar, then try again.";
    pub const MAYBE_DONE: &str = "The connection to Sightline was lost while it worked on this request, so it may or may not have been done. Call sightline_status before trying again.";
    pub const BAD_REPLY: &str = "Sightline sent a reply this add-on couldn't read, so the request may or may not have been done. Call sightline_status before trying again.";
    pub const TOO_LONG: &str =
        "The request is longer than Sightline accepts (64 KiB). Send fewer keys at once.";
}

fn refusal(kind: RefusalKind, code: &str, message: &str) -> Refusal {
    Refusal::coded(kind, code, message)
}

/// Where discovery files live: `%LOCALAPPDATA%\Sightline\remote`.
fn discovery_dir() -> Option<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA")?;
    let mut dir = PathBuf::from(base);
    for part in DISCOVERY_DIR.split(['\\', '/']) {
        dir.push(part);
    }
    Some(dir)
}

/// Discovery files that look right, newest first.
fn candidates() -> Vec<Discovery> {
    let Some(dir) = discovery_dir() else {
        return Vec::new();
    };
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut found: Vec<(SystemTime, Discovery)> = Vec::new();
    for entry in entries.flatten().take(256) {
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        let Some(stem) = name.strip_suffix(".json") else {
            continue;
        };
        if stem.is_empty() || stem.len() > 10 || !stem.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let Ok(meta) = entry.metadata() else { continue };
        if !meta.is_file() || meta.len() > MAX_DISCOVERY_FILE {
            continue;
        }
        let Ok(bytes) = std::fs::read(entry.path()) else {
            continue;
        };
        let Ok(d) = serde_json::from_slice::<Discovery>(&bytes) else {
            continue;
        };
        if d.port == 0
            || stem.parse::<u32>().ok() != Some(d.pid)
            || !is_hex(&d.token.0, TOKEN_HEX_LEN)
        {
            continue;
        }
        found.push((meta.modified().unwrap_or(SystemTime::UNIX_EPOCH), d));
    }
    found.sort_by_key(|f| std::cmp::Reverse(f.0));
    found.into_iter().map(|(_, d)| d).collect()
}

struct Conn {
    stream: TcpStream,
    /// Bytes read past the last reply line.
    buf: Vec<u8>,
    last_used: Instant,
}

/// Why a read or write on an open connection failed.
enum Broken {
    /// Nothing could have reached Sightline's app (the connection was gone
    /// before the request was written).
    Before,
    /// The request may have been read.
    After,
    /// A reply came but couldn't be read as one.
    BadReply,
}

impl Conn {
    async fn write_line(&mut self, line: &str) -> Result<(), Broken> {
        let mut bytes = Vec::with_capacity(line.len() + 1);
        bytes.extend_from_slice(line.as_bytes());
        bytes.push(b'\n');
        match timeout(WRITE_TIMEOUT, self.stream.write_all(&bytes)).await {
            Ok(Ok(())) => Ok(()),
            _ => Err(Broken::After),
        }
    }

    async fn read_line(&mut self, wait: Duration) -> Result<Vec<u8>, Broken> {
        let deadline = Instant::now() + wait;
        let mut scanned = 0;
        loop {
            if let Some(pos) = self.buf[scanned..].iter().position(|&b| b == b'\n') {
                let end = scanned + pos;
                let mut line: Vec<u8> = self.buf.drain(..=end).collect();
                line.pop();
                if line.last() == Some(&b'\r') {
                    line.pop();
                }
                return Ok(line);
            }
            scanned = self.buf.len();
            if self.buf.len() > MAX_REPLY {
                return Err(Broken::BadReply);
            }
            self.buf.reserve(64 * 1024);
            let read = timeout_at(deadline, async {
                self.stream.readable().await?;
                let mut chunk = [0u8; 64 * 1024];
                loop {
                    match self.stream.try_read(&mut chunk) {
                        Ok(n) => return Ok::<_, std::io::Error>(chunk[..n].to_vec()),
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            self.stream.readable().await?;
                        }
                        Err(e) => return Err(e),
                    }
                }
            })
            .await;
            match read {
                Ok(Ok(bytes)) if !bytes.is_empty() => self.buf.extend_from_slice(&bytes),
                _ => return Err(Broken::After),
            }
        }
    }

    /// The connection is still usable: not idle too long, and Sightline
    /// hasn't closed it or sent anything unasked.
    fn healthy(&self) -> bool {
        if self.last_used.elapsed() >= IDLE_RECONNECT || !self.buf.is_empty() {
            return false;
        }
        let mut probe = [0u8; 1];
        matches!(self.stream.try_read(&mut probe), Err(e) if e.kind() == std::io::ErrorKind::WouldBlock)
    }

    async fn exchange(&mut self, envelope: &Envelope, wait: Duration) -> Result<Reply, Broken> {
        let line = serde_json::to_string(envelope).map_err(|_| Broken::Before)?;
        self.write_line(&line).await?;
        let reply = self.read_line(wait).await?;
        self.last_used = Instant::now();
        let reply: Reply = serde_json::from_slice(&reply).map_err(|_| Broken::BadReply)?;
        if reply.id != Some(envelope.id) {
            return Err(Broken::BadReply);
        }
        Ok(reply)
    }
}

/// The add-on's one connection to Sightline.
#[derive(Default)]
pub struct Link {
    conn: Option<Conn>,
    next_id: u64,
}

impl Link {
    fn id(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id
    }

    /// Finds a Sightline and says hello, trying each discovery file newest
    /// first. A file whose port refuses or whose token is refused is stale.
    async fn connect(&mut self) -> Result<Conn, Refusal> {
        let mut busy = false;
        let mut protocol = false;
        for d in candidates() {
            if d.protocol != PROTOCOL {
                protocol = true;
                continue;
            }
            let addr = std::net::SocketAddr::from(([127, 0, 0, 1], d.port));
            let Ok(Ok(stream)) = timeout(CONNECT_TIMEOUT, TcpStream::connect(addr)).await else {
                continue;
            };
            let _ = stream.set_nodelay(true);
            let mut conn = Conn {
                stream,
                buf: Vec::new(),
                last_used: Instant::now(),
            };
            let hello = Envelope {
                id: self.id(),
                guard: None,
                req: Request::Hello {
                    token: d.token.clone(),
                    protocol: PROTOCOL,
                    client: Some(CLIENT_NAME.into()),
                },
            };
            match conn.exchange(&hello, HELLO_TIMEOUT).await {
                Ok(Reply {
                    result: Outcome::Ok(Response::Hello { protocol: p, .. }),
                    ..
                }) if p == PROTOCOL => return Ok(conn),
                Ok(Reply {
                    result: Outcome::Err(r),
                    ..
                }) => match r.kind {
                    RefusalKind::Busy => busy = true,
                    RefusalKind::Protocol => protocol = true,
                    _ => {}
                },
                _ => {}
            }
        }
        Err(if busy {
            refusal(RefusalKind::Busy, "another_client", msg::BUSY_CLIENT)
        } else if protocol {
            refusal(RefusalKind::Protocol, "protocol", msg::PROTOCOL)
        } else {
            refusal(RefusalKind::Offline, "offline", msg::OFFLINE)
        })
    }

    /// Sends one request and returns Sightline's answer.
    ///
    /// A request that can't change anything is retried once on a fresh
    /// connection if the old one broke. One that might have (an edit, a
    /// movie request) never is: it comes back as `internal` /
    /// `may_have_been_done`, so the model checks `status` first.
    pub async fn call(&mut self, guard: Option<Guard>, req: Request) -> Result<Response, Refusal> {
        let retry_safe =
            !req.is_edit() && !matches!(req, Request::RecordMovie | Request::Hello { .. });
        let mut envelope = Envelope { id: 0, guard, req };
        envelope.id = self.id();
        let len = serde_json::to_string(&envelope)
            .map(|s| s.len())
            .unwrap_or(usize::MAX);
        if len.saturating_add(1) > MAX_REQUEST {
            return Err(refusal(RefusalKind::BadRequest, "too_long", msg::TOO_LONG));
        }
        let mut attempt = 0;
        loop {
            attempt += 1;
            if self.conn.as_ref().is_some_and(|c| !c.healthy()) {
                self.conn = None;
            }
            let mut conn = match self.conn.take() {
                Some(c) => c,
                None => self.connect().await?,
            };
            envelope.id = self.id();
            match conn.exchange(&envelope, REPLY_TIMEOUT).await {
                Ok(reply) => {
                    self.conn = Some(conn);
                    return match reply.result {
                        Outcome::Ok(r) => Ok(r),
                        Outcome::Err(r) => Err(r),
                    };
                }
                Err(Broken::Before) => {
                    return Err(refusal(
                        RefusalKind::Internal,
                        "internal",
                        "The add-on couldn't encode this request.",
                    ));
                }
                Err(broken) => {
                    // The connection is dropped here (`conn` goes out of scope).
                    if retry_safe && attempt == 1 {
                        continue;
                    }
                    let text = match broken {
                        Broken::BadReply => msg::BAD_REPLY,
                        _ => msg::MAYBE_DONE,
                    };
                    return Err(refusal(RefusalKind::Internal, "may_have_been_done", text));
                }
            }
        }
    }
}
