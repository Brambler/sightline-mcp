//! `sightline-mcp setup list | do <row> | undo`: puts this program into the
//! settings of the assistants on this PC, and takes it out again. Sightline
//! runs it from Settings > Add-ons (`docs/addons.md`, "Setup, version 1") and
//! draws the rows it answers with.
//!
//! Only the assistants' own commands change their settings (`claude mcp`,
//! `codex mcp`); nothing here writes into their files. The one entry touched
//! is the player's own `sightline`:
//! - A missing one is added by its "Set up" button.
//! - One that starts another program is replaced only by "Use this one". That
//!   button's row id carries a mark of the entry the player saw, so one that
//!   changed since is left alone.
//! - `undo` takes out only entries that start this program.
//!
//! What a button would change is looked at again right before it is changed.
//! The assistants' commands can't be told "only if it is still this one", so
//! a change made in the moment between the two isn't seen.
//!
//! Which settings: `CLAUDE_CONFIG_DIR` and `CODEX_HOME` where they are set,
//! else the assistants' usual folders. A folder named by a variable is shown in
//! the row and is part of the button's id, so a button never acts on another
//! folder than the one the player saw. Every place written to is noted in
//! `SIGHTLINE_ADDON_DATA\setup.json` first, so `undo` finds it when those
//! variables have changed.
//!
//! An entry that is about to be replaced is kept in that file until the new one
//! is there. It may hold a key, so it is never shown, and it goes back through
//! standard input: other programs can read a command line. Codex can't take an
//! entry that way, so there the player is told where the copy is.
//!
//! Codex finds its usual folder without `USERPROFILE`,
//! so tests must set `CODEX_HOME` or use a stand-in for it.

use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// The entry's name in every assistant.
const NAME: &str = "sightline";
const DATA_VAR: &str = "SIGHTLINE_ADDON_DATA";
const NOTES: &str = "setup.json";
const UNREAD: &str = "Its settings can't be read.";
const AWAY: &str = "Its folder can't be reached.";
/// `setup list` has 15 s in all. This is for everything one assistant's program
/// is asked at a time; starting up and [`END_TIME`] come on top.
const READ_TIME: Duration = Duration::from_secs(6);
/// `setup do` has 2 minutes for at most three changes and the reads between.
const WRITE_TIME: Duration = Duration::from_secs(25);
/// For looking whether a folder is there: it can be on a server that is off.
const REACH_TIME: Duration = Duration::from_secs(3);
/// For ending a program that didn't answer.
const END_TIME: Duration = Duration::from_secs(2);
/// More than this from an assistant's command isn't read.
const MAX_OUTPUT: u64 = 1024 * 1024;
/// Claude Code keeps its history in the same file as its settings.
const MAX_SETTINGS: u64 = 256 * 1024 * 1024;

/// Runs a setup command; `args` come after `setup`.
pub fn main(args: &[String]) -> ExitCode {
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let answer = Here::now().and_then(|here| {
        // Without the note nothing can say what is registered, so there is no
        // answer, and Sightline keeps the list it has.
        here.notes()?;
        let done = match args[..] {
            ["list"] => here.answer(None),
            ["do", row] => here.act(row),
            ["undo"] => here.undo(),
            _ => return Err("sightline-mcp setup list | do <row> | undo".into()),
        };
        // A failure too says how things stand: Sightline keeps `registered`
        // for the day it can't run this program any more.
        done.or_else(|e| {
            let mut v = here.answer(None)?;
            v["error"] = json!(e);
            Ok(v)
        })
    });
    let v = match answer {
        Ok(v) => v,
        // Nothing is known, so nothing that could be taken for an answer.
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::FAILURE;
        }
    };
    match writeln!(std::io::stdout(), "{v}") {
        Ok(()) => ExitCode::SUCCESS,
        Err(_) => ExitCode::FAILURE,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum App {
    Claude,
    Codex,
}

impl App {
    const ALL: [Self; 2] = [Self::Claude, Self::Codex];

    /// Also its row's id.
    fn id(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
        }
    }

    /// Claude's Chat tab reads another file that no command writes.
    fn label(self) -> &'static str {
        match self {
            Self::Claude => "Claude Code and Claude's Code tab",
            Self::Codex => "ChatGPT and Codex",
        }
    }

    /// The variable that moves its settings.
    fn var(self) -> &'static str {
        match self {
            Self::Claude => "CLAUDE_CONFIG_DIR",
            Self::Codex => "CODEX_HOME",
        }
    }
}

/// One assistant's settings: the folder its variable names, or its usual one.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
struct Place {
    app: App,
    folder: Option<PathBuf>,
}

impl Place {
    /// Where the assistant looks now.
    fn current(app: App) -> Self {
        Self {
            app,
            folder: var(app.var()),
        }
    }

    /// The id of the row, and so of its button: another one when the folder or
    /// the entry it would replace is another.
    fn button(&self, found: &Found) -> String {
        let old = match found {
            Found::Entry(e) if !e.good() => Some(e.raw.to_string()),
            _ => None,
        };
        if self.folder.is_none() && old.is_none() {
            return self.app.id().into();
        }
        // Compared only between two runs of the same program, moments apart.
        let mut h = DefaultHasher::new();
        (&self.folder, old).hash(&mut h);
        format!("{}-{:016x}", self.app.id(), h.finish())
    }

    /// Why nothing can be known about it, before looking inside.
    fn unreachable(&self) -> Option<String> {
        let folder = self.folder.as_deref()?;
        if !folder.is_absolute() {
            // Every program would take it from another folder.
            return Some(format!("{} isn't a full path.", self.app.var()));
        }
        (!folder.is_dir() && !deleted(folder)).then(|| AWAY.into())
    }
}

/// It isn't there and the folder it was in can be read: really gone, and not on
/// a drive that is unplugged.
fn deleted(folder: &Path) -> bool {
    for f in folder.ancestors() {
        match f.symlink_metadata() {
            Ok(_) => return f != folder && f.read_dir().is_ok(),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return false,
        }
    }
    false
}

#[derive(Default, Serialize, Deserialize)]
struct Notes {
    places: BTreeSet<Place>,
    /// Entries that were there before, until the new one is.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    kept: Vec<Kept>,
}

#[derive(Clone, Serialize, Deserialize)]
struct Kept {
    place: Place,
    entry: Value,
}

impl Notes {
    /// The newest one. There are more if a replacement failed, and somebody
    /// put another entry there since.
    fn kept(&self, place: &Place) -> Option<&Value> {
        let mut all = self.kept.iter().rev();
        all.find(|k| k.place == *place).map(|k| &k.entry)
    }

    fn drop_kept(&mut self, place: &Place) {
        self.kept.retain(|k| k.place != *place);
    }
}

/// The `sightline` entry in one place.
#[derive(Clone, Debug, PartialEq)]
enum Found {
    Nothing,
    Entry(Entry),
    /// It couldn't be read; why, for the player.
    Unknown(String),
}

#[derive(Clone, Debug, PartialEq)]
struct Entry {
    raw: Value,
    /// The program it starts; none for a server on the web.
    command: Option<String>,
    /// It starts this program.
    ours: bool,
    /// With nothing added: this program takes no arguments.
    plain: bool,
    enabled: bool,
}

impl Entry {
    /// `raw` is the entry, `t` the part of it that says what to start.
    fn new(raw: &Value, t: &Value, enabled: bool, exe: &Path) -> Self {
        let command = t["command"].as_str().map(str::to_owned);
        let empty = |v: &Value| match v {
            Value::Null => true,
            Value::Array(a) => a.is_empty(),
            Value::Object(o) => o.is_empty(),
            _ => false,
        };
        Self {
            raw: raw.clone(),
            ours: (command.as_deref()).is_some_and(|c| same_file(Path::new(c), exe)),
            plain: empty(&t["args"]) && empty(&t["env"]),
            command,
            enabled,
        }
    }

    fn good(&self) -> bool {
        self.ours && self.plain
    }
}

/// The same file, however its path is written.
fn same_file(a: &Path, b: &Path) -> bool {
    let key = |p: &Path| {
        let p = std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
        let s = p.to_string_lossy().replace('/', "\\");
        s.strip_prefix(r"\\?\").unwrap_or(&s).to_lowercase()
    };
    a.is_absolute() && key(a) == key(b)
}

/// This program, and where it may keep its notes.
struct Here {
    exe: PathBuf,
    data: PathBuf,
}

fn var(name: &str) -> Option<PathBuf> {
    std::env::var_os(name)
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

impl Here {
    fn now() -> Result<Self, String> {
        let exe =
            std::env::current_exe().map_err(|_| "Windows didn't say where this program is.")?;
        let data = var(DATA_VAR)
            .filter(|d| d.is_dir())
            .ok_or("Set this up in Sightline, under Settings > Add-ons.")?;
        Ok(Self { exe, data })
    }

    // ----- Notes -----

    fn notes(&self) -> Result<Notes, String> {
        match std::fs::read(self.data.join(NOTES)) {
            Ok(b) => serde_json::from_slice(&b)
                .map_err(|_| "The note of what was set up can't be read.".to_string()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Notes::default()),
            Err(_) => Err("The note of what was set up can't be read.".into()),
        }
    }

    fn save(&self, notes: &Notes) -> Result<(), String> {
        let (to, part) = (self.data.join(NOTES), self.data.join("setup.json.part"));
        let done = if notes.places.is_empty() && notes.kept.is_empty() {
            match std::fs::remove_file(&to) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
                _ => Ok(()),
            }
        } else {
            let text = serde_json::to_vec(notes).map_err(|e| e.to_string())?;
            std::fs::write(&part, text).and_then(|()| std::fs::rename(&part, &to))
        };
        done.map_err(|e| {
            format!(
                "The note of what was set up couldn't be saved ({}).",
                e.kind()
            )
        })
    }

    /// The new entry is there; or, with `only`, that old one is again.
    fn forget_kept(&self, place: &Place, only: Option<&Value>) -> Result<(), String> {
        let mut notes = self.notes()?;
        let before = notes.kept.len();
        (notes.kept).retain(|k| k.place != *place || only.is_some_and(|o| *o != k.entry));
        if notes.kept.len() < before {
            self.save(&notes)?;
        }
        Ok(())
    }

    /// Every place an entry of ours can be: noted ones, and the ones the
    /// assistants use now.
    fn places(notes: &Notes) -> BTreeSet<Place> {
        let mut all = notes.places.clone();
        all.extend(App::ALL.map(Place::current));
        all
    }

    // ----- Reading -----

    fn find(&self, place: &Place) -> Found {
        if place.folder.is_some() {
            let (send, got) = mpsc::channel();
            let p = place.clone();
            std::thread::spawn(move || send.send(p.unreachable()));
            match got.recv_timeout(REACH_TIME) {
                Ok(None) => {}
                Ok(Some(why)) => return Found::Unknown(why),
                Err(_) => return Found::Unknown(AWAY.into()),
            }
        }
        match place.app {
            App::Claude => self.find_claude(place),
            App::Codex => self.find_codex(place),
        }
    }

    /// The player's own servers are `mcpServers` in `.claude.json`
    /// (<https://code.claude.com/docs/en/mcp>), beside its settings folder, or
    /// in it when `CLAUDE_CONFIG_DIR` names that. An older `.config.json` in the
    /// settings folder goes first if it isn't empty (Claude Code 2.1.355 says so
    /// where it explains moving servers). Read as a file, because
    /// `claude mcp get` has no JSON and may start the program it names.
    fn find_claude(&self, place: &Place) -> Found {
        let unknown = |why: &str| Found::Unknown(why.into());
        if var("SELF_HOSTED_RUNNER_HOST_CONFIG_DIR").is_some() {
            return unknown("It uses the settings of a self-hosted runner.");
        }
        let (dir, beside) = match (&place.folder, var("USERPROFILE")) {
            (Some(f), _) => (f.clone(), f.clone()),
            (None, Some(home)) => (home.join(".claude"), home),
            (None, None) => return unknown(UNREAD),
        };
        let entry = |all: &Value| match all.get("mcpServers").and_then(|s| s.get(NAME)) {
            None | Some(Value::Null) => Found::Nothing,
            Some(e) => Found::Entry(Entry::new(e, e, true, &self.exe)),
        };
        match settings(&dir.join(".config.json")) {
            // Whether that counts as empty isn't said anywhere, so nobody can
            // say which file it goes by.
            Ok(Settings::Json(v)) if v == json!({}) => {
                return unknown("It has an older settings file, .config.json, with nothing in it.");
            }
            Ok(Settings::Json(v)) => return entry(&v),
            Ok(Settings::Missing | Settings::Empty) => {}
            Err(()) => return unknown(UNREAD),
        }
        match settings(&beside.join(".claude.json")) {
            Ok(Settings::Missing) => Found::Nothing,
            Ok(Settings::Json(v)) => entry(&v),
            Ok(Settings::Empty) | Err(()) => unknown(UNREAD),
        }
    }

    fn find_codex(&self, place: &Place) -> Found {
        // It refuses a folder that isn't there.
        if place.folder.as_ref().is_some_and(|f| !f.is_dir()) {
            return Found::Nothing;
        }
        let Some(codex) = program(App::Codex) else {
            return self.codex_text(place);
        };
        let unknown = || Found::Unknown(UNREAD.into());
        let entry = |v: &Value| {
            let on = v["enabled"].as_bool().unwrap_or(true);
            Found::Entry(Entry::new(v, &v["transport"], on, &self.exe))
        };
        let until = Instant::now() + READ_TIME;
        let Ok(got) = self.run(&codex, place, &["mcp", "get", NAME, "--json"], None, until) else {
            return unknown();
        };
        if got.ok {
            return serde_json::from_slice(&got.out).map_or_else(|_| unknown(), |v| entry(&v));
        }
        if got.err.contains("No MCP server named") {
            return Found::Nothing;
        }
        // Another wording, or settings it can't read: its whole list tells.
        match self.run(&codex, place, &["mcp", "list", "--json"], None, until) {
            Ok(all) if all.ok => match serde_json::from_slice::<Vec<Value>>(&all.out) {
                Ok(l) => l
                    .iter()
                    .find(|v| v["name"] == NAME)
                    .map_or(Found::Nothing, entry),
                Err(_) => unknown(),
            },
            _ => unknown(),
        }
    }

    /// Without its program nothing can be changed, but the player should
    /// know that something of ours is still there.
    fn codex_text(&self, place: &Place) -> Found {
        let folder = (place.folder.clone()).or_else(|| Some(var("USERPROFILE")?.join(".codex")));
        let Some(folder) = folder else {
            return Found::Unknown(UNREAD.into());
        };
        match std::fs::read_to_string(folder.join("config.toml")) {
            Ok(t) if names_us(&t) => Found::Unknown(
                "It has an entry called sightline, but its program wasn't found.".into(),
            ),
            Ok(_) => Found::Nothing,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Found::Nothing,
            Err(_) => Found::Unknown(UNREAD.into()),
        }
    }

    // ----- Rows -----

    /// How things stand now. `done`: the assistant that was just set up.
    fn answer(&self, done: Option<App>) -> Result<Value, String> {
        let mut rows = Vec::new();
        let mut registered = Vec::new();
        let notes = self.notes()?;
        // Side by side, for the time `setup list` has.
        let all: Vec<(Place, Found)> = std::thread::scope(|s| {
            let asked: Vec<_> = (Self::places(&notes).into_iter())
                .map(|p| (p.clone(), s.spawn(move || self.find(&p))))
                .collect();
            let gone = |_| Found::Unknown(UNREAD.into());
            (asked.into_iter())
                .map(|(p, f)| (p, f.join().unwrap_or_else(gone)))
                .collect()
        });
        for (place, found) in all {
            let ours = match &found {
                Found::Nothing => false,
                Found::Entry(e) => e.ours,
                // It was put there, and nothing says that it is gone.
                Found::Unknown(_) => notes.places.contains(&place),
            };
            if ours {
                registered.push(json!({
                    "app": place.app.label(),
                    "what": match &place.folder {
                        None => format!("an entry called {NAME}"),
                        Some(f) => format!("an entry called {NAME}, in {}", f.display()),
                    },
                }));
            }
            if place == Place::current(place.app) {
                let kept = notes.kept(&place).is_some().then(|| self.data.join(NOTES));
                rows.extend(row(
                    &place,
                    &found,
                    done == Some(place.app),
                    kept.as_deref(),
                ));
            }
        }
        if rows.is_empty() {
            rows.push(json!({
                "id": "none", "label": "No assistant found", "state": "waiting",
                "detail": "Install Claude Code or ChatGPT, open it once, then come back.",
            }));
        }
        Ok(json!({ "format": "sightline-setup", "rows": rows, "registered": registered }))
    }

    // ----- Changing -----

    fn act(&self, id: &str) -> Result<Value, String> {
        let app = App::ALL
            .into_iter()
            .find(|a| id == a.id() || id.starts_with(&format!("{}-", a.id())))
            .ok_or("That button isn't there any more.")?;
        let place = Place::current(app);
        let found = self.find(&place);
        if let Found::Unknown(why) = &found {
            return Err(format!("{}: {why}", app.label()));
        }
        let good = matches!(&found, Found::Entry(e) if e.good());
        // Set up already, or not what the player saw: the rows say how it is.
        if good || id != place.button(&found) {
            return self.answer(None);
        }
        let program = program(app).ok_or_else(|| format!("{} wasn't found.", app.label()))?;
        // Noted first, so an entry is never there without a note, and never
        // taken out without a copy.
        let mut notes = self.notes()?;
        notes.places.insert(place.clone());
        if let Found::Entry(e) = &found
            && notes.kept(&place) != Some(&e.raw)
        {
            notes.kept.push(Kept {
                place: place.clone(),
                entry: e.raw.clone(),
            });
        }
        self.save(&notes)?;
        if self.find(&place) != found {
            if let Found::Entry(e) = &found {
                self.forget_kept(&place, Some(&e.raw))?;
            }
            return self.answer(None);
        }
        // Codex's `add` puts it in place of one that has the name; Claude
        // Code's refuses.
        let added = match (app, &found) {
            (App::Claude, Found::Entry(_)) => self
                .remove(&program, &place)
                .and_then(|()| self.add(&program, &place)),
            _ => self.add(&program, &place),
        };
        let done = match (added, notes.kept(&place)) {
            (Err(why), Some(old)) => match self.put_back(&program, &place, old) {
                Back::There => Err(format!("{why} The old entry is there as before.")),
                Back::New => Ok(()),
                Back::Nearly => Err(format!(
                    "{why} The old entry is back, but perhaps not with every setting. This add-on's {NOTES} has a copy."
                )),
                Back::No => Err(format!(
                    "{why} The old entry is gone. This add-on's {NOTES} has a copy."
                )),
                Back::Unknown => Err(format!(
                    "{why} Whether the old entry is still there can't be told now. This add-on's {NOTES} has a copy."
                )),
            },
            (added, _) => added,
        };
        done.map_err(|e| format!("{} couldn't be set up: {e}", app.label()))?;
        self.forget_kept(&place, None)?;
        self.answer(Some(app))
    }

    /// Adds the entry. Whether it is there counts, not what the command said:
    /// one that failed or was ended may have done it all the same.
    fn add(&self, program: &Path, place: &Place) -> Result<(), String> {
        let exe = self
            .exe
            .to_str()
            .ok_or("this program's path can't be written there")?;
        let args: &[&str] = match place.app {
            App::Claude => &[
                "mcp",
                "add",
                "--transport",
                "stdio",
                "--scope",
                "user",
                NAME,
                "--",
                exe,
            ],
            App::Codex => &["mcp", "add", NAME, "--", exe],
        };
        let said = self.run(program, place, args, None, Instant::now() + WRITE_TIME);
        match self.find(place) {
            Found::Entry(e) if e.good() => Ok(()),
            Found::Unknown(why) => Err(why),
            _ => Err(said.map_or_else(|e| e, |s| s.why())),
        }
    }

    /// After a replacement that failed: is the old entry there, and if nothing
    /// is, can it be put back?
    fn put_back(&self, program: &Path, place: &Place, old: &Value) -> Back {
        let mut now = self.find(place);
        if now == Found::Nothing && place.app == App::Claude {
            let args = ["mcp", "add-json", "--scope", "user", NAME, "-"];
            let _ = self.run(
                program,
                place,
                &args,
                Some(old.to_string()),
                Instant::now() + WRITE_TIME,
            );
            now = self.find(place);
        }
        match now {
            // If the copy can't be dropped, it is only there for longer.
            Found::Entry(e) if e.raw == *old => {
                let _ = self.forget_kept(place, Some(old));
                Back::There
            }
            Found::Entry(e) if e.good() => Back::New,
            // Claude Code may have added a field or left one out.
            Found::Entry(e) if same_start(place.app, &e.raw, old) => Back::Nearly,
            Found::Unknown(_) => Back::Unknown,
            _ => Back::No,
        }
    }

    fn remove(&self, program: &Path, place: &Place) -> Result<(), String> {
        let args: &[&str] = match place.app {
            App::Claude => &["mcp", "remove", "--scope", "user", NAME],
            App::Codex => &["mcp", "remove", NAME],
        };
        let said = self.run(program, place, args, None, Instant::now() + WRITE_TIME);
        match self.find(place) {
            Found::Nothing => Ok(()),
            Found::Unknown(why) => Err(why),
            Found::Entry(_) => Err(said.map_or_else(|e| e, |s| s.why())),
        }
    }

    fn undo(&self) -> Result<Value, String> {
        let mut notes = self.notes()?;
        let mut left = Vec::new();
        for place in Self::places(&notes) {
            let program = || program(place.app).ok_or_else(|| "its program wasn't found.".into());
            let only_copy = || Err(format!("the entry it had before is only in {NOTES} now."));
            let nearly = || {
                Err(format!(
                    "the entry it had before is back, but perhaps not with every setting. {NOTES} has a copy."
                ))
            };
            let found = self.find(&place);
            // The new one was in place, so nothing waits to go back.
            let replaced = matches!(&found, Found::Entry(e) if e.ours);
            let kept = notes.kept(&place);
            let gone: Result<(), String> = match (found, kept) {
                // Nothing was ever put there.
                (Found::Unknown(_), None) if !notes.places.contains(&place) => Ok(()),
                (Found::Unknown(why), _) => Err(why),
                (Found::Entry(e), _) if e.ours => program().and_then(|p| self.remove(&p, &place)),
                (Found::Entry(e), Some(old)) if e.raw != *old => {
                    if same_start(place.app, &e.raw, old) {
                        nearly()
                    } else {
                        only_copy()
                    }
                }
                (Found::Entry(_), _) | (Found::Nothing, None) => Ok(()),
                // A replacement that was cut off after the old entry was gone.
                // One that started this program too, with other options, isn't
                // wanted back.
                (Found::Nothing, Some(old)) if self.starts_us(place.app, old) => Ok(()),
                (Found::Nothing, Some(old)) => program()
                    .map(|p| self.put_back(&p, &place, old))
                    .and_then(|b| match b {
                        Back::There => Ok(()),
                        Back::Nearly => nearly(),
                        _ => only_copy(),
                    }),
            };
            let gone = gone.and_then(|()| {
                if replaced {
                    notes.drop_kept(&place);
                } else if let Some(at) = notes.kept.iter().rposition(|k| k.place == place) {
                    notes.kept.remove(at);
                }
                match notes.kept(&place) {
                    // Of a replacement before that one.
                    Some(_) => Err(format!("an entry it had before is only in {NOTES} now.")),
                    None => Ok(()),
                }
            });
            match gone {
                Ok(()) => {
                    notes.places.remove(&place);
                }
                Err(why) => left.push(format!("{}: {why}", place.app.label())),
            }
        }
        self.save(&notes)?;
        let mut answer = self.answer(None)?;
        if !left.is_empty() {
            answer["error"] = json!(format!("Not everything was taken out. {}", left.join(" ")));
        }
        Ok(answer)
    }

    fn starts_us(&self, app: App, raw: &Value) -> bool {
        Entry::new(raw, starts(app, raw), true, &self.exe).ours
    }

    // ----- An assistant's own command -----

    fn run(
        &self,
        program: &Path,
        place: &Place,
        args: &[&str],
        input: Option<String>,
        until: Instant,
    ) -> Result<Said, String> {
        let mut c = quiet(program);
        // An empty folder of our own: no project's settings, and nothing
        // Claude Code trusts, so it doesn't start servers to check them.
        c.args(args)
            .current_dir(&self.data)
            .env_remove(DATA_VAR)
            .env_remove("SIGHTLINE_ADDON_CACHE")
            .stdin(if input.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        match &place.folder {
            Some(f) => c.env(place.app.var(), f),
            None => c.env_remove(place.app.var()),
        };
        let mut child = c.spawn().map_err(|_| "its program couldn't be started.")?;
        if let (Some(text), Some(mut pipe)) = (input, child.stdin.take()) {
            // Smaller than a pipe holds, or it is written while it is read.
            std::thread::spawn(move || pipe.write_all(text.as_bytes()));
        }
        // The threads aren't joined: something it started may keep a pipe
        // open after it has ended.
        let (send, got) = mpsc::channel();
        let read = |pipe: Option<Box<dyn Read + Send>>, first: bool| {
            let send = send.clone();
            std::thread::spawn(move || {
                let mut b = Vec::new();
                if let Some(p) = pipe {
                    let _ = p.take(MAX_OUTPUT).read_to_end(&mut b);
                }
                let _ = send.send((first, b));
            });
        };
        read(child.stdout.take().map(|p| Box::new(p) as _), true);
        read(child.stderr.take().map(|p| Box::new(p) as _), false);
        let (mut out, mut err) = (Vec::new(), Vec::new());
        for _ in 0..2 {
            match got.recv_timeout(until.saturating_duration_since(Instant::now())) {
                Ok((true, b)) => out = b,
                Ok((false, b)) => err = b,
                Err(_) => break,
            }
        }
        loop {
            match child.try_wait() {
                Ok(Some(status)) => {
                    return Ok(Said {
                        ok: status.success(),
                        out,
                        err: String::from_utf8_lossy(&err).into_owned(),
                    });
                }
                _ if Instant::now() >= until => {
                    end(&mut child);
                    return Err("it didn't answer in time.".into());
                }
                _ => std::thread::sleep(Duration::from_millis(10)),
            }
        }
    }
}

/// What became of an entry that was to be replaced.
enum Back {
    There,
    /// The new one is there after all.
    New,
    /// It is there, but not exactly as it was.
    Nearly,
    No,
    Unknown,
}

enum Settings {
    Missing,
    Empty,
    Json(Value),
}

/// Reads a settings file; more than once if it was just being written.
fn settings(file: &Path) -> Result<Settings, ()> {
    let mut last = Err(());
    for wait in [0, 150, 400] {
        std::thread::sleep(Duration::from_millis(wait));
        let mut text = Vec::new();
        last = match std::fs::File::open(file) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Settings::Missing),
            Err(_) => Err(()),
            Ok(f) => match f.take(MAX_SETTINGS).read_to_end(&mut text) {
                Ok(0) => Ok(Settings::Empty),
                Ok(_) => match serde_json::from_slice(&text) {
                    Ok(v) => return Ok(Settings::Json(v)),
                    Err(_) => Err(()),
                },
                Err(_) => Err(()),
            },
        };
    }
    last
}

/// What an assistant's command answered.
struct Said {
    ok: bool,
    out: Vec<u8>,
    err: String,
}

impl Said {
    /// Its last words, for the player.
    fn why(&self) -> String {
        let out = String::from_utf8_lossy(&self.out);
        let line = (self.err.lines().chain(out.lines()))
            .map(str::trim)
            .find(|l| !l.is_empty() && !l.starts_with("WARNING"));
        match line {
            Some(l) if !self.ok => format!("it said \"{}\".", crate::text::clean(l, 120)),
            _ => "its settings aren't as they should be now.".into(),
        }
    }
}

/// `kept`: the file with the entry that was there before, if a replacement was
/// cut off.
fn row(place: &Place, found: &Found, done: bool, kept: Option<&Path>) -> Option<Value> {
    let app = place.app;
    let can = program(app).is_some();
    let (state, detail, action) = match found {
        Found::Unknown(why) => ("problem", why.clone(), None),
        Found::Entry(e) if e.good() && !e.enabled => (
            "todo",
            "Set up, but switched off in its own settings".into(),
            None,
        ),
        Found::Entry(e) if e.good() && done => {
            ("ok", "Set up. Close it and open it again.".into(), None)
        }
        Found::Entry(e) if e.good() => ("ok", "Set up".into(), None),
        Found::Entry(e) => {
            let name = e.command.as_deref().map(|c| Path::new(c).file_name());
            let detail = if e.ours {
                "Set up with other options"
            } else if name
                .flatten()
                .is_some_and(|n| n.eq_ignore_ascii_case("sightline-mcp.exe"))
            {
                "Uses an older copy"
            } else {
                "Something else there is called sightline"
            };
            // What the button would replace. Only its program: arguments and
            // options can hold a key.
            let which = e.command.as_ref().filter(|_| !e.ours);
            let room = if place.folder.is_some() { 70 } else { 140 };
            let detail = which.map_or(detail.into(), |c| format!("{detail}: {}", short(c, room)));
            ("todo", detail, can.then_some("Use this one"))
        }
        Found::Nothing => match kept {
            Some(f) => {
                let f = short(&f.to_string_lossy(), 90);
                let detail = format!("Not set up. The entry it had before is in {f}");
                ("problem", detail, can.then_some("Set up"))
            }
            None if can => ("todo", "Not set up".into(), Some("Set up")),
            None if app_is_here(app) => {
                let open = match app {
                    App::Claude => "Open Claude's Code tab once, then come back",
                    App::Codex => "Open ChatGPT once, then come back",
                };
                ("waiting", open.into(), None)
            }
            None => return None,
        },
    };
    // Its usual folder goes without saying.
    let detail = match &place.folder {
        Some(f) => {
            let dot = if detail.ends_with('.') { "" } else { "." };
            format!(
                "{detail}{dot} Settings: {}",
                short(&f.to_string_lossy(), 70)
            )
        }
        None => detail,
    };
    Some(json!({
        "id": place.button(found), "label": app.label(), "state": state, "detail": detail,
        "action": action,
    }))
}

/// Its beginning and its end: Sightline cuts a long line off at the end.
fn short(text: &str, max: usize) -> String {
    let n = text.chars().count();
    if n <= max {
        return text.into();
    }
    let start: String = text.chars().take(max / 3).collect();
    let end: String = text.chars().skip(n - (max - max / 3 - 1)).collect();
    format!("{start}…{end}")
}

/// Codex's settings mention our entry, in one of the ways TOML has for that:
/// `[mcp_servers.sightline]`, `[mcp_servers."sightline"]`, or a line
/// `sightline = { … }`. A project's folder of that name isn't meant.
fn names_us(toml: &str) -> bool {
    toml.lines().map(str::trim_start).any(|l| {
        l.trim_start_matches(['"', '\'']).starts_with(NAME)
            || l.contains("mcp_servers") && l.contains(NAME)
    })
}

/// The part of an entry that says what to start.
fn starts(app: App, raw: &Value) -> &Value {
    match app {
        App::Claude => raw,
        App::Codex => &raw["transport"],
    }
}

/// Both start the same thing, whatever else is in them.
fn same_start(app: App, a: &Value, b: &Value) -> bool {
    let (a, b) = (starts(app, a), starts(app, b));
    let empty = |v: &Value| match v {
        Value::Array(a) => a.is_empty(),
        Value::Object(o) => o.is_empty(),
        v => v.is_null(),
    };
    ["command", "args", "env", "url", "headers"]
        .iter()
        .all(|k| a[*k] == b[*k] || empty(&a[*k]) && empty(&b[*k]))
}

// ----- Finding the assistants -----

/// The assistant's own command-line program: the one the player's terminal
/// would start, else a usual place, else the desktop app's own copy.
fn program(app: App) -> Option<PathBuf> {
    let file = format!("{}.exe", app.id());
    let on_path = |file: &str| {
        let dirs = std::env::var_os("PATH")?;
        std::env::split_paths(&dirs)
            // Aliases there can open a desktop app instead.
            .filter(|d| d.is_absolute() && !d.ends_with(r"Microsoft\WindowsApps"))
            .map(|d| d.join(file))
            .find(|p| p.is_file())
    };
    let usual = match app {
        App::Claude => var("USERPROFILE").map(|h| h.join(r".local\bin")),
        App::Codex => var("LOCALAPPDATA").map(|l| l.join(r"Programs\OpenAI\Codex\bin")),
    };
    on_path(&file)
        .or_else(|| usual.map(|d| d.join(&file)).filter(|p| p.is_file()))
        .or_else(|| of_the_desktop_app(app, &file))
        // npm's.
        .or_else(|| on_path(&format!("{}.cmd", app.id())))
}

/// The newest copy the desktop app keeps for itself:
/// `Claude\claude-code\<version>\<id>\claude.exe`,
/// `OpenAI\Codex\bin\<id>\codex.exe`. Windows may keep an app's files in its
/// package's folder instead.
fn of_the_desktop_app(app: App, file: &str) -> Option<PathBuf> {
    let (base, part, inside) = match app {
        App::Claude => (var("APPDATA"), r"Claude\claude-code", "Roaming"),
        App::Codex => (var("LOCALAPPDATA"), r"OpenAI\Codex\bin", "Local"),
    };
    let packaged = packages(app).map(|p| p.join("LocalCache").join(inside));
    let mut found: Vec<(Vec<u64>, std::time::SystemTime, PathBuf)> = Vec::new();
    for root in base.into_iter().chain(packaged).map(|b| b.join(part)) {
        for one in folders(&root, "") {
            let version = one.file_name().map(numbers).unwrap_or_default();
            for dir in folders(&one, "").chain([one.clone()]) {
                let p = dir.join(file);
                if let Ok(m) = p.metadata().and_then(|m| m.modified()) {
                    found.push((version.clone(), m, p));
                }
            }
        }
    }
    // Codex's folders have no version, only an id.
    match app {
        App::Claude => found.into_iter().max(),
        App::Codex => found.into_iter().max_by_key(|f| f.1),
    }
    .map(|f| f.2)
}

fn app_is_here(app: App) -> bool {
    packages(app).next().is_some()
}

fn packages(app: App) -> impl Iterator<Item = PathBuf> {
    let start = match app {
        App::Claude => "Claude_",
        App::Codex => "OpenAI.Codex_",
    };
    let all = var("LOCALAPPDATA").map(|l| l.join("Packages"));
    all.into_iter().flat_map(move |p| folders(&p, start))
}

/// The folders in it whose names begin with `start`.
fn folders(of: &Path, start: &'static str) -> impl Iterator<Item = PathBuf> + use<> {
    let all = std::fs::read_dir(of).ok().into_iter().flatten().flatten();
    all.filter(move |e| e.file_name().to_string_lossy().starts_with(start))
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .take(256)
}

/// `2.1.355` as numbers.
fn numbers(name: &OsStr) -> Vec<u64> {
    let name = name.to_string_lossy();
    name.split('.').map_while(|n| n.parse().ok()).collect()
}

// ----- Programs -----

/// A command that opens no console window.
fn quiet(program: &Path) -> Command {
    #[allow(unused_mut)]
    let mut c = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        c.creation_flags(CREATE_NO_WINDOW);
    }
    c
}

/// End a program and what it started.
fn end(child: &mut std::process::Child) {
    if let Some(root) = var("SystemRoot") {
        let all = quiet(&root.join(r"System32\taskkill.exe"))
            .args(["/T", "/F", "/PID", &child.id().to_string()])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        if let Ok(mut all) = all {
            let until = Instant::now() + END_TIME;
            while matches!(all.try_wait(), Ok(None)) {
                if Instant::now() >= until {
                    let _ = all.kill();
                    break;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        }
    }
    let _ = child.kill();
    let _ = child.wait();
}
