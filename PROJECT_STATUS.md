# DM Ultra - Project status (READ THIS FIRST)

Resume order for a new conversation (do not ask the user to re-explain the project):

1. `AGENTS.md` - permanent rules: build, deploy, git, and the HARD rule that every
   download window is its own OS-level window.
2. `PROJECT_STATUS.md` - this file: exactly where things stand right now.
3. `TASKS.md` - finished / in progress / next, with the command that proves each item.
4. `DECISIONS.md` - why the code is shaped the way it is; do not re-litigate or
   "simplify" a locked decision.
5. `CHANGELOG.md` - one-line release index. `PROGRESS.md` - the full per-version
   history (it is the source of truth for what shipped; `PARITY_PLAN.md` checkboxes
   are stale for phases 2-8).

Last checkpoint: 2026-12-08 13:46 - v0.092 released: fixed v0.091 regression (Waterfox/Firefox overlay never appeared); restored visible_browser_contains fallback + 5 sample points; rust 66/66 ext 18/18; deployed, tagged, pushed, zipped [git e39536a master, dirty=1, VERSION 0.092]
Refresh: `.\checkpoint.ps1 save -Note "what just changed"`
Briefing: `.\checkpoint.ps1 status`
Self-check: `.\checkpoint.ps1 verify` (fails if a memory file is missing, thin or stale)
Suites: `.\checkpoint.ps1 test -StopApp` (cargo + extension + drag harness, one line each,
        exit code = red suites; `-SkipGui` drops the cursor-dependent harness)

## 1. What we are building

DM Ultra: a from-scratch, multi-threaded download manager written in Rust (tokio
engine + eframe/egui GUI) for Windows, being brought to feature parity with Internet
Download Manager (`PARITY_PLAN.md`). Strictly local use: no IDM branding, no RSS,
no plugins, no BitTorrent, no eD2K, no accounts, no API service. Two binaries:

- `dmultra.exe` - Windows GUI-subsystem app (no console; `println!` panics here),
  hosts the download engine in-process. Run with no arguments to open the window.
- `dmultra-nmh.exe` - console-subsystem native messaging host spawned by Chrome/Edge.

## 2. Where everything lives

| Path | What it is |
|---|---|
| `C:\dmultra\dmultra-base` | The only buildable tree (Rust + egui version). Working dir. (Older notes say `C:\dmultra-base`; that path was the pre-move layout and no longer exists.) |
| `C:\dmultra` | Deploy target: `dmultra.exe` + `dmultra-nmh.exe`. Has a Defender exclusion because ASR blocks new unsigned exes. |
| `C:\dmultra\unused\.git` | The real git directory. The cleanup moved it out of `C:\dmultra`, which broke this worktree - see 7.9. |
| `C:\dmultra\unused\releases` | Historical release zips (`dmultra-v0.064.zip` .. `dmultra-v0.073-20261105.zip`). |
| `C:\dmultra\dmultra-base\reference` | IDM reverse-engineering material (ghidra output, `desktop_strings*.txt`, `browser-key.xml`). |
| `C:\dmultra\dmultra-base\unused` | Items moved out of the clean tree, including the six `test-*.ps1` regression scripts. Explained in `UNUSED_FILES_LOG.md`. |
| `%APPDATA%\dmultra` | Runtime state: `state.json`, `logs\dmultra.log` (5 MB rotate), `pending\*.json` (browser queue + `overlay.json` heartbeat), `panic.log`. Migrated automatically from the legacy `idm-rs` folder. |

## 3. Current state (measured on 2026-11-24, not remembered)

| Check | Result |
|---|---|
| `.\build.ps1 check` | `Finished`, 0 errors, 82 warnings (the accepted baseline; +2 from the v0.093 liveness probe). |
| `.\build.ps1 test` | **66 passed, 0 failed** - re-run 2026-12-09 after the v0.093 download-liveness gate. |
| `node --test browser-extension/background.test.js browser-extension/content.test.js` | **21 pass, 0 fail** (v0.093 added the liveness-probe test + the not-loaded fallback / takes-over-when-up content tests). |
| `.\checkpoint.ps1 test -StopApp` (v0.086) | exit 0: `rust unit tests 45 passed, 0 failed`, `extension tests 17 of 17 pass, 0 fail`, 44 drag frames median 0.2 ms. Measured 2026-12-02. |
| v0.086 live probe | `C:\tmp\probe_overlay_v086.ps1` against the deployed exes: pill visible 190x32, `preview frame decoded: 64x36`, menu opens 420x244 (header + 3 rows), row click logged `queued: M3U8 - 1920x1080 -> Overlay probe (1080p).ts`, and the overlay correctly refused to show while the console (not Chrome) owned the foreground. Measured 2026-12-02. |
| v0.093 live probe | A native-messaging frame `{"action":"probe"}` written into the deployed `dmultra-nmh.exe` returns `{"ok":true,"guiRunning":false}` with the GUI down, `{"ok":true,"guiRunning":true}` with `dmultra.exe` running, and `false` again after it is stopped - the liveness signal the extension gates download interception on. Measured 2026-12-09. |
| Frame cost by mode (`test-window-drag-profile.ps1`, v0.078) | 44 drag frames median 0.1 ms, idle median 0.6 ms, exit 0 - measured with VS Code maximized over the desktop, which the harness handles by escalating to the topmost band (7.23). v0.077 was 259 drag frames at 0.1 ms (max 1.4 ms), idle median 0.7 ms; v0.076 was 0.2 ms plain / 0.6 ms with a popout. **Re-measured 2026-12-02 on the deployed v0.083: 135 drag frames median 0.2 ms (max 0.5 ms), idle median 1.2 ms, exit 0**; `checkpoint.ps1 test -StopApp` reported 43 drag frames median 0.2 ms and 37 idle frames median 1.0 ms, exit 0. |
| GUI end-to-end scripts | On 2026-11-24 against the deployed v0.079 binaries, and now asserting the **shell's real UIA taskbar buttons** instead of `WS_EX_TOOLWINDOW`: tray-only-transition **11/11** and minimize-modes **16/16** (traces print `taskbarButtons=1:dmultra - 1 running window` in the two taskbar modes, `taskbarButtons=0:` in tray-only). minimized-progress 6/6, minimized-capture exit 0, single-instance 4/4 also re-run on v0.079; placement 7/7 and startup-registry 6/6 were last measured 2026-11-19 on v0.077. Each runs in a fresh shell (`Add-Type` collides in a reused one) and needs the previous instance stopped **first**. |
| `.\checkpoint.ps1 test -StopApp` (v0.079) | exit 0: `rust unit tests 31 passed, 0 failed`, `extension tests 9 of 9 pass, 0 fail`, `44 drag frames median 0.1 ms`, 102 idle frames median 0.5 ms. `-SkipGui` runs the same two non-desktop suites. Measured 2026-11-24. |
| v0.081 live probe | `unused\probe-popout-caption.ps1` against the deployed v0.081: **13/13 PASS** - the real "Download status" window has `WS_SYSMENU`/`WS_MINIMIZEBOX`/`WS_MAXIMIZEBOX` and no `WS_EX_TOOLWINDOW`; `SC_MINIMIZE` -> `IsIconic` -> restore; `SC_MAXIMIZE` -> `IsZoomed`; the main window carries `WS_EX_TOPMOST` with `config always-on-top 1` and not with `0`. State is backed up and restored. Measured 2026-12-02. |
| v0.082 live probe | `unused\probe-popout-onscreen.ps1` with `window_positions."add-url"` and `"dl-progress-last"` seeded at (3000,300) on a 1920-wide desktop: the real Add URL window opened at (717,388) and the real download status window at (1404,220), both on screen, and `WINDOW ignoring off-screen saved position for "add-url"` was logged once (deduped). **6/6 PASS**. `unused\probe-addurl-click.ps1` clicks the actual toolbar button with the user's stale `add-url` position still saved: dialog at (717,388), on screen, 1 guard log line. Both measured 2026-12-02. |
| v0.083 live probes | `unused\probe-nmh.ps1` writes one native-messaging frame into `dmultra-nmh.exe`: host replies, pending request consumed, GUI opens File Info **on screen** (proves Chrome's half of the chain without Chrome). `unused\probe-ext-sync.ps1` restores the stale 0.28.0 extension copy into `Downloads\browser-extension`, launches the GUI, and asserts the files become 0.28.2 (hashes match the deployed copy), one `EXT refreshed stale installed extension copy` line, and no rewrite on the next launch: **4/4 PASS**. `checkpoint.ps1 test -SkipGui` green (35 unit tests, 9/9 extension). The drag harness could not engage its synthesized drag on 2026-12-02 once Chrome held the foreground (it throws before measuring; the same frame path measured 0.1-0.2 ms in the v0.081/v0.082 runs). Measured 2026-12-02. |
| Release binaries | `C:\dmultra\dmultra.exe` 17,745,408 B (SHA256 `5C9C5856...`) and `C:\dmultra\dmultra-nmh.exe` 509,952 B (SHA256 `BE568B83...`), built 2026-12-09 from `VERSION` 0.093. The title bar reads "DM Ultra v0.093". File/ProductVersion 0.28.10.0 (package version, D-014). Both files carry the `ALL APPLICATION PACKAGES` read-and-execute grant (D-018). NOTE: built with the in-progress `src/overlay.rs` quality-grouping work present in the working tree (uncommitted, not part of the v0.093 tag). Older binaries kept for A/B: `C:\dmultra\unused\dmultra-v0077.exe`, `C:\dmultra\unused\dmultra-v0078.exe`. |
| Version strings | `Cargo.toml` 0.28.10 = `EXT_VERSION` (`env!("CARGO_PKG_VERSION")`) = generated and on-disk extension manifest 0.28.10. `VERSION` 0.093 is the release counter (title bar, About, tags) and is deliberately independent of the package version - see D-014. |
| Git | On `master`, reached with `git checkout --ignore-other-worktrees master`: the branch was locked to the stale `C:/dmultra/unused` worktree, which is why HEAD was detached. v0.086 release commit `d18581b`, tag `v0.086`; earlier tags `v0.080`..`v0.085`. `unused/` and `reference/` are ignored (D-019); the eight `test-*.ps1` scripts are tracked. Remote `https://github.com/junkyinny2/dmultra.git`; other branch `tauri-gui` (abandoned non-egui GUI). |
| Release zips | `C:\dmultra\unused\releases\dmultra-v0.074-20261119.zip` .. `dmultra-v0.086-20261202.zip` - each the source tree plus both exes under a `dmultra-vX.YYY/` folder. `dmultra-v0.086-20261202.zip` has 111 entries (built from tag `v0.086`); both exes match the deployed files (SHA256 `3BB59F4D...` and `1F1FC38E...`). |
| Deployed browser integration | `C:\dmultra\browser-extension\` (`content.js` 35,074 B with the v0.093 liveness gate; `background.js` 21,333 B with the v0.093 probe/broadcast; `manifest.json` 0.28.10) plus `dmultra-chrome.zip/.crx` and `dmultra-firefox.xpi`, regenerated on 2026-12-09 by running `C:\dmultra\dmultra.exe browser`. The Chrome-loaded copy at `C:\Users\Stewball\Downloads\browser-extension` was refreshed to the same 0.28.10 files by `sync_installed_extension_copies`; the browser still needs one `chrome://extensions` -> Reload to run the new service worker + content script. |
| Published | Pushed 2026-12-02: `origin/master` contains the v0.084..v0.086 releases plus their docs, and the tags `v0.080`..`v0.086` are on GitHub. Proof: `git --no-pager ls-remote --heads --tags origin` lists `refs/tags/v0.086`. |

## 4. Architecture (25 modules, `src/`, line counts as of 2026-11-18)

| Module | Lines | Responsibility |
|---|---:|---|
| `engine.rs` | 1530 | Segmented multi-connection engine: chunk split (default 8, `MIN_PART_SIZE` 1 MiB), dynamic re-split of the largest remaining chunk, 64-byte overlap verification, `Range` resume with `If-Range`, part files + assembly with 49x200 ms sharing retries, `Outcome`/`JobOptions`/`Job`/`Shared`. |
| `gui.rs` | 5739 | eframe app: download list, toolbar, tray, popouts (`render_details`, `render_add_url`, delete confirm, grabber, scheduler), `centered_popup_pos`, `POPOUT_CHROME_W/H`, `frame_seq`, `open_download_file` (shell open verb), minimize-mode change handling (D-026). |
| `options.rs` | 3368 | Settings dialog as its own OS window (`dm-settings`), theme palette, per-host limits, proxy, post-download + antivirus sections. |
| `main.rs` | 879 | CLI (`add list resume pause remove queue schedule limits config monitor clean gui browser nm`), `--background`, single-instance handoff, panic hook, shared tokio runtime. |
| `browser.rs` | 1931 | Extension source + manifests embedded in the binary, NM host registration (`com.dmultra.nm`), pending queue (`take_pending`, 60 s max age), `spawn_busy_waker` (self-clocking), AppContainer ACL grants, main-window park hook and `ITaskbarList` tab control (D-025). |
| `state.rs` | 704 | `State`/`Settings`/`DownloadRec`/`ChunkRec`/`Webhook`/`Proxies`/`Quota`, `schema` + `migrate()`, atomic save via `state.json.tmp`, corrupt file -> `state.json.corrupt`, `derive_save_path`. |
| `http.rs` | 511 | Hand-rolled HTTP/1.x client, digest (Basic/Bearer) auth, proxies. |
| `manager.rs` | 437 | GUI-facing manager: `start/stop/set_connections/start_queue/reap`, `DownloadStats` (`ProgressSink`), `lock_ui()` (the ONLY safe GUI-side state lock). |
| `overlay.rs` | 1942 | Native topmost labelled "Download this video" pill (glyph + text + chevron) and a VDH-style media panel: preview thumbnail, title/duration/site, 40 px quality rows with badges and detail, audio tracks, click-to-queue with a tested human file name; the dropdown grows leftward from the pill's fixed edge; `poll_file()` parses only a changed `overlay.json`; verifies the foreground window is a browser and the rect still matches; `STALE_AFTER` heartbeat. |
| `limiter.rs` | 180 | Global token-bucket speed limiter (KB/s * 0x400; fallback 10240 B/s) + MB-per-hour quota. |
| `postdownload.rs` | 257 | After-download program (`%file%` `%folder%` `%filename%` `%url%`), antivirus hook, power actions with cancellable countdown, `DMULTRA_TEST_NO_POWER=1`. |
| `queue.rs` | 234 | Named queues + scheduler (start/stop times, days of week, one-shot, on-finish action). |
| `clipboard.rs` | 210 | Clipboard polling + prompt. |
| `startup.rs` | 220 | HKCU Run value `DM Ultra` -> `<exe> --background`, self-repair on launch. |
| `ftp.rs` | 183 | Hand-written async FTP (USER/PASS, TYPE I, SIZE, PASV, REST, RETR). |
| `grabber.rs` | 244 | Site grabber crawl + link filtering. |
| `batch.rs` | 70 | URL expansion: numeric ranges `file[01-20].zip`, `{a,b}` alternation. |
| `hls.rs` | 330 | HLS VOD m3u8 (highest variant, 4 segments at a time). |
| `dash.rs` | 252 | DASH `.mpd` + optional FFmpeg remux. |
| `rtsp.rs` | 340 | RTSP/RTP-over-TCP recording, MMS HTTP fallback. |
| `nmh.rs` | 196 | Native messaging host: read one message, write the pending file, launch DM Ultra if it is not running. |
| `ui.rs` | 208 | `ProgressSink` shared by CLI bars and the GUI. |
| `hooks.rs` | 87 | Task event fan-out: log line + webhook POST. |
| `logfile.rs` | 110 | Rotating log + `panic.log` hook plumbing. |
| `filetypes.rs` | 134 | Default/capture file-type lists. |
| `i18n.rs` | 37 | English-only string loader (`locales/en.json`). |

Data flow (browser click to bytes on disk):

`content.js` intercepts -> `background.js` -> `dmultra-nmh.exe` writes
`%APPDATA%\dmultra\pending\<id>.json` (write-then-rename) and starts the app if
needed -> the GUI reads the pending queue every frame (`browser::take_pending`) ->
`Manager::start` (per-host connection cap, `JobOptions`) -> `engine::run` ->
`DownloadStats` polled each frame -> list rows + the progress popout ->
`postdownload::on_complete` -> `hooks::notify` (log + webhooks) -> `State::save`.

## 5. Just finished (v0.093 - committed, tagged, zipped, deployed 2026-12-09)

- v0.093 (2026-12-09): a download-link click is only taken over when DM Ultra is
  actually running. The content script used to `preventDefault()` **every** download
  link and hand the URL to the native host, so with DM Ultra closed the browser's own
  download was cancelled and nothing downloaded at all - the user had to launch DM
  Ultra first for any download to happen. The click handler now consults a cached
  liveness flag (`dmultraLoaded`) and only intercepts when it is true; otherwise the
  click is left alone and the browser downloads the file normally. The flag is kept
  fresh by the service worker, which probes the native host
  (`{"action":"probe"}` -> `{"ok":true,"guiRunning":<bool>}`, answered by
  `gui_running()` in both `nmh.rs` and `browser::host_loop`) and broadcasts the result
  to every page; the content script re-asks on load and every 10 s. A probe that
  cannot reach the host is treated as "not loaded" so the browser always falls back.
  The context-menu "Download with DM Ultra" stays unconditional (explicit user choice;
  the host auto-launches the GUI for it). Rust 66/66, ext 21/21; live probe proved
  `guiRunning` false/true/false across GUI down/up/down. D-035.

## 5a. Earlier releases (v0.074 .. v0.092)

- v0.084 (2026-12-02): the video "Download this video" popup is visible and broad.
  The overlay was a 26x26 arrow icon (present but unnoticeable) and only URLs ending
  in a media extension raised it, so MSE/`blob:` videos (YouTube, many DASH/HLS
  players) never got the panel; the GUI also re-parsed `overlay.json` every frame
  (the `OVERLAY ignored update` flood). `overlay.rs` now paints a labelled 190x32 pill
  (download glyph + "Download this video" + chevron) with a 320-wide quality menu as a
  separate topmost `WS_EX_LAYERED | WS_EX_NOACTIVATE` window; `overlay::poll_file()`
  parses only a changed heartbeat and hides on `videoOverlayHide`/stale;
  `background.js` adds `webRequest.onResponseStarted` content-type sniffing (manifests
  > whole files > segments, `.ts`/`.m4s` ignored). Extension 10/10, Rust 35/35,
  check 0 errors/80 warnings, both exes deployed, extension regenerated to 0.28.3 and
  the Chrome-loaded copy refreshed. **Live probe: the real `DMUVideoOverlay` window was
  visible over the video** (190x32 at its top-right). Chrome still needs one Reload.
  D-031.

- v0.083 (2026-12-02): Chrome link clicks did nothing while the clipboard path
  worked. The host and the GUI were proven fine (one injected native-messaging frame
  opened File Info). Chrome was running a **stale 0.28.0 copy** of the unpacked
  extension loaded from `Downloads\browser-extension`; the manifest `key` pins the
  extension id, so the old copy stays allowed and the browser never looks at the
  deployed folder. `browser::sync_installed_extension_copies()` now refreshes every
  installed `browser-extension` folder found in the Chrome/Beta/SxS/Edge/Brave/
  Chromium profile databases, at GUI startup and from `dmultra browser` (D-029).
  Probe 4/4; the user's copy was synced (backup kept); Chrome needs one Reload.
- v0.082 (2026-12-02): fixed "Add URL does nothing / browser link starts nothing".
  Remembered popout positions are now validated against the attached displays before
  they are used: the user's `add-url` position was `[2627, 436]` on a 1920-wide
  desktop, so the File Info window (which browser captures open when "Ask before
  downloading browser links" is on) was created off-screen. `saved_position`, the
  progress popout's per-ID/`dl-progress-last` positions and the Options position all
  fall back to centring now and log `WINDOW ignoring off-screen saved position`.
  Probe 6/6 (real windows on screen), caption probe still 13/13. D-028.
- v0.081 (2026-12-02): the "Download status" window has the standard minimize /
  maximize / close caption buttons - the popout hook no longer turns it into a
  `WS_EX_TOOLWINDOW` (a tool window only offers X) and forces
  `WS_SYSMENU | WS_MINIMIZEBOX | WS_MAXIMIZEBOX`. Because popouts are topmost and
  `ShowWindow(SW_MAXIMIZE)` cannot expand a topmost window on this shell, the popout
  wndproc answers `SC_MAXIMIZE` with `SetWindowPlacement(SW_SHOWMAXIMIZED)` (D-027).
  Options -> General -> Behavior gained "Always on top"
  (`Settings.always_on_top`, CLI `config always-on-top`), applied at creation and
  live via `ViewportCommand::WindowLevel`. Probe 13/13, tests 34/34.

- The "Download status" popout **Open** button and the list's "Open File" now use the
  shell open verb (`ShellExecuteW "open"`, plain FFI in `gui.rs`) instead of
  `explorer.exe <path>`, which only ever opened the containing folder. Shared helper
  `DmApp::open_download_file` reports the result in the status bar and logs an `OPEN`
  line; `open_action_blocker` disables Open with a tooltip until the file exists.
  New `gui::open_action_tests` (3 tests).
- `src/state.rs` no longer uses `println!`: this binary has no console, so a stderr
  write fails and `println!` panics, killing the process. A panic hook now writes
  `panic.log` under the app-data dir; diagnostics go to the log file, never stderr.
- v0.067's self-clocking busy-waker was completed (only the GUI half had landed, so
  v0.066 did not actually compile): `spawn_busy_waker` takes `frame_seq` and keeps at
  most one synthetic wake in flight (2 s fallback), so input and `WM_CLOSE` are no
  longer starved. Measured close latency 401 ms.
- v0.075 (browser extension): `content.js` attaches the video `MutationObserver` only
  once `document.documentElement` exists (it runs at `document_start`, and observing a
  null root threw); a stream with no declared quality is labelled with the resolution
  the player is actually playing (`MP4 - 1920x1080`); and while the button is visible
  the extension re-sends the overlay update every 2 s, the cadence `overlay.rs`
  (`STALE_AFTER` 6 s) always assumed but `content.js` never sent. `EXT_VERSION` is now
  `env!("CARGO_PKG_VERSION")`, which closes D-014. Extension 9/9, Rust 29/29.

## 6. Open work (details and priority in `TASKS.md`)

1. The browser extension has to be reloaded (chrome://extensions -> Reload) so the
   v0.093 `content.js` (liveness gate) and `background.js` (probe/broadcast) and the
   0.28.10 manifest are the ones running; the sync already rewrote the Chrome-loaded
   copy at `Downloads\browser-extension`. Then a download-link click should download
   normally with DM Ultra closed and be taken over only when DM Ultra is running.
2. Docs drift: `README.md` still advertises RSS (there is no RSS code in `src/`) and
   `PARITY_PLAN.md` checkboxes lag far behind `PROGRESS.md`.
3. 82 compiler warnings are the standing baseline.

## 7. Errors hit and how they were fixed (do not re-derive these)

| # | Symptom | Cause | Fix (where) |
|---|---|---|---|
| 7.1 | App died silently after a download | `println!` in `state.rs` panics: GUI-subsystem exe has no console, so the stderr write fails | Log to the rotating file + panic hook writing `panic.log` (`logfile.rs`, v0.074) |
| 7.2 | Whole app busy-spun at ~75% CPU and froze when the progress popout tracked a live download | `show_viewport_deferred` child paint scheduling in eframe 0.27 | Use `show_viewport_immediate` and paint the popout inside the root frame (AGENTS.md table) |
| 7.3 | UI thread deadlock when a download and the window both wanted state | tokio `blocking_lock` on the GUI thread | `Manager::lock_ui()` - bounded spin on `try_lock_owned` (`manager.rs:267`) |
| 7.4 | Progress popout stuck at 0% while the main window was minimized | Immediate viewports only paint with the parent frame, and eframe skips frames for minimized/hidden windows | Synthetic `WM_SIZE` wake from `browser::spawn_busy_waker` (500 ms idle pulse when hidden) |
| 7.5 | Popout frozen for minutes after a download finished; one core at ~45% | Waker posted a wake every 100 ms but a frame costs ~200 ms, so the Win32 queue grew unbounded and starved mouse input and `WM_CLOSE` | Self-clocking waker: re-post only after `frame_seq` advanced, 2 s fallback (v0.066/0.067) |
| 7.6 | 100-215 ms stalls installing popout hooks | `EnumWindows` + `GetWindowTextW` blocks ~100 ms on driver/IME windows (`NVOGLDC invisible`, `Default IME`) | Cache the handle and validate with `IsWindow`; scan only this process' own top-level windows (v0.064/0.065) |
| 7.7 | Title-bar X took 300 ms (worst 3.4 s) to close a popout | Close request had to travel through the eframe event loop | Subclass the popout wndproc and `ShowWindow(SW_HIDE)` inside `WM_CLOSE` before forwarding (v0.064) |
| 7.8 | Two progress windows with the same title: only one got instant close | `FindWindowW` returns only the first match | Hook every own-process window that matches the title (v0.065) |
| 7.9 | `git status` said "not a git repository" in `C:\dmultra-base` | The cleanup moved `C:\dmultra\.git` to `C:\dmultra\unused\.git`, so this worktree's `gitdir:` pointer file was gone | Recreated `C:\dmultra-base\.git` containing `gitdir: C:/dmultra/unused/.git/worktrees/dmultra-base` on 2026-11-18; `git status` works again. Revert by deleting that one file if you prefer no git here. |
| 7.10 | Browser clicks opened the Add-URL window even with auto-download on | The old `browser_auto_download` flag had the inverse meaning and a serde alias carried the old value through | Alias removed; option is now "Ask before downloading browser links", default off (v0.043) |
| 7.11 | Sub-window positions never persisted | Position was saved mid-drag and that save was skipped | Save only after a real move (v0.039) |
| 7.12 | `src/state.rs` was 1.7 MB and unparseable by tools | ~770 KB of corrupted byte noise inside doc comments | Repaired 7 lines, file is now 22 KB / 704 lines (v0.031) |
| 7.13 | Minimize to tray never took effect | Windows reports a minimize as a zero-sized resize, which eframe drops, so the app never saw the minimize | The frame waker also wakes the app while tray-only mode waits for the minimize (v0.051) |
| 7.14 | Native messaging silently did nothing | Registry written to the Firefox-style `NativeMessaging\Hosts` path | Must be `HKCU\Software\Google\Chrome\NativeMessagingHosts\com.dmultra.nm` (one word) |
| 7.15 | Browser integration blocked on this machine | Defender ASR + AppContainer for NM hosts; `HKCU\Software\Policies` is ACL-locked | Keep the `C:\dmultra` exclusion and the ALL APPLICATION PACKAGES grants on `C:\dmultra` and the pending dir |
| 7.16 | Dragging the window was choppy, clicks felt ignored, the app ran at ~5 fps | `apply_titlebar_theme` called `EnumWindows` once per frame; one sweep of ~340 top-level windows costs ~200 ms inside win32k on this machine, and Windows runs a title-bar drag in a modal loop on the GUI thread, so the drag could only advance one frame per step (~400 ms/step with a popout open) | Cache the sweep and skip it - plus the hook sweep and every file / registry / clipboard / state read - while `main_window_dragging()` is true (`gui.rs::native_win::ChromeCache`, v0.076, D-021). Measured 402 ms -> 0.6 ms per frame |
| 7.17 | `test-window-drag-profile.ps1` said "no drag frames" and the window never moved | Not an app bug: `GetWindowRect` includes the invisible resize border, and Excel's window was sitting over the caption, so the synthesized click landed in Excel | The harness raises our window first, finds the caption with `WM_NCHITTEST`, verifies with `WindowFromPoint` + `GetAncestor`, escalates to `SwitchToThisWindow` when `SetForegroundWindow` is refused, and throws if the window never moved |
| 7.18 | `test-single-instance.ps1` could not start: "cannot find C:\dmultra-base\dmultra.exe" | The script still pointed at the repo root, a pre-cleanup layout; the repo tree holds no binaries | Point it at the deployed `C:\dmultra\dmultra.exe` (v0.076) - 4/4 PASS after the change |
| 7.19 | `test-minimize-modes.ps1` failed 3 checks, `test-minimized-progress.ps1` 2, `test-minimized-capture.ps1` threw at its minimize step | The scripts asserted `IsIconic`. Since v0.073 (D-007) the tray modes park the window at (-32000,-32000) while keeping it `WS_VISIBLE` (and "tray only" adds `WS_EX_TOOLWINDOW`), so it is never iconic - the app was right, the assertion was stale | Assert "out of sight" (iconic OR hidden OR off-screen) plus the presence of the taskbar button: `IsOutOfSight` / `HasTaskbarButton` in each script. All three now exit 0 |
| 7.20 | After the fix, the "taskbar" check failed on one run and passed on the next with the same binary | Not a flake: `gui.rs:2348` parks the window in *any* mode while a popout is open, and a leftover download in `state.json` had its 'Download status' window open at startup on the first run | The script now counts the app's own titled top-level windows before minimizing and expects a real iconic minimize only when that count is 0 (`unused\probe-taskbar.ps1` proved it) |
| 7.21 | Clicking the taskbar icon of a hidden (parked) main window did nothing | A parked window stays `WS_VISIBLE` and non-iconic - that is what keeps its taskbar button and keeps eframe painting the popouts - so the shell believes it is open and its button click sends `SC_MINIMIZE`, never `SC_RESTORE`; the hook intercepted that as a minimize and parked it again, and even a hook restore was undone by the GUI's own "a hidden window must really be hidden" safety net on the next frame | While parked, `SC_MINIMIZE` **or** `SC_RESTORE` (and any `WM_ACTIVATE`) means "show it": `wakeup::restore_from_park` unparks, sets `RESTORE_REQUESTED` and posts the synthetic resize, and `DmApp::update` consumes `browser::main_window_restore_requested()` in the same frame (v0.077, D-023). Proved through the shell's own UIA taskbar button and asserted by two new checks in `test-minimize-modes.ps1` |
| 7.22 | `test-single-instance.ps1` failed its first check on v0.077 after passing 4/4 on v0.076 | Not an app change. The script asserted `NOT IsWindowVisible` for a `--background` launch - the pre-v0.073 hide semantics - while a background launch parks as `visible=True at=(-32000,-32000)`. `unused\probe-bg.ps1` run against the deployed 0.077 **and** the saved `C:\dmultra\unused\dmultra-v0076.exe` gives both binaries the identical settled state, and the not-visible state exists only 230-350 ms after the window is created (eframe's anti-flash), so the old check passed only when its 150 ms poll happened to land in that transient | Assert the state *settled* (out of sight and holding) instead of one sample; wait for a genuine on-screen reveal, because a parked window is also `WS_VISIBLE`; and wait for the second process to exit instead of sampling it once. 4/4 exit 0, twice in a row |
| 7.23 | `test-window-drag-profile.ps1` threw "our window will not come to the top of the Z-order at its caption" and took `checkpoint.ps1 test` red with it | Not an app bug: VS Code was maximized and owned the caption - `WindowFromPoint` returned its hwnd while our own `WM_NCHITTEST` on the same point answered HTCAPTION - and a process that did not start in the foreground may legitimately be refused, so both `SetForegroundWindow` and `SwitchToThisWindow` failed | The harness escalates a third time: `HWND_TOPMOST` with `SWP_NOMOVE\|NOSIZE\|NOACTIVATE` for the duration of the drag, then `HWND_NOTOPMOST` before anything is reported, so no lasting change is left. Measured 259 drag frames at 0.1 ms median with VS Code still maximized |
| 7.24 | `Tray only` selected in Options still left a DM Ultra taskbar button | `park()` added `WS_EX_TOOLWINDOW` but skipped the `SW_HIDE`/`SW_SHOW` cycle that tells the shell about the style change whenever the window was *already* parked (`&& !already`). A fresh close was always correct; only the mode-change transition failed. `wake_for_popouts` also hard-coded `park(false)` | Removed the guard, added the pure `needs_taskbar_refresh` helper + unit test, and made the popout path honour `MAIN_MODE` (v0.078, D-024). Both exes rebuilt and deployed; `build.ps1 check` 0 errors / 80 warnings |
| 7.25 | v0.078's "8/8 PASS" did not match the user's report: the taskbar button was still drawn with the style bit set | The suites asserted `WS_EX_TOOLWINDOW`, not the shell's button. On this Windows 11 shell, changing the style plus a hide/show cycle does not drop an existing taskbar button; only an explicit `ITaskbarList::DeleteTab` does (proved live by UIA probe and COM experiment) | `wakeup::set_taskbar_tab` calls `DeleteTab`/`AddTab` through a hand-written COM vtable, deduplicated and throttled, with a 2 s re-assert window when Options closes; Apply/OK activation churn suppressed (v0.079, D-025/D-026). Both suites now query `Shell_TrayWnd` via UIA: 11/11 and 16/16 |
| 7.26 | The drag harness went red with `could not find a visible 'DM Ultra v0.083' window`, and `checkpoint.ps1 test` reported "harness exited 1 (it throws when the drag never engaged)" | Not an app bug. A leftover A/B build (`%TEMP%\dmultra-v082-ab.exe`, pid 20332, window "DM Ultra v0.082") was still running from the v0.082 investigation. `browser::gui_window` matches **any** window titled "DM Ultra v...", so the exe the harness started handed off to it and exited (`[APP] another instance is already running; asked it to show its window`, 13:11:43 in `logs\dmultra.log`). Both `checkpoint.ps1` and `test-window-drag-profile.ps1` only looked for a process named exactly `dmultra`, so the stale copy was invisible to them - the same "harness wrong, app fine" class as 7.22/7.25 | Killed the stale instance and taught both scripts to select `ProcessName -like 'dmultra*'` (excluding `dmultra-nmh`), so `-StopApp` stops any renamed copy and the harness now refuses to start with `a DM Ultra instance is already running: <name> (pid .., window "..", <path>)`. Re-measured green on the deployed v0.083: 135 drag frames median 0.2 ms, idle median 1.2 ms, `checkpoint.ps1 test -StopApp` exit 0 |

## 8. Exact next steps

1. v0.093 is released: tagged `v0.093`, both exes deployed to `C:\dmultra`, zip at
   `C:\dmultra\dmultra-v0.093.zip` (source tree + both exes under a `dmultra-v0.093/`
   folder). Live probe proved the liveness signal (`guiRunning` false/true/false). The
   only open user-side step is the one chrome://extensions -> Reload (step 2) and the
   human check that a download-link click downloads normally with DM Ultra closed and
   is taken over only when DM Ultra is running.
2. Reload the browser extension so the deployed `content.js` in
   `C:\dmultra\browser-extension` is the running one, then confirm a download-link click
   downloads normally with DM Ultra closed (no swallowed download) and is handed to DM
   Ultra only while its window is up. The deployed files are already byte-identical to
   the repo copy; only the browser's own chrome://extensions -> Reload is outstanding,
   and that needs a human at the browser.
3. Only then pick the next feature from `PARITY_PLAN.md` (the live list is `TASKS.md` P1).
4. Measure, never eyeball, any change to frame production:
   `pwsh -NoProfile -File .\test-window-drag-profile.ps1` (add `-ChildUrl <url>` to drag
   with a progress window open), or `.\checkpoint.ps1 test -StopApp` for the whole tree at
   once. v0.079 must stay at <= 1 ms per dragging frame (D-021) - it measured 0.1 ms on
   2026-11-24.
5. When a GUI script or harness disagrees with the app, prove which of the two is wrong
   before touching code. 7.25 is the latest example: two suites passed 8/8 and 16/16
   while the user could still see the button, because they checked a window style rather
   than the shell. A probe that drives the real thing (the shell's own UIA taskbar button
   in `diag-taskbar.ps1` / `unused\probe-uia-taskbar.ps1`) beats a synthesized message.
6. At every milestone run `.\checkpoint.ps1 save -Note "..."`, keep `TASKS.md` and
   `CHANGELOG.md` current, and `.\checkpoint.ps1 verify` must stay at exit 0.

Done since the previous checkpoint: v0.079 in flight - the real shell taskbar button is
now removed in `Tray only` mode with an explicit `ITaskbarList::DeleteTab` (D-025), and
Apply/OK activation churn in Options is suppressed without disabling normal taskbar-click
restores (D-026). `test-tray-only-transition.ps1` is rewritten to assert UIA buttons and
passes 11/11; `test-minimize-modes.ps1` passes 16/16 with the same real-button assertion.
Full suite green; both exes built and deployed. Proof commands are in `TASKS.md`.

## 9. Standing rules that override convenience

- Download progress window, Add-URL/File Info, delete confirm, Site Grabber, Scheduler
  and Options are ALWAYS separate OS windows (`show_viewport_immediate`), never
  `egui::Window` panes inside the main window. See AGENTS.md - the user has required
  this repeatedly.
- Build with `.\build.ps1 check` (0 errors), then `.\build.ps1 build --release`; deploy BOTH
  `dmultra.exe` and `dmultra-nmh.exe` to `C:\dmultra`; on a version bump bump `VERSION`,
  commit, tag `vX.YYY` and zip source + binaries with the version in the zip name.
- After any meaningful milestone run `.\checkpoint.ps1 save -Note "..."` and update
  `TASKS.md` + `CHANGELOG.md`. Before context runs out, save a checkpoint even if the
  work is mid-flight.

<!-- CHECKPOINT:BEGIN -->
- 2026-12-08 13:46 | git e39536a master dirty=1 | v0.092 released: fixed v0.091 regression (Waterfox/Firefox overlay never appeared); restored visible_browser_contains fallback + 5 sample points; rust 66/66 ext 18/18; deployed, tagged, pushed, zipped
- 2026-12-08 13:55 | git fcf96df master dirty=0 | v0.092 released: fixed v0.091 regression (Waterfox/Firefox overlay never appeared - restored visible_browser_contains fallback, 5 sample points); rust 66/66 ext 18/18; deployed + tagged + pushed
- 2026-12-08 13:29 | git 86ca40c master dirty=1 | v0.091 released: overlay pill occlusion-gated + auto-hides until hovered (D-034); tagged v0.091, pushed to origin, zip created
- 2026-12-07 12:15 | git 75e9aec master dirty=14 | v0.091: overlay pill occlusion-gated (hides when another program covers the video) + auto-hides until hovered (D-034)
- 2026-12-05 14:53 | git 0ca96b8 master dirty=2 | FEATURES.md: source-grounded feature list for v0.090 (engine, media, browser integration, UI); docs-only, no code changes
- 2026-12-04 21:39 | git a831a6f master dirty=1 | v0.090: Waterfox/Firefox extension copies self-update like Chrome's (profiles.ini scan + .xpi refresh from the embedded MV2 package); rust 61/61 ext 17/17; deployed + tagged + zipped
- 2026-12-04 20:14 | git 75e6be6 master dirty=0 | v0.089: HLS AES-128 segments, DASH rewrite, tray-safe overlay poller, MSE/blob detection, auto-FFmpeg mux, Firefox NM paths; rust 59/59 ext 17/17; deployed + zipped
- 2026-12-03 08:02 | git b1de768 master dirty=0 | v0.088: fixed background.js forwarding overlay heartbeats as auto-downloads; overlay now shows full quality list, waits for row click; ext 17/17 rust 45/45
- 2026-12-02 22:53 | git d18581b master dirty=0 | v0.086: service-worker manifest parsing (full quality lists), 12 panel rows, pill/menu polish, tested file names; ext 17/17 rust 45/45; live probe green; deployed + zipped
- 2026-12-02 20:35 | git 3b6f727 master dirty=0 | v0.085: VDH-style video panel with preview frame, per-quality rows, HLS audio tracks and human file names; ext 14/14 rust 38/38; deployed + zipped
- 2026-12-02 15:28 | git 31fdd4a master dirty=0 | v0.084: labelled Download this video panel visible over videos; extension content-type sniffing (MSE/blob/YouTube); overlay poll_file parses changed heartbeat only; ext 10/10 rust 35/35; deployed, tagged, zipped
- 2026-12-02 13:28 | git 77de30d master dirty=7 | published v0.080-v0.083 (origin/master 77de30d, tags pushed); drag harness + checkpoint.ps1 detect any dmultra* GUI copy after a leftover dmultra-v082-ab.exe stole the handoff (7.26/D-030); suite 35/35 + 9/9 + drag 0.2 ms, exit 0
- 2026-12-02 12:36 | git ffba249 master dirty=0 | v0.083 released: Chrome was running a stale extension copy from Downloads; sync_installed_extension_copies refreshes installed copies at startup/install; nmh chain + ext-sync probes green
- 2026-12-02 11:56 | git c54bc9a master dirty=0 | v0.082 released: popout positions validated against attached displays (Add URL / File Info opened off-screen); guard logs once; probe 6/6 + click probe + 13/13, suites green
- 2026-12-02 11:27 | git a561d45 master dirty=0 | v0.082 released: saved popout positions validated against attached displays (Add URL / File Info was opening off-screen); probe 6/6 + 13/13, suites green
- 2026-12-02 10:48 | git bb9ed51 master dirty=0 | v0.081 released: download status caption buttons (min/max/close) + always-on-top; probe 13/13, suites green
- 2026-11-30 | master dirty=0 | v0.080 released: queue export/import + ordering; PARITY_PLAN re-synced with PROGRESS.md; README RSS/feature drift fixed; 34/34 tests; tagged + zipped
- 2026-11-24 22:17 | git 6835203 master dirty=2 | v0.079 released: real UIA taskbar button removed with ITaskbarList::DeleteTab; transition 11/11 and modes 16/16; tagged, pushed and zipped
- 2026-11-24 21:45 | git 428bb63 master dirty=0 | v0.078 tray-only transition verified end to end: new test-tray-only-transition.ps1 8/8 and minimize-modes 16/16 against the release-zip binaries; deployed hashes re-verified; no new version needed
- 2026-11-19 20:24 | git 88191aa master dirty=0 | v0.077 released: a taskbar-button click on a parked main window shows it again (D-023); test-single-instance.ps1 and test-window-drag-profile.ps1 proven wrong rather than the app and fixed; every suite re-measured green on the deployed 0.077; tagged, pushed and zipped
<!-- CHECKPOINT:END -->


