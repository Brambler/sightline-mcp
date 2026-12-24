# sightline-mcp

An MCP server (stdio) that lets an assistant such as Claude Code see and steer
a **running** [Sightline](https://github.com/Brambler/sightline), the CS2 demo
camera planner: find a play, build a camera for it, look at it, improve it and
undo it, while you watch. It is a separate program and only talks to a
Sightline on the same computer (`127.0.0.1`).

It reads no demos, writes no files, saves nothing and never starts CS2.

## Set up

1. Build it (Rust 1.97.1 or newer), in this folder:

   ```powershell
   cargo build --locked --release
   ```

   The program is `target\release\sightline-mcp.exe`.
2. In Sightline, open **Settings > Add-ons** and tick **Let add-ons connect**.
   Any add-on on this computer can now look: read the open project and the
   demo (where players are and look, by number), check shots and take pictures. It can't move or change anything,
   players are numbered, and names you typed for paths, shots and folders are
   hidden.
3. To let it do more, choose **Browse…**, pick `sightline-mcp.exe`, choose
   **Pin**, and tick what it may do:
   - **Move the playhead and the camera**: take you to a moment, show you a shot.
   - **Change paths and shots**: each edit is one undo step.
   - **Share player identities**: player names, SteamIDs and the names you typed
     for paths, shots and folders. The assistant's provider sees whatever is
     shared.
4. Register it, e.g. with Claude Code:

   ```powershell
   claude mcp add --transport stdio --scope user sightline -- C:\path\to\sightline-mcp.exe
   ```

   or, for the ChatGPT app, Codex CLI and the Codex IDE extension:

   ```powershell
   codex mcp add sightline -- C:\path\to\sightline-mcp.exe
   ```

Everything starts off. When the assistant needs something that is off, it tells
you which one, and Sightline shows it too. Switching one off applies at once.

Pin only this program, never a shell or an interpreter.

### Updating the add-on

1. Close the apps that use it. Windows won't replace a program while it runs.
   (You can also rename the old file, put the new one in its place and restart
   the apps later; until then they keep using the old one.)
2. Put the new `sightline-mcp.exe` at the same path. The apps' settings stay as
   they are.
3. In Sightline's **Settings > Add-ons**, choose **Re-pin**. Sightline checks
   that the file is the one you pinned, so until then the new file can only look.
   After it, it has the permissions you gave before, never more.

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

## Security and privacy

The threat model is `docs/research.md` §28.5 in the Sightline repository.

- Off by default. Loopback only, with a new random token each time, which the
  add-on reads from `%LOCALAPPDATA%\Sightline\remote`. The token is never
  logged, returned or put in a tool's inputs.
- Permissions belong to the program file (path, size and SHA-256) that Sightline
  finds at the other end of the connection, not to a name it claims. This
  doesn't protect against malware already running as you.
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

## Test

```powershell
cargo test --locked
```

The tests drive the real program over stdio against a fake Sightline.

## Sources

- MCP Rust SDK `rmcp` 3.11.0 (Apache-2.0):
  <https://github.com/modelcontextprotocol/rust-sdk>
- MCP specification: <https://modelcontextprotocol.io/specification/2025-11-25>
- The protocol: `crates/sightline-remote`.

## Licence

MIT; see `LICENSE`.
