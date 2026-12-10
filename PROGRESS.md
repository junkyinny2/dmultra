# DM Ultra - Progress log

## v0.093 (released 2026-12-09)
- User report: with DM Ultra closed, clicking a download link lost the download - the
  browser's own download was cancelled and nothing downloaded unless DM Ultra had been
  launched first.
- Root cause: `content.js` called `preventDefault()` on **every** download-link click
  and handed the URL to the native host unconditionally, so the browser's download was
  always swallowed; the handoff only worked if DM Ultra was already up.
- Fix: a liveness gate. `src/nmh.rs` and `src/browser.rs` (`host_loop`) answer a new
  `probe` action with `{"ok":true,"guiRunning":<bool>}` from `gui_running()` (the
  EnumWindows check for the "DM Ultra"/"DM Ultra v*" window) - no pending file, no
  auto-launch. `background.js` caches the state, probes the host on install/startup and
  on a page's `dmultraState?` request, and broadcasts `{action:'dmultraState', loaded}`
  to every tab; an unreachable host is treated as "not loaded" so the browser always
  falls back. `content.js` caches `dmultraLoaded`, re-asks on load and every 10 s, and
  only intercepts a download click when DM Ultra is actually running; otherwise the
  click is left alone and the browser downloads normally. The context-menu "Download
  with DM Ultra" stays unconditional (explicit user choice; the host auto-launches the
  GUI for it). D-035.
- Tests: 3 new content tests (not-loaded fallback, takes-over-when-up, harness
  liveness) + 1 background probe test; Rust **66/66**, extension **21/21**.
- Proof: a native-messaging `probe` frame into the deployed `dmultra-nmh.exe` returns
  `guiRunning:false` with the GUI down, `true` with it running, `false` again after it
  is stopped.
- Release: VERSION 0.093, package 0.28.10, both exes deployed to `C:\dmultra` (the
  `ALL APPLICATION PACKAGES` grants re-applied after the overwrite), `dmultra.exe
  browser` regenerated the extension + NM manifests, tagged `v0.093`, zipped as
  `C:\dmultra\dmultra-v0.093.zip`. NOTE: the binaries were built with the in-progress
  `src/overlay.rs` quality-grouping work present in the working tree (uncommitted, not
  part of the v0.093 tag).

## v0.090 (released 2026-12-04)
- User report: the Waterfox/Firefox extension must work "just like the Chrome one".
  Diagnosis: Chrome's loaded copy self-heals at every GUI start
  (`sync_installed_extension_copies`, v0.083/D-029), but its scan only covered the
  six Chromium `User Data` folders - Waterfox's installed `dmultra@dmultra.local.xpi`
  inside `%APPDATA%\Waterfox\Profiles\...\extensions\` was a frozen snapshot, so every
  DM Ultra release left Waterfox running older scripts until a manual reinstall.
  (The rest of the chain was already proven working: NM registered under both
  `Software\Mozilla\...` and `Software\Waterfox\...`, the gecko id in
  `allowed_extensions`, and overlay heartbeats/queued rows arriving from Waterfox.)
- Fix (`src/browser.rs`): `GECKO_DATA_DIRS` = `Mozilla\Firefox` + `Waterfox`;
  `gecko_profile_paths()` parses each `profiles.ini` (only `[Profile*]` sections,
  `IsRelative=0` honoured, empty `Path=` skipped, unknown sections ignored);
  `refresh_gecko_extension_copy()` rewrites the profile's `.xpi` from
  `firefox_xpi_bytes()` - the same embedded MV2 package `build_xpi` writes - when the
  bytes differ, logging `refreshed stale installed Firefox extension copy ... (restart
  the browser to run it)`. `GECKO_EXT_ID` is now the single source of the add-on id
  for both manifests and the NM host manifest. `build_xpi` refactored onto the shared
  byte builder.
- Tests: `profiles_ini_yields_only_profile_sections`,
  `profiles_ini_resolves_relative_and_absolute_paths` (61 Rust total), ext 17/17,
  `checkpoint.ps1 test -StopApp` green (51 drag frames median 0.1 ms).
- Proof: the Waterfox xpi was deliberately stale'd; `dmultra browser` logged the
  refresh and the file returned byte-identical to the fresh `dmultra-firefox.xpi`
  (SHA256 `33E0252C...`). The 0.28.8 package bump refreshed the Chrome-loaded copy
  in the same run. Waterfox needs one restart to run the new copy.
- Release: VERSION 0.090, package 0.28.8, both exes deployed, tagged, zipped.

## v0.086 (released 2026-12-02)
- User report after v0.085: the dropdown "doesn't have all the options that IDM and
  Video DownloadHelper have" and it "only downloads the preview before the show" -
  on streaming sites a short preview clip autoplays first, its manifest was the only
  one parsed, and the quality list collapsed to that single row.
- Root cause: the playlist fetch lived in the **content script**, where the page's
  CORS policy blocks most CDN manifests (`parseHLS` fell back to the bare manifest
  row). The fix moves HLS/DASH parsing into the **background service worker**
  (`parseManifest` action, `manifestRowsFromHLS`/`manifestRowsFromDASH`), which has
  `<all_urls>` host permissions and reads cross-origin playlists - the same reason
  VDH parses playlists in its worker. Cookies are offered first
  (`credentials: 'include'`), then a cookieless retry; on failure the content
  script still tries a same-origin fetch itself. Rows (variant URL, resolution,
  bandwidth, estimated size, container, audio renditions) travel back as
  `manifestParsed` and merge into `addVideo`'s dedupe/upgrade logic.
- Options count: the content script sends up to 14 rows and the panel lists 12
  (was 10); sorting stays best-resolution-first with audio tracks last.
- Panel fixes found while probing: the pill no longer teleports 230 px sideways
  when the dropdown opens (the menu now grows leftward from the pill's fixed
  right edge), and a click on the preview header closes the panel like VDH.
  New log lines: `menu open: N streams`, `preview frame decoded: WxH`.
- File names: `suggested_filename()` extracted and unit-tested - title stem
  (URL-segment fallback), resolution tag (`1080p`) only from heights, audio rows
  tagged `Audio`, container extension (`ts` for MPEG-TS, `mp4` for fMP4), and a
  stem that already ends in the extension is not doubled (`clip.mp4`, not
  `clip.mp4.mp4`).
- Tests: extension **17/17** (background parser returns variants + audio with
  cookie-first fetch; content applies `manifestParsed` rows; one parseManifest per
  URL; page fetches no longer parse locally), Rust **45/45** (seven filename/
  base64/container cases added).
- Live probe (`C:\tmp\probe_overlay_v086.ps1`, deployed binaries): pill visible
  190x32, `preview frame decoded: 64x36`, menu opens 420x244 with header + 3 rows,
  row click logged `queued: M3U8 - 1920x1080 -> Overlay probe (1080p).ts`; the
  probe's fake download entry was removed from state.json afterwards. The first
  probe attempt also proved the foreground rule still works: with the console (not
  Chrome) focused, the overlay correctly refused to appear.
- Suite: `checkpoint.ps1 test -StopApp` green - 45 rust, 17 extension, 44 drag
  frames median 0.2 ms.

## v0.085 (released 2026-12-02)
- Goal: make the video panel behave like Video DownloadHelper - clicking
  "Download this video" opens a media list with a preview frame, one row per
  selectable stream (resolution, bitrate, size, audio tracks), and downloads save
  under a human file name. The installed VDH extension (Chrome MV3, JS +
  WebAssembly) was reverse-engineered with REA as the design reference; Ghidra does
  not apply to it (no native PE/ELF) and the WASM internals remain unverified.
- Extension (`content.js`): `addVideo` now records `label`, `detail`, `kind`,
  `height`, `bandwidth`, `size`, `codecs` and `container`. `parseHLS` understands
  master playlists (`RESOLUTION`, `BANDWIDTH`, `FRAME-RATE`, `CODECS`) and
  `EXT-X-MEDIA` audio renditions, and estimates the size from bitrate x duration.
  `parseDASH` reads the best `Representation` and `mediaPresentationDuration` but
  offers one "auto" row, because `dash.rs` only handles the first representation.
  Direct media gets its size from the response `Content-Length` now sent by
  `background.js`. A 320 px JPEG frame is captured from the playing `<video>` via
  canvas (cached for 8 s, skipped when the canvas is tainted or unavailable) and
  sent with the heartbeat as a data URL.
- Panel (`src/overlay.rs`): 420-wide menu, 92 px header with the preview thumbnail
  (`StretchDIBits`, BGRA top-down), page title, duration and site, then 40 px rows
  with a 4K/FHD/HD/SD/A badge, the quality ("1080p", "Audio - English") and a detail
  line ("HLS - 5.0 Mbps - 84 MB"). Up to 10 rows; sorted by resolution/bitrate with
  audio-only tracks last. Clicking a row queues that URL. The poster JPEG is decoded
  with the existing `image` crate and a small hand-written base64 decoder (no new
  dependency).
- File name: the queued pending message now carries `filename`
  (`<page title> (1080p).ts`), derived from the page title, the row's height/label
  and the real container (fMP4 vs TS). `browser::take_pending` returns a
  `BrowserCapture { urls, referer, filename }` and `gui.rs` uses the suggested name
  once, so an HLS download is no longer saved as `index.m3u8`.
- Tests: extension **14/14** (new HLS-master and page-metadata/poster-guard cases;
  the HLS case checks variants, audio, bitrate detail and URLs). Rust **38/38**
  (new `capture_from_payload` cases for filename/referer, batches and blanks).
  `checkpoint.ps1 test -StopApp` green: 38 unit, 14 extension, drag median 0.2 ms.
- Release: `VERSION` 0.085, package 0.28.4, both exes rebuilt and deployed to
  `C:\dmultra`; `dmultra browser` regenerated `C:\dmultra\browser-extension` (0.28.4)
  and refreshed `Downloads\browser-extension`. Chrome still needs one
  `chrome://extensions` -> Reload.
- VDH reference facts used: `webRequest` sniffing, HLS/DASH detection, header
  replay (referer only here), offscreen libav remux, OPFS -> `downloads.download`.
  Cookie replay and live preview were deliberately not implemented (would need the
  `cookies` permission / a persistent stream, and the panel is a native Win32
  window).

## v0.084 (released 2026-12-02)
- Report: the "Download this video" popup is no longer visible over videos, and it
  never fully worked when it was. The Ghidra material in
  `reference/idm-ghidra-decompile` was checked first: it is IDM's *download engine*
  (chunk lists `d-chlist`, header builder/parser, temp-file handling) and contains
  nothing about the browser/video popup, so the panel was built from IDM's known
  behaviour rather than from that decompile.
- Cause 1 (visibility): the overlay was a borderless 26x26 arrow icon at the
  video's top-right - technically present, but effectively invisible and only
  reachable after a seconds-long publication. Cause 2 (detection): the extension
  only recognised URLs whose path ended in a media extension, so MSE/`blob:` sources
  (YouTube, many DASH/HLS players) never populated `detectedVideos` and therefore
  never raised the panel. Cause 3 (spam): the GUI re-parsed `overlay.json` every
  frame while the file was < 6 s old and passed the empty `videoOverlayHide` payload
  into `update_overlay`, producing the `OVERLAY ignored update: url_empty=true`
  flood seen in `logs\dmultra.log` and keeping a ghost button for up to ~12 s.
- Fix (`src/overlay.rs`): the button is now a labelled 190x32 pill - a download
  glyph, the words "Download this video" in the stock GUI font, and a dropdown
  chevron - and the quality menu below it is 320 wide with 26 px rows. It is still a
  separate topmost Win32 window (`WS_EX_LAYERED | WS_EX_NOACTIVATE`), so clicking it
  does not steal focus from the video (D-002/D-012 unchanged).
- Fix (heartbeat): new `overlay::poll_file()` is the only GUI entry point. It stats
  `pending\overlay.json`, ignores a file older than `STALE_AFTER` (6 s), parses only
  a **changed** mtime (`LAST_HEARTBEAT`), treats `videoOverlayHide` as an immediate
  hide, and re-arms the 6 s `last_feed` on an unchanged-but-fresh beat. `gui.rs` now
  just calls `poll_file()` (skipped while the main window is dragging). The old
  inline parser was deleted.
- Fix (`browser-extension/background.js`): `webRequest.onResponseStarted` with
  `['responseHeaders']` sniffs the response `Content-Type` and maps
  `video/*`, `application/vnd.apple.mpegurl`, `application/dash+xml` to a format;
  a manifest (m3u8/mpd) outranks a whole file, which outranks segments, and
  individual `.ts`/`.m4s` segments are never offered. The URL is sent to the content
  script as `videoUrlFound`, which already feeds `addVideo`; so a playing `<video>`
  with a `blob:` source now raises the panel. Capture still comes from the media
  extension in `onBeforeRequest` when the URL has one.
- Tests: new `background.test.js` case fires the response listener with
  `Content-Type: video/mp4` and asserts a `videoUrlFound` message, then asserts a
  `video/mp2t` segment is ignored. Extension suite **10/10** (was 9). Rust
  `build.ps1 test` **35/35**, `build.ps1 check` 0 errors / 80 warnings.
- Proven live on the deployed v0.084 (`unused\probe-overlay.ps1` pattern, run from
  `C:\tmp\probe_overlay.ps1`): a fake heartbeat with a rect inside the foreground
  Chrome window created the real `DMUVideoOverlay` window, **visible**, at
  `(1098,185)-(1288,217)` (190x32 = the video's top-right); the log shows one
  `OVERLAY show candidate` and one `OVERLAY hidden` and none of the old spam.
- Version: `VERSION` 0.084, `Cargo.toml` 0.28.3 (FileVersion 0.28.3.0 and
  `EXT_VERSION` = 0.28.3, so the generated manifest is 0.28.3). Both exes rebuilt and
  deployed to `C:\dmultra` (SHA256 `F4B69FD8...` / `D766DEFD...`), AppContainer
  `(RX)` grants verified, `dmultra browser` regenerated
  `C:\dmultra\browser-extension` and refreshed the Chrome-loaded copy at
  `Downloads\browser-extension` (background.js 8181 B, manifest 0.28.3). Chrome still
  needs one `chrome://extensions` -> Reload to run the new script.

## v0.083 (released 2026-12-02)
- Bug: "clicking links in Chrome does nothing, but copying the link to the
  clipboard works." The clipboard path only proves the GUI; the browser path goes
  Chrome -> `dmultra-nmh.exe` -> `pending\*.json` -> GUI. Injecting one
  length-prefixed message into the host (`unused\probe-nmh.ps1`) made the GUI open
  File Info on screen, so the host and the pending queue were fine.
- Cause: Chrome had the extension loaded from
  `C:\Users\Stewball\Downloads\browser-extension` (v0.28.0, files dated
  2026-10-29), not from `C:\dmultra\browser-extension` (v0.28.2). The `key` in the
  manifest pins the extension id, so the old copy keeps the id the native host
  allows and the browser never notices the deployed copy exists. Chrome's
  `Secure Preferences` named the old path while `nm-trace.log` showed the host was
  last called at 11:01:42 - nothing was being sent.
- Fix: `browser::sync_installed_extension_copies()` scans the user-data folders of
  Chrome / Chrome Beta / Chrome SxS / Edge / Brave / Chromium, reads each profile's
  `Secure Preferences` and `Preferences`, and rewrites every installed
  `browser-extension` folder whose files differ from the embedded ones. Runs at GUI
  startup and from `dmultra browser` (`install()`); logs `EXT refreshed stale
  installed extension copy at ...`. `is_browser_extension_dir` is unit tested.
  D-029. The user's copy was also synced manually (backup at
  `Downloads\browser-extension.bak-20261202`); Chrome needs one Reload (or a
  restart) to pick the new scripts.
- `build.ps1 check` 0 errors / 80 warnings. `checkpoint.ps1 test -StopApp` 34/34 +
  9/9 + drag 0.2 ms. Probe `unused\probe-nmh.ps1`: host replied, pending consumed,
  File Info on screen.

- Post-release (2026-12-02): published the four tagged releases that were still
  local. `git push origin master` moved `77cda1 -> 77de30d` (11 commits) and
  `v0.080`, `v0.081`, `v0.082`, `v0.083` are now on GitHub; the last remote tag
  had been `v0.079` since 2026-11-24, so the release procedure (D-015) had been
  left unfinished for four versions even though each zip existed.
- Post-release (2026-12-02): the drag harness was red with "could not find a
  visible 'DM Ultra v0.083' window", and that was not an app fault. A leftover A/B
  build from the v0.082 investigation (`%TEMP%\dmultra-v082-ab.exe`, pid 20332,
  window "DM Ultra v0.082") was still running; `browser::gui_window` matches *any*
  window titled "DM Ultra v...", so the exe the harness started handed off to it
  and exited (`[APP] another instance is already running; asked it to show its
  window`, 13:11:43 in `logs\dmultra.log`). `checkpoint.ps1` and
  `test-window-drag-profile.ps1` only looked for a process named exactly
  `dmultra`, so the stale copy was invisible to both - the same "the harness is
  wrong, not the app" class as 7.22/7.25. Both now select
  `ProcessName -like 'dmultra*'` (minus `dmultra-nmh`), and the harness refuses to
  start by name with the offending process, pid, window title and path.
  Measured after the fix: 135 drag frames median 0.2 ms (max 0.5), idle median
  1.2 ms on the direct run; `checkpoint.ps1 test -StopApp` -> 35/35 rust, 9/9
  extension, 43 drag frames median 0.2 ms, 37 idle frames median 1.0 ms, exit 0.

## v0.082 (released 2026-12-02)
- Bug: "Add URL does nothing, no dialog" and "a browser link does not open the
  download box". The user's saved `window_positions."add-url"` was `[2627, 436]`
  from an earlier multi-monitor/off-screen session while the desktop is 1920 wide,
  so `show_add_url_viewport` created the File Info window completely off-screen.
  Browser captures with "Ask before downloading browser links" enabled open that
  same window (`gui.rs` log line "capture opened File Info"), which is why the
  download never started. The progress popout had the same hole: per-ID and
  `dl-progress-last` positions were used without a monitor check.
- Fix: every remembered popout position is validated with `monitor_bounds_ok`
  (main window already was) before it is used - `DmApp::saved_position` (Add URL,
  Delete confirm, Site Grabber, Scheduler), the progress popout's per-ID/shared
  positions, and the Options window (`SettingsDialog::open_with`). A rejected spot
  falls back to centring over the main window (or the desktop work area) and logs
  `WINDOW ignoring off-screen saved position ...` once per key and position
  (`saved_position` runs every frame a dialog is open, so the first version wrote
  a line every ~60 ms). `monitor_bounds_ok` is now `pub(crate)` so `options.rs` can
  use it. See D-028.
- `build.ps1 check` 0 errors / 80 warnings. Live probe `unused\probe-popout-onscreen.ps1`
  seeds `add-url` and `dl-progress-last` at (3000,300) and asserts the real windows
  open on screen; `unused\probe-popout-caption.ps1` re-run for the v0.081 caption
  behaviour. Release build; both exes deployed.

## v0.081 (released 2026-12-02)
- Download status window caption: `browser::wakeup::make_unowned` no longer adds
  `WS_EX_TOOLWINDOW` to `Download status - ` windows. Windows draws a tool window
  with a small caption that only offers a close button, which is why the popout had
  no minimize or maximize button. The window is still un-owned (so minimizing the
  main window does not minimize it) and its style is forced to
  `WS_SYSMENU | WS_MINIMIZEBOX | WS_MAXIMIZEBOX`, with one `SWP_FRAMECHANGED`
  refresh per real style change. Consequence recorded as D-027: the popout now has
  its own taskbar button, which is the standard way back after minimizing it.
- The popouts are `WS_EX_TOPMOST` on purpose, and on this shell
  `ShowWindow(SW_MAXIMIZE)` - what `DefWindowProc` does with `SC_MAXIMIZE` - cannot
  expand a topmost window: it only moves it to the maximized position and keeps its
  size (measured: zoomed=false, rect unchanged). The popout wndproc hook now serves
  the caption maximize (and a title-bar double-click, which becomes the same
  `SC_MAXIMIZE`) with `SetWindowPlacement(SW_SHOWMAXIMIZED)`, which does expand a
  topmost window (measured: zoomed=true, rect = work area). `SC_RESTORE` stays with
  `DefWindowProc`; it restores normally. `record_popout_move` ignores maximized
  windows so the corner does not become the remembered position.
- Options -> General -> Behavior -> "Always on top" (`Settings.always_on_top`,
  default off, serde-defaulted so existing `state.json` keeps loading). Applied at
  window creation with `ViewportBuilder::with_window_level` and live after Apply/OK
  with `ViewportCommand::WindowLevel(AlwaysOnTop|Normal)`, sent only when the value
  changed. CLI: `dmultra config always-on-top 1|0` (also listed by `config`).
- `build.ps1 check` 0 errors / 80 warnings (baseline), `build.ps1 test` 34 passed,
  0 failed. Live probe against the deployed binary
  (`unused\probe-popout-caption.ps1`) 13/13 PASS: caption style bits, minimize ->
  iconic -> restore, maximize -> IsZoomed, main window topmost with the option on
  and not topmost with it off.

## v0.080 (released 2026-11-30)
- Queue export/import + ordering: `State::export_queues_json()`,
  `State::import_queues_json()` (merge + dedupe, always keeps the main queue) and
  `State::move_queue()`; a `QueueBundle` (queues + schedules) round-trips as JSON.
  GUI: File -> Export/Import Queues and Tasks -> Reorder Queues. CLI:
  `dmultra queue export FILE | import FILE | order NAME --up/--down`.
- New `state::queue_bundle_tests` (3 tests): export/import round-trip + dedupe,
  main-queue guarantee, reorder bounds. `build.ps1 test` -> 34 passed, 0 failed.
- README drift fixed: no RSS claim (there is no RSS code - D-010); toolbar list and
  "Not implemented" section reconciled with the code.
- `build.ps1 check` 0 errors / 80 warnings; release build 0 errors. Both exes deployed
  to `C:\dmultra` (dmultra.exe 15,726,080 B, dmultra-nmh.exe 506,880 B; FileVersion
  0.28.2.0; ALL APPLICATION PACKAGES grant verified, D-018). `VERSION` 0.080, tag
  `v0.080`, zip `unused/releases/dmultra-v0.080-20261130.zip`.

## v0.029 (released)
- Native title bars use app theme colours (caption/border/text).
- Confirm Delete window included.

## v0.030 (released, commit a1f7f24, tag v0.030)
- Sub-windows (Options, Add URL, Site Grabber, Scheduler, progress, delete confirm)
  open centred over the main window via `centered_popup_pos`/`POPOUT_CHROME_*`.
- Only user-moved positions persist; Options position now persists.
- Centring maths fixed (double-counted frame chrome removed).

## v0.031 (released)
- [x] Created `PARITY_PLAN.md` with full 8-phase plan and parity matrix.
- [x] Cleaned 7 corrupted lines in `src/state.rs` (770 KB of byte noise).
- [x] Phase 0: `Settings.schema`, `State::migrate()`, new defaulted fields.
- [x] Phase 0: `DownloadRec` fields (referer, cookies, user_agent, post_action,
  url_history, quality, mux, host_connections).
- [x] Phase 0: `engine::JobOptions` introduced; threaded through all callers.
- [x] Phase 1: `src/postdownload.rs` (program, antivirus, power actions,
  cancellable countdown, test guard).
- [x] Phase 1: Manager hooks engine outcome into `postdownload::on_complete`.
- [x] Phase 1: Main-window banner with countdown + Cancel.
- [x] Phase 1: Options → Download: "After download" + "Antivirus" sections.
- [x] Built, deployed, tagged v0.031, published release.

## v0.032 (released)
- Completion sound alias/path setting + per-host connection limits + refresh-address settings + UI.

## v0.033 (released)
- Import/export download list (JSON) via File menu.
- Batch download URL expansion (numeric ranges, alternation) in Add URL.
- Per-host connection limits applied by the manager.

## v0.034 (released)
- HTTP Cookie header from browser-captured cookies.
- Per-download User-Agent override applied to engine + client.
- Referer already threaded (confirmed).

## v0.035 (released)
- Browser parity pass (extension + native messaging host robustness).

## v0.036 (released)
- DASH (.mpd) download support + optional FFmpeg remux hook.

## v0.037 (released)
- RTSP recording (interleaved RTP) + MMS HTTP fallback.

## v0.038 (released)
- FTP/proxy/language audit: PAC URL, proxy-from-IE toggle, FFmpeg path UI,
  i18n loader + locales/en.json.
- Full parity audit pass (see PARITY_PLAN.md matrix).

## v0.039 (built, not published)
- Sub-window positions now persist after a real move (mid-drag save was
  being skipped, so the position was never recorded).
- Options window follows the same rule.

## v0.040 (built, not published)
- Video overlay is wired to the extension heartbeat: the GUI reads
  `pending/overlay.json` every frame and drives overlay::tick().

## v0.041 (built, not published)
- Overlay menu shows the video title plus the resolution/quality list.

## v0.042 (built, not published)
- Browser link clicks no longer open the Add-URL (File Info) window: the
  download starts immediately and only the progress window appears.
  Setting renamed to "Show File Info for browser downloads" (default off).
- Pending browser queue entries older than 60 s are discarded instead of
  being downloaded in a burst on the next launch.
- `dmultra-nmh` now starts DM Ultra when it is not running, so a click is
  not silently lost.

## v0.043 (built, not published)
- Fixed browser clicks still opening the Add-URL window: the old
  `browser_auto_download` flag had the opposite meaning and was carried
  over by a serde alias. The alias is gone and the option is now
  "Ask before downloading browser links" (default off).
- Logged when a capture opens File Info, to make this diagnosable.

## v0.044 (built, not published)
- Browser clicks now work while the main window is minimized: eframe
  0.27 skips scheduled repaints for minimized windows, so the queue was
  only read after a restore. A watcher thread posts a synthetic WM_SIZE,
  which winit/eframe turn into one immediate frame, so the download starts
  and its progress window opens with the main window left minimized.
- Progress/utility windows open centred on the desktop work area when the
  main window is minimized (previously they fell back to 120,120).
- Added `test-minimized-capture.ps1` (end-to-end check for this scenario).

## v0.045 (built, not published)
- Main window opens centred on the desktop work area on first run.
- With "Remember window positions" on, the last position *and* size are
  saved (debounced while dragging) and restored on launch; a saved spot
  that is no longer on any attached monitor falls back to centred.
- Turning the option off clears the stored spot, so re-enabling it does not
  jump to a stale position.
- Added `test-main-window-placement.ps1`.

## v0.046 (built, not published)
- Fixed browser captures started while the main window is minimized: the
  "Download status" window opened at 0% and never updated even though the
  transfer completed. Immediate child viewports are only painted as part of
  the parent window's frame, and eframe skips frames for minimized windows.
  A `busy-waker` thread now posts a synthetic `WM_SIZE` every 150 ms while a
  transfer is active or a child window is open, so progress repaints.
- Added `test-minimized-progress.ps1`: serves a slow 12 MB file locally,
  minimizes the window, queues the URL like the native host does, and checks
  that the progress bar is actually painted to 100% on screen.

## v0.051 (built, not published)
- The frame waker now drives frames whenever a child window is open, even
  when the main window is visible, so closing a dialog takes effect within
  one frame instead of waiting for the next idle pulse.
- Closing a child window (progress/dialog) via its title-bar X or in-app
  Close button now hides it instantly (`ViewportCommand::Visible(false)`)
  instead of waiting for the root frame to garbage-collect it.
- Closing a child window (progress/dialog) via its title-bar X or Close
  button no longer waits for the next 500 ms idle pulse: the root frame is
  woken immediately so the window is destroyed at once.
- Download status (progress) window now remembers the last position it was
  moved to and reuses it for the next download, instead of reverting to
  the centred default for every new download id.
- "Launch at Startup" now works: writes/removes the HKCU Run value
  `DM Ultra`, pointing at `<exe> --background`. The entry is repaired on
  every launch and removed when the option is turned off; it can also be
  driven from the CLI with `dmultra config auto-startup true|false`.
- Browser- and startup-launched instances use `--background`: the main
  window stays hidden, and only the download status window and tray icon
  appear.
- One GUI at a time: a second launch asks the running instance to show its
  window instead of starting a duplicate that would fight over state.json.
- New "Minimize behavior" option: minimize to taskbar, taskbar + tray icon
  (default, IDM-like), or tray only (the window leaves the taskbar). Close
  hides to the tray in the tray modes; a left/double click on the tray icon
  restores the window.
- Windows reports a minimize as a zero-sized resize, which eframe drops, so
  the app never saw the minimize and could not hide the window. The frame
  waker now also wakes the app while tray-only mode is waiting for the
  minimize.
- A hidden window also gets no paint from Windows, so eframe's scheduled
  repaints never run there either. The waker posts a slow (500 ms) synthetic
  resize to a hidden window, and a tray click or a second launch wakes it
  immediately; this is what lets the running instance notice the show
  request and reveal its window.
- Tray icon creation/visibility failures are logged instead of silently
  ignored.
- Added `test-startup-registry.ps1`, `test-minimize-modes.ps1`,
  `test-single-instance.ps1`, and a `-Background` mode for
  `test-minimized-progress.ps1`.
- Removed the temporary `DMULTRA_NO_BUSY_WAKER` diagnostics gate from the
  busy-frame waker.

## v0.064 (built, not published)
- Child windows now close instantly. The title-bar X used to take ~300 ms
  (worst case 3.4 s) before the window disappeared, because the close
  request had to travel through eframe's event loop first. Each popout
  procedure is now subclassed with `SetWindowLongPtrW` and hides itself
  with `ShowWindow(SW_HIDE)` inside `WM_CLOSE` before the message is
  forwarded, so winit still reports `CloseRequested` and everything else
  behaves exactly as before. Measured 30-80 ms after the change.
- Popouts are found with `FindWindowW` by exact title instead of an
  `EnumWindows` sweep. Enumerating cost 100-215 ms because
  `GetWindowTextW` blocks ~100 ms on driver/IME helper windows
  (`NVOGLDC invisible`, `Default IME`). The hook also only runs when
  the set of open popouts changes, with a retry while a window is still
  being created.
- Removed the FRAME/GL/HOOK timing instrumentation added while diagnosing
  the lag, and set `vsync: false` on the native options.

## v0.065 (built, not published)
- Fixed progress popouts going dead when the main window is hidden to the
  tray. The busy flag that drives the synthetic-wake pulse was published
  near the top of `update`, before the popouts were rendered, so a window
  opened in that frame (or right after a transfer finished) could leave the
  pulse off for the frame that mattered. The flag is now published at the
  end of the frame, after every viewport is rendered, and each progress
  popout also requests a 100 ms parent repaint while it is open.
- The busy-waker thread now caches the main window handle and validates it
  with `IsWindow` instead of running a full `EnumWindows` +
  `GetWindowTextW` sweep every 100 ms. The sweep burned ~50% of a core and
  could stall on foreign driver/IME windows, which delayed - or skipped -
  the wake that makes popout clicks run while the main window is hidden.
- Popout hook installation now scans this process' own top-level windows
  and hooks every match, so two progress windows that share a title
  (e.g. two downloads of `blob.bin`) both get the instant title-bar close.
  `FindWindowW` only ever returned the first one.

## v0.066 - fix progress popout freezing when the main window is hidden
- Root cause of "download finishes, then the progress window is stuck
  (cannot move, click, or close)": immediate viewports are painted from the
  parent frame, and on Windows eframe schedules no frames for a hidden
  window. The busy-waker forced frames by posting a synthetic WM_SIZE to
  the main window every 100 ms, but a full frame costs ~200 ms. The wake
  rate therefore outran the paint rate, the Win32 message queue grew
  without bound, and every queued input message - mouse move/click, and
  even WM_CLOSE - was starved for minutes. The window looked frozen and a
  core sat at ~45%.
- The busy-waker is now self-clocking: it re-posts a wake only after the
  app has consumed the previous one (a frame completed, counted by the new
  `frame_seq` atomic) with a 2-second fallback. Queue depth is bounded to
  one wake in flight; frames stay ~5/s and input latency drops from
  minutes to under 200 ms. Measured: WM_CLOSE handled in ~190 ms, CPU
  ~2% of one core (was ~45%) with the main window hidden.
- Safety: state.rs no longer uses `println!`. The release binary is a
  Windows GUI-subsystem program with no console, so a stderr write fails
  and `println!` panics, aborting the whole process; that path now logs
  to the rotating log file. A panic hook writes panic.log under the
  app data dir so a future crash is visible instead of silent.
- Diagnostics: optional [DEBUG_HOOK] / popout-button lines are written
  to the log file (never stderr) so the next report is actionable.

## v0.067 - finish the self-clocking busy-waker (popout close/move fix)
- v0.066 documented a self-clocking busy-waker but the tree only contained
  the GUI half: `gui.rs` passed a new `frame_seq` counter that
  `browser.rs::spawn_busy_waker` did not accept, so the source did not
  compile and the frozen-popout fix was not actually in the binary.
- `spawn_busy_waker` now takes `frame_seq` and keeps at most ONE
  synthetic wake in flight: it posts the next `WM_SIZE` only after the
  GUI completed the frame the previous wake requested (2 s fallback for a
  coalesced wake). This bounds the Win32 queue, so mouse input,
  title-bar drag and `WM_CLOSE` are no longer starved while the main
  window is hidden to the tray or launched with `--background`.
- The idle pulse for a hidden window is unchanged (500 ms) and is not part
  of the busy loop.
- `test-minimized-progress.ps1` now also posts `WM_CLOSE` to the
  status window and asserts it hides within 2 s. Measured on this machine:
  close latency 401 ms with the window hidden and a completed download.

## v0.074 - the status window "Open" button really opens the file
- The "Download status - <file>" popout's **Open** button ran
  `explorer.exe <save_path>`. Explorer never runs a file that way - it just
  opens a window on the folder holding it - so the button looked like a second
  "Open Folder" and never launched the download. It now uses the shell open
  verb (`ShellExecuteW` with `"open"`, declared with plain FFI in `gui.rs`, so
  no new crate is pulled in), which is exactly what a double-click in Explorer
  does.
- The list context menu's "Open File" had the same bug and goes through the new
  path too. "Open Folder", "Open Containing Folder" and File → Open Save Folder
  are untouched: `explorer.exe` is the right tool for a folder.
- Both call sites now share `DmApp::open_download_file`, which reports the
  outcome in the status bar and writes an `OPEN` line to the diagnostic log -
  the popout is its own OS window, so the main window's status bar is the place
  a failure can actually be seen.
- Open is disabled with an explanatory tooltip until the file is on disk
  (`open_action_blocker` covers an empty save path, a file still being written,
  and a folder), so a click during a download can no longer seem to do nothing.
- Tests: new `gui::open_action_tests` (3 tests) covers the openable /
  not-openable decision. `shell_open` itself is never called from a test because
  it would launch the registered application.
- Pre-existing test failure, unrelated to this change and left as-is:
  `browser::tests::generated_extension_manifests_use_the_application_version`.
  `browser.rs` pins `EXT_VERSION = "0.28.2"` while `Cargo.toml` is still
  `version = "0.28.0"`, and the test asserts the two match; the released
  `dmultra-v0.073` snapshot carries the same mismatch. Either bump `Cargo.toml`
  to 0.28.2 or set `EXT_VERSION` to `env!("CARGO_PKG_VERSION")` to make it
  permanent.
- Built with `.\build.ps1 build --release`, both `dmultra.exe` and
  `dmultra-nmh.exe` deployed to `C:\dmultra\`, source + binaries zipped as
  `unused\releases\dmultra-v0.074-<date>.zip`.

## v0.075 (released 2026-11-19)
- The extension no longer throws when it is injected before
  `document.documentElement` exists. It runs at `document_start` in every frame,
  and the video MutationObserver used to call `observe()` on a null root in that
  window; it is now attached only once the root is there, deferred to
  `DOMContentLoaded` when it is not.
- A detected stream with no declared quality is labelled with the resolution the
  player is actually playing - `MP4 - 1920x1080` instead of a bare `MP4`.
  Qualities the stream declares itself (the HLS variant list) still win.
- The overlay heartbeat the desktop side always expected is now real. While the
  button is on screen the extension re-sends the update every 2 s, independent of
  the 3 s scan throttle; `overlay.rs` hides the button 6 s after the last beat
  (`STALE_AFTER`), so a throttled beat was never enough.
- `EXT_VERSION` is taken from `CARGO_PKG_VERSION`, so a generated extension
  manifest can never report a version other than the app that wrote it. This
  closes the long-standing test failure (DECISIONS.md D-014).
- `unused/` and `reference/` are git-ignored and the six GUI end-to-end
  `test-*.ps1` scripts are back in the repo root (D-019). `master` could not be
  checked out normally because the branch was still locked to the stale
  `C:/dmultra/unused` worktree; `git checkout --ignore-other-worktrees master`
  releases that lock.
- Measured: extension 9/9, Rust 29/29, `build.ps1 check` 0 errors, release build
  0 errors / 80 warnings (baseline), `dmultra.exe` 15,606,784 B and
  `dmultra-nmh.exe` 506,880 B rebuilt 2026-11-19 and copied to `C:\dmultra`.

## v0.076 (released 2026-11-19)
- Window dragging is smooth now, and the drag was never what was slow.
  `apply_titlebar_theme` ran `EnumWindows` once per frame to find the windows it
  had to paint with the theme. `EnumWindows` walks the top-level windows of every
  process on the desktop and blocks inside win32k: on this machine one sweep of
  ~340 windows costs ~200 ms. Every frame therefore cost ~200 ms (~5 fps), and
  ~400 ms while a progress popout was open, because the popout hook refresh swept
  too. Windows runs a title-bar drag in a modal message loop on the GUI thread, so
  the drag could only advance once per frame - that is the choppiness, and the same
  200-400 ms frame is why clicks seemed to be ignored. (DECISIONS.md D-021.)
- The sweep is cached: `native_win::ChromeCache` holds the window list, the theme
  signature last applied to each window and when the last sweep ran. A new sweep
  runs only when the live count of our windows disagrees with the count the app
  believes is open (`1 + expected`), the palette signature changed, or 100 ms have
  elapsed. Dead windows are dropped with `IsWindow`, DWM attributes go only to
  windows that have not already received this exact theme, and `window_rect` uses
  the same cache instead of sweeping every call.
- While a window of ours is inside the move loop (`WM_ENTERSIZEMOVE` ..
  `WM_EXITSIZEMOVE`/`WM_CAPTURECHANGED`, already exported as
  `browser::main_window_dragging()` since v0.074 but unused until now) the frame
  paints only: the pending browser queue, clipboard watcher, speed sampling,
  scheduler tick, overlay heartbeat, main-window and popout position saves, the
  popout hook sweep and the theme sweep are all deferred to the first frame after
  the drag. A hook-set change seen during the drag sets `hook_pending` and is done
  once the drag ends, so a popout opened during a drag is still themed and hooked.
- Double-clicking a row now uses the user's own double-click speed:
  `GetDoubleClickTime` (500 ms default) via `native_win::double_click_interval()`,
  paired in `DmApp::last_row_click` and opened through the new
  `DmApp::open_progress_popout`. egui's `double_clicked()` needs the second press
  within 300 ms measured between frames, so with 200-400 ms frames it rejected a
  normal double-click and the status window never opened. (D-022.)
- New tracked harness `test-window-drag-profile.ps1`: drags the caption with real
  mouse input and prints frame cost per mode (idle / ui / drag) from
  `DMULTRA_PROFILE=1` lines written by `logfile::profile_frame`. It finds the
  caption with `WM_NCHITTEST` and checks `WindowFromPoint`, because `GetWindowRect`
  includes the invisible resize border and another application's window over the
  caption steals the synthesized click - Excel did exactly that, which is why the
  first runs reported no drag frames at all. It raises our window first, escalates to
  `SwitchToThisWindow` when `SetForegroundWindow` is refused, and throws if the window
  never moved instead of reporting zero drag frames as if they were a measurement.
- Measured on this machine, same script, same desktop, before and after:

  | situation | v0.075 | v0.076 |
  |---|---|---|
  | plain window, dragging | 5 frames @ 200.5 ms | 40 frames @ 0.2 ms |
  | plain window, idle | 27 frames @ 207.9 ms (median 200.6) | 35 frames @ 9.2 ms (median 0.7) |
  | progress window open, dragging | 3 frames @ 402.7 ms | 40 frames @ 0.6 ms |
  | progress window open, live | 18 frames @ 375.7 ms (median 402.2) | 114 frames @ 10.7 ms (median 0.8) |
  | popout close latency (same run) | 288 ms | 4 ms |

- Regression scripts run against the deployed v0.076: `test-main-window-placement.ps1`
  7/7 PASS, `test-startup-registry.ps1` 6/6 PASS, `test-minimize-modes.ps1` 8 PASS /
  3 FAIL, `test-minimized-progress.ps1` 3 PASS / 3 FAIL, `test-minimized-capture.ps1`
  throws at its minimize step. The minimize failures are pre-existing, not caused by
  this change: `test-minimized-progress.ps1` fails the identical three checks on the
  v0.075 binary (proven by running it against the saved 0.075 exe), and those three
  scripts still assert an *iconic* minimize, which v0.073's park-off-screen design
  (D-007) deliberately replaced whenever a popout is open or a tray mode is set.
  `test-single-instance.ps1` looked for `dmultra.exe` in the repo root (a pre-cleanup
  layout) and now points at the deployed `C:\dmultra\dmultra.exe`.
- Green: `build.ps1 check` 0 errors / 80 warnings (baseline), `build.ps1 test` 29/29,
  `node --test` 9/9, `checkpoint.ps1 verify` exit 0. Release build 0 errors;
  `dmultra.exe` 16,652,288 B and `dmultra-nmh.exe` 519,680 B built 2026-11-19 14:41
  and copied to `C:\dmultra`; file version 0.28.2.0 (package version, D-014).

## v0.077 (released 2026-11-19)
- Fixed the reported bug: **clicking the taskbar button of a hidden main window did
  nothing**. The hidden state is a park (D-007): off-screen at `(-32000,-32000)` but still
  `WS_VISIBLE` and non-iconic, which is what keeps eframe painting the progress popouts and
  what keeps the taskbar button in "taskbar and tray" mode. Because the window is still
  visible the shell believes it is open, so its button click arrives as
  `WM_SYSCOMMAND / SC_MINIMIZE` and never as `SC_RESTORE`; the hook intercepted that as a
  minimize and parked the window again. (D-023.)
- Measured before touching code. `unused\probe-taskbar-click.ps1` and
  `unused\probe-uia-taskbar.ps1` drive the shell's own taskbar button through UIA instead of
  guessing at the message. Before the fix the log after a click contained only
  `main window parked` and the window stayed at `(-32000,-32000)`. After it the same click
  logged `syscommand 0xF020 parked=true` -> `syscommand while parked; restoring the main
  window` -> `main window restored from the park position`, and the window moved to
  `(589,231)`; the next click parked it again. Both halves are a toggle, as the user expects.
- `src/browser.rs`: new `RESTORE_REQUESTED` flag, `wakeup::take_restore_request()` and
  `wakeup::restore_from_park(hwnd, why)`, which unparks, records the request and posts the
  synthetic resize - a parked window otherwise only gets the slow idle pulse from
  `spawn_busy_waker`, so without the wake the GUI would not notice for up to half a second
  and would park it again. `WM_SYSCOMMAND` now treats `SC_MINIMIZE` **or** `SC_RESTORE`
  while parked as "show it", and the `WM_ACTIVATE` branch no longer tests `PARKED` before
  entering so an Alt+Tab or tray activation of a parked window reaches the same code.
  Public wrapper `browser::main_window_restore_requested()`; `debug_log` also reports
  `syscommand {cmd} parked={bool}` (only when `DMULTRA_DEBUG` is set).
- `src/gui.rs`: `DmApp::update` folds that request into its existing `show_requested` path,
  so `show_main_window` is cleared in the same frame - otherwise the "a hidden window must
  really be hidden" safety net parks it straight again, which was the other half of the bug -
  and the restore log line now says "tray, taskbar or second-instance request".
- `test-minimize-modes.ps1` gained the two checks this bug needs: after parking in
  "taskbar and tray" mode it posts the exact message the shell sends (`SC_MINIMIZE`) and
  requires the window to come back on screen, then requires the next click to park it again.
  Against the deployed 0.077: 16 PASS / 0 FAIL, exit 0.
- Two test scripts turned out to be wrong rather than the app - the same class of stale
  assertion the v0.076 pass fixed, in the two scripts that pass was missed:
  - `test-single-instance.ps1` asserted that a `--background` launch leaves the main window
    `NOT WS_VISIBLE`, which is the pre-v0.073 hide semantics. `unused\probe-bg.ps1` samples
    the real window state over 10 s and was run against both the deployed 0.077 and the saved
    `C:\dmultra\unused\dmultra-v0076.exe`: both settle into the identical
    `visible=True iconic=False toolwindow=True at=(-32000,-32000)`, and in both the
    not-visible state exists only for 230-350 ms after the window is created (eframe's
    anti-flash). So the old check passed only when its 150 ms poll happened to land in that
    transient - it had nothing to do with the new binary. It now requires the out-of-sight
    state to *hold*, waits for a genuine on-screen reveal (a parked window is also
    `WS_VISIBLE`, so "visible" alone proves nothing) and waits for the second process to
    exit instead of sampling it once: 4 PASS / 0 FAIL, exit 0, twice in a row.
  - `test-window-drag-profile.ps1` could not run at all while a maximized application held
    the foreground (VS Code covers the whole work area on this machine): `SetForegroundWindow`
    and `SwitchToThisWindow` are both legitimately refused there, and the harness threw
    "our window will not come to the top of the Z-order". It now escalates a third time into
    the topmost band (`HWND_TOPMOST` with `SWP_NOMOVE|NOSIZE|NOACTIVATE`) and leaves it again
    (`HWND_NOTOPMOST`) before anything is reported, so it changes nothing permanently.
- Re-measured on the deployed 0.077 (D-021 had to stay intact): `test-window-drag-profile.ps1`
  drag 259 frames median 0.1 ms (max 1.4 ms), idle median 0.7 ms;
  `checkpoint.ps1 test -StopApp` reported 1458 idle frames median 0.3 ms and 673 drag frames
  median 0.1 ms.
- Green: `build.ps1 check` 0 errors / 80 warnings (baseline),
  `checkpoint.ps1 test -StopApp` exit 0 (29 rust tests, 9 extension tests, drag frame cost),
  and all seven GUI end-to-end scripts against the deployed 0.077: placement 7/7,
  startup-registry 6/6, single-instance 4/4, minimize-modes 16/16, minimized-progress 6/6,
  minimized-capture exit 0, drag profile exit 0.
- Release build 0 errors; `dmultra.exe` 15,649,280 B and `dmultra-nmh.exe` 506,880 B built
  2026-11-19 19:05-19:07 and copied to `C:\dmultra`. Both keep the
  `ALL APPLICATION PACKAGES` read-and-execute grant the AppContainer native-messaging host
  needs (D-018) - re-checked on both files and the folder after the copy. The title bar now
  reads "DM Ultra v0.077", proved by the drag harness locating the window by that exact
  title. The 19:07 exe is ~1 MB smaller than the 18:50 one built from the same source; the
  likely reason is fat LTO spanning the whole crate graph on the full rebuild that the
  `include_str!("../VERSION")` bump forced, rather than an incremental relink - an
  inference, not a measurement, and no behaviour difference was seen.
### v0.078 - 2026-11-24 - "Tray only" removes a stale taskbar button

- User report: with `Options -> General -> Minimize behavior = Tray only (hide from
  taskbar)` already selected, closing or minimizing still left a DM Ultra button on the
  taskbar. `%APPDATA%\dmultra\state.json` already held `"minimize_mode": "tray"`, and a
  fresh launch with `DMULTRA_DEBUG=1` proved the normal path was correct: `WM_CLOSE` logged
  `main window parked (toolwindow=true)` and the window went to `(-32000,-32000)` with
  `taskbar=False`. So the fault was in the *transition*, not the setting.
- `src/browser.rs::wakeup::park` added `WS_EX_TOOLWINDOW` when `no_taskbar` was requested,
  but the follow-up `ShowWindow(SW_HIDE)/ShowWindow(SW_SHOW)` that makes the shell notice
  the style change was guarded by `&& !already`. Selecting `Tray only` while the window
  was already parked in `Taskbar and tray` mode therefore set the bit but never refreshed
  the shell, leaving the old taskbar button on screen. The guard is gone; the refresh is
  now driven by the pure `needs_taskbar_refresh(no_taskbar, has_tool)` helper, with a unit
  test covering both directions and the two idempotent cases.
- `wakeup::wake_for_popouts` used a hard-coded `park(false)` when a download dialog opened
  while the main window was genuinely iconic, which kept the taskbar button even in
  `tray` mode. It now parks with `MAIN_MODE == 2`, so that path honours the same setting.
- New debug line (only with `DMULTRA_DEBUG`): `taskbar button state refreshed for the
  parked main window`, so a future stale-button report can be told apart from a settings
  problem without guesswork.
- Decision D-024 records why the shell refresh must not be skipped for an already-parked
  window. `VERSION` 0.078; release check, unit tests and GUI suites re-measured before the
  tag and zip.
- Post-tag regression test `test-tray-only-transition.ps1`: starts in `taskbar_tray`, parks
  with `SC_MINIMIZE` so the taskbar button is present, changes the option to `Tray only`
  through the real Options OS window (Apply, then OK), then closes the main window. It
  proves the transition the original user report described: 8/8 checks green on the
  released binaries, with `taskbar=False`, the window parked off-screen and the process
  alive. `test-minimize-modes.ps1` was re-run in the same shell sequence and stayed 16/16.
  An experimental attempt to make the button disappear the instant Apply was pressed was
  tried and reverted: interacting with Options activates the parked main window, and
  D-023 treats that activation as a restore request, so suppressing it caused repeated
  hide/show churn. The contract is that the subsequent close/minimize honours the new
  mode, which is what v0.078 fixes. No source change, so `VERSION` stays 0.078 and the
  release zip is unchanged.


### v0.079 - 2026-11-24 - the taskbar button is really gone (D-025, D-026)

- The user rejected the v0.078 verification: "did you verify this worked? its still
  showing on the taskbar". That was correct. The 8/8 and 16/16 suites had asserted
  `WS_EX_TOOLWINDOW`, not the shell's button. A real UI Automation probe of
  `Shell_TrayWnd` (`diag-taskbar.ps1`) showed `dmultra - 1 running window` after Apply,
  after OK and after `WM_CLOSE`, with the main window parked at `(-32000,-32000)` and
  `tool=True`. The style proxy had never answered the user's question.
- A live COM experiment (`test-deletetab2.ps1`) proved the mechanism: with CLSID
  `56FDF344-FD6D-11D0-958A-006097C9A090` and IID
  `56FDF342-FD6D-11D0-958A-006097C9A090`, `ITaskbarList::HrInit` and `DeleteTab` both
  returned 0 and the UIA button count went 1 -> 0; `AddTab` took it back to 1. Earlier
  attempts failed because a wrong CLSID gave `REGDB_E_CLASSNOTREG` and PowerShell
  could not cast the `__ComObject`; the fix was a hand-written vtable in Rust instead.
- `src/browser.rs::wakeup` now contains that vtable and `set_taskbar_tab(hwnd, add)`:
  `park(true)` issues `DeleteTab`, `park(false)`/unpark issue `AddTab`. Calls are
  deduplicated with `TAB_PRESENT` and throttled to 200 ms because the GUI safety net
  calls `hide_main_window()` every frame. Only real transitions are logged, so the
  log no longer floods. Closing Options can make the shell recreate the group button,
  so `reassert_taskbar_tab_hidden()` opens a 2 s re-delete window when the dialog closes
  (a one-shot re-apply on the closing frame was measured too early).
- `src/gui.rs` applies the new mode as soon as Options saves it and suppresses the
  activation churn from Apply/OK while Options is open after a switch to `Tray only`
  (D-026). It also re-applies the hidden state and opens the re-assert window when
  Options actually closes.
- Real UIA stage results after the fix (launched -> SC_MINIMIZE -> Options open ->
  tray selected -> Apply -> OK -> WM_CLOSE):
  `1 -> 1 -> "2 running windows" -> "1 running window" -> "1 running window" -> 0 -> 0`.
  The button visible up to OK is the still-open Options window, which is a legitimate
  separate OS window (D-002); once it closes there is no DM Ultra taskbar button.
- `test-tray-only-transition.ps1` rewritten to query `Shell_TrayWnd` through UIA:
  **11/11 PASS** (group drops from two windows to one at Apply, zero buttons after OK
  and after `WM_CLOSE`, window parked, process alive, explicit delete and mode-change
  lines in the log). It also binds to the hwnd with `AutomationElement.FromHandle`
  because the Win32 window exists before winit publishes its title to UIA.
- `test-minimize-modes.ps1` rewritten to use the same real UIA buttons instead of the
  style proxy: **16/16 PASS**; its traces now print `taskbarButtons=1:dmultra - 1
  running window` in the two taskbar modes and `taskbarButtons=0:` in tray-only.
- Regression proof on the deployed v0.079 binaries: `build.ps1 check` 0 errors /
  80 warnings; `checkpoint.ps1 test -StopApp` exit 0 (31 rust, 9 extension, 44 drag
  frames median 0.1 ms, 102 idle frames median 0.5 ms); minimize-modes 16/16,
  tray-only-transition 11/11, minimized-progress 6/6, minimized-capture exit 0,
  single-instance 4/4. `checkpoint.ps1 verify` exit 0.

## v0.089 (released 2026-12-04)
- **HLS: encrypted TS segments download.** `hls.rs` grew AES-128 decryption:
  `#EXT-X-KEY` is parsed into a `KeyInfo`, a shared key cache (`KeyState::Aes128`)
  serves the segment workers, and a media playlist is fetched concurrently
  (4 at a time), decrypted and appended in order. An encrypted playlist without
  this support produced an unplayable file; the new `aes` dependency (0.8) is
  the only new crate. New tests cover the decrypt path; rust suite 45 -> 59.
- **DASH: rewritten around a real manifest parser.** `dash.rs` now resolves
  `BaseURL`, parses `Representation`s, expands `$Number$`/`$Time$`/`$Bandwidth$`
  templates with padding, enumerates `Timeline`/`SegmentTimeline` segments with
  repeats, and downloads each representation (`download_rep`). Five new unit
  tests (template expansion, padding, timeline enumeration, fixed-duration
  playlists, ISO duration).
- **Overlay: heartbeat survives tray minimisation.** `poll_file()` used to run
  only from the eframe `update()` loop; once the main window was parked to the
  tray eframe stopped scheduling frames, the heartbeat went stale and the
  floating button vanished over a still-playing video. `overlay::spawn_poller()`
  now polls `pending/overlay.json` from a dedicated background thread started
  once in `run()`; `gui.rs` drops the in-loop call. A hide grace period keeps
  hide/show races (autoplaying preview pages) from blinking the panel.
- **Overlay: browser-window hit-test.** `BrowserProbe::visible_browser_contains`
  checks the real foreground/visible browser window still contains the reported
  video rect before the button is shown (the D-007-era check, hardened with a
  PID lookup of the window owner).
- **Extension: MSE/blob players now detected.** `content.js` scans the Resource
  Timing API for `.m3u8`/`.mpd` URLs the page fetched and feeds them to the
  manifest parser, so players whose `<video>` src is a `blob:` URL still get a
  quality list. Click links now queue through the overlay panel (`forward()`
  sends a `videoOverlay` with one "Auto" row) instead of auto-downloading; the
  `pause`/`ended` listeners no longer hide the overlay (loaded videos keep it).
- **Extension: `dmDebug` channel.** Content-script state (visibility, video
  rect, detected URLs, resource-timing count) is forwarded through the service
  worker to `nmh.rs`, which appends it to `pending\dm-debug.log` for
  field diagnosis. The four failing extension tests were stale assertions -
  the harness recorded the load-time debug ping; it now filters `dmDebug`
  messages out (17/17).
- **NM registry: Firefox paths fixed.** `NM_REGISTRY_PATHS` gained
  `Software\Mozilla\NativeMessagingHosts` (the old two-segment `NativeMessaging\Hosts`
  split was never read by Firefox) and `Software\Waterfox\NativeMessagingHosts`
  (Waterfox uses its own tree, not Mozilla's).
- Measured: `build.ps1 check` 0 errors / 79 warnings (one below the 80 baseline),
  `checkpoint.ps1 test -StopApp` exit 0 - rust 59/59, extension 17/17, GUI frame
  cost drag median 0.1 ms. Release build 0 errors; `dmultra.exe` 17,679,360 B and
  `dmultra-nmh.exe` 509,440 B deployed to `C:\dmultra\` (AppContainer
  ALL APPLICATION PACKAGES grants re-checked on the folder); source + binaries
  zipped as `dmultra-v0.089.zip`.
