//! A stand-in for `claude` and `codex` in the setup tests (`tests/setup.rs`),
//! which copy it under those names. It answers like the real ones did on
//! 2026-12-25 (Claude Code 2.1.355, Codex CLI) for the commands setup uses, and
//! works only inside a scratch folder of these tests.
//!
//! `STAND_IN` changes how it behaves; several go with commas between:
//! - `hang`, `hang-add`: it never answers.
//! - `slow-remove`, `failing-remove`: it takes the entry out, then hangs or
//!   says that it failed.
//! - `breaking-remove`: it takes the entry out and leaves half a file.
//! - `refuse-add`, `no-stdin` (no `add-json`), `other-words`.
//! - `own-json`: `add-json` adds a field of its own.
//! - `losing-add`: it fails and the old entry is gone.
//! - `other-add`: it fails, and somebody else's entry is there instead.
//! - `meanwhile`: right after it was read, somebody else changes the entry.

use std::io::{Read, Write};
use std::path::PathBuf;

use serde_json::{Value, json};

fn main() -> std::process::ExitCode {
    let exe = std::env::current_exe().unwrap();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mode = std::env::var("STAND_IN").unwrap_or_default();
    let codex = exe.file_stem().unwrap() == "codex";
    let var = if codex {
        "CODEX_HOME"
    } else {
        "CLAUDE_CONFIG_DIR"
    };
    let home = PathBuf::from(std::env::var_os("USERPROFILE").unwrap());
    let moved = std::env::var_os(var).map(PathBuf::from);
    let dir = moved
        .clone()
        .unwrap_or(home.join(if codex { ".codex" } else { ".claude" }));
    assert!(
        dir.to_string_lossy().contains("sightline-setup-test-"),
        "the stand-in only works in a test's folder"
    );
    // What it was asked, for the test to read.
    let line = json!({
        "app": if codex { "codex" } else { "claude" }, "args": args,
        "moved": moved, "pid": std::process::id(), "cwd": std::env::current_dir().unwrap(),
    });
    let mut log = std::fs::File::options()
        .create(true)
        .append(true)
        .open(home.join("calls.jsonl"))
        .unwrap();
    // In one piece: a test may be reading it.
    log.write_all(format!("{line}\n").as_bytes()).unwrap();
    let is = |m: &str| mode.split(',').any(|x| x == m);
    let hang = || std::thread::sleep(std::time::Duration::from_secs(60));
    if is("hang") || is("hang-add") && args[1] == "add" {
        hang();
    }
    let older = dir.join(".config.json");
    let file = if codex {
        dir.join("config.json")
    } else if older.metadata().is_ok_and(|m| m.len() > 0) {
        older
    } else {
        moved.as_ref().unwrap_or(&home).join(".claude.json")
    };
    let mut all: Value = std::fs::read(&file)
        .ok()
        .map_or_else(|| json!({}), |b| serde_json::from_slice(&b).unwrap());
    if !all["mcpServers"].is_object() {
        all["mcpServers"] = json!({});
    }
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let before = all.clone();
    let (out, err, mut code) = answer(codex, &is, &args, &mut all);
    if is("meanwhile") && args[1] == "get" {
        all["mcpServers"]["sightline"] = json!({ "command": "somebody-elses" });
    }
    if all != before {
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(&file, all.to_string()).unwrap();
    }
    if args[1] == "remove" {
        if is("breaking-remove") {
            std::fs::write(&file, "{ half").unwrap();
        }
        if is("slow-remove") {
            hang();
        }
        if is("failing-remove") {
            code = 1;
        }
    }
    print!("{out}");
    eprint!("{err}");
    std::process::ExitCode::from(code)
}

fn answer(
    codex: bool,
    is: &dyn Fn(&str) -> bool,
    args: &[&str],
    all: &mut Value,
) -> (String, String, u8) {
    let servers = all["mcpServers"].as_object_mut().unwrap();
    let ok = |s: &str| (s.to_owned(), String::new(), 0);
    let no = |s: &str| (String::new(), s.to_owned(), 1);
    if is("losing-add") && args[1] == "add" {
        servers.remove("sightline");
        return no("Not today");
    }
    if is("other-add") && args[1] == "add" {
        servers.insert("sightline".into(), json!({ "command": "somebody-elses" }));
        return no("Not today");
    }
    if is("refuse-add") && args[1] == "add" {
        return no("Not today");
    }
    let shown = |v: &Value| json!({ "name": "sightline", "enabled": v.get("enabled").unwrap_or(&json!(true)), "transport": v });
    match (codex, args) {
        (
            false,
            [
                "mcp",
                "add",
                "--transport",
                "stdio",
                "--scope",
                "user",
                name,
                "--",
                command,
            ],
        ) => {
            if servers.contains_key(*name) {
                return no("MCP server sightline already exists in user config");
            }
            let e = json!({ "type": "stdio", "command": command, "args": [], "env": {} });
            servers.insert((*name).into(), e);
            ok("Added")
        }
        (false, ["mcp", "add-json", "--scope", "user", name, "-"]) => {
            if is("no-stdin") {
                return no("Invalid JSON");
            }
            if servers.contains_key(*name) {
                return no("MCP server sightline already exists in user config");
            }
            let mut text = String::new();
            std::io::stdin().read_to_string(&mut text).unwrap();
            let mut e: Value = serde_json::from_str(&text).unwrap();
            if is("own-json") {
                e["scope"] = json!("user");
            }
            servers.insert((*name).into(), e);
            ok("Added")
        }
        (false, ["mcp", "remove", "--scope", "user", name]) => match servers.remove(*name) {
            Some(_) => ok("Removed"),
            None => no("No MCP server named \"sightline\" in user scope"),
        },
        (true, ["mcp", "get", name, "--json"]) => match servers.get(*name) {
            Some(v) => ok(&shown(v).to_string()),
            None if is("other-words") => no("Error: nothing of that kind"),
            None => no("Error: No MCP server named 'sightline' found."),
        },
        (true, ["mcp", "list", "--json"]) => {
            let l: Vec<Value> = servers.get("sightline").map(shown).into_iter().collect();
            ok(&json!(l).to_string())
        }
        (true, ["mcp", "add", name, "--", command]) => {
            let e = json!({ "type": "stdio", "command": command, "args": [], "env": null });
            servers.insert((*name).into(), e);
            ok("Added global MCP server")
        }
        (true, ["mcp", "remove", name]) => {
            servers.remove(*name);
            ok("Removed")
        }
        _ => panic!("setup asked for something the stand-in doesn't know: {args:?}"),
    }
}
