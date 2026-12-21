# sightline-mcp

An MCP server (stdio) that lets an LLM client such as Claude Code drive a
**running** Sightline over its live control channel (`docs/research.md` §28).
It is a separate program, distributed apart from Sightline, and it only talks
to a Sightline on the same computer (`127.0.0.1`).

It reads no demos, writes no files, launches nothing and never starts CS2.
Recording a movie is only ever *requested*: the user approves it inside
Sightline.

## Build

Requires Rust 1.97.1 or newer. Run from the directory containing the server's
`Cargo.toml` (in a desktop checkout, `addons\sightline-mcp`). The standalone
repository includes its own matching `crates/sightline-remote` source. Running
the server still requires a Windows desktop build with **Settings > Add-ons**
and matching movie tools. A desktop without that panel is not compatible.

```powershell
cargo build --locked --release
cargo test --locked --workspace
```

The binary is `target\release\sightline-mcp.exe`.

## Use with Claude Code

Turn on **Settings > Add-ons > Let add-ons connect** in Sightline. Anyone with
local access to the discovery file can connect for viewing. For editing, paste
the full path of the dedicated `sightline-mcp.exe` into the program field and
choose **Pin**. Never pin a shell or interpreter. Turn on **Allow editing**;
for recording, also turn on **Allow writing files** and **Allow rendering**.
Leave **Share player identities** off. Start or reconnect the server after
pinning. For Claude Code, register the binary with:

```powershell
claude mcp add --transport stdio --scope user sightline-mcp -- C:\path\to\sightline-mcp.exe
```

The add-on finds Sightline through `%LOCALAPPDATA%\Sightline\remote\<pid>.json`
(port and token, written by Sightline while the listener is on). It never asks
the model for a path, a port or the token.

## Tools

24 tools, one per protocol command (use matching desktop and add-on builds):

| Group | Tools |
|---|---|
| Session and movie | `sightline_status`, `sightline_highlights`, `sightline_prepare_movie`, `sightline_prepare_montage`, `sightline_record_movie`, `sightline_movie_status` |
| Grenade B-roll | `sightline_grenades`, `sightline_track_grenade` |
| Playhead and view | `sightline_seek`, `sightline_camera_set`, `sightline_camera_look_at`, `sightline_view` |
| Keys | `sightline_key_add`, `sightline_key_set`, `sightline_key_delete` |
| Paths | `sightline_path_new`, `sightline_path_select`, `sightline_path_rename`, `sightline_path_smoothing`, `sightline_path_delete` |
| History | `sightline_undo`, `sightline_redo` |
| Pictures | `sightline_capture`, `sightline_contact_sheet` |

**Guards.** Results that show the document carry `guard` `{session, revision}`.
Edits, captures through anything but the free camera, and the movie tools need
it passed back unchanged. If the user changed the project since, Sightline
answers `stale` and the model reads `sightline_status` again. The add-on never
fills a guard in by itself.

## Track a grenade

Call `sightline_grenades` with the current `guard`. Omit `offset` to start,
then use `next` until null. Each page has up to 64 anonymous flights. `start`,
`last_motion` (null without samples) and `end` are demo ticks. There is no
thrower identity. Use `sightline_track_grenade` with `guard` and `grenade`
(the flight `id`, not a highlight ID). This needs Edit and a loaded map.

On success inspect `path`, `start`, `end` and `keys` and use the new guard
for a contact sheet. A path can cover just part of the flight. A refusal
adds nothing. Success is one undo step and makes earlier movie preparation
stale. The path is unticked in the local render queue. It is not an extra
movie take, an automatic cut or permission to record.

## Record a highlight or montage

Open a demo in the desktop app. Keep the same client connection throughout.
For example, ask your client: “Find the best two distinct plays, prepare them
at 120 fps, and show me the replay angles before requesting recording.”

1. Call `sightline_status`, then `sightline_highlights` with its `guard`.
   For an automatic movie, use `recommended`: up to six IDs from the first 128
   ranked `moments` with at least three kills or a two-kill clutch. Each has
   `events`, `headshots` and `clutch_vs` (null outside a clutch). These pass
   the shot duration and player checks, not yet the camera or batch checks.
   If empty, ask for another demo or a specific play. Never fill gaps with
   `singles` unless explicitly requested. Use IDs, not array positions.
   The private POV recording shows the original attacker and victim names in
   CS2’s kill feed. External shots hide it; the catalog stays anonymous.
2. Call `sightline_prepare_movie` with `guard`, `moment` (one ID) and `fps`
   (try 120). Or use `sightline_prepare_montage` with `guard`, `moments`
   (2–6 IDs in **edit order**) and `fps`. No repeated shooter/event across
   plays, bots, plays over 30 s or combined action over 90 s. This adds all
   cameras in one undo step without launching CS2. If geometry is still
   loading, wait until it is ready before preparing.
3. Inspect `plays[]`: `start`/`end` are POV ticks; `replay_start`/`replay_end`
   may be tighter. `path` is a zero-based path index for a two-player orbit,
   site crane or flyover, victim-side reverse or slider, or shooter-side drift.
   Null means a follow shot. `smoke_risk` estimates whether smoke may hide
   an impact in either view (true = possible, null = incomplete). Even false
   cannot rule out dynamic smoke, players or moving doors. Preview both views
   in Sightline. With no geometry the follow is unverified. For `blocked-all-angles`,
   never record. Undo only your own successfully added plan with its fresh guard,
   not a refused request. A refusal added nothing.
   Only after reviewing a successful plan and getting permission, pass the **new** guard to
   `sightline_record_movie`. An edit or reconnect requires new preparation.
   Never retry recording automatically, even on a timeout.
4. In Sightline, choose untouched footage with game audio, or an After Effects
   edit. For the edit, close After Effects, choose a local track you have
   permission to use and enter the time of an accent **in the track**, in
   milliseconds. Leave enough music on either side of the cue. The last kill
   in the first-person shot lands on that accent. For sustained travel between
   fights, adjust **frames saved** or turn the ramp off for real time. Music
   replaces game audio during the ramp only. For a single play, **Fit both
   fights** can line up a pre-run kill and the finish with strong detected beats.
   Check the suggestion before accepting. A miss of more than one master frame
   on the recorded pictures requires adjusting timing or using manual cues.
   Only **Allow once and record**
   authorizes the windowed, `-insecure` CS2 launch. The prompt expires after
   five minutes.
5. Check `sightline_movie_status` with the new guard. `awaiting_approval`,
   `recording` and `verifying` are not success. Wait for `complete`, `denied`
   or `failed`. Sightline shows local details, not the MCP client. In the job
   under `%USERPROFILE%\Videos\Sightline`, keep the entire `Edit` folder with
   `Sightline.aep` and `Review.mp4` together, or use the `Footage` folder for
   original takes. On success, **Compare recorded impacts…** in Sightline
   shows the original POV at each kill, plus the second angle when recorded.
   On long plays the second angle can start just before the final duel. Frame numbers
   start at zero and can differ between takes. Check for walls, smoke and names.
   The pictures stay local; they are not the final cut. Watch the full result
   with sound for personal data before sharing.

6. Before closing the result, use **Change music, cues or output…** to build a
   fresh copy from the same verified recordings, even after an edit fails.
   This never launches the game. Closing ends the rebuild session.

You need the normal Sightline recording setup (Steam, CS2, HLAE with its
FFmpeg), **6 GiB plus 1 GiB per take** free on the Videos drive (two takes per
play; this is a minimum, not a size guarantee), and `ffmpeg.exe` and `ffprobe.exe`
in `C:\ProgramData\chocolatey\lib\ffmpeg\tools\ffmpeg\bin`. The edit uses
`AfterFX.exe` and `aerender.exe` in `C:\Program Files\Adobe\Adobe After Effects 2026\Support Files`.
It produces a 60 fps edit from 60/120/240 fps footage. At 30 fps choose raw
only. Edited delivery also budgets 20 MiB per planned master frame, rounded
up to whole GiB, above the Videos minimum and above 6 GiB on the temporary
files drive. On one drive the larger requirement applies. Check separate
Adobe cache drives yourself. Changing Windows' temporary folder or the output
path does not move the disk cache configured in After Effects. If a recording
is interrupted, close CS2 and check the recording recovery prompt in Sightline
before trying again. Restoring the backup can replace changes made after the
interruption.

### Saved project, failed review

The recovery commands in this section require a matching **desktop source
checkout** with `sightline-edit`. They are not MCP tools or server dependencies.

A saved `.aep` is not a finished export. If the job is still open, use the
rebuild option above. Otherwise you can recover a review **without recording
again**:

1. Keep the original `Edit` folder intact. Check the output, temporary and
   After Effects disk cache drives for free space. Open a working copy of
   `Sightline.aep` with its media and render the queued **Sightline** master
   to a new MP4. Do not change the timing, mix or output preset.
2. From the repository root, run this local verifier with four absolute paths.
   The last folder named `Checked` must not exist yet.

   ```powershell
   cargo run --locked -p sightline-edit --example verify_export -- "C:\Job\Edit" "D:\Export\Adobe.mp4" "D:\Export\Checked" "C:\ProgramData\chocolatey\lib\ffmpeg\tools\ffmpeg\bin"
   ```

3. Use `Checked\Review.mp4` only after verification succeeds, `sync.json`
   records the expected number of replays and `review.sha256` matches the
   review. This checks picture cadence and music timing, not whether the right
   shots were rendered. Watch and listen before sharing. Neither the verifier
   nor the MCP client can reopen the previous recording approval.
4. Optional: compare the checked review to the original takes without opening
   Adobe. From the Sightline repository root:

   ```powershell
   cargo run --locked -p sightline-edit --example compare_pictures -- "C:\Job\Edit" "D:\Export\Checked" "C:\ProgramData\chocolatey\lib\ffmpeg\tools\ffmpeg\bin"
   ```

   Check the zero-based master frames in `inspect` first. `uncertain` means
   adjacent pictures were hard to tell apart or there was too little evidence.
   `distinct` means the planned picture matched better than its neighbours.
   This is a visual spot-check aid, not proof of exact timing or visibility.
5. To check game sound and music at the last kill in each POV and the kills
   bracketing any run (`before_run` and `after_run`), use the same
   three folders with `--release --example compare_audio` instead of
   `--example compare_pictures`. `lag_samples` is positive for late sound
   (800 samples per frame). Listen to any `inspect` hit first. `uncertain`
   means weak, ambiguous or insufficient evidence, not a pass. Even `aligned`
   doesn't tell you whether the balance sounds right. Neither diagnostic
   launches Adobe or alters the review.

## Editing and music

- **Event** keeps the full replay when possible. **Velocity** shortens it and
  cuts away sooner. **Cinematic** can use spare wide replay frames as a location
  shot over game audio, never from a camera that starts later. POV fights
  stay at normal speed, with up to 1.2 s of real footage after the last kill.
  Use 120 or 240 fps for half-speed replay ramps; 60 fps replays stay at normal speed.
- On a single play, pin the POV cue first. When offered, **Land replay impact**
  puts the same hit in the second view on a later accent. It trims only the
  replay approach, keeping at least 0.75 s before impact and all POV frames.
  If the recorded pictures cannot fit, release the pin and rebuild.
- The mix checks every distinct POV hit for competing music. It uses one game
  gain per play and merges overlapping music dips. To change the balance, edit
  **Audio Levels** on the action WAV and music layers. The original WAVs and
  raw-only delivery are unchanged.
- Choose a rights-cleared WAV, MP3 or FLAC. Sightline analyzes the first ten
  minutes locally and shows estimated tempo, beats and possible bar and section
  starts. The initial first cue reserves lead-in; it is not a detected beat.
- Review the suggested times for the last kill of each play. **Use detected
  beats** fills unset cues together, preserving your edits. If there is no
  complete fit or the pulse sounds wrong, click individual attacks or type
  absolute milliseconds in the song. **Reset** releases the first cue;
  **Natural** (zero) releases a later one. Bar and section labels are guesses.
- Pins can trim lead-in and replay, never required kills. Final fit uses
  recorded frames. Rebuild with the same song to keep your corrections.
  Sightline never accepts detected cues on its own. See the desktop source
  `docs/research.md` §29.3 for the music tests and limits.
- **Optional, paid:** turn off add-ons, wait for disconnect and use Settings >
  Add-ons to store a restricted, credit-limited ElevenLabs key. Disable clipboard
  history and sync before copying, use **Save clipboard as encrypted music key**
  (not Ctrl+V), then clear the clipboard. Never give a key to a model or an
  MCP tool. Windows protects the saved key for your account, not against other
  software running as you. Re-enable and reconnect. In the edit dialog choose a
  style, confirm the credit charge and choose **Generate once**. Only a fixed
  instrumental brief based on style and duration goes to ElevenLabs. A timeout
  may still cost credits. There is no automatic retry. Saved MP3s stay in
  `%LOCALAPPDATA%\Sightline\music` even if you deny recording. Music generation
  never authorizes a launch. Using your own track needs no key or music service.

## Security and privacy (§28.5)

- On Windows, grants belong to the verified socket owner's executable path,
  size and SHA-256, not its claimed client name. Changed builds need re-pinning
  and reconnection. Re-pinning the same path retains its grants; review them.
  Disconnect or remove the pin to revoke access beyond viewing. Disable the
  listener to prevent viewing too. This is not protection against malware
  running as the same Windows user.

- The token is sent only in the hello on loopback. It never appears in a tool
  result, a tool schema or stderr (tested).
- No tool takes a file path, folder, port or secret. Every input refuses
  unknown fields.
- Bounds are checked before anything is sent: positions finite and within
  ±65536, angles finite, key FOV 1–179, free camera FOV 10–150, key ticks
  whole and within ±(2^53−1), path names 1–64 characters with no control or
  bidi characters, smoothing `linear` or `cubic` only, captures 16–1280 px
  (`window` takes no width), contact sheets 2–16 frames of 16–640 px, movie
  fps 30 (raw only), 60, 120 or 240, 1–1000 distinct key indices.
- Every string in a result is cleaned (control and bidi characters become
  U+FFFD) and every `name` is cut to 64 characters. Tool descriptions that
  return names say they are data, not instructions.
- Refusals come back as `isError` results with `{error: {kind, code, message}}`.
- An edit or movie request whose connection broke mid-request is never sent
  again silently: it returns `internal` / `may_have_been_done`. Read-only
  requests are retried once on a fresh connection.
- Images come back as `image/png` content; the base64 is kept out of the text
  and structured content.

## Limitations

- A discovery file left by a crashed Sightline is skipped only because its
  port refuses the connection (2 s timeout); the process id isn't checked.
- `Movie` replies are passed through as Sightline sends them (cleaned and with
  names cut, but not otherwise checked), so what they reveal is up to the app.
- One request at a time; Sightline itself accepts one client.
- Wrong types, unknown fields and `custom` smoothing are refused by the SDK's
  schema check as JSON-RPC invalid-params errors, not as `isError` results;
  range and combination checks come back as `isError` with kind `bad_request`.
- Only fields literally called `name` are cut to 64 characters; other strings
  (including names under other keys in `Movie` replies) are cleaned but not cut.
- The server runs on an 8 MiB thread: rmcp's request futures overflowed
  Windows' 1 MiB main-thread stack in an unoptimised build.

## Sources

- MCP Rust SDK `rmcp` 3.11.0 (Apache-2.0):
  <https://github.com/modelcontextprotocol/rust-sdk>,
  <https://crates.io/crates/rmcp/3.11.0>, <https://docs.rs/rmcp/3.11.0>.
  `rmcp-macros` is pinned to 3.11.0 in `Cargo.lock` to match.
- MCP specification (stdio transport, tools, `isError`, structured content):
  <https://modelcontextprotocol.io/specification/2025-11-25>.
- Claude Code MCP setup: <https://docs.claude.com/en/docs/claude-code/mcp>.
- Sightline's control protocol: `crates/sightline-remote` and `docs/research.md` §28.

## Licence

MIT; see `LICENSE`.
