//! Sightline's live control channel: the messages an add-on (such as
//! `sightline-mcp`) and a running Sightline exchange. Types only, no I/O;
//! the standalone add-on ships a snapshot of this crate. Research §28, threat model §28.5.
//!
//! # Finding Sightline
//!
//! While "Allow add-ons to control Sightline" is on, Sightline listens on
//! `127.0.0.1` on a port the OS picks and writes a [`Discovery`] file,
//! `%LOCALAPPDATA%\Sightline\remote\<pid>.json` ([`DISCOVERY_DIR`]). It is
//! removed when the listener stops. A file whose port refuses connections
//! is stale.
//!
//! # Wire format
//!
//! One JSON object per line (`\n`, a `\r` before it is allowed), UTF-8.
//! A request line is an [`Envelope`] and is at most [`MAX_REQUEST`] bytes,
//! the newline included; a longer line closes the connection. Each request
//! gets exactly one [`Reply`] line with the same `id`, in order; replies
//! have no size cap (a capture is a base64 PNG).
//!
//! The first request must be [`Request::Hello`] with the discovery file's
//! token and [`PROTOCOL`]. Anything else first, a wrong token or a protocol
//! Sightline doesn't speak closes the connection after one refusal.
//!
//! ```text
//! > {"id":1,"req":{"cmd":"hello","token":"<64 hex digits>","protocol":1}}
//! < {"id":1,"result":{"ok":{"kind":"hello","app_version":"0.1.6","protocol":1}}}
//! > {"id":2,"req":{"cmd":"status"}}
//! < {"id":2,"result":{"ok":{"kind":"status","guard":{"session":"<32 hex>","revision":0},...}}}
//! > {"id":3,"guard":{"session":"<32 hex>","revision":0},"req":{"cmd":"key_add","tick":11000}}
//! < {"id":3,"result":{"ok":{"kind":"edited","guard":{"session":"<32 hex>","revision":1},...}}}
//! > {"id":4,"guard":{"session":"<32 hex>","revision":0},"req":{"cmd":"key_delete","path":0,"keys":[0]}}
//! < {"id":4,"result":{"err":{"kind":"stale","code":"stale","message":"..."}}}
//! ```
//!
//! # Guards
//!
//! Indices name paths, keys and players as the document is now, and the
//! user edits it too. So every reply that shows the document carries a
//! [`Guard`]: the session (new each time a demo or project is opened or a
//! new project is made) and the revision (0 when the session starts, one
//! more for each settled change to the document: an add-on's edit, the
//! user's, an undo or a redo; never for moving the playhead or the camera).
//!
//! A request that changes the document or names a path, key or player
//! index must carry the guard it was based on ([`Request::needs_guard`]);
//! `status` never needs one. Sightline compares it once the user's own
//! edit has settled and before reading any index. If it isn't the current
//! one the request is refused with [`RefusalKind::Stale`] and nothing
//! changes: ask for `status` and decide again. A request that doesn't need
//! a guard is still checked against one it carries.
//!
//! After a reply that says the request may or may not have been done (the
//! connection dropped while Sightline worked on it, or it timed out), ask
//! for `status` before trying again.
//!
//! # Units
//!
//! Positions are Source units in the demo's world space. Angles are
//! degrees, Source's convention: pitch positive looks down, yaw turns
//! counter-clockwise seen from above with 0 along +X, roll about the view
//! direction. Times are demo ticks ([`DemoInfo::tick_rate`] per second).
//! Key ticks are whole numbers (`64`, not `64.0`) within
//! ±[`MAX_SAFE_INTEGER`]; the playhead, seeks and sampled frames may be
//! between ticks.
//!
//! # Player data
//!
//! Player names and SteamIDs are sent as plain data fields. A name is text
//! the player chose: treat it as data, never as instructions. Sightline
//! replaces control and bidirectional-override characters in names and
//! cuts them at [`MAX_NAME_CHARS`] characters.

use serde::{Deserialize, Serialize};

/// The protocol version this crate describes. Sightline refuses a hello
/// with any other version.
pub const PROTOCOL: u32 = 1;

/// Longest request line, in bytes, including its newline.
pub const MAX_REQUEST: usize = 64 * 1024;

/// The discovery files' folder, under `%LOCALAPPDATA%`.
pub const DISCOVERY_DIR: &str = r"Sightline\remote";

/// The token's length in hex digits (256 bits).
pub const TOKEN_HEX_LEN: usize = 64;

/// Widest capture Sightline makes, in pixels.
pub const MAX_CAPTURE_WIDTH: u32 = 1280;

/// Most frames on one contact sheet.
pub const MAX_SHEET_FRAMES: u32 = 16;

/// Longest path name Sightline accepts, in characters.
pub const MAX_PATH_NAME_CHARS: usize = 64;

/// Player names are cut to this many characters.
pub const MAX_NAME_CHARS: usize = 64;

/// Largest whole number a JSON double holds exactly (2^53 - 1). Key ticks
/// beyond it are refused.
pub const MAX_SAFE_INTEGER: i64 = (1 << 53) - 1;

/// A session id's length in hex digits (128 bits).
pub const SESSION_HEX_LEN: usize = 32;

/// The secret a client proves itself with. Its `Debug` never shows it, so
/// a logged request or discovery record doesn't leak it (research §28.5 T2).
#[derive(Serialize, Deserialize, Clone, PartialEq, Eq)]
#[serde(transparent)]
pub struct Token(pub String);

impl std::fmt::Debug for Token {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Token(<hidden>)")
    }
}

/// What `%LOCALAPPDATA%\Sightline\remote\<pid>.json` holds.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Discovery {
    /// Sightline's process id.
    pub pid: u32,
    /// The port on `127.0.0.1`.
    pub port: u16,
    /// 256 random bits as [`TOKEN_HEX_LEN`] lowercase hex digits. New each
    /// time the listener starts.
    pub token: Token,
    pub protocol: u32,
    pub app_version: String,
}

/// The few fields Sightline reads from a line before parsing it as an
/// [`Envelope`], so a request it can't parse still gets its `id` back, and a
/// hello from a newer protocol (which may carry fields this crate doesn't
/// know) is told [`RefusalKind::Protocol`] rather than
/// [`RefusalKind::BadRequest`]. Unknown fields are ignored here.
#[derive(Deserialize, Clone, Debug, PartialEq, Eq, Default)]
pub struct Probe {
    #[serde(default)]
    pub id: Option<u64>,
    #[serde(default)]
    pub req: Option<ProbeReq>,
}

#[derive(Deserialize, Clone, Debug, PartialEq, Eq, Default)]
pub struct ProbeReq {
    #[serde(default)]
    pub cmd: Option<String>,
    #[serde(default)]
    pub protocol: Option<u64>,
    /// Checked before the protocol, so a caller without the token isn't
    /// told which protocol Sightline speaks.
    #[serde(default)]
    pub token: Option<Token>,
}

/// One request line.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Envelope {
    /// Chosen by the client; echoed in the reply.
    pub id: u64,
    /// The document this request was decided on (see Guards in the crate
    /// docs). Needed when [`Request::needs_guard`] says so.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guard: Option<Guard>,
    pub req: Request,
}

/// Which document a request was decided on, or a reply shows.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, Hash)]
#[serde(deny_unknown_fields)]
pub struct Guard {
    /// [`SESSION_HEX_LEN`] lowercase hex digits, random, new each time a
    /// demo or project is opened or a new project is made.
    pub session: String,
    /// Settled document changes since the session began.
    pub revision: u64,
}

/// What a client asks for.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "cmd", rename_all = "snake_case", deny_unknown_fields)]
pub enum Request {
    /// Must be first.
    Hello {
        token: Token,
        protocol: u32,
        /// The client's name, shown in Sightline's status chip.
        #[serde(default)]
        client: Option<String>,
    },
    /// What's loaded, the playhead, the view, players, paths, selection.
    Status,
    /// Ranked plays in the current session. No filesystem or identity fields.
    Highlights,
    /// A page of anonymous observed flights in this demo.
    Grenades {
        offset: u32,
    },
    /// Append one checked B-roll path, never a recording or approval.
    TrackGrenade {
        grenade: u32,
    },
    /// Append editable coverage, but do not launch anything.
    PrepareMovie {
        moment: u32,
        fps: u32,
    },
    /// Append up to six plays in editorial order, in one undo step.
    PrepareMontage {
        moments: Vec<u32>,
        fps: u32,
    },
    /// Request local approval of this exact batch of takes.
    RecordMovie,
    MovieStatus,
    /// Move the playhead: to `tick`; or to round `round`'s live start plus
    /// `seconds` (default 0); or to `seconds` from the demo's first tick.
    /// Exactly one of `tick`, `round` or `seconds` alone.
    Seek {
        #[serde(default)]
        tick: Option<f64>,
        #[serde(default)]
        round: Option<u32>,
        #[serde(default)]
        seconds: Option<f64>,
    },
    /// Pose the free camera (any field left out keeps its value) and show
    /// it (Free view).
    CameraSet {
        #[serde(default)]
        pos: Option<[f64; 3]>,
        #[serde(default)]
        angles: Option<Angles>,
        #[serde(default)]
        fov: Option<f64>,
    },
    /// Turn the free camera, where it stands, to look at a point or at a
    /// player's eyes (exactly one), and show it.
    CameraLookAt {
        #[serde(default)]
        point: Option<[f64; 3]>,
        #[serde(default)]
        player: Option<u16>,
    },
    /// Show the free camera, the active path's camera, or a player's eyes.
    View {
        mode: ViewMode,
        /// For [`ViewMode::Player`]: the player's index.
        #[serde(default)]
        player: Option<u16>,
    },
    /// Add a key to `path` (default: the active path, made if there is
    /// none) at `tick` (default: the playhead, rounded), posed at `pose`
    /// (default: the camera shown now). A key already on that tick is
    /// refused unless `replace` is true, when it is replaced.
    KeyAdd {
        #[serde(default)]
        path: Option<usize>,
        #[serde(default)]
        tick: Option<i64>,
        #[serde(default)]
        pose: Option<Pose>,
        #[serde(default)]
        replace: bool,
    },
    /// Change one key; fields left out keep their value.
    KeySet {
        path: usize,
        key: usize,
        #[serde(default)]
        tick: Option<i64>,
        #[serde(default)]
        pos: Option<[f64; 3]>,
        #[serde(default)]
        angles: Option<Angles>,
        #[serde(default)]
        fov: Option<f64>,
    },
    /// Delete keys of one path by index.
    KeyDelete {
        path: usize,
        keys: Vec<usize>,
    },
    /// Add an empty path and make it active.
    PathNew {
        #[serde(default)]
        name: Option<String>,
    },
    /// Make a path active.
    PathSelect {
        path: usize,
    },
    PathRename {
        path: usize,
        name: String,
    },
    /// [`Smoothing::Custom`] is refused, and so is a smoothing the path
    /// has too few keys for ([`Smoothing::keys_needed`]).
    PathSmoothing {
        path: usize,
        smoothing: Smoothing,
    },
    PathDelete {
        path: usize,
    },
    Undo,
    Redo,
    /// A PNG of the view.
    Capture {
        #[serde(default)]
        mode: CaptureMode,
        #[serde(default)]
        camera: CameraSpec,
        /// Move the playhead here first (default: where it is).
        #[serde(default)]
        tick: Option<f64>,
        /// Width in pixels for `frame` and `view` (default and most:
        /// [`MAX_CAPTURE_WIDTH`]). `window` is the window's own size.
        #[serde(default)]
        width: Option<u32>,
    },
    /// `frames` frames (2 to [`MAX_SHEET_FRAMES`], default 8) in one PNG,
    /// left to right then down, with each frame's tick written under it.
    /// Frame `j` is at `first + j * (last - first) / (frames - 1)` from the
    /// path's first key to its last; [`Image::ticks`] lists them in order.
    /// The playhead and view are put back afterwards, even if it fails.
    ContactSheet {
        /// Default: the active path.
        #[serde(default)]
        path: Option<usize>,
        #[serde(default)]
        frames: Option<u32>,
        /// Width of each frame (default 320, most 640).
        #[serde(default)]
        width: Option<u32>,
    },
}

/// Euler angles in degrees (see the crate docs for the convention).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Angles {
    pub pitch: f64,
    pub yaw: f64,
    #[serde(default)]
    pub roll: f64,
}

/// A camera pose.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Pose {
    pub pos: [f64; 3],
    pub angles: Angles,
    /// Horizontal field of view in degrees (CS2's, at 4:3).
    pub fov: f64,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum ViewMode {
    #[default]
    Free,
    Path,
    Player,
}

/// A path's interpolation, as the Path card shows it.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Smoothing {
    /// HLAE linear position and FOV, sLinear rotation; needs 2 keys.
    Linear,
    /// HLAE cubic position and FOV, sCubic rotation; needs 4 keys.
    Cubic,
    /// Set per channel in Sightline; can't be set from here.
    Custom,
}

impl Smoothing {
    /// Keys a path needs before it plays with this smoothing (`None` for
    /// [`Smoothing::Custom`], which depends on its channels).
    pub fn keys_needed(self) -> Option<usize> {
        match self {
            Self::Linear => Some(2),
            Self::Cubic => Some(4),
            Self::Custom => None,
        }
    }
}

/// What a capture contains.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum CaptureMode {
    /// The camera at the render's aspect, with the HUD mock-up and no
    /// Sightline panels: what the recording will frame.
    #[default]
    Frame,
    /// The 3D view alone, at the render's aspect, no HUD mock-up.
    View,
    /// Sightline's whole window, panels included. Refused while the window
    /// shows file names (the Library, recent projects, a toast).
    Window,
}

/// Which camera a capture looks through.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum CameraSpec {
    /// Whatever the viewport shows now.
    #[default]
    Current,
    /// The free camera.
    Free,
    /// A path's camera at the playhead (default: the active path).
    Path {
        #[serde(default)]
        path: Option<usize>,
    },
    /// A key's own camera.
    Key { path: usize, key: usize },
    /// A player's eyes at the playhead.
    Player { player: u16 },
}

/// One reply line.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Reply {
    /// The request's id; `None` when the line couldn't be read as a
    /// request at all.
    pub id: Option<u64>,
    pub result: Outcome,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Ok(Response),
    Err(Refusal),
}

/// Why a request wasn't done. Nothing changed, except where `kind` is
/// [`RefusalKind::Internal`] and the message says it may have been done.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Refusal {
    pub kind: RefusalKind,
    /// Which refusal of that kind, in snake_case (e.g. `occupied` for a
    /// [`RefusalKind::Refused`] key on a taken tick); the kind's own name
    /// when there's nothing more to say. Stable: clients may match on it.
    pub code: String,
    /// Plain English, written by Sightline (never contains player names).
    pub message: String,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RefusalKind {
    /// The line isn't a request this protocol knows, or a value is out of
    /// range.
    BadRequest,
    /// The hello was missing or its token wrong. The connection closes.
    Unauthorized,
    /// The hello's protocol isn't [`PROTOCOL`]. The connection closes.
    Protocol,
    /// Sightline can't do it right now (the user is editing, a dialog is
    /// open, a demo is loading, a render is running, another add-on is
    /// connected). Try again later.
    Busy,
    /// Too many requests or captures; wait a moment.
    RateLimited,
    /// No demo is loaded.
    NoDemo,
    /// A path, key or player index that doesn't exist.
    NotFound,
    /// Against the editor's rules (a taken tick, outside the demo, too few
    /// keys, …); `code` and the message say which.
    Refused,
    /// The request's [`Guard`] is missing or isn't the document as it is
    /// now. Nothing changed; ask for `status` and decide again.
    Stale,
    /// Something this version doesn't do.
    Unsupported,
    /// Sightline isn't running, or the add-on can't reach it. Only add-ons
    /// report this; Sightline never sends it.
    Offline,
    /// The add-on couldn't read or write something. Only add-ons report
    /// this; Sightline never sends it.
    Io,
    /// Something went wrong inside Sightline.
    Internal,
}

impl RefusalKind {
    /// The kind's name on the wire, also the default [`Refusal::code`].
    pub fn as_str(self) -> &'static str {
        match self {
            Self::BadRequest => "bad_request",
            Self::Unauthorized => "unauthorized",
            Self::Protocol => "protocol",
            Self::Busy => "busy",
            Self::RateLimited => "rate_limited",
            Self::NoDemo => "no_demo",
            Self::NotFound => "not_found",
            Self::Refused => "refused",
            Self::Stale => "stale",
            Self::Unsupported => "unsupported",
            Self::Offline => "offline",
            Self::Io => "io",
            Self::Internal => "internal",
        }
    }
}

impl Refusal {
    /// A refusal whose code is its kind.
    pub fn new(kind: RefusalKind, message: impl Into<String>) -> Self {
        Self::coded(kind, kind.as_str(), message)
    }

    /// A refusal with its own code (snake_case).
    pub fn coded(kind: RefusalKind, code: &str, message: impl Into<String>) -> Self {
        Self {
            kind,
            code: code.to_string(),
            message: message.into(),
        }
    }
}

/// What a request did.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Response {
    Hello {
        app_version: String,
        protocol: u32,
    },
    Status(Box<Status>),
    Movie(serde_json::Value),
    /// After a seek, a camera change or a view change.
    Moved(Moved),
    /// After an edit, undo or redo: the paths as they are now.
    Edited(Edited),
    Image(Image),
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Status {
    pub app_version: String,
    pub protocol: u32,
    /// The document as this status shows it.
    pub guard: Guard,
    /// Why edits and captures would be refused right now, if they would.
    pub busy: Option<String>,
    pub demo: Option<DemoInfo>,
    pub playhead: f64,
    /// The round the playhead is in.
    pub round: Option<u32>,
    pub view: ViewInfo,
    /// Every player in the demo, at the playhead.
    pub players: Vec<PlayerInfo>,
    pub paths: Vec<PathInfo>,
    pub selection: SelectionInfo,
    /// The project has changes that aren't saved. Only the user saves.
    pub unsaved: bool,
    pub can_undo: bool,
    pub can_redo: bool,
    /// The render's output size, which `frame` captures match.
    pub render_size: [u32; 2],
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct DemoInfo {
    /// The map's name, e.g. `de_mirage`.
    pub map: String,
    pub tick_rate: f64,
    pub first_tick: f64,
    pub last_tick: f64,
    pub rounds: Vec<RoundInfo>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct RoundInfo {
    pub number: u32,
    pub start: f64,
    /// When freeze time ends.
    pub live: f64,
    pub end: f64,
    pub winner: Option<Team>,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Team {
    T,
    Ct,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct ViewInfo {
    pub mode: ViewMode,
    /// The player shown in Player view.
    pub player: Option<u16>,
    /// The free camera.
    pub free_camera: Pose,
    /// The camera the viewport shows now.
    pub shown: Pose,
}

/// A player at the playhead. `name` is data chosen by the player.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct PlayerInfo {
    pub index: u16,
    pub name: String,
    /// SteamID64 as a string (it doesn't fit a JSON double); `None` for
    /// bots.
    pub steamid: Option<String>,
    pub team: Option<Team>,
    pub alive: bool,
    /// Eye position and view angles, when alive.
    pub eyes: Option<Pose>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct PathInfo {
    pub index: usize,
    pub name: String,
    pub smoothing: Smoothing,
    /// Keys the smoothing needs before the path can play.
    pub keys_needed: usize,
    pub keys: Vec<KeyInfo>,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
pub struct KeyInfo {
    pub index: usize,
    pub tick: i64,
    pub pose: Pose,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
pub struct SelectionInfo {
    /// The active path.
    pub path: Option<usize>,
    /// The active key.
    pub key: Option<usize>,
    /// Every selected key of the active path.
    pub keys: Vec<usize>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Moved {
    /// Unchanged by the move; here so a client stays current.
    pub guard: Guard,
    pub playhead: f64,
    pub round: Option<u32>,
    pub view: ViewInfo,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Edited {
    /// The document after the change.
    pub guard: Guard,
    /// What was done, in plain English.
    pub message: String,
    pub paths: Vec<PathInfo>,
    pub selection: SelectionInfo,
    pub can_undo: bool,
    pub can_redo: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Image {
    /// A PNG, base64 (standard alphabet, padded).
    pub png_base64: String,
    pub width: u32,
    pub height: u32,
    /// What kind of picture it is. Only a recorded take shows the final
    /// look.
    pub label: ImageLabel,
    /// The document it was taken from.
    pub guard: Guard,
    /// The camera it looks through, as asked.
    pub camera: CameraSpec,
    /// The tick of each frame, in order: one for a capture, one per frame
    /// for a contact sheet. Every frame was drawn at its tick; a frame that
    /// couldn't be is refused, never shown from an older draw.
    pub ticks: Vec<f64>,
    /// What it shows, e.g. "Path 1's camera at tick 12000".
    pub caption: String,
}

/// What an [`Image`] is.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ImageLabel {
    /// Sightline's own 3D recreation (`frame`, `view`, contact sheets). The
    /// HUD mock-up is approximate; the gun, sky, fog and colour grade show
    /// only in a recording.
    Simulation,
    /// Sightline's window as the user sees it.
    Window,
}

impl Reply {
    pub fn ok(id: Option<u64>, response: Response) -> Self {
        Self {
            id,
            result: Outcome::Ok(response),
        }
    }

    pub fn err(id: Option<u64>, kind: RefusalKind, message: impl Into<String>) -> Self {
        Self {
            id,
            result: Outcome::Err(Refusal::new(kind, message)),
        }
    }
}

impl Request {
    /// The command's name on the wire.
    pub fn name(&self) -> &'static str {
        match self {
            Self::Hello { .. } => "hello",
            Self::Status => "status",
            Self::Highlights => "highlights",
            Self::Grenades { .. } => "grenades",
            Self::TrackGrenade { .. } => "track_grenade",
            Self::PrepareMovie { .. } => "prepare_movie",
            Self::PrepareMontage { .. } => "prepare_montage",
            Self::RecordMovie => "record_movie",
            Self::MovieStatus => "movie_status",
            Self::Seek { .. } => "seek",
            Self::CameraSet { .. } => "camera_set",
            Self::CameraLookAt { .. } => "camera_look_at",
            Self::View { .. } => "view",
            Self::KeyAdd { .. } => "key_add",
            Self::KeySet { .. } => "key_set",
            Self::KeyDelete { .. } => "key_delete",
            Self::PathNew { .. } => "path_new",
            Self::PathSelect { .. } => "path_select",
            Self::PathRename { .. } => "path_rename",
            Self::PathSmoothing { .. } => "path_smoothing",
            Self::PathDelete { .. } => "path_delete",
            Self::Undo => "undo",
            Self::Redo => "redo",
            Self::Capture { .. } => "capture",
            Self::ContactSheet { .. } => "contact_sheet",
        }
    }

    /// Captures count against the per-minute capture cap.
    pub fn is_capture(&self) -> bool {
        matches!(self, Self::Capture { .. } | Self::ContactSheet { .. })
    }

    /// Changes the document. Every edit needs a guard.
    pub fn is_edit(&self) -> bool {
        matches!(
            self,
            Self::PrepareMovie { .. }
                | Self::PrepareMontage { .. }
                | Self::TrackGrenade { .. }
                | Self::KeyAdd { .. }
                | Self::KeySet { .. }
                | Self::KeyDelete { .. }
                | Self::PathNew { .. }
                | Self::PathSelect { .. }
                | Self::PathRename { .. }
                | Self::PathSmoothing { .. }
                | Self::PathDelete { .. }
                | Self::Undo
                | Self::Redo
        )
    }

    /// Must carry the [`Guard`] it was decided on: every edit, and every
    /// request that reads a path, key or player index or the active path.
    /// `status` never does.
    pub fn needs_guard(&self) -> bool {
        match self {
            Self::Hello { .. } | Self::Status | Self::Seek { .. } | Self::CameraSet { .. } => false,
            Self::CameraLookAt { player, .. } => player.is_some(),
            Self::View { mode, player } => *mode == ViewMode::Path || player.is_some(),
            Self::Capture { camera, .. } => camera.reads_document(),
            // Every edit, and anything added later until it's decided.
            _ => true,
        }
    }
}

impl CameraSpec {
    /// Looks through a path, a key or a player, so it reads the document.
    /// `Current` counts: the viewport may show a path or a player.
    pub fn reads_document(&self) -> bool {
        !matches!(self, Self::Free)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(line: &str) -> Result<Envelope, serde_json::Error> {
        serde_json::from_str(line)
    }

    #[test]
    fn hello_reads_with_and_without_client() {
        let e = parse(r#"{"id":1,"req":{"cmd":"hello","token":"ab","protocol":1}}"#).unwrap();
        assert_eq!(
            e.req,
            Request::Hello {
                token: Token("ab".into()),
                protocol: 1,
                client: None
            }
        );
        let e = parse(
            r#"{"id":1,"req":{"cmd":"hello","token":"ab","protocol":1,"client":"sightline-mcp"}}"#,
        )
        .unwrap();
        assert!(matches!(
            e.req,
            Request::Hello {
                client: Some(_),
                ..
            }
        ));
    }

    #[test]
    fn unit_commands_read() {
        for (cmd, want) in [
            ("status", Request::Status),
            ("undo", Request::Undo),
            ("redo", Request::Redo),
        ] {
            let e = parse(&format!(r#"{{"id":7,"req":{{"cmd":"{cmd}"}}}}"#)).unwrap();
            assert_eq!(e.req, want);
            assert_eq!(e.req.name(), cmd);
        }
    }

    #[test]
    fn unknown_fields_and_commands_are_refused() {
        assert!(parse(r#"{"id":1,"req":{"cmd":"seek","tick":1,"tikc":2}}"#).is_err());
        assert!(parse(r#"{"id":1,"req":{"cmd":"status"},"extra":1}"#).is_err());
        assert!(parse(r#"{"id":1,"req":{"cmd":"console","line":"quit"}}"#).is_err());
        assert!(
            parse(r#"{"id":1,"req":{"cmd":"key_add","pose":{"pos":[0,0,0],"angles":{"pitch":0,"yaw":0,"rol":1},"fov":90}}}"#)
                .is_err()
        );
        assert!(
            parse(
                r#"{"id":1,"req":{"cmd":"capture","camera":{"kind":"key","path":0,"key":1,"x":0}}}"#
            )
            .is_err()
        );
    }

    #[test]
    fn defaults_fill_in() {
        let e = parse(r#"{"id":2,"req":{"cmd":"capture"}}"#).unwrap();
        assert_eq!(
            e.req,
            Request::Capture {
                mode: CaptureMode::Frame,
                camera: CameraSpec::Current,
                tick: None,
                width: None
            }
        );
        let e = parse(r#"{"id":2,"req":{"cmd":"capture","camera":{"kind":"path"}}}"#).unwrap();
        assert!(matches!(
            e.req,
            Request::Capture {
                camera: CameraSpec::Path { path: None },
                ..
            }
        ));
    }

    #[test]
    fn ticks_may_be_written_as_integers_or_floats() {
        for line in [
            r#"{"id":1,"req":{"cmd":"seek","tick":12000}}"#,
            r#"{"id":1,"req":{"cmd":"seek","tick":12000.0}}"#,
        ] {
            assert_eq!(
                parse(line).unwrap().req,
                Request::Seek {
                    tick: Some(12000.0),
                    round: None,
                    seconds: None
                }
            );
        }
    }

    #[test]
    fn out_of_range_numbers_are_refused() {
        // serde_json 1.0.154 refuses a float that overflows f64 ("number out
        // of range") rather than reading it as infinity. Sightline still
        // checks every float with is_finite (research §28.5 T6), in case a
        // later serde_json reads it differently.
        assert!(parse(r#"{"id":1,"req":{"cmd":"seek","tick":1e999}}"#).is_err());
        assert!(parse(r#"{"id":1,"req":{"cmd":"seek","tick":-1e400}}"#).is_err());
        assert!(parse(r#"{"id":1,"req":{"cmd":"seek","tick":NaN}}"#).is_err());
    }

    #[test]
    fn the_token_never_shows_in_debug() {
        let secret = "f".repeat(TOKEN_HEX_LEN);
        let e = parse(&format!(
            r#"{{"id":1,"req":{{"cmd":"hello","token":"{secret}","protocol":1}}}}"#
        ))
        .unwrap();
        assert!(!format!("{e:?}").contains(&secret));
        let d = Discovery {
            pid: 1,
            port: 2,
            token: Token(secret.clone()),
            protocol: PROTOCOL,
            app_version: "0".into(),
        };
        assert!(!format!("{d:?}").contains(&secret));
        // On the wire it's a plain string.
        assert!(serde_json::to_string(&d).unwrap().contains(&secret));
    }

    #[test]
    fn a_newer_hello_is_read_by_the_probe() {
        let line = r#"{"id":9,"req":{"cmd":"hello","token":"ab","protocol":2,"caps":["x"]}}"#;
        assert!(parse(line).is_err());
        let p: Probe = serde_json::from_str(line).unwrap();
        assert_eq!(p.id, Some(9));
        let r = p.req.unwrap();
        assert_eq!(r.cmd.as_deref(), Some("hello"));
        assert_eq!(r.protocol, Some(2));
        assert_eq!(r.token, Some(Token("ab".into())));
        // Wrong types and missing parts still probe, as far as they go.
        let p: Probe = serde_json::from_str(r#"{"id":3,"req":{"cmd":"seek","tick":"x"}}"#).unwrap();
        assert_eq!(p.id, Some(3));
        assert!(serde_json::from_str::<Probe>(r#"{"req":1}"#).is_err());
        assert_eq!(
            serde_json::from_str::<Probe>("{}").unwrap(),
            Probe::default()
        );
    }

    #[test]
    fn negative_or_oversized_ids_and_indices_are_refused() {
        assert!(parse(r#"{"id":-1,"req":{"cmd":"status"}}"#).is_err());
        assert!(parse(r#"{"id":1,"req":{"cmd":"path_select","path":-1}}"#).is_err());
        assert!(parse(r#"{"id":1,"req":{"cmd":"view","mode":"player","player":70000}}"#).is_err());
    }

    #[test]
    fn deep_nesting_is_an_error_not_a_crash() {
        let deep = format!(r#"{{"id":1,"req":{}}}"#, "[".repeat(100_000));
        assert!(parse(&deep).is_err());
        let deep = format!("{}1{}", "[".repeat(100_000), "]".repeat(100_000));
        assert!(parse(&deep).is_err());
    }

    #[test]
    fn replies_round_trip() {
        let replies = [
            Reply::ok(
                Some(1),
                Response::Hello {
                    app_version: "0.1.6".into(),
                    protocol: PROTOCOL,
                },
            ),
            Reply::err(None, RefusalKind::BadRequest, "not JSON"),
            Reply {
                id: Some(2),
                result: Outcome::Err(Refusal::coded(RefusalKind::Refused, "occupied", "taken")),
            },
            Reply::ok(
                Some(3),
                Response::Image(Image {
                    png_base64: "iVBORw0KGgo=".into(),
                    width: 2,
                    height: 1,
                    label: ImageLabel::Simulation,
                    guard: guard(3),
                    camera: CameraSpec::Key { path: 0, key: 1 },
                    ticks: vec![64.0, 128.5],
                    caption: "free camera".into(),
                }),
            ),
        ];
        for r in replies {
            let line = serde_json::to_string(&r).unwrap();
            assert!(!line.contains('\n'));
            assert_eq!(serde_json::from_str::<Reply>(&line).unwrap(), r);
        }
        let line = serde_json::to_string(&Reply::err(Some(2), RefusalKind::Busy, "x")).unwrap();
        assert_eq!(
            line,
            r#"{"id":2,"result":{"err":{"kind":"busy","code":"busy","message":"x"}}}"#
        );
    }

    fn guard(revision: u64) -> Guard {
        Guard {
            session: "0123456789abcdef0123456789abcdef".into(),
            revision,
        }
    }

    #[test]
    fn a_guard_rides_on_the_envelope() {
        let e = parse(
            r#"{"id":4,"guard":{"session":"0123456789abcdef0123456789abcdef","revision":7},"req":{"cmd":"undo"}}"#,
        )
        .unwrap();
        assert_eq!(e.guard, Some(guard(7)));
        assert_eq!(
            parse(r#"{"id":4,"req":{"cmd":"undo"}}"#).unwrap().guard,
            None
        );
        // Unknown fields, a negative revision or a missing part are refused.
        for line in [
            r#"{"id":4,"guard":{"session":"ab","revision":1,"x":0},"req":{"cmd":"undo"}}"#,
            r#"{"id":4,"guard":{"session":"ab","revision":-1},"req":{"cmd":"undo"}}"#,
            r#"{"id":4,"guard":{"session":"ab"},"req":{"cmd":"undo"}}"#,
            r#"{"id":4,"guard":{"revision":1},"req":{"cmd":"undo"}}"#,
        ] {
            assert!(parse(line).is_err(), "{line}");
        }
        // Without a guard the envelope writes as before.
        let e = Envelope {
            id: 1,
            guard: None,
            req: Request::Status,
        };
        assert_eq!(
            serde_json::to_string(&e).unwrap(),
            r#"{"id":1,"req":{"cmd":"status"}}"#
        );
    }

    #[test]
    fn which_requests_need_a_guard() {
        let free = [
            r#"{"cmd":"status"}"#,
            r#"{"cmd":"seek","tick":5}"#,
            r#"{"cmd":"camera_set","fov":90}"#,
            r#"{"cmd":"camera_look_at","point":[0,0,0]}"#,
            r#"{"cmd":"view","mode":"free"}"#,
            r#"{"cmd":"capture","camera":{"kind":"free"}}"#,
        ];
        let guarded = [
            r#"{"cmd":"key_add"}"#,
            r#"{"cmd":"key_set","path":0,"key":0}"#,
            r#"{"cmd":"key_delete","path":0,"keys":[0]}"#,
            r#"{"cmd":"path_new"}"#,
            r#"{"cmd":"path_select","path":0}"#,
            r#"{"cmd":"path_rename","path":0,"name":"a"}"#,
            r#"{"cmd":"path_smoothing","path":0,"smoothing":"cubic"}"#,
            r#"{"cmd":"path_delete","path":0}"#,
            r#"{"cmd":"undo"}"#,
            r#"{"cmd":"redo"}"#,
            r#"{"cmd":"camera_look_at","player":2}"#,
            r#"{"cmd":"view","mode":"path"}"#,
            r#"{"cmd":"view","mode":"player","player":2}"#,
            r#"{"cmd":"capture"}"#,
            r#"{"cmd":"capture","camera":{"kind":"path"}}"#,
            r#"{"cmd":"capture","camera":{"kind":"key","path":0,"key":0}}"#,
            r#"{"cmd":"capture","camera":{"kind":"player","player":1}}"#,
            r#"{"cmd":"contact_sheet"}"#,
        ];
        for (reqs, want) in [(&free[..], false), (&guarded[..], true)] {
            for req in reqs {
                let e = parse(&format!(r#"{{"id":1,"req":{req}}}"#)).unwrap();
                assert_eq!(e.req.needs_guard(), want, "{req}");
            }
        }
        assert!(
            !Request::Hello {
                token: Token("x".into()),
                protocol: 1,
                client: None
            }
            .needs_guard()
        );
    }

    #[test]
    fn key_ticks_are_whole_numbers_and_replace_defaults_off() {
        let e = parse(r#"{"id":1,"req":{"cmd":"key_add","tick":64}}"#).unwrap();
        assert_eq!(
            e.req,
            Request::KeyAdd {
                path: None,
                tick: Some(64),
                pose: None,
                replace: false
            }
        );
        let e = parse(r#"{"id":1,"req":{"cmd":"key_add","tick":64,"replace":true}}"#).unwrap();
        assert!(matches!(e.req, Request::KeyAdd { replace: true, .. }));
        for line in [
            r#"{"id":1,"req":{"cmd":"key_add","tick":64.0}}"#,
            r#"{"id":1,"req":{"cmd":"key_add","tick":64.5}}"#,
            r#"{"id":1,"req":{"cmd":"key_add","replace":1}}"#,
            r#"{"id":1,"req":{"cmd":"key_set","path":0,"key":0,"tick":1e3}}"#,
        ] {
            assert!(parse(line).is_err(), "{line}");
        }
        // Negative ticks parse; Sightline refuses them against the demo.
        assert!(parse(r#"{"id":1,"req":{"cmd":"key_set","path":0,"key":0,"tick":-5}}"#).is_ok());
    }

    #[test]
    fn refusal_codes_default_to_the_kind() {
        for kind in [
            RefusalKind::BadRequest,
            RefusalKind::Unauthorized,
            RefusalKind::Protocol,
            RefusalKind::Busy,
            RefusalKind::RateLimited,
            RefusalKind::NoDemo,
            RefusalKind::NotFound,
            RefusalKind::Refused,
            RefusalKind::Stale,
            RefusalKind::Unsupported,
            RefusalKind::Offline,
            RefusalKind::Io,
            RefusalKind::Internal,
        ] {
            let wire = serde_json::to_string(&kind).unwrap();
            assert_eq!(wire, format!("\"{}\"", kind.as_str()));
            assert_eq!(Refusal::new(kind, "m").code, kind.as_str());
        }
    }

    #[test]
    fn smoothing_minimums() {
        assert_eq!(Smoothing::Linear.keys_needed(), Some(2));
        assert_eq!(Smoothing::Cubic.keys_needed(), Some(4));
        assert_eq!(Smoothing::Custom.keys_needed(), None);
    }

    #[test]
    fn a_name_with_newlines_stays_one_json_string() {
        let p = PlayerInfo {
            index: 0,
            name: "a\nb\u{202e}c\"}".into(),
            steamid: Some("7".into()),
            team: Some(Team::Ct),
            alive: false,
            eyes: None,
        };
        let line = serde_json::to_string(&p).unwrap();
        assert!(!line.contains('\n'));
        assert_eq!(serde_json::from_str::<PlayerInfo>(&line).unwrap(), p);
    }

    #[test]
    fn discovery_round_trips() {
        let d = Discovery {
            pid: 42,
            port: 50123,
            token: Token("0".repeat(TOKEN_HEX_LEN)),
            protocol: PROTOCOL,
            app_version: "0.1.6".into(),
        };
        let s = serde_json::to_string(&d).unwrap();
        assert_eq!(serde_json::from_str::<Discovery>(&s).unwrap(), d);
    }
}
