//! `sightline-mcp setup …`, run as Sightline runs it, against stand-ins for
//! `claude` and `codex` (`examples/stand_in.rs`).
//!
//! **Never the real ones.** The environment is made from nothing: every folder
//! an assistant could be found in, and every settings folder, lies in the
//! test's own scratch folder. The real Codex ignores `USERPROFILE` and would
//! change the settings of whoever runs the tests, so `CODEX_HOME` and
//! `CLAUDE_CONFIG_DIR` are set too, except where a test is about the usual
//! folders; those check first that only a stand-in can be found.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

struct Pc {
    root: PathBuf,
    mode: &'static str,
    /// `CODEX_HOME` and `CLAUDE_CONFIG_DIR` are set.
    moved: bool,
}

impl Pc {
    fn new() -> Self {
        static N: AtomicU32 = AtomicU32::new(0);
        let n = N.fetch_add(1, Ordering::Relaxed);
        let root =
            std::env::temp_dir().join(format!("sightline-setup-test-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for d in [
            "home", "roaming", "local", "data", "bin", "addon", "cx", "cl",
        ] {
            std::fs::create_dir_all(root.join(d)).unwrap();
        }
        std::fs::copy(
            env!("CARGO_BIN_EXE_sightline-mcp"),
            root.join("addon/sightline-mcp.exe"),
        )
        .unwrap();
        Self {
            root,
            mode: "",
            moved: true,
        }
    }

    fn with(apps: &[&str]) -> Self {
        let pc = Self::new();
        for a in apps {
            pc.install(a, &pc.root.join("bin"));
        }
        pc
    }

    /// Puts a stand-in there.
    fn install(&self, app: &str, dir: &Path) {
        std::fs::create_dir_all(dir).unwrap();
        let built = Path::new(env!("CARGO_BIN_EXE_sightline-mcp")).with_file_name("examples");
        std::fs::copy(built.join("stand_in.exe"), dir.join(format!("{app}.exe"))).unwrap();
    }

    fn exe(&self) -> PathBuf {
        self.root.join("addon").join("sightline-mcp.exe")
    }

    fn command(&self) -> Command {
        let mut c = Command::new(self.exe());
        c.env_clear()
            .env("SystemRoot", std::env::var_os("SystemRoot").unwrap())
            .env("TEMP", &self.root)
            .env("TMP", &self.root)
            .env("PATH", self.root.join("bin"))
            .env("USERPROFILE", self.root.join("home"))
            .env("APPDATA", self.root.join("roaming"))
            .env("LOCALAPPDATA", self.root.join("local"))
            .env("SIGHTLINE_ADDON_DATA", self.root.join("data"))
            .env("SIGHTLINE_ADDON_CACHE", self.root.join("cache"))
            .env("STAND_IN", self.mode)
            .current_dir(self.root.join("data"))
            .stdin(Stdio::null());
        if self.moved {
            c.env("CODEX_HOME", self.root.join("cx"))
                .env("CLAUDE_CONFIG_DIR", self.root.join("cl"));
        }
        c
    }

    /// Presses the row's button as it is now.
    fn press(&self, app: &str) -> Value {
        let button = id(&self.setup(&["list"]), app).to_owned();
        self.setup(&["do", &button])
    }

    /// No answer: Sightline keeps what it was told last.
    fn silent(&self, args: &[&str]) {
        let out = self.command().arg("setup").args(args).output().unwrap();
        assert!(!out.status.success() && out.stdout.is_empty(), "{args:?}");
    }

    fn notes(&self) -> String {
        std::fs::read_to_string(self.root.join("data/setup.json")).unwrap_or_default()
    }

    /// From here on the usual folders are used. The real Codex would take its
    /// user's own, so only stand-ins may be there to be found.
    fn unmove(&mut self) {
        let built = Path::new(env!("CARGO_BIN_EXE_sightline-mcp")).with_file_name("examples");
        let real = std::fs::read(built.join("stand_in.exe")).unwrap();
        let mut dirs = vec![self.root.clone()];
        while let Some(d) = dirs.pop() {
            for e in std::fs::read_dir(d).unwrap().map(|e| e.unwrap().path()) {
                let name = e.file_stem().unwrap().to_string_lossy().into_owned();
                if e.is_dir() {
                    dirs.push(e);
                } else if ["claude", "codex"].contains(&name.as_str()) {
                    assert!(std::fs::read(&e).unwrap() == real, "{e:?} is no stand-in");
                }
            }
        }
        let c = self.command();
        for (k, v) in c.get_envs() {
            let own = ["SystemRoot", "STAND_IN"].iter().any(|n| k == *n);
            assert!(
                own || Path::new(v.unwrap()).starts_with(&self.root),
                "{k:?}"
            );
        }
        self.moved = false;
    }

    fn setup(&self, args: &[&str]) -> Value {
        let out = self.command().arg("setup").args(args).output().unwrap();
        assert!(out.status.success());
        let v: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(v["format"], "sightline-setup");
        v
    }

    fn file(&self, app: &str) -> PathBuf {
        match (app, self.moved) {
            ("codex", true) => self.root.join("cx/config.json"),
            ("codex", false) => self.root.join("home/.codex/config.json"),
            (_, true) => self.root.join("cl/.claude.json"),
            (_, false) => self.root.join("home/.claude.json"),
        }
    }

    /// The settings as an assistant would have them.
    fn write(&self, app: &str, entry: &Value) {
        let f = self.file(app);
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        let all = json!({ "theme": "dark", "mcpServers": { "other": { "command": "x" }, "sightline": entry } });
        std::fs::write(f, all.to_string()).unwrap();
    }

    fn entry(&self, app: &str) -> Value {
        let all: Value = serde_json::from_slice(&std::fs::read(self.file(app)).unwrap()).unwrap();
        all["mcpServers"]["sightline"].clone()
    }

    fn calls(&self) -> Vec<Value> {
        let text = std::fs::read_to_string(self.root.join("home/calls.jsonl")).unwrap_or_default();
        text.lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect()
    }

    fn changes(&self) -> usize {
        let reads = [json!("get"), json!("list")];
        self.calls()
            .iter()
            .filter(|c| !reads.contains(&c["args"][1]))
            .count()
    }
}

impl Drop for Pc {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn row<'a>(v: &'a Value, app: &str) -> &'a Value {
    let rows = v["rows"].as_array().unwrap();
    rows.iter()
        .find(|r| r["id"].as_str().unwrap().starts_with(app))
        .unwrap_or_else(|| panic!("no {app} row in {v}"))
}

fn id<'a>(v: &'a Value, app: &str) -> &'a str {
    row(v, app)["id"].as_str().unwrap()
}

/// Its detail, without the folder that is named after it.
fn says<'a>(v: &'a Value, app: &str) -> &'a str {
    let d = row(v, app)["detail"].as_str().unwrap();
    d.split_once(" Settings: ").map_or(d, |(d, _)| d)
}

fn older() -> Value {
    json!({ "type": "stdio", "command": r"C:\old\sightline-mcp.exe", "args": ["a"], "env": { "KEY": "secret" } })
}

#[test]
fn both_are_set_up_and_taken_out_again() {
    let pc = Pc::with(&["claude", "codex"]);
    let v = pc.setup(&["list"]);
    for app in ["claude", "codex"] {
        let r = row(&v, app);
        assert_eq!(
            (&r["state"], &r["action"]),
            (&json!("todo"), &json!("Set up"))
        );
    }
    assert_eq!((v["registered"].clone(), pc.changes()), (json!([]), 0));
    for app in ["claude", "codex"] {
        let button = id(&v, app);
        let v = pc.setup(&["do", button]);
        assert_eq!(v["error"], Value::Null);
        assert_eq!(says(&v, app), "Set up. Close it and open it again.");
        assert_eq!(pc.entry(app)["command"], json!(pc.exe()));
        // Asked twice: nothing more happens.
        let before = pc.changes();
        assert_eq!(says(&pc.setup(&["do", button]), app), "Set up.");
        assert_eq!(pc.changes(), before);
    }
    let v = pc.setup(&["list"]);
    assert_eq!(v["registered"].as_array().unwrap().len(), 2);
    assert!(row(&v, "codex")["action"].is_null());
    let v = pc.setup(&["undo"]);
    assert_eq!((&v["error"], &v["registered"]), (&Value::Null, &json!([])));
    assert_eq!(
        (pc.entry("claude"), pc.entry("codex")),
        (Value::Null, Value::Null)
    );
    assert_eq!(pc.notes(), "", "nothing is left behind");
    let n = pc.changes();
    assert_eq!(pc.setup(&["undo"])["error"], Value::Null);
    assert_eq!(pc.changes(), n);
    // Never from a project's folder, which has settings of its own.
    let data = std::fs::canonicalize(pc.root.join("data")).unwrap();
    for c in pc.calls() {
        assert_eq!(
            std::fs::canonicalize(c["cwd"].as_str().unwrap()).unwrap(),
            data
        );
    }
}

#[test]
fn another_entry_is_replaced_only_by_its_own_button() {
    let older = json!({ "type": "stdio", "command": r"C:\old\sightline-mcp.exe", "args": [], "env": { "KEY": "secret" } });
    for app in ["claude", "codex"] {
        let pc = Pc::with(&[app]);
        pc.write(app, &older);
        let v = pc.setup(&["list"]);
        let r = row(&v, app);
        assert_eq!(
            (&r["state"], &r["action"]),
            (&json!("todo"), &json!("Use this one"))
        );
        // What will be replaced is shown, but not its keys.
        assert_eq!(
            says(&v, app),
            r"Uses an older copy: C:\old\sightline-mcp.exe."
        );
        assert!(!v.to_string().contains("secret"));
        assert_eq!(v["registered"], json!([]));
        // "Set up", from a page that is behind.
        pc.setup(&["do", app]);
        assert_eq!((pc.entry(app), pc.changes()), (older.clone(), 0));
        // It changed after the player saw it.
        let button = id(&v, app).to_owned();
        let newer =
            json!({ "type": "stdio", "command": r"C:\newer\sightline-mcp.exe", "args": [] });
        pc.write(app, &newer);
        let v = pc.setup(&["do", &button]);
        assert_eq!((pc.entry(app), pc.changes()), (newer, 0));
        let now = id(&v, app).to_owned();
        assert_ne!(now, button);
        assert_eq!(pc.setup(&["undo"])["error"], Value::Null);
        assert_eq!(pc.changes(), 0, "undo leaves what isn't ours");
        let v = pc.setup(&["do", &now]);
        assert_eq!(v["error"], Value::Null);
        assert_eq!(pc.entry(app)["command"], json!(pc.exe()));
        assert!(!pc.notes().contains("kept"));
        let all: Value = serde_json::from_slice(&std::fs::read(pc.file(app)).unwrap()).unwrap();
        assert_eq!(
            (&all["theme"], &all["mcpServers"]["other"]["command"]),
            (&json!("dark"), &json!("x"))
        );
    }
}

#[test]
fn other_entries_are_named_for_what_they_are() {
    let pc = Pc::with(&["codex"]);
    let ours = json!(pc.exe());
    for (entry, text, button) in [
        (
            json!({ "url": "https://example.com/mcp" }),
            "Something else there is called sightline",
            true,
        ),
        (
            json!({ "command": "node", "args": ["x.js"] }),
            "Something else there is called sightline: node",
            true,
        ),
        (
            json!({ "command": ours, "args": ["--x"] }),
            "Set up with other options",
            true,
        ),
        (
            json!({ "command": ours, "enabled": false }),
            "Set up, but switched off in its own settings",
            false,
        ),
    ] {
        pc.write("codex", &entry);
        let v = pc.setup(&["list"]);
        let r = row(&v, "codex");
        assert_eq!(says(&v, "codex"), format!("{text}."));
        assert_eq!(!r["action"].is_null(), button, "{text}");
        assert_eq!(
            v["registered"].as_array().unwrap().len(),
            usize::from(entry["command"] == ours)
        );
    }
    // The same file by another spelling is ours.
    let text = pc.exe().to_string_lossy().to_uppercase().replace('\\', "/");
    pc.write("codex", &json!({ "command": text }));
    assert_eq!(row(&pc.setup(&["list"]), "codex")["state"], "ok");
}

#[test]
fn a_replacement_that_fails_puts_the_old_entry_back() {
    // Codex's `add` that is refused never took it out.
    for app in ["claude", "codex"] {
        let mut pc = Pc::with(&[app]);
        pc.write(app, &older());
        pc.mode = "refuse-add";
        let v = pc.press(app);
        let why = v["error"].as_str().unwrap();
        assert!(
            why.contains("Not today") && why.contains("The old entry is there as before."),
            "{why}"
        );
        assert_eq!(pc.entry(app), older());
        // The keys in it never were on a command line, nor in an answer, and
        // the copy is gone again.
        let all = format!("{v}{}{}", json!(pc.calls()), pc.notes());
        assert!(!all.contains("secret"));
    }
}

/// The remove did its work, but said that it failed or never ended.
#[test]
fn a_remove_that_worked_but_failed_loses_nothing() {
    std::thread::scope(|s| {
        for mode in ["failing-remove", "slow-remove"] {
            s.spawn(move || {
                let mut pc = Pc::with(&["claude"]);
                pc.write("claude", &older());
                pc.mode = mode;
                let v = pc.press("claude");
                assert_eq!(v["error"], Value::Null, "{mode}");
                assert_eq!(pc.entry("claude")["command"], json!(pc.exe()));
                assert!(!pc.notes().contains("secret"));
            });
        }
    });
    let mut pc = Pc::with(&["claude"]);
    pc.write("claude", &older());
    pc.mode = "failing-remove,refuse-add";
    assert!(pc.press("claude")["error"].is_string());
    assert_eq!(pc.entry("claude"), older());
}

/// After a remove that left settings nobody can read, nothing more is tried,
/// nothing is claimed, and the old entry comes back later.
#[test]
fn what_became_of_the_old_entry_is_never_guessed() {
    let mut pc = Pc::with(&["claude"]);
    pc.write("claude", &older());
    pc.mode = "breaking-remove";
    let v = pc.press("claude");
    let why = v["error"].as_str().unwrap();
    assert!(
        why.contains("can't be told now") && why.contains("setup.json has a copy."),
        "{why}"
    );
    assert_eq!(pc.changes(), 1);
    assert!(pc.notes().contains("secret") && !v.to_string().contains("secret"));
    // Read again, and it is gone.
    std::fs::write(pc.file("claude"), "{}").unwrap();
    pc.mode = "";
    let v = pc.setup(&["list"]);
    let r = row(&v, "claude");
    assert_eq!(
        (&r["state"], &r["action"]),
        (&json!("problem"), &json!("Set up"))
    );
    assert!(
        says(&v, "claude").contains("The entry it had before is in"),
        "{v}"
    );
    assert_eq!(pc.changes(), 1, "list changes nothing");
    assert_eq!(pc.setup(&["undo"])["error"], Value::Null);
    assert_eq!((pc.entry("claude"), pc.notes().as_str()), (older(), ""));
}

/// Presses the button, and stops setup between the two steps.
fn cut_off(pc: &mut Pc) {
    let button = id(&pc.setup(&["list"]), "claude").to_owned();
    pc.mode = "hang-add";
    let mut running = pc.command().args(["setup", "do", &button]).spawn().unwrap();
    let until = Instant::now() + Duration::from_secs(20);
    while !pc.calls().iter().any(|c| c["args"][1] == "add") {
        assert!(Instant::now() < until, "it never came to the add");
        std::thread::sleep(Duration::from_millis(20));
    }
    // Setup first: it would put the entry back if its assistant ended.
    running.kill().unwrap();
    running.wait().unwrap();
    let hung = pc.calls().last().unwrap()["pid"].to_string();
    let kill = Path::new(&std::env::var_os("SystemRoot").unwrap()).join("System32/taskkill");
    let done = Command::new(kill).args(["/F", "/PID", &hung]).output();
    assert!(done.unwrap().status.success());
    pc.mode = "";
    assert!(pc.entry("claude").is_null() && pc.notes().contains("kept"));
}

/// Sightline or the PC stopped between the two steps.
#[test]
fn a_replacement_that_is_cut_off_can_go_on_or_back() {
    for back in [true, false] {
        let mut pc = Pc::with(&["claude"]);
        pc.write("claude", &older());
        cut_off(&mut pc);
        if back {
            assert_eq!(pc.setup(&["undo"])["error"], Value::Null);
            assert_eq!((pc.entry("claude"), pc.notes().as_str()), (older(), ""));
        } else {
            assert_eq!(pc.press("claude")["error"], Value::Null);
            assert_eq!(pc.entry("claude")["command"], json!(pc.exe()));
            assert!(!pc.notes().contains("secret"));
        }
    }
}

/// An entry that started this program too, with other options.
#[test]
fn undo_never_puts_an_entry_of_its_own_back() {
    let mut pc = Pc::with(&["claude"]);
    pc.write("claude", &json!({ "command": pc.exe(), "args": ["--x"] }));
    cut_off(&mut pc);
    let v = pc.setup(&["undo"]);
    assert_eq!((&v["error"], &v["registered"]), (&Value::Null, &json!([])));
    assert!(pc.entry("claude").is_null());
    assert_eq!(pc.notes(), "");
}

/// Somebody put another entry there after one was lost.
#[test]
fn the_only_copy_of_an_entry_isnt_dropped_silently() {
    let mut pc = Pc::with(&["claude"]);
    pc.write("claude", &older());
    pc.mode = "refuse-add,no-stdin";
    assert!(pc.press("claude")["error"].is_string());
    let other = json!({ "command": "somebody-elses" });
    pc.write("claude", &other);
    let v = pc.setup(&["undo"]);
    assert!(v["error"].as_str().unwrap().contains("only in setup.json"));
    assert!(pc.notes().contains("secret"));
    // A replacement of the new one that fails leaves the first copy alone.
    pc.mode = "refuse-add";
    let v = pc.press("claude");
    assert!(v["error"].as_str().unwrap().contains("there as before"));
    assert_eq!(pc.entry("claude"), other);
    assert!(pc.notes().contains("secret") && !pc.notes().contains("somebody-elses"));
    // The new entry is there: nothing is waiting to go back any more.
    pc.mode = "";
    assert_eq!(pc.press("claude")["error"], Value::Null);
    assert!(!pc.notes().contains("kept"));
}

#[test]
fn an_entry_that_came_back_a_little_different_isnt_called_gone() {
    let mut pc = Pc::with(&["claude"]);
    pc.write("claude", &older());
    pc.mode = "refuse-add,own-json";
    let v = pc.press("claude");
    let why = v["error"].as_str().unwrap();
    assert!(
        why.contains("back, but perhaps not with every setting"),
        "{why}"
    );
    assert_eq!(pc.entry("claude")["command"], older()["command"]);
    assert!(pc.notes().contains("secret"));
    // Undo doesn't call it gone either, now or when it puts it back itself.
    for gone in [false, true] {
        if gone {
            std::fs::write(pc.file("claude"), "{}").unwrap();
        }
        let v = pc.setup(&["undo"]);
        let why = v["error"].as_str().unwrap();
        assert!(
            why.contains("back, but perhaps not with every setting"),
            "{why}"
        );
        assert_eq!(pc.entry("claude")["command"], older()["command"]);
        assert!(pc.notes().contains("secret"));
    }
}

/// A different entry isn't the old one, in Codex's own form too.
#[test]
fn somebody_elses_entry_isnt_called_the_old_one() {
    let mut pc = Pc::with(&["codex"]);
    pc.write("codex", &older());
    pc.mode = "other-add";
    let v = pc.press("codex");
    let why = v["error"].as_str().unwrap();
    assert!(why.contains("The old entry is gone."), "{why}");
    assert!(pc.notes().contains("secret"));
}

/// Two replacements went wrong: each old entry has its own copy.
#[test]
fn undo_puts_the_newest_back_and_keeps_the_older_copy() {
    let mut pc = Pc::with(&["claude"]);
    pc.write("claude", &older());
    pc.mode = "refuse-add,no-stdin";
    assert!(pc.press("claude")["error"].is_string());
    let other = json!({ "command": "somebody-elses" });
    pc.write("claude", &other);
    std::fs::remove_file(pc.root.join("home/calls.jsonl")).unwrap();
    pc.mode = "";
    cut_off(&mut pc);
    let v = pc.setup(&["undo"]);
    assert!(v["error"].as_str().unwrap().contains("only in setup.json"));
    assert_eq!(pc.entry("claude"), other);
    assert!(pc.notes().contains("secret") && !pc.notes().contains("somebody-elses"));
}

/// Without Codex's program its file is only searched.
#[test]
fn an_entry_of_codex_is_seen_however_it_is_written() {
    let pc = Pc::with(&["codex"]);
    assert_eq!(pc.press("codex")["error"], Value::Null);
    std::fs::remove_file(pc.root.join("bin/codex.exe")).unwrap();
    let toml = pc.root.join("cx/config.toml");
    for there in [
        "[mcp_servers.sightline]\ncommand = 'x'",
        "[mcp_servers.\"sightline\"]\ncommand = 'x'",
        "[mcp_servers]\nsightline = { command = 'x' }",
        "mcp_servers = { sightline = { command = 'x' } }",
    ] {
        std::fs::write(&toml, there).unwrap();
        let v = pc.setup(&["list"]);
        assert_eq!(v["registered"].as_array().unwrap().len(), 1, "{there}");
        assert_eq!(row(&v, "codex")["state"], "problem");
        assert!(pc.setup(&["undo"])["error"].is_string());
    }
    std::fs::write(
        &toml,
        "[projects.'C:\\code\\sightline']\ntrust_level = 'trusted'",
    )
    .unwrap();
    assert_eq!(pc.setup(&["undo"])["error"], Value::Null);
    assert_eq!(pc.notes(), "");
}

/// Where the old entry can't be put back, the player is told where it is.
#[test]
fn an_old_entry_that_is_lost_is_kept() {
    for (app, mode) in [("codex", "losing-add"), ("claude", "refuse-add,no-stdin")] {
        let mut pc = Pc::with(&[app]);
        pc.write(app, &older());
        pc.mode = mode;
        let v = pc.press(app);
        let why = v["error"].as_str().unwrap();
        assert!(
            why.contains("The old entry is gone.") && why.contains("setup.json has a copy."),
            "{why}"
        );
        assert!(!v.to_string().contains("secret") && pc.notes().contains("secret"));
        assert!(
            says(&v, app).contains("The entry it had before is in"),
            "{v}"
        );
        // Taking the add-on out can't bring it back either, and doesn't
        // forget it.
        let v = pc.setup(&["undo"]);
        assert!(v["error"].as_str().unwrap().contains("only in setup.json"));
        assert!(pc.notes().contains("secret"));
        pc.mode = "";
        assert_eq!(pc.press(app)["error"], Value::Null);
        assert!(!pc.notes().contains("secret"));
    }
}

/// Between the first look and the change.
#[test]
fn an_entry_somebody_changes_meanwhile_is_left_alone() {
    let mut pc = Pc::with(&["codex"]);
    pc.write("codex", &older());
    let button = id(&pc.setup(&["list"]), "codex").to_owned();
    pc.mode = "meanwhile";
    let v = pc.setup(&["do", &button]);
    assert_eq!((&v["error"], pc.changes()), (&Value::Null, 0));
    assert_eq!(
        pc.entry("codex"),
        json!({ "command": "somebody-elses" }),
        "{v}"
    );
    assert!(!pc.notes().contains("secret"));
}

#[test]
fn a_folder_of_ones_own_is_named_and_holds_for_the_button() {
    let mut pc = Pc::with(&["claude", "codex"]);
    let v = pc.setup(&["list"]);
    let buttons = ["claude", "codex"].map(|a| id(&v, a).to_owned());
    for (app, dir) in [("claude", "cl"), ("codex", "cx")] {
        let d = row(&v, app)["detail"].as_str().unwrap();
        assert!(d.starts_with("Not set up. Settings: ") && d.ends_with(&format!(r"\{dir}")));
        // An id that names no folder isn't for this one.
        pc.setup(&["do", app]);
    }
    assert_eq!(pc.changes(), 0);
    pc.unmove();
    for (app, button) in ["claude", "codex"].iter().zip(&buttons) {
        // Nor the other way round.
        let v = pc.setup(&["do", button]);
        assert_eq!(
            (id(&v, app), row(&v, app)["detail"].as_str()),
            (*app, Some("Not set up"))
        );
    }
    assert_eq!(pc.changes(), 0);
}

#[test]
fn a_folder_that_isnt_a_full_path_is_refused() {
    let pc = Pc::with(&["claude", "codex"]);
    for (app, var) in [("claude", "CLAUDE_CONFIG_DIR"), ("codex", "CODEX_HOME")] {
        for args in [&["list"][..], &["do", app], &["undo"]] {
            let mut c = pc.command();
            c.env(var, "somewhere").arg("setup").args(args);
            let v: Value = serde_json::from_slice(&c.output().unwrap().stdout).unwrap();
            let r = row(&v, app);
            assert_eq!(
                (&r["state"], &r["action"]),
                (&json!("problem"), &Value::Null)
            );
            assert!(says(&v, app).contains("isn't a full path."));
            // Undo has nothing to take out there.
            assert_eq!(v["error"].is_null(), args[0] != "do");
            assert_eq!(v["registered"], json!([]));
        }
    }
    assert_eq!(pc.changes(), 0);
    assert!(pc.calls().iter().all(|c| c["moved"] != "somewhere"));
}

/// `.config.json` in the settings folder goes before `.claude.json`.
#[test]
fn claudes_older_settings_file_is_followed() {
    for moved in [true, false] {
        let mut pc = Pc::with(&["claude"]);
        if !moved {
            pc.unmove();
        }
        let dir = pc.root.join(if moved { "cl" } else { "home/.claude" });
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join(".config.json");
        // Empty: as if it weren't there.
        std::fs::write(&file, "").unwrap();
        pc.write("claude", &older());
        assert!(says(&pc.setup(&["list"]), "claude").starts_with("Uses an older copy"));
        // In use, and without the entry the other one has.
        std::fs::write(&file, json!({ "theme": "light" }).to_string()).unwrap();
        assert!(says(&pc.setup(&["list"]), "claude").starts_with("Not set up"));
        let v = pc.press("claude");
        assert_eq!(v["error"], Value::Null);
        assert_eq!(v["registered"].as_array().unwrap().len(), 1);
        assert_eq!(pc.entry("claude"), older(), "the other file is left alone");
        let now = std::fs::read_to_string(&file).unwrap();
        assert!(now.contains("sightline-mcp.exe") && now.contains("light"));
        assert_eq!(pc.setup(&["undo"])["error"], Value::Null);
        assert!(
            !std::fs::read_to_string(&file)
                .unwrap()
                .contains("sightline-mcp")
        );
        // Nobody says which file counts then, whatever is in the other one.
        std::fs::write(&file, "{}").unwrap();
        for other in [older(), Value::Null] {
            pc.write("claude", &other);
            let v = pc.setup(&["list"]);
            let r = row(&v, "claude");
            assert_eq!(
                (&r["state"], &r["action"]),
                (&json!("problem"), &Value::Null)
            );
        }
        std::fs::write(&file, "{ half").unwrap();
        assert_eq!(row(&pc.setup(&["list"]), "claude")["state"], "problem");
    }
}

/// A drive that is unplugged isn't a folder that was deleted.
#[test]
fn a_noted_folder_that_cant_be_reached_is_kept_in_mind() {
    let pc = Pc::with(&["claude"]);
    assert_eq!(pc.press("claude")["error"], Value::Null);
    let letter = ('D'..='Z')
        .rev()
        .find(|l| std::fs::symlink_metadata(format!(r"{l}:\")).is_err())
        .unwrap();
    let away = format!(r"{letter}:\claude");
    let note = |folder: &str| {
        let n = json!({ "places": [{ "app": "claude", "folder": folder }] });
        std::fs::write(pc.root.join("data/setup.json"), n.to_string()).unwrap();
    };
    note(&away);
    for command in ["list", "undo"] {
        let v = pc.setup(&[command]);
        let what = v["registered"].to_string();
        assert!(what.contains(&format!("{letter}:")), "{command}: {what}");
        assert_eq!(v["error"].is_string(), command == "undo");
    }
    assert!(pc.notes().contains(&format!("{letter}:")));
    // Deleted for good: nothing is left there.
    note(pc.root.join("deleted/claude").to_str().unwrap());
    let v = pc.setup(&["undo"]);
    assert_eq!((&v["error"], &v["registered"]), (&Value::Null, &json!([])));
    assert_eq!(pc.notes(), "");
}

#[test]
fn undo_finds_the_folders_that_were_used_then() {
    let mut pc = Pc::with(&["claude", "codex"]);
    pc.press("claude");
    pc.press("codex");
    let files = [pc.file("claude"), pc.file("codex")];
    pc.unmove();
    let v = pc.setup(&["list"]);
    assert_eq!(row(&v, "claude")["detail"], "Not set up");
    assert_eq!(
        v["registered"].as_array().unwrap().len(),
        2,
        "and still told where"
    );
    pc.setup(&["do", "claude"]);
    assert!(pc.entry("claude")["command"].is_string());
    let v = pc.setup(&["undo"]);
    assert_eq!((&v["error"], &v["registered"]), (&Value::Null, &json!([])));
    assert!(pc.entry("claude").is_null());
    for f in files {
        assert!(
            !std::fs::read_to_string(f)
                .unwrap()
                .contains("sightline-mcp.exe")
        );
    }
}

#[test]
fn what_cant_be_taken_out_is_said_and_kept_in_mind() {
    let pc = Pc::with(&["claude"]);
    pc.press("claude");
    std::fs::remove_file(pc.root.join("bin/claude.exe")).unwrap();
    let v = pc.setup(&["undo"]);
    assert!(
        v["error"]
            .as_str()
            .unwrap()
            .contains("its program wasn't found")
    );
    assert_eq!(v["registered"].as_array().unwrap().len(), 1);
    pc.install("claude", &pc.root.join("bin"));
    assert_eq!(pc.setup(&["undo"])["error"], Value::Null);
    assert!(pc.entry("claude").is_null());
}

#[test]
fn a_note_that_cant_be_read_is_never_written_over() {
    let pc = Pc::with(&["claude"]);
    std::fs::write(pc.root.join("data/setup.json"), "half").unwrap();
    // Without it nobody knows everything that is registered.
    for args in [&["list"][..], &["do", "claude"], &["undo"]] {
        pc.silent(args);
    }
    assert_eq!((pc.notes().as_str(), pc.changes()), ("half", 0));
}

#[test]
fn settings_that_cant_be_read_are_left_alone() {
    let pc = Pc::with(&["claude"]);
    std::fs::write(pc.file("claude"), "{ half").unwrap();
    let v = pc.setup(&["list"]);
    assert_eq!(
        (&row(&v, "claude")["state"], &row(&v, "claude")["action"]),
        (&json!("problem"), &Value::Null)
    );
    assert!(pc.setup(&["do", "claude"])["error"].is_string());
    assert_eq!(
        (
            std::fs::read_to_string(pc.file("claude")).unwrap().as_str(),
            pc.changes()
        ),
        ("{ half", 0)
    );
}

/// Sightline keeps the last `registered` it heard, for when it can't run the
/// add-on any more: a failure must not empty it.
#[test]
fn a_failure_still_says_what_is_registered() {
    let mut pc = Pc::with(&["claude", "codex"]);
    pc.press("claude");
    pc.mode = "refuse-add";
    let v = pc.press("codex");
    assert!(v["error"].as_str().unwrap().contains("Not today"), "{v}");
    assert_eq!(v["registered"].as_array().unwrap().len(), 1);
    assert_eq!(v["rows"].as_array().unwrap().len(), 2);
    // Nor must settings that can't be read just now.
    std::fs::write(pc.file("claude"), "{ half").unwrap();
    let v = pc.setup(&["list"]);
    assert_eq!(row(&v, "claude")["state"], "problem");
    let left = v["registered"].as_array().unwrap();
    assert!(left.iter().any(|r| r["app"] == row(&v, "claude")["label"]));
}

#[test]
fn another_wording_of_codex_is_still_understood() {
    let mut pc = Pc::with(&["codex"]);
    pc.mode = "other-words";
    assert_eq!(says(&pc.setup(&["list"]), "codex"), "Not set up.");
}

#[test]
fn an_assistant_that_hangs_is_ended_in_time() {
    let mut pc = Pc::with(&["codex"]);
    pc.mode = "hang";
    let mut c = pc.command();
    c.args(["setup", "list"]).stdout(Stdio::piped());
    let asked = Instant::now();
    let running = c.spawn().unwrap();
    // The tests' programs are started one after the other, and one that was
    // just copied starts slowly: that wait isn't setup's.
    let began = Instant::now();
    let out = running.wait_with_output().unwrap();
    let took = began.elapsed();
    println!("started after {:?}, ended after {took:?}", began - asked);
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(row(&v, "codex")["state"], "problem");
    assert!(took < Duration::from_secs(12), "{took:?}");
    // Its file can go, so it runs no more.
    std::fs::remove_file(pc.root.join("bin/codex.exe")).unwrap();
}

#[test]
fn the_desktop_apps_own_copies_are_found() {
    let pc = Pc::new();
    assert_eq!(id(&pc.setup(&["list"]), "none"), "none");
    for p in ["Claude_abc", "OpenAI.Codex_abc"] {
        std::fs::create_dir_all(pc.root.join("local/Packages").join(p)).unwrap();
    }
    let v = pc.setup(&["list"]);
    assert_eq!(
        (&row(&v, "claude")["state"], &row(&v, "codex")["state"]),
        (&json!("waiting"), &json!("waiting"))
    );
    for d in ["2.1.9/a", "2.1.355/b", "2.1.40/c"] {
        pc.install(
            "claude",
            &pc.root.join("roaming/Claude/claude-code").join(d),
        );
    }
    pc.install(
        "codex",
        &pc.root
            .join("local/Packages/OpenAI.Codex_abc/LocalCache/Local/OpenAI/Codex/bin/0f"),
    );
    // Far more folders than are looked at.
    for n in 0..300 {
        std::fs::create_dir_all(pc.root.join(format!("local/Packages/A{n}"))).unwrap();
    }
    for app in ["claude", "codex"] {
        assert_eq!(pc.press(app)["error"], Value::Null);
        assert_eq!(pc.entry(app)["command"], json!(pc.exe()));
    }
    // The newest, by number and not by letter: only that one can't be removed
    // from the list of candidates without the answer changing.
    std::fs::remove_file(
        pc.root
            .join("roaming/Claude/claude-code/2.1.9/a/claude.exe"),
    )
    .unwrap();
    std::fs::remove_file(
        pc.root
            .join("roaming/Claude/claude-code/2.1.40/c/claude.exe"),
    )
    .unwrap();
    assert_eq!(pc.setup(&["undo"])["error"], Value::Null);
}

/// As when Windows blocks it: what was there stays, and the player is told.
#[test]
fn an_assistant_that_windows_wont_start_loses_nothing() {
    let pc = Pc::new();
    for app in ["claude", "codex"] {
        pc.write(app, &older());
        std::fs::write(pc.root.join(format!("bin/{app}.exe")), "no program").unwrap();
    }
    let why = pc.press("claude")["error"].as_str().unwrap().to_owned();
    assert!(why.contains("its program couldn't be started"), "{why}");
    // Only Codex itself can say what is in its settings, so there is no button.
    let v = pc.setup(&["list"]);
    let codex = row(&v, "codex");
    assert_eq!(
        (&codex["state"], &codex["action"]),
        (&json!("problem"), &Value::Null)
    );
    for app in ["claude", "codex"] {
        assert_eq!(pc.entry(app), older());
    }
}

#[test]
fn it_wants_to_be_started_by_sightline() {
    let pc = Pc::with(&["claude"]);
    let out = pc
        .command()
        .env_remove("SIGHTLINE_ADDON_DATA")
        .args(["setup", "do", "claude"])
        .output()
        .unwrap();
    // No answer at all: an empty one would say that nothing is registered.
    assert!(!out.status.success() && out.stdout.is_empty());
    assert_eq!(pc.changes(), 0);
    assert!(pc.setup(&["do", "x"])["error"].is_string());
    // A button that was there once: the rows say how it is now.
    pc.setup(&["do", "claude-0"]);
    assert_eq!(pc.changes(), 0);
    for bad in [&["do"][..], &[], &["list", "x"]] {
        pc.silent(bad);
    }
    assert_eq!(
        pc.command().arg("--help").output().unwrap().status.code(),
        Some(2)
    );
}
