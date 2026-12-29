# Sightline Assistant

A [Sightline](https://github.com/Brambler/sightline) add-on that lets an
assistant on your PC, such as Claude Code, ChatGPT or Codex, see and steer the
**running** Sightline: find a play, build a camera for it, look at it, improve it
and undo it, while you watch. Its program, `sightline-mcp.exe`, is an MCP server
on stdio. It only talks to a Sightline on the same computer (`127.0.0.1`).

It reads no demos, saves nothing in your projects and never starts CS2.

## Set up

You need Sightline 0.2.0 or newer on 64-bit Windows, and Claude Code, ChatGPT or
Codex. Nothing else has to be installed. The program isn't signed, so Windows or
an antivirus may stop it.

1. In Sightline, open **Settings > Add-ons** and install **Sightline Assistant**.
2. Its card has a row for each assistant found on this PC. Choose **Set up**,
   then close that app and open it again.
   - **Claude Code and Claude's Code tab** share one list, and so do **ChatGPT
     and Codex**. Claude's Chat tab has another one, which isn't covered.
   - If the assistant already has an entry called `sightline` that starts
     another program, the row shows which, and **Use this one** replaces it.
3. The assistant can now look: read the open project and the demo (where players
   are and look, by number), check shots and take pictures. To let it do more,
   switch it on in the same card:
   - **Move the playhead and the camera**: take you to a moment, show you a shot.
   - **Change paths and shots**: each edit is one undo step.
   - **See player names**: also SteamIDs, and the names you typed for paths,
     shots and folders. The assistant's provider sees whatever is
     shared.

When the assistant needs something that is off, it tells you which one, and
Sightline shows it too. Switching one off applies at once.

**After an update,** close the apps that use it and open them again: they still
run the older copy, and Sightline doesn't let that one in. Your switches stay as
they were.

**Removing the add-on** in Sightline also takes its entry out of the assistants'
settings.

An entry called `sightline` in a project's own settings hides yours while you
work in that project. Sightline can't see that.

### What it changes

Set up runs the assistants' own commands and writes into none of their files
itself:

```powershell
claude mcp add --transport stdio --scope user sightline -- <this program>
codex mcp add sightline -- <this program>
```

It only ever touches your own entry called `sightline`. It keeps a note of where
it did so (`setup.json` in the add-on's data folder), and Remove takes out only
entries that start this program. `CLAUDE_CONFIG_DIR` and `CODEX_HOME` are
followed where they are set, and the row then names the folder.

**Use this one** replaces another entry called `sightline`. Until the new one is
there, the old one is kept in `setup.json` too, with any key it holds. If the
replacement fails, the old entry is put back; where that isn't possible, the row
says where the copy is.

To let it find "my" plays, right-click yourself in Sightline's Match tab and
choose **This is me**.

Then ask, for example: *Find my best AWP play, make a close chase shot, and
check that the final kill stays visible.*

## Tools

| Tool | What it does | Needs |
|---|---|---|
| `sightline_status` | What is loaded, what is allowed, and what to fix, each with its next step | look |
| `sightline_moments` | Searches plays by player, round, weapon, kind, kills or near the playhead; says when to ask you | look |
| `sightline_track` | Where players go and look over a whole play, in one reply | look |
| `sightline_look` | A picture through any camera: one frame, or up to 16 on a sheet | look |
| `sightline_review` | Measures a path or shot (who is in frame, how large, walls, smoke, abrupt moves, each kill) and shows its frames | look |
| `sightline_go_to` | Moves your playhead and chooses what your view looks through | move |
| `sightline_camera` | Places the free camera, optionally looking at a player or point | move |
| `sightline_edit` | A list of changes to paths, keys and shots: all or none, one undo step | change |
| `sightline_delete` | Deletes a path, a shot or some keys | change |
| `sightline_undo` | Undoes (or redoes) its own last change, never yours | change |

It can try a camera before adding it: `sightline_review` and `sightline_look`
take a `draft`, a list of changes they measure and show without making them.
You see a draft in the chat's pictures, not in Sightline. It is never in your
project, its undo steps or its file, so trying needs no permission; adding it is
one ordinary change.

Pictures are Sightline's own 3D recreation. The gun, sky, fog and colour grade
show only in a CS2 recording, and the HUD is an approximation. Objects that CS2
paints one by one (Nuke's containers, for example) look grey here.

Sightline lists what the assistant changed under its add-on chip in the
status bar, by request, each with **Undo all**. MCP doesn't say which of your
messages a change belongs to, so the assistant names the request with every
change; changes in a row with the same words are one request. Undo all never
undoes your own edits: if you have changed one of the same items since, it says
so and leaves everything as it is.

If you change the project while the assistant works, its next change is refused
as `stale` and it has to look again first. The same goes for a change whose
connection broke: it is never sent twice.

While CS2 is open from Sightline (Play in CS2), changes to your project can be
held back. The assistant then says which button to click in Sightline: it can't
start, play, stop or close anything in CS2 itself.

## Security and privacy

The threat model is `docs/research.md` §28.5 in the Sightline repository.

- Loopback only, with a new random token each time Sightline listens, which the
  add-on reads from `%LOCALAPPDATA%\Sightline\remote`. The token is never
  logged, returned or put in a tool's inputs.
- Sightline finds out which program is at the other end of the connection and
  lets in only the one it installed (path, size and SHA-256), started after that
  install. It goes by that, not by a name the program claims, and anything else
  gets nothing. This doesn't protect against malware already running as you.
- No tool takes a file path, a folder, a port or a secret, and unknown inputs
  are refused. Replies carry no file paths.
- Names from the demo or the project are cleaned of control and
  text-reordering characters, cut, and marked as data rather than instructions.
  An assistant can still be misled by one; the worst it can do here is a change
  you can undo.

## Limits

- One assistant at a time. Each one runs its own copy of the add-on, which
  lets go of Sightline five seconds after its last answer, so several can take
  turns. One that finds it taken waits up to eight seconds.
- It can't open, save or record. Recording, montages, music and After Effects
  are left out of this version.
- Reviews use player positions as simple boxes; every review lists what it
  measured, estimated and didn't check.

## Build and test

Rust 1.97.1 or newer, and Python 3 to pack it:

```powershell
cargo test --locked
python -I pack.py sightline-assistant-0.3.0.sightline-addon.zip
```

`pack.py` builds the program itself, so that it runs on a clean Windows and
holds none of your PC's folders, and stops if anything private is left in it.
It prints the package's SHA-256 and the commit it was built from. The same
commit built in the same folder with the same Rust gives the same package.

The tests drive the real program over stdio against a fake Sightline, and its
setup against stand-ins for the assistants' commands, in folders of their own.
They never touch the settings on your PC.

## Sources

- MCP Rust SDK `rmcp` 3.11.0 (Apache-2.0):
  <https://github.com/modelcontextprotocol/rust-sdk>
- MCP specification: <https://modelcontextprotocol.io/specification/2025-11-25>
- The protocol: `crates/sightline-remote`.

## Licence

MIT; see `LICENSE`.
