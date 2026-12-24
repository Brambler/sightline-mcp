//! What the tools take. Most of it is the protocol's own types
//! (`sightline-remote`, feature `schema`), so a tool can't drift from what
//! Sightline understands; Sightline checks every value. Unknown fields are
//! refused, never ignored.

use rmcp::schemars::JsonSchema;
use serde::Deserialize;
use sightline_remote::{Angles, CameraSpec, Change, Frames, Item, Show, Target};

#[derive(Deserialize, JsonSchema, Debug, Default)]
#[serde(deny_unknown_fields, default)]
pub struct StatusIn {
    /// Everything in full: every path's keys (not only the active path's),
    /// follow cameras' numbers, the ticks a shot may cover, the shot list.
    pub detail: bool,
}

#[derive(Deserialize, JsonSchema, Debug, Default)]
#[serde(deny_unknown_fields, default)]
pub struct LookIn {
    /// Which camera to look through (default: what the user sees now):
    /// `{"kind": "current"}`, `{"kind": "free"}`, `{"kind": "path", "path": 1}`,
    /// `{"kind": "key", "path": 1, "key": 640}`, `{"kind": "shot", "shot": 1}` or
    /// `{"kind": "player", "player": 3}`.
    pub camera: CameraSpec,
    /// A frame at each of these ticks, 1 to 16. Without `ticks` or `count` it
    /// is one frame at the playhead, or for a `draft` 6 spread over it.
    pub ticks: Option<Vec<f64>>,
    /// Instead of `ticks`: this many frames, 2 to 16, spread evenly over the
    /// path or shot, or over `from` to `to`.
    pub count: Option<u32>,
    /// The first tick of a spread (default: the path's or shot's own).
    pub from: Option<f64>,
    /// The last tick of a spread.
    pub to: Option<f64>,
    /// Draw an approximate HUD (default: for one frame yes, for several no).
    pub hud: Option<bool>,
    /// Each frame's width in pixels: up to 1280 for one frame (the default),
    /// up to 640 for several (default 320).
    pub width: Option<u32>,
    /// Changes to see without making them, as sightline_edit takes them. The
    /// default camera is then the path or shot the last of them is about.
    pub draft: Vec<Change>,
}

impl LookIn {
    /// The frames it asks for.
    pub fn frames(&self) -> Result<Frames, &'static str> {
        const SPREAD: u32 = 6;
        let ranged = self.count.is_some() || self.from.is_some() || self.to.is_some();
        match &self.ticks {
            Some(_) if ranged => Err("Give `ticks`, or `count` with `from` and `to`, not both."),
            Some(ticks) => Ok(Frames::At {
                ticks: ticks.clone(),
            }),
            // A draft has no playhead of its own to be looked at.
            None if ranged || !self.draft.is_empty() => Ok(Frames::Spread {
                count: self.count.unwrap_or(SPREAD),
                from: self.from,
                to: self.to,
            }),
            None => Ok(Frames::Playhead),
        }
    }
}

#[derive(Deserialize, JsonSchema, Debug, Default)]
#[serde(deny_unknown_fields, default)]
pub struct GoToIn {
    /// The demo tick. Not with `round` or `seconds`.
    pub tick: Option<f64>,
    /// The round's live start (the end of freeze time).
    pub round: Option<u32>,
    /// With `round`: seconds after its live start. Alone: seconds from the
    /// demo's first tick.
    pub seconds: Option<f64>,
    /// What the user's view looks through: `"free"`, `{"path": 1}`,
    /// `{"shot": 1}` or `{"player": 3}`. A path or shot is selected too, and
    /// the playhead moves into it unless you also give a time.
    pub show: Option<Show>,
}

#[derive(Deserialize, JsonSchema, Debug, Default)]
#[serde(deny_unknown_fields, default)]
pub struct CameraIn {
    /// Where the camera is, in Source units.
    pub pos: Option<[f64; 3]>,
    /// Not with `look_at`.
    pub angles: Option<Angles>,
    /// Turn to this, after `pos`: `{"player": 3}` (their eyes at the
    /// playhead) or `{"point": [x, y, z]}`.
    pub look_at: Option<Target>,
    /// Horizontal field of view, 10 to 150 degrees.
    pub fov: Option<f64>,
}

#[derive(Deserialize, JsonSchema, Debug)]
#[serde(deny_unknown_fields)]
pub struct EditIn {
    /// What the user asked for, in a few words (at most 100 characters, so
    /// about 12 words), as they would recognise it. Send exactly the same words with every edit
    /// and delete you make for that one request, and different words for
    /// their next request: the user sees your changes under them and can undo
    /// the whole request at once.
    pub request: String,
    /// 1 to 32 changes, done in order.
    pub changes: Vec<Change>,
}

#[derive(Deserialize, JsonSchema, Debug, Default)]
#[serde(deny_unknown_fields)]
pub struct DeleteIn {
    /// What the user asked for, in the same words as your other edits for it.
    pub request: String,
    /// Delete this path, or only its `keys`.
    pub path: Option<u32>,
    /// Ticks of the keys to delete from `path`; the path stays.
    pub keys: Option<Vec<i64>>,
    /// Delete this shot. Not with `path`.
    pub shot: Option<u32>,
}

impl DeleteIn {
    /// The one change it asks for.
    pub fn change(self) -> Result<Change, &'static str> {
        match (self.path, self.keys, self.shot) {
            (Some(path), Some(keys), None) if !keys.is_empty() => {
                Ok(Change::KeysDelete { path, keys })
            }
            (Some(_), Some(_), None) => Err("`keys` is empty; leave it out to delete the path."),
            (Some(path), None, None) => Ok(Change::Delete {
                item: Item::Path(path),
            }),
            (None, None, Some(shot)) => Ok(Change::Delete {
                item: Item::Shot(shot),
            }),
            _ => Err("Give a `path` (with or without `keys`) or a `shot`."),
        }
    }
}

#[derive(Deserialize, JsonSchema, Debug, Default)]
#[serde(deny_unknown_fields, default)]
pub struct ReviewIn {
    /// The path to review. Not with `shot`.
    pub path: Option<u32>,
    /// The shot to review.
    pub shot: Option<u32>,
    /// Changes to try without making them, as sightline_edit takes them: they
    /// are measured and shown, and nothing is added to the project. Without
    /// `path` or `shot` it reviews what the last of them is about.
    pub draft: Vec<Change>,
    /// The player it should show, by index (default: a shot's own player).
    pub subject: Option<u16>,
    /// Leave the pictures out.
    pub without_pictures: bool,
}

impl ReviewIn {
    pub fn item(&self) -> Result<Option<Item>, &'static str> {
        match (self.path, self.shot) {
            (Some(p), None) => Ok(Some(Item::Path(p))),
            (None, Some(s)) => Ok(Some(Item::Shot(s))),
            (None, None) if !self.draft.is_empty() => Ok(None),
            _ => Err("Give a `path`, a `shot` or a `draft`."),
        }
    }
}

#[derive(Deserialize, JsonSchema, Debug, Default)]
#[serde(deny_unknown_fields, default)]
pub struct UndoIn {
    /// Redo the change last undone here instead.
    pub redo: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delete_takes_one_thing() {
        let d = |path, keys, shot| {
            let request = String::new();
            DeleteIn {
                request,
                path,
                keys,
                shot,
            }
            .change()
        };
        assert_eq!(
            d(Some(1), Some(vec![5]), None),
            Ok(Change::KeysDelete {
                path: 1,
                keys: vec![5]
            })
        );
        let item = Item::Path(1);
        assert_eq!(d(Some(1), None, None), Ok(Change::Delete { item }));
        let item = Item::Shot(2);
        assert_eq!(d(None, None, Some(2)), Ok(Change::Delete { item }));
        assert!(d(Some(1), Some(vec![]), None).is_err());
        assert!(d(Some(1), None, Some(2)).is_err());
        assert!(d(None, Some(vec![1]), None).is_err());
        assert!(d(None, None, None).is_err());
    }

    #[test]
    fn unknown_fields_are_refused() {
        let bad = serde_json::json!({"path": 1, "file": "x"});
        assert!(serde_json::from_value::<ReviewIn>(bad).is_err());
        let bad = serde_json::json!({"request": "x", "changes": [{"do": "key_add", "path": 1, "save": true}]});
        assert!(serde_json::from_value::<EditIn>(bad).is_err());
    }

    /// Some clients show a model only the names and simple types of a tool's
    /// fields, so which frames is asked for in plain ones.
    #[test]
    fn frames_are_asked_for_plainly() {
        let frames = |v: serde_json::Value| {
            let look: LookIn = serde_json::from_value(v).unwrap();
            look.frames()
        };
        let spread = |count, from, to| Ok(Frames::Spread { count, from, to });
        let draft = serde_json::json!([{"do": "path_new"}]);
        for (ask, want) in [
            (serde_json::json!({}), Ok(Frames::Playhead)),
            (serde_json::json!({ "draft": draft }), spread(6, None, None)),
            (
                serde_json::json!({"ticks": [5.0, 9.0]}),
                Ok(Frames::At {
                    ticks: vec![5.0, 9.0],
                }),
            ),
            (serde_json::json!({"count": 4}), spread(4, None, None)),
            (
                serde_json::json!({"from": 5.0, "to": 9.0}),
                spread(6, Some(5.0), Some(9.0)),
            ),
        ] {
            assert_eq!(frames(ask), want);
        }
        assert!(frames(serde_json::json!({"ticks": [5.0], "count": 4})).is_err());
    }

    /// The camera has kinds; its text shows each, and each works.
    #[test]
    fn the_cameras_text_shows_every_kind() {
        let schema = serde_json::to_value(rmcp::schemars::schema_for!(LookIn)).unwrap();
        let text = schema["properties"]["camera"]["description"]
            .as_str()
            .unwrap();
        let shown: Vec<serde_json::Value> = (text.split('`'))
            .filter(|s| s.starts_with('{'))
            .map(|s| serde_json::from_str(s).unwrap())
            .collect();
        for v in &shown {
            assert!(
                serde_json::from_value::<CameraSpec>(v.clone()).is_ok(),
                "{v}"
            );
        }
        let kinds: Vec<_> = shown.iter().map(|v| v["kind"].as_str().unwrap()).collect();
        assert_eq!(kinds, ["current", "free", "path", "key", "shot", "player"]);
    }
}
