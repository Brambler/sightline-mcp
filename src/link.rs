//! The connection to a running Sightline: discovery, hello, one request at
//! a time. Research §28.5.
//!
//! Every failure is a [`Refusal`] with a fixed message the add-on writes: no
//! OS error text, no file paths, no bytes Sightline sent that couldn't be read.
//! The token is read from the discovery file and never sent, logged or
//! returned: the hello proves both ends know it (`sightline_remote::proof`),
//! so a program listening on the port of a Sightline that crashed isn't
//! believed.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::{Arc, PoisonError};
use std::time::{Duration, SystemTime};

use sightline_remote::{
    Access, Change, DISCOVERY_DIR, Discovery, Envelope, Guard, MAX_REQUEST, Outcome, PROTOCOL,
    Refusal, RefusalKind, Reply, Request, Response, TOKEN_HEX_LEN,
    proof::{self, Side},
};
use tokio::io::AsyncWriteExt;
use tokio::net::TcpStream;
use tokio::time::{Instant, timeout, timeout_at};

use crate::text::is_hex;

/// Waiting for a TCP connect on loopback.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(2);
/// Waiting for the hello's reply.
const HELLO_TIMEOUT: Duration = Duration::from_secs(10);
/// Finding a Sightline and saying hello, whatever listens on the ports.
const CONNECT_DEADLINE: Duration = Duration::from_secs(25);
/// Largest hello reply. Until it proves itself, the other end can be anyone.
const MAX_HELLO: usize = 8 * 1024;
/// Writing a request. Sightline reads them off the Bevy thread at once.
const WRITE_TIMEOUT: Duration = Duration::from_secs(10);
/// Waiting for a reply: Sightline gives a taken job 180 s (a contact sheet
/// renders many frames), plus up to 10 s before Bevy takes it.
const REPLY_TIMEOUT: Duration = Duration::from_secs(200);
/// Sightline takes one client at a time, and every assistant runs its own
/// add-on. So the connection is let go this long after its last answer
/// ([`Link::release`]) and the next request connects again: Sightline keeps
/// the session and the user's permissions, the [`Link`] keeps the guard.
pub const IDLE_RELEASE: Duration = Duration::from_secs(5);
/// How long to wait for another assistant's add-on to let go: longer than
/// [`IDLE_RELEASE`], plus the 100 ms Sightline takes to notice.
const BUSY_PATIENCE: Duration = Duration::from_secs(8);
const BUSY_WAIT: Duration = Duration::from_millis(200);
/// Largest reply the add-on reads (a 16-frame contact sheet is a few MiB).
pub const MAX_REPLY: usize = 64 * 1024 * 1024;
/// Discovery files are a few hundred bytes; anything bigger isn't one.
const MAX_DISCOVERY_FILE: u64 = 4096;
/// The name the hello gives, shown in Sightline's status chip.
pub const CLIENT_NAME: &str = "sightline-mcp";

/// The fixed texts the add-on itself writes.
pub mod msg {
    pub const OFFLINE: &str = "Sightline isn't reachable. Either it isn't open, or this add-on is off in Sightline or needs attention there: see Settings > Add-ons.";
    pub const PROTOCOL: &str = "This Sightline speaks a different control protocol than this add-on. Update Sightline or sightline-mcp so they match.";
    pub const OLD_SIGHTLINE: &str = "This Sightline can't make impact shots yet. Nothing was changed. Tell the user that a newer Sightline can (Help > Check for updates).";
    pub const BUSY_CLIENT: &str =
        "Another assistant is using Sightline right now. Try again in a few seconds.";
    pub const MAYBE_DONE: &str = "The connection to Sightline was lost while it worked on this request, so it may or may not have been done. Call sightline_status to see.";
    pub const BAD_REPLY: &str = "Sightline sent a reply this add-on couldn't read, so the request may or may not have been done. Call sightline_status to see.";
    pub const TOO_LONG: &str = "The request is longer than Sightline accepts (64 KiB). Send fewer changes or keys at once.";
    pub const OLD_COPY_RUNS: &str = "An older copy of this add-on is still running, so Sightline lets none in. Close every app that uses it, then open this one again.";
    pub const RESTART_UNNAMED: &str = "Restart the app you're using this from.";
    pub const CHANGED: &str =
        "This add-on's program was changed. Choose Repair in Sightline, under Settings > Add-ons.";
    pub const NOT_INSTALLED: &str = "Sightline doesn't know this copy of the add-on. Install it or switch it on under Settings > Add-ons, or see there what it needs. Then set up this app there.";
    pub const NOT_CHECKED: &str = "Sightline couldn't check this add-on. Try again. If that doesn't help and this app runs as administrator, start it normally.";
    pub const NO_GUARD: &str = "Call sightline_status first: this request names something in the project, which has to be seen before it is used.";
}

fn refusal(kind: RefusalKind, code: &str, message: &str) -> Refusal {
    Refusal::coded(kind, code, message)
}

/// Why Sightline lets this program do nothing at all, in the order they are
/// told when several Sightlines answer: the first is the most the user can do
/// something about.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum Shut {
    OldCopyRuns,
    RestartNeeded,
    Changed,
    NotChecked,
    NotInstalled,
}

impl Shut {
    /// By the code alone. The message a refusal came with is never shown: at
    /// the hello nothing proves yet that Sightline wrote it.
    fn of(r: &Refusal) -> Option<Self> {
        Some(match (r.kind, r.code.as_str()) {
            (RefusalKind::Unauthorized, "old_copy_runs") => Self::OldCopyRuns,
            (RefusalKind::Unauthorized, "restart_needed") => Self::RestartNeeded,
            (RefusalKind::Unauthorized, "changed") => Self::Changed,
            (RefusalKind::Unauthorized, "not_installed") => Self::NotInstalled,
            (RefusalKind::Internal, "not_checked") => Self::NotChecked,
            _ => return None,
        })
    }

    /// In the add-on's own words; `app` is the one that runs it.
    fn told(self, app: Option<&str>) -> Refusal {
        let shut = |code, message: &str| refusal(RefusalKind::Unauthorized, code, message);
        match self {
            Self::OldCopyRuns => shut("old_copy_runs", msg::OLD_COPY_RUNS),
            Self::RestartNeeded => match app {
                Some(app) => shut(
                    "restart_needed",
                    &format!("Restart {app} to finish the update."),
                ),
                None => shut("restart_needed", msg::RESTART_UNNAMED),
            },
            Self::Changed => shut("changed", msg::CHANGED),
            Self::NotInstalled => shut("not_installed", msg::NOT_INSTALLED),
            Self::NotChecked => refusal(RefusalKind::Internal, "not_checked", msg::NOT_CHECKED),
        }
    }
}

/// What to call the app that runs this add-on, from the name and title it
/// gave: something a person would recognise, or nothing.
pub fn app_name(name: &str, title: Option<&str>) -> Option<String> {
    if name.starts_with("claude-code") {
        return Some("Claude Code".into());
    }
    // ChatGPT's app and Codex run the same client.
    if name.starts_with("codex") {
        return Some("ChatGPT or Codex".into());
    }
    let plain = |s: &&str| {
        s.starts_with(|c: char| c.is_ascii_alphanumeric())
            && s.len() <= 40
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || " .-_+()".contains(c))
    };
    title
        .map(str::trim)
        .filter(plain)
        .or(Some(name.trim()).filter(plain))
        .map(Into::into)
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
    /// What this Sightline said it can do.
    features: Vec<String>,
}

/// The feature a request needs that not every Sightline has.
fn needs(req: &Request) -> Option<&'static str> {
    let changes = match req {
        Request::Edit { changes, .. } => changes,
        Request::Review { draft, .. } | Request::Picture { draft, .. } => draft,
        _ => return None,
    };
    let impact = |c: &Change| matches!(c, Change::ImpactNew { .. } | Change::ImpactSet { .. });
    changes.iter().any(impact).then_some("impact")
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

    async fn read_line(&mut self, wait: Duration, most: usize) -> Result<Vec<u8>, Broken> {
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
            if self.buf.len() > most {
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

    /// The connection is still usable: Sightline hasn't closed it or sent
    /// anything unasked.
    fn healthy(&self) -> bool {
        if !self.buf.is_empty() {
            return false;
        }
        let mut probe = [0u8; 1];
        matches!(self.stream.try_read(&mut probe), Err(e) if e.kind() == std::io::ErrorKind::WouldBlock)
    }

    async fn exchange(
        &mut self,
        envelope: &Envelope,
        wait: Duration,
        most: usize,
    ) -> Result<Reply, Broken> {
        let line = serde_json::to_string(envelope).map_err(|_| Broken::Before)?;
        self.write_line(&line).await?;
        let reply = self.read_line(wait, most).await?;
        self.last_used = Instant::now();
        let reply: Reply = serde_json::from_slice(&reply).map_err(|_| Broken::BadReply)?;
        if reply.id != Some(envelope.id) {
            return Err(Broken::BadReply);
        }
        Ok(reply)
    }
}

/// So many edits made here are remembered, far more than fit into one wait.
const OWN_EDITS: usize = 64;

/// The newest project seen, readable while the connection is in use.
#[derive(Clone, Default)]
pub struct Seen(Arc<std::sync::Mutex<Option<Guard>>>);

impl Seen {
    pub fn get(&self) -> Option<Guard> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn set(&self, guard: Option<Guard>) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = guard;
    }
}

/// The add-on's one connection to Sightline.
#[derive(Default)]
pub struct Link {
    conn: Option<Conn>,
    next_id: u64,
    /// The project as the model last saw it whole (a status) or changed it
    /// itself. Sent with every request that needs a guard, so one decided on
    /// an older project is refused as stale. A stale refusal doesn't move
    /// it: only looking again does.
    pub seen: Seen,
    /// The project before and after each edit made here, the newest last:
    /// how a request that waits keeps up with those, and with nothing else.
    own: VecDeque<(Guard, Guard)>,
    /// The app that runs this add-on ([`app_name`]).
    pub app: Option<String>,
}

/// Sightline's answer.
pub struct Answer {
    pub response: Response,
    /// The project isn't the one the model last saw whole.
    pub changed: bool,
}

/// The guard a reply shows.
fn guard_of(r: &Response) -> Option<&Guard> {
    match r {
        Response::Hello { .. } => None,
        Response::Status(s) => Some(&s.guard),
        Response::Moments(m) => Some(&m.guard),
        Response::Track(t) => Some(&t.guard),
        Response::Review(r) => Some(&r.guard),
        Response::Moved(m) => Some(&m.guard),
        Response::Edited(e) => Some(&e.guard),
        Response::Image(i) => Some(&i.guard),
    }
}

impl Link {
    /// Lets go of a connection not used for [`IDLE_RELEASE`].
    pub fn release(&mut self) {
        if self
            .conn
            .as_ref()
            .is_some_and(|c| c.last_used.elapsed() >= IDLE_RELEASE)
        {
            self.conn = None;
        }
    }

    fn id(&mut self) -> u64 {
        self.next_id += 1;
        self.next_id
    }

    /// [`Link::try_connect`], again for a moment while another client seems to
    /// be connected.
    async fn connect(&mut self) -> Result<Conn, Refusal> {
        timeout(CONNECT_DEADLINE, self.connect_waiting())
            .await
            .unwrap_or_else(|_| Err(refusal(RefusalKind::Offline, "offline", msg::OFFLINE)))
    }

    async fn connect_waiting(&mut self) -> Result<Conn, Refusal> {
        let started = Instant::now();
        loop {
            match self.try_connect().await {
                Err(r) if r.kind == RefusalKind::Busy && started.elapsed() < BUSY_PATIENCE => {
                    tokio::time::sleep(BUSY_WAIT).await;
                }
                r => return r,
            }
        }
    }

    /// Finds a Sightline and says hello, trying each discovery file newest
    /// first. A file whose port refuses, whose token is refused or whose
    /// listener can't prove it knows the token is stale.
    async fn try_connect(&mut self) -> Result<Conn, Refusal> {
        let mut busy = false;
        let mut protocol = false;
        let mut shut: Option<Shut> = None;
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
                features: Vec::new(),
            };
            let Some(nonce) = proof::nonce() else {
                continue;
            };
            let hello = Envelope {
                id: self.id(),
                guard: None,
                req: Request::Hello {
                    proof: proof::sign(&d.token, Side::Client, &nonce),
                    nonce: nonce.clone(),
                    protocol: PROTOCOL,
                    client: Some(CLIENT_NAME.into()),
                },
            };
            match conn.exchange(&hello, HELLO_TIMEOUT, MAX_HELLO).await {
                Ok(Reply {
                    result:
                        Outcome::Ok(Response::Hello {
                            protocol: p,
                            proof,
                            features,
                            ..
                        }),
                    ..
                }) if p == PROTOCOL && proof::verify(&d.token, Side::Server, &nonce, &proof) => {
                    conn.features = features;
                    return Ok(conn);
                }
                Ok(Reply {
                    result: Outcome::Err(r),
                    ..
                }) => match r.kind {
                    RefusalKind::Busy => busy = true,
                    RefusalKind::Protocol => protocol = true,
                    _ => shut = shut.into_iter().chain(Shut::of(&r)).min(),
                },
                _ => {}
            }
        }
        Err(if busy {
            refusal(RefusalKind::Busy, "another_client", msg::BUSY_CLIENT)
        } else if let Some(shut) = shut {
            shut.told(self.app.as_deref())
        } else if protocol {
            refusal(RefusalKind::Protocol, "protocol", msg::PROTOCOL)
        } else {
            refusal(RefusalKind::Offline, "offline", msg::OFFLINE)
        })
    }

    /// Sends one request and returns Sightline's answer.
    ///
    /// Only a request that changes nothing ([`Access::Read`]) is sent again,
    /// once, on a fresh connection if the old one broke. One that might
    /// have been done comes back as `internal` / `may_have_been_done`, and
    /// the project has to be looked at again.
    ///
    /// `decided` is the project the request was decided on: [`Link::seen`]
    /// when the assistant sent it, and the same one again when it is asked
    /// again, so a change the user made meanwhile still refuses it, whoever
    /// has looked since.
    pub async fn call(
        &mut self,
        req: Request,
        decided: &mut Option<Guard>,
    ) -> Result<Answer, Refusal> {
        let guard = if req.needs_guard() {
            let Some(g) = decided.take() else {
                return Err(refusal(RefusalKind::Stale, "no_guard", msg::NO_GUARD));
            };
            let g = self.after_own(g);
            *decided = Some(g.clone());
            Some(g)
        } else {
            None
        };
        let from = guard.clone();
        let retry_safe = req.access() == Access::Read;
        let result = self
            .exchange(Envelope { id: 0, guard, req }, retry_safe)
            .await;
        match result {
            Ok(response) => {
                if let (Some(from), Response::Edited(e)) = (from, &response)
                    && from != e.guard
                {
                    if self.own.len() == OWN_EDITS {
                        self.own.pop_front();
                    }
                    self.own.push_back((from, e.guard.clone()));
                }
                let changed = match (guard_of(&response), &response) {
                    (Some(g), Response::Status(_) | Response::Edited(_)) => {
                        self.seen.set(Some(g.clone()));
                        false
                    }
                    (Some(g), _) => self.seen.get().is_some_and(|s| s != *g),
                    (None, _) => false,
                };
                Ok(Answer { response, changed })
            }
            Err(r) => {
                if r.code == "may_have_been_done" {
                    self.seen.set(None);
                }
                Err(r)
            }
        }
    }

    /// `g`, or the project as edits made here have left it since. Sightline
    /// took each of those on exactly the project before it, so nobody else's
    /// change is in between.
    fn after_own(&self, mut g: Guard) -> Guard {
        for (from, to) in &self.own {
            if *from == g {
                g = to.clone();
            }
        }
        g
    }

    async fn exchange(
        &mut self,
        mut envelope: Envelope,
        retry_safe: bool,
    ) -> Result<Response, Refusal> {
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
            if let Some(f) = needs(&envelope.req)
                && !conn.features.iter().any(|has| has == f)
            {
                self.conn = Some(conn);
                return Err(refusal(
                    RefusalKind::Unsupported,
                    "old_sightline",
                    msg::OLD_SIGHTLINE,
                ));
            }
            envelope.id = self.id();
            match conn.exchange(&envelope, REPLY_TIMEOUT, MAX_REPLY).await {
                Ok(reply) => {
                    return match reply.result {
                        Outcome::Ok(r) => {
                            self.conn = Some(conn);
                            Ok(r)
                        }
                        // Shut out since the hello: Sightline closes the
                        // connection, and nothing was done.
                        Outcome::Err(r) if let Some(shut) = Shut::of(&r) => {
                            Err(shut.told(self.app.as_deref()))
                        }
                        Outcome::Err(r) => {
                            self.conn = Some(conn);
                            Err(r)
                        }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_waiting_request_keeps_up_with_edits_made_here_only() {
        let at = |revision| Guard {
            session: "0".repeat(32),
            revision,
        };
        let link = Link {
            own: [(at(1), at(2)), (at(2), at(3)), (at(5), at(6))].into(),
            ..Link::default()
        };
        assert_eq!(link.after_own(at(1)), at(3));
        // From 3 to 5 was the user's.
        assert_eq!(link.after_own(at(3)), at(3));
        assert_eq!(link.after_own(at(5)), at(6));
    }

    #[test]
    fn apps_have_a_name_a_person_knows() {
        let of = |n, t| app_name(n, t);
        assert_eq!(of("claude-code", None).unwrap(), "Claude Code");
        assert_eq!(
            of("codex-mcp-client", Some("Codex")).unwrap(),
            "ChatGPT or Codex"
        );
        assert_eq!(of("x", Some("Some App 2")).unwrap(), "Some App 2");
        assert_eq!(of("some-app", None).unwrap(), "some-app");
        assert_eq!(of("some-app", Some("a\nb")).unwrap(), "some-app");
        assert_eq!(of("", None), None);
        assert_eq!(of("\u{202e}x", Some(&"x".repeat(41))), None);
    }

    /// The five codes and their kinds, and nothing else.
    #[test]
    fn only_the_agreed_codes_shut_the_add_on_out() {
        use RefusalKind::*;
        let of = |k, c| Shut::of(&Refusal::coded(k, c, "x"));
        for c in [
            "old_copy_runs",
            "restart_needed",
            "changed",
            "not_installed",
        ] {
            assert!(of(Unauthorized, c).is_some(), "{c}");
            assert_eq!(of(Refused, c), None);
        }
        assert_eq!(of(Internal, "not_checked"), Some(Shut::NotChecked));
        assert_eq!(of(Unauthorized, "unauthorized"), None);
    }
}
