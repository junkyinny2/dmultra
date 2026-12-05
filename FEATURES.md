# DM Ultra — Features

**Version: 0.090**

A strictly local, Windows-focused download manager (Rust + tokio + egui) built
toward full-featured Internet Download Manager parity. Everything below was
derived from direct source-code inspection of the `src/` tree (27 modules),
the bundled `browser-extension/`, and the build scripts.

---

## Highlights

1. **Segmented, multi-connection downloads** — files are split across parallel
   connections with per-segment resume, then stitched locally.
2. **Browser video interception** — a "Download this video" pill appears over
   playing HTML5 video in Chrome/Edge, with heartbeat + foreground-window
   safety checks so it never appears anywhere else.
3. **Full streaming-protocol support** — HLS and MPEG-DASH manifest-aware
   download, plus RTSP capture, muxed to a single playable file via FFmpeg.
4. **Every download flow is its own OS window** — Add-URL, progress popouts,
   settings, scheduler and site grabber all run as separate native
   `show_viewport_immediate` viewports (a hard project rule, never an in-app
   pane).
5. **Crash-resilient state** — atomic JSON state file, corruption recovery,
   and automatic migration from the legacy `idm-rs` folder.
6. **Scheduling and queues** — named sequential queues with day-of-week time
   windows and MB-per-hour quotas, plus a global token-bucket speed limiter.
7. **Site grabber** — crawl a site for media/file links (with bounded depth,
   page count and same-origin rules) and hand results straight to the queue.
8. **Batch URL expansion** — `[01-20]` numeric ranges and `{jpg,png}` sets
   expand into whole download lists, including from clipboard contents.

---

## Download Engine (`engine.rs`, `http.rs`, `limiter.rs`, `ftp.rs`)

### Segmented downloads
- Files are split into numbered segments and fetched over **parallel
  connections**; segment bytes are written into the output file at their final
  offsets.
- **Resume via HTTP `Range`**: each segment resumes from its existing byte
  range; completed segments are skipped.
- **`If-Range` validation** (`http.rs`): resumes send `If-Range` with the
  ETag/Last-Modified seen earlier; if the server returns 200 instead of 206
  the file changed, and the affected segment restarts from zero — no silent
  mixing of old and new content.
- **Corruption detection**: overlapping re-downloaded byte ranges are tracked
  in a per-download `HashMap` and compared; mismatched overlap bytes are
  detected and the segment is re-fetched (engine.rs ~L98, L1186).
- **Dynamic chunk splitting**: slow segments can be split further at runtime
  to keep all connections busy.
- **Live connection supervisor**: the engine watches active connections and
  respawns/adjusts them; connection count is configurable per download.
- **Mirror rotation**: on failure the engine rotates to an alternate mirror
  URL for the same download (engine.rs ~L476).
- **Per-download rate limits and connection caps**, configurable from CLI and
  settings.

### HTTP layer (`http.rs`)
- **Digest and Basic authentication** for protected servers.
- **Cookie jar** persisted across requests.
- **Per-scheme proxies** (HTTP/HTTPS/SOCKS settings honored per scheme).
- Conditional-request handling as described above.

### FTP (`ftp.rs` — separate module)
- Minimal async FTP client with **PASV (passive) mode as default**.
- **`REST` + `RETR`** for resumable, per-segment fetches — FTP downloads use
  the same segmented pipeline as HTTP.

### Speed limiting (`limiter.rs`)
- **Token-bucket rate limiter** shared across active downloads.
- **MB-per-hour quota windows** (e.g. cap nightly traffic), with configurable
  hour boundaries (validated 1..=23).

---

## Queueing, Scheduling & Automation (`queue.rs`, `batch.rs`, `hooks.rs`)

### Named sequential queues (`queue.rs`)
- Downloads are assigned to **named queues**; each queue runs its items
  **sequentially** while different queues can proceed in parallel.
- Queues can be **reordered** and **started manually**
  (`start_queue_manual`).
- **Schedule windows** per queue: start/stop times, day-of-week selection;
  the scheduler Save/Clear UI edits them, and closing the scheduler wakes the
  main window immediately (no restart needed).

### Batch expansion (`batch.rs`)
- **Numeric ranges**: `[01-20]` expands to 20 URLs.
- **Alternation sets**: `{jpg,png}` expands per extension.
- Both forms **combine** (e.g. `file[01-20]{jpg,png}`), driven from the Add
  dialog or clipboard batch prompt.

### Webhooks (`hooks.rs`)
- Fan-out of task events — `added`, `started`, `completed`, `failed`,
  `deleted` — to user-configured **HTTP POST webhooks** plus a diagnostic
  log line per event; webhook list is cloned under the state lock so the
  engine never holds it during I/O.

### Clipboard monitoring (`clipboard.rs`)
- Continuously extracts URLs (`http`/`https`/`ftp` schemes) from clipboard
  text and prompts to download one, several, or the whole batch.

### Post-download actions (`postdownload.rs`)
- **Launch a program** after a download completes.
- **Power actions** on completion: exit, shutdown, restart, sleep,
  hibernate — each on a **cancellable countdown**, implemented with Win32 FFI
  including privilege elevation.

---

## Streaming Media (`hls.rs`, `dash.rs`, `rtsp.rs`, `mux.rs`)

### HLS (`hls.rs`)
- Parses **master playlists** and auto-selects the best variant.
- **AES-128 segment decryption** with key caching.
- **Byte-range segments** (`BYTERANGE`) and **`EXT-X-MAP`** fMP4 init
  segments are fetched and prepended.
- Segments download with **4-way concurrency**, then concatenate.

### MPEG-DASH (`dash.rs`)
- Picks the **best representation** from the MPD.
- Full **`SegmentTemplate` expansion**: `$RepresentationID$`, `$Number$`,
  `$Time$` — including **timeline** and **fixed-duration** math, with
  ISO-8601 duration parsing.
- Fetches init segment + media segments and concatenates them.

### RTSP (`rtsp.rs`)
- Full **DESCRIBE → SETUP → PLAY** handshake.
- **RTP-over-TCP interleaved** transport.
- Captures the first media track.

### Muxing (`mux.rs`)
- **FFmpeg auto-discovery** chain: configured path → `PATH` → `C:\ffmpeg\bin`
  (mux.rs L15–28).
- **A/V muxing** of the demuxed streams into a single playable file.

### Site grabber (`grabber.rs`)
- Crawls a site for media/file links with hard limits: **max 200 pages, 2,000
  links**, configurable depth, **same-origin only** — then queues the results.
- **File-type rules** (`filetypes.rs`): `R0*`/`R1*` wildcard rules
  (reject/accept patterns) over a built-in `DEFAULT_FILE_TYPES` list of media
  and document extensions.

---

## Browser Integration (`browser.rs`, `nmh.rs`, `overlay.rs`, `clipboard.rs`, `browser-extension/`)

### Chromium extension (MV3, Chrome/Edge)
- Watches link clicks and forwards matching URLs via **native messaging**
  (`content.js`, `background.js`).
- Media detection covers **URL-extension matching** *and* response
  **`Content-Type`** (`onBeforeRequest` + `onResponseStarted`), so
  MSE/`blob:` streamed video is caught too.
- Fixed extension ID (`EXT_ID`, derived from the pinned `EXT_KEY`) and
  manifest version locked to the app version (`CARGO_PKG_VERSION`, DECISIONS
  D-014, with a test asserting it).
- **Right-click context menus** (`background.js` L463–499, rebuilt
  idempotently on `onInstalled`): *"Download with DM Ultra"* (on a link),
  *"Grab download links from this page"* and *"Download videos from this
  page"* (page actions that feed the site grabber / video scan).

### Packaging & installation — all hand-rolled in `browser.rs`
- **CRX3 builder** (`build_crx` L386) with a hand-written ZIP writer and a
  small **CRC32** implementation (L195) — no external zip/cryptography
  dependency; the pinned `EXT_KEY` keeps the extension ID stable on every
  machine.
- **XPI builder** (`build_xpi` L295) produces the Firefox package from the
  same MV3 manifest; the Gecko-side ID is `dmultra@dmultra.local` (L520).
- **Firefox/Waterfox profile discovery**: scans `profiles.ini` (L301–304,
  L508, L643) to locate installed profiles for extension/NM-host install.
- **Five-browser native-messaging registry sweep** (L144–153): registers
  `NativeMessagingHosts\com.dmultra.nm` under HKCU for Chrome, Chromium,
  Edge, Mozilla (Firefox) and Waterfox in one pass.

### Native messaging host (`nmh.rs` → `dmultra-nmh.exe`)
- Tiny console-subsystem binary spawned by the browser inside its
  **AppContainer sandbox**; deliberately dependency-light — it reads one
  length-prefixed JSON message, writes the URL to the **pending queue** (the
  only path it needs, granted to ALL APPLICATION PACKAGES), replies, and
  exits. Trace log at `pending/nm-trace.log`.
- **Message-size guard** (L121): empty frames and anything over **1 MB**
  (1 000 000 bytes) are rejected — a misbehaving host can't pump unbounded
  data into the queue.
- Registered under `HKCU\...\NativeMessagingHosts\com.dmultra.nm` for all
  five browsers above.

### Pending-queue pickup & overlay
- A running GUI picks intercepted URLs up within **~0.4 s** and opens the
  Add-URL dialog; if the GUI isn't running, the host **launches it**.
- **Pending items expire after 60 s** (`PENDING_MAX_AGE`, L706/L782) so a
  stale heartbeat or abandoned URL never pops a dialog much later.
- Everything is local — **no network listener** anywhere in the chain.
- **Video overlay pill** (`overlay.rs`): a Win32/GDI labelled pill (download
  glyph + "Download this video" + chevron) drawn over the playing video.
  Safety gates: heartbeat file `overlay.json` treated as a heartbeat not a
  setting (write-then-rename by the host, deleted when older than ~6 s
  `STALE_AFTER`), the foreground window must belong to a known browser
  process (`BROWSER_EXES`) and still contain the reported video rect — so it
  never flashes at stale coordinates or over non-browser apps.

### Clipboard pickup
- **Extensionless-URL probe** (`clipboard.rs` L52–88): when a copied URL has
  no file extension and the `clipboard_probe` setting is enabled, a **HEAD
  request (10 s timeout)** checks whether it actually serves a downloadable
  file before offering the download — no blind GETs.

### Tray / window hygiene
- Minimizing the main window **parks it off-screen at (-32000, -32000)**
  (L1184, L1838) instead of hiding it, and reopening restores the exact
  saved placement via `SetWindowPlacement` (L1445, L2193–2248) — the window
  never loses its geometry and never flashes in the taskbar animation.

---

## User Interface (`gui.rs`, `options.rs`, `overlay.rs`, `ui.rs`, `startup.rs`, `i18n.rs`, `logfile.rs`)

### Window model (hard rule — separate OS windows)
- Add-URL/File Info, Settings, Scheduler, Site Grabber, search, column
  settings and **per-download progress popouts** each run as their own native
  egui viewport via `ctx.show_viewport_immediate` (gui.rs L4014, L4146,
  L4397, L4611, L4787) — never an in-app pane.
- Progress popouts are positioned beside the main window and adopted as Win32
  owned windows (`popout_win::adopt`, `GWL_HWNDPARENT`) so they never sink
  behind it; positions persist.

### Progress display
- Three surfaces: CLI multi-bar renderer with per-stream rates and ETA
  (`ui.rs`), the main-window native panel, and the detachable progress
  popout tracking live downloads.

### Settings (`options.rs`)
- **Nine-page, searchable settings dialog** (PageId-driven), including:
  - **Doctor page**: environment self-check & one-click repair — Run
    diagnostics, Copy report, Open folder.
  - **WinINET proxy import**: reads the system proxy configuration instead of
    re-entering it.
  - Per-download connection counts, rate limits, queues and schedules.

### Resilience & polish
- **State persistence**: `%APPDATA%\dmultra\state.json` (queue, schedules,
  column layout, settings), atomic writes, crash recovery, and automatic
  migration from the legacy `idm-rs` folder.
- **Rotating log file** (`logfile.rs`): size-based rotation, durable trail
  for support/crash triage.
- **Global panic hook** routes Rust panics into the log file.
- **i18n** (`i18n.rs`): loads `locales/<lang>.json` translation tables at
  startup.
- **Autostart** (`startup.rs`): opt-in HKCU Run-key registration at sign-in,
  no elevation required.
- Site logins and save-path derivation are part of persisted state
  (`state.rs` L185–237).

---

## Project hygiene notes

- Two binaries are deployed: `dmultra.exe` (GUI/CLI) and `dmultra-nmh.exe`
  (native messaging host).
- Strictly local: no accounts, no API service, no RSS/plugins/torrent — link
  interception, engine, and integrations are all local-file/Win32 based.
- One-command test gate: `.\checkpoint.ps1 test -StopApp` (cargo test +
  extension `node --test` + drag-profile test).