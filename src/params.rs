//! Tool inputs: what the model may send, checked before anything reaches
//! Sightline (research §28.5 T6). No input names a file, a folder or a
//! secret; every struct refuses unknown fields.

use schemars::JsonSchema;
use serde::Deserialize;
use sightline_remote as wire;

use crate::text::{is_clean, is_hex};

/// Largest coordinate Sightline accepts, Source units.
pub const MAX_COORD: f64 = 65_536.0;
/// Key FOV range, degrees.
pub const KEY_FOV: (f64, f64) = (1.0, 179.0);
/// Free camera FOV range, degrees.
pub const FREE_FOV: (f64, f64) = (10.0, 150.0);
/// Widest contact sheet frame, pixels.
pub const MAX_SHEET_WIDTH: u32 = 640;
/// Narrowest capture the add-on asks for, pixels.
pub const MIN_WIDTH: u32 = 16;
/// Most keys deleted in one request.
pub const MAX_KEYS: usize = 1000;
/// Unsampled movie recording profiles. 30 fps is footage only.
pub const FPS: [u32; 4] = [30, 60, 120, 240];

/// A local refusal: bad input, never sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bad {
    pub code: &'static str,
    pub message: String,
}

fn bad(code: &'static str, message: impl Into<String>) -> Bad {
    Bad {
        code,
        message: message.into(),
    }
}

pub type Checked<T> = Result<T, Bad>;

/// The document a request was decided on: copy `guard` from the last
/// result that showed the document.
#[derive(Deserialize, JsonSchema, Debug, Clone, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct GuardIn {
    /// 32 lowercase hex digits, from the last result's `guard.session`.
    pub session: String,
    /// From the last result's `guard.revision`.
    pub revision: u64,
}

impl GuardIn {
    fn check(&self) -> Checked<wire::Guard> {
        if !is_hex(&self.session, wire::SESSION_HEX_LEN) {
            return Err(bad(
                "bad_guard",
                "guard.session must be the 32 lowercase hex digits from the last result's guard.",
            ));
        }
        Ok(wire::Guard {
            session: self.session.clone(),
            revision: self.revision,
        })
    }
}

pub fn guard(g: &Option<GuardIn>) -> Checked<Option<wire::Guard>> {
    g.as_ref().map(GuardIn::check).transpose()
}

#[derive(Deserialize, JsonSchema, Debug, Clone, Copy, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct AnglesIn {
    /// Degrees; positive looks down.
    pub pitch: f64,
    /// Degrees; counter-clockwise seen from above, 0 along +X.
    pub yaw: f64,
    /// Degrees about the view direction (default 0).
    #[serde(default)]
    pub roll: Option<f64>,
}

#[derive(Deserialize, JsonSchema, Debug, Clone, Copy, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct PoseIn {
    /// Source units, world space: [x, y, z].
    pub pos: [f64; 3],
    pub angles: AnglesIn,
    /// Horizontal field of view in degrees (1-179).
    pub fov: f64,
}

fn finite(v: f64, what: &str) -> Checked<f64> {
    if v.is_finite() {
        Ok(v)
    } else {
        Err(bad(
            "not_finite",
            format!("{what} must be a finite number."),
        ))
    }
}

pub fn pos(p: [f64; 3], what: &str) -> Checked<[f64; 3]> {
    for v in p {
        finite(v, what)?;
        if v.abs() > MAX_COORD {
            return Err(bad(
                "out_of_range",
                format!("Each axis of {what} must be within ±65536 units."),
            ));
        }
    }
    Ok(p)
}

pub fn angles(a: AnglesIn) -> Checked<wire::Angles> {
    let roll = a.roll.unwrap_or(0.0);
    for v in [a.pitch, a.yaw, roll] {
        finite(v, "an angle")?;
        if v.abs() > 1.0e6 {
            return Err(bad(
                "out_of_range",
                "Angles must be within ±1000000 degrees.",
            ));
        }
    }
    Ok(wire::Angles {
        pitch: a.pitch,
        yaw: a.yaw,
        roll,
    })
}

pub fn fov(v: f64, range: (f64, f64), what: &str) -> Checked<f64> {
    finite(v, what)?;
    if v < range.0 || v > range.1 {
        return Err(bad(
            "out_of_range",
            format!("{what} must be from {} to {} degrees.", range.0, range.1),
        ));
    }
    Ok(v)
}

pub fn pose(p: PoseIn) -> Checked<wire::Pose> {
    Ok(wire::Pose {
        pos: pos(p.pos, "pose.pos")?,
        angles: angles(p.angles)?,
        fov: fov(p.fov, KEY_FOV, "pose.fov")?,
    })
}

pub fn key_tick(t: i64) -> Checked<i64> {
    if t.unsigned_abs() > wire::MAX_SAFE_INTEGER as u64 {
        return Err(bad(
            "out_of_range",
            "A key tick must be a whole number within ±(2^53 - 1).",
        ));
    }
    Ok(t)
}

pub fn tick(t: f64, what: &str) -> Checked<f64> {
    finite(t, what)?;
    if t.abs() > wire::MAX_SAFE_INTEGER as f64 {
        return Err(bad("out_of_range", format!("{what} is out of range.")));
    }
    Ok(t)
}

pub fn path_name(name: &str) -> Checked<String> {
    let n = name.chars().count();
    if n == 0 || n > wire::MAX_PATH_NAME_CHARS || !is_clean(name) || name.trim().is_empty() {
        return Err(bad(
            "bad_name",
            "A path name is 1-64 characters, not only spaces, with no control characters.",
        ));
    }
    Ok(name.to_string())
}

#[derive(Deserialize, JsonSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ViewModeIn {
    /// The free camera.
    Free,
    /// The active path's camera at the playhead.
    Path,
    /// A player's eyes (give `player`).
    Player,
}

#[derive(Deserialize, JsonSchema, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SmoothingIn {
    /// Needs 2 keys.
    Linear,
    /// Needs 4 keys.
    Cubic,
}

#[derive(Deserialize, JsonSchema, Debug, Clone, Copy, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum CaptureModeIn {
    /// Default: the camera at render aspect with anonymous HUD mock-up
    /// according to the visual settings; this is not CS2 footage.
    #[default]
    Frame,
    /// The 3D view alone at the render's aspect, no HUD mock-up.
    View,
    /// Sightline's whole window, panels included. Refused while it shows
    /// file names.
    Window,
}

#[derive(Deserialize, JsonSchema, Debug, Clone, Copy, PartialEq, Eq, Default)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum CameraIn {
    /// Whatever the viewport shows now (the default).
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

impl From<CameraIn> for wire::CameraSpec {
    fn from(c: CameraIn) -> Self {
        match c {
            CameraIn::Current => Self::Current,
            CameraIn::Free => Self::Free,
            CameraIn::Path { path } => Self::Path { path },
            CameraIn::Key { path, key } => Self::Key { path, key },
            CameraIn::Player { player } => Self::Player { player },
        }
    }
}

// ----- One struct per tool -----

/// No arguments; anything given is refused.
#[derive(Deserialize, JsonSchema, Debug, Clone, Default)]
#[serde(deny_unknown_fields)]
pub struct Nothing {}

#[derive(Deserialize, JsonSchema, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct GuardOnly {
    /// Copy from the last result's `guard`.
    pub guard: Option<GuardIn>,
}

#[derive(Deserialize, JsonSchema, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct GrenadesIn {
    pub guard: Option<GuardIn>,
    /// Omit for the first page. Use the previous page's `next` otherwise.
    #[serde(default)]
    pub offset: u32,
}

#[derive(Deserialize, JsonSchema, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct TrackGrenadeIn {
    pub guard: Option<GuardIn>,
    /// Flight id from sightline_grenades, not a highlight id.
    pub grenade: u32,
}

#[derive(Deserialize, JsonSchema, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct PrepareMovieIn {
    /// Copy from the last result's `guard`.
    pub guard: Option<GuardIn>,
    /// A moment id from sightline_highlights.
    pub moment: u32,
    /// Record at 60, 120 (recommended for replay), 240 or 30 (raw only).
    pub fps: u32,
}

#[derive(Deserialize, JsonSchema, Debug, Clone, Default)]
#[serde(deny_unknown_fields)]
pub struct SeekIn {
    /// A demo tick (may be fractional).
    #[serde(default)]
    pub tick: Option<f64>,
    /// A round number: go to its live start (end of freeze time), plus
    /// `seconds` if given.
    #[serde(default)]
    pub round: Option<u32>,
    /// With `round`: seconds after its live start. Alone: seconds from the
    /// demo's first tick.
    #[serde(default)]
    pub seconds: Option<f64>,
}

impl SeekIn {
    pub fn to_request(&self) -> Checked<wire::Request> {
        let tick = self.tick.map(|t| tick(t, "tick")).transpose()?;
        let seconds = self.seconds.map(|s| finite(s, "seconds")).transpose()?;
        if seconds.is_some_and(|s| s.abs() > 1.0e7) {
            return Err(bad("out_of_range", "seconds is out of range."));
        }
        match (tick.is_some(), self.round.is_some(), seconds.is_some()) {
            (true, false, false) | (false, true, _) | (false, false, true) => {}
            _ => {
                return Err(bad(
                    "bad_combination",
                    "Give exactly one of: tick; round (optionally with seconds); or seconds alone.",
                ));
            }
        }
        Ok(wire::Request::Seek {
            tick,
            round: self.round,
            seconds,
        })
    }
}

#[derive(Deserialize, JsonSchema, Debug, Clone, Default)]
#[serde(deny_unknown_fields)]
pub struct CameraSetIn {
    /// Source units, [x, y, z].
    #[serde(default)]
    pub pos: Option<[f64; 3]>,
    #[serde(default)]
    pub angles: Option<AnglesIn>,
    /// Degrees, 10-150.
    #[serde(default)]
    pub fov: Option<f64>,
}

impl CameraSetIn {
    pub fn to_request(&self) -> Checked<wire::Request> {
        if self.pos.is_none() && self.angles.is_none() && self.fov.is_none() {
            return Err(bad(
                "nothing_to_do",
                "Give at least one of pos, angles or fov.",
            ));
        }
        Ok(wire::Request::CameraSet {
            pos: self.pos.map(|p| pos(p, "pos")).transpose()?,
            angles: self.angles.map(angles).transpose()?,
            fov: self.fov.map(|f| fov(f, FREE_FOV, "fov")).transpose()?,
        })
    }
}

#[derive(Deserialize, JsonSchema, Debug, Clone, Default)]
#[serde(deny_unknown_fields)]
pub struct LookAtIn {
    /// Needed with `player`. Copy from the last result's `guard`.
    #[serde(default)]
    pub guard: Option<GuardIn>,
    /// A point in Source units, [x, y, z].
    #[serde(default)]
    pub point: Option<[f64; 3]>,
    /// A player index from sightline_status: look at their eyes.
    #[serde(default)]
    pub player: Option<u16>,
}

impl LookAtIn {
    pub fn to_request(&self) -> Checked<wire::Request> {
        if self.point.is_some() == self.player.is_some() {
            return Err(bad(
                "bad_combination",
                "Give exactly one of point or player.",
            ));
        }
        Ok(wire::Request::CameraLookAt {
            point: self.point.map(|p| pos(p, "point")).transpose()?,
            player: self.player,
        })
    }
}

#[derive(Deserialize, JsonSchema, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct ViewIn {
    /// Needed for `path` and `player`. Copy from the last result's `guard`.
    #[serde(default)]
    pub guard: Option<GuardIn>,
    pub mode: ViewModeIn,
    /// With mode `player`: the player index from sightline_status.
    #[serde(default)]
    pub player: Option<u16>,
}

impl ViewIn {
    pub fn to_request(&self) -> Checked<wire::Request> {
        if (self.mode == ViewModeIn::Player) != self.player.is_some() {
            return Err(bad(
                "bad_combination",
                "Give player with mode \"player\", and only then.",
            ));
        }
        let mode = match self.mode {
            ViewModeIn::Free => wire::ViewMode::Free,
            ViewModeIn::Path => wire::ViewMode::Path,
            ViewModeIn::Player => wire::ViewMode::Player,
        };
        Ok(wire::Request::View {
            mode,
            player: self.player,
        })
    }
}

#[derive(Deserialize, JsonSchema, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct KeyAddIn {
    /// Copy from the last result's `guard`.
    pub guard: Option<GuardIn>,
    /// Path index (default: the active path, made if there is none).
    #[serde(default)]
    pub path: Option<usize>,
    /// Whole demo tick (default: the playhead, rounded).
    #[serde(default)]
    pub tick: Option<i64>,
    /// The key's camera (default: the camera shown now).
    #[serde(default)]
    pub pose: Option<PoseIn>,
    /// Replace a key already on that tick (default false: refused).
    #[serde(default)]
    pub replace: bool,
}

impl KeyAddIn {
    pub fn to_request(&self) -> Checked<wire::Request> {
        Ok(wire::Request::KeyAdd {
            path: self.path,
            tick: self.tick.map(key_tick).transpose()?,
            pose: self.pose.map(pose).transpose()?,
            replace: self.replace,
        })
    }
}

#[derive(Deserialize, JsonSchema, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct KeySetIn {
    /// Copy from the last result's `guard`.
    pub guard: Option<GuardIn>,
    pub path: usize,
    pub key: usize,
    /// New whole demo tick.
    #[serde(default)]
    pub tick: Option<i64>,
    /// Source units, [x, y, z].
    #[serde(default)]
    pub pos: Option<[f64; 3]>,
    #[serde(default)]
    pub angles: Option<AnglesIn>,
    /// Degrees, 1-179.
    #[serde(default)]
    pub fov: Option<f64>,
}

impl KeySetIn {
    pub fn to_request(&self) -> Checked<wire::Request> {
        if self.tick.is_none() && self.pos.is_none() && self.angles.is_none() && self.fov.is_none()
        {
            return Err(bad(
                "nothing_to_do",
                "Give at least one of tick, pos, angles or fov.",
            ));
        }
        Ok(wire::Request::KeySet {
            path: self.path,
            key: self.key,
            tick: self.tick.map(key_tick).transpose()?,
            pos: self.pos.map(|p| pos(p, "pos")).transpose()?,
            angles: self.angles.map(angles).transpose()?,
            fov: self.fov.map(|f| fov(f, KEY_FOV, "fov")).transpose()?,
        })
    }
}

#[derive(Deserialize, JsonSchema, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct KeyDeleteIn {
    /// Copy from the last result's `guard`.
    pub guard: Option<GuardIn>,
    pub path: usize,
    /// Key indices on that path (1-1000, no repeats).
    pub keys: Vec<usize>,
}

impl KeyDeleteIn {
    pub fn to_request(&self) -> Checked<wire::Request> {
        if self.keys.is_empty() || self.keys.len() > MAX_KEYS {
            return Err(bad("out_of_range", "Give 1 to 1000 key indices."));
        }
        let mut sorted = self.keys.clone();
        sorted.sort_unstable();
        if sorted.windows(2).any(|w| w[0] == w[1]) {
            return Err(bad("duplicate", "A key index is listed twice."));
        }
        Ok(wire::Request::KeyDelete {
            path: self.path,
            keys: self.keys.clone(),
        })
    }
}

#[derive(Deserialize, JsonSchema, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct PathNewIn {
    /// Copy from the last result's `guard`.
    pub guard: Option<GuardIn>,
    /// 1-64 characters (default: Sightline picks one).
    #[serde(default)]
    pub name: Option<String>,
}

#[derive(Deserialize, JsonSchema, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct PathIn {
    /// Copy from the last result's `guard`.
    pub guard: Option<GuardIn>,
    pub path: usize,
}

#[derive(Deserialize, JsonSchema, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct PathRenameIn {
    /// Copy from the last result's `guard`.
    pub guard: Option<GuardIn>,
    pub path: usize,
    /// 1-64 characters, no control characters.
    pub name: String,
}

#[derive(Deserialize, JsonSchema, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct PathSmoothingIn {
    /// Copy from the last result's `guard`.
    pub guard: Option<GuardIn>,
    pub path: usize,
    pub smoothing: SmoothingIn,
}

#[derive(Deserialize, JsonSchema, Debug, Clone, Default)]
#[serde(deny_unknown_fields)]
pub struct CaptureIn {
    /// Needed unless camera is `free`. Copy from the last result's `guard`.
    #[serde(default)]
    pub guard: Option<GuardIn>,
    #[serde(default)]
    pub mode: CaptureModeIn,
    #[serde(default)]
    pub camera: CameraIn,
    /// Move the playhead here first (default: where it is).
    #[serde(default)]
    pub tick: Option<f64>,
    /// Width in pixels for `frame` and `view` (16-1280, default 1280). Not
    /// for `window`.
    #[serde(default)]
    pub width: Option<u32>,
}

impl CaptureIn {
    pub fn to_request(&self) -> Checked<wire::Request> {
        if let Some(w) = self.width {
            if self.mode == CaptureModeIn::Window {
                return Err(bad(
                    "bad_combination",
                    "width isn't used with mode \"window\".",
                ));
            }
            if !(MIN_WIDTH..=wire::MAX_CAPTURE_WIDTH).contains(&w) {
                return Err(bad("out_of_range", "width must be 16-1280."));
            }
        }
        let mode = match self.mode {
            CaptureModeIn::Frame => wire::CaptureMode::Frame,
            CaptureModeIn::View => wire::CaptureMode::View,
            CaptureModeIn::Window => wire::CaptureMode::Window,
        };
        Ok(wire::Request::Capture {
            mode,
            camera: self.camera.into(),
            tick: self.tick.map(|t| tick(t, "tick")).transpose()?,
            width: self.width,
        })
    }
}

#[derive(Deserialize, JsonSchema, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct ContactSheetIn {
    /// Copy from the last result's `guard`.
    pub guard: Option<GuardIn>,
    /// Path index (default: the active path).
    #[serde(default)]
    pub path: Option<usize>,
    /// Frames on the sheet, 2-16 (default 8).
    #[serde(default)]
    pub frames: Option<u32>,
    /// Width of each frame, 16-640 pixels (default 320).
    #[serde(default)]
    pub width: Option<u32>,
}

impl ContactSheetIn {
    pub fn to_request(&self) -> Checked<wire::Request> {
        if self
            .frames
            .is_some_and(|f| !(2..=wire::MAX_SHEET_FRAMES).contains(&f))
        {
            return Err(bad("out_of_range", "frames must be 2-16."));
        }
        if self
            .width
            .is_some_and(|w| !(MIN_WIDTH..=MAX_SHEET_WIDTH).contains(&w))
        {
            return Err(bad("out_of_range", "width must be 16-640."));
        }
        Ok(wire::Request::ContactSheet {
            path: self.path,
            frames: self.frames,
            width: self.width,
        })
    }
}

#[derive(Deserialize, JsonSchema, Debug, Clone)]
#[serde(deny_unknown_fields)]
pub struct PrepareMontageIn {
    /// Copy from sightline_highlights.
    pub guard: Option<GuardIn>,
    /// Two to six distinct ids in desired playback order. Do not overlap the same player's events.
    pub moments: Vec<u32>,
    /// 60, 120 (recommended), 240 or 30 (raw only).
    pub fps: u32,
}
impl PrepareMontageIn {
    pub fn to_request(&self) -> Checked<wire::Request> {
        if !FPS.contains(&self.fps)
            || !(2..=6).contains(&self.moments.len())
            || self
                .moments
                .iter()
                .enumerate()
                .any(|(i, id)| self.moments[..i].contains(id))
        {
            return Err(bad(
                "out_of_range",
                "Choose 2–6 unique plays and 30, 60, 120 or 240 fps.",
            ));
        }
        Ok(wire::Request::PrepareMontage {
            moments: self.moments.clone(),
            fps: self.fps,
        })
    }
}

impl PrepareMovieIn {
    pub fn to_request(&self) -> Checked<wire::Request> {
        if !FPS.contains(&self.fps) {
            return Err(bad("out_of_range", "fps must be 30, 60, 120 or 240."));
        }
        Ok(wire::Request::PrepareMovie {
            moment: self.moment,
            fps: self.fps,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse<T: for<'de> Deserialize<'de>>(v: serde_json::Value) -> Result<T, serde_json::Error> {
        serde_json::from_value(v)
    }

    #[test]
    fn no_input_takes_a_path_or_token() {
        use serde_json::json;
        // Unknown fields are refused everywhere a model might slip one in.
        assert!(parse::<CaptureIn>(json!({"file": "C:/x.png"})).is_err());
        assert!(parse::<GuardOnly>(json!({"token": "ab"})).is_err());
        assert!(parse::<SeekIn>(json!({"tick": 1, "dir": "."})).is_err());
        assert!(parse::<CameraIn>(json!({"kind": "key", "path": 0, "key": 0, "x": 1})).is_err());
        assert!(parse::<GuardIn>(json!({"session": "a", "revision": 1, "token": "b"})).is_err());
        for schema in [
            serde_json::to_string(&schemars::schema_for!(CaptureIn)).unwrap(),
            serde_json::to_string(&schemars::schema_for!(KeyAddIn)).unwrap(),
            serde_json::to_string(&schemars::schema_for!(PrepareMovieIn)).unwrap(),
        ] {
            for word in ["token", "\"file", "folder", "\"dir"] {
                assert!(!schema.contains(word), "{word} in {schema}");
            }
        }
    }

    #[test]
    fn bounds() {
        assert!(pos([65_536.0, 0.0, -65_536.0], "p").is_ok());
        assert!(pos([65_536.5, 0.0, 0.0], "p").is_err());
        assert!(pos([f64::NAN, 0.0, 0.0], "p").is_err());
        assert!(fov(0.5, KEY_FOV, "f").is_err());
        assert!(fov(179.0, KEY_FOV, "f").is_ok());
        assert!(fov(9.0, FREE_FOV, "f").is_err());
        assert!(key_tick(wire::MAX_SAFE_INTEGER).is_ok());
        assert!(key_tick(wire::MAX_SAFE_INTEGER + 1).is_err());
        assert!(key_tick(i64::MIN).is_err());
        assert!(path_name("").is_err());
        assert!(path_name("   ").is_err());
        assert!(path_name("a\nb").is_err());
        assert!(path_name("a\u{202e}b").is_err());
        assert!(path_name(&"x".repeat(65)).is_err());
        assert!(path_name(&"é".repeat(64)).is_ok());
    }

    #[test]
    fn seek_combinations() {
        let s = |tick, round, seconds| {
            SeekIn {
                tick,
                round,
                seconds,
            }
            .to_request()
        };
        assert!(s(Some(1.0), None, None).is_ok());
        assert!(s(None, Some(3), None).is_ok());
        assert!(s(None, Some(3), Some(2.0)).is_ok());
        assert!(s(None, None, Some(2.0)).is_ok());
        assert!(s(None, None, None).is_err());
        assert!(s(Some(1.0), Some(3), None).is_err());
        assert!(s(Some(1.0), None, Some(1.0)).is_err());
    }

    #[test]
    fn guard_session_is_checked() {
        let g = |s: &str| {
            GuardIn {
                session: s.into(),
                revision: 0,
            }
            .check()
        };
        assert!(g(&"0".repeat(32)).is_ok());
        assert!(g(&"0".repeat(31)).is_err());
        assert!(g(&"A".repeat(32)).is_err());
    }

    #[test]
    fn sheets_and_captures() {
        let c = |frames, width| {
            ContactSheetIn {
                guard: None,
                path: None,
                frames,
                width,
            }
            .to_request()
        };
        assert!(c(Some(2), Some(640)).is_ok());
        assert!(c(Some(1), None).is_err());
        assert!(c(Some(17), None).is_err());
        assert!(c(None, Some(641)).is_err());
        let w = CaptureIn {
            mode: CaptureModeIn::Window,
            width: Some(100),
            ..Default::default()
        };
        assert!(w.to_request().is_err());
        let w = CaptureIn {
            width: Some(1281),
            ..Default::default()
        };
        assert!(w.to_request().is_err());
        let p = |fps| {
            PrepareMovieIn {
                guard: None,
                moment: 1,
                fps,
            }
            .to_request()
        };
        assert!(p(0).is_err());
        assert!(p(1001).is_err());
        assert!(p(60).is_ok());
    }
}
