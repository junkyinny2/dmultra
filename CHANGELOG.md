# DM Ultra - Changelog

One line per release. `PROGRESS.md` holds the full per-version detail (it is the
source of truth); this file is the index and the place to look first for "what changed
in version X". Newest first. Status column: `released` = tagged and published,
`built` = built and deployed to `C:\dmultra` but never tagged, `tagged` = in git only.

## Unreleased

- 2026-12-09 browser (v0.093): a download-link click is only taken over when DM Ultra is
  actually running. The content script used to `preventDefault()` every download link and
  hand it to the native host, so with DM Ultra closed the browser's own download was
  cancelled and nothing downloaded at all; now the click is left alone (the browser
  downloads normally) unless a liveness probe confirms the DM Ultra GUI window exists.
  The service worker probes the host (`probe` -> `guiRunning`) and broadcasts the state;
  the content script re-asks on load and every 10 s. Rust 66/66, ext 21/21.
- 2026-12-08 overlay (v0.092): fixed the v0.091 regression where the "Download this
  video" pill never appeared in Waterfox/Firefox - the occlusion gating had deleted
  the `visible_browser_contains()` fallback, so a heartbeat was rejected whenever a
  non-browser window (e.g. the terminal) sat over or near the video rect; the
  fallback is restored (any visible browser window whose rect contains the video),
  the sample points grew from 3 to 5, and auto-hide-until-hovered still works.
- 2026-12-07 overlay (v0.091): the "Download this video" pill no longer floats over
  other programs or screens - `should_show` now requires the video to be physically
  on top inside a browser window (the occlusion check is wired back in and the
  always-true "some browser window exists" fallback is deleted, D-034) - and it
  auto-hides until hovered: idle it is fully transparent and click-through
  (`WS_EX_TRANSPARENT` + alpha 0), the cursor entering its rect wakes it (80 ms poll,
  `WM_MOUSELEAVE` re-hides instantly) and an open dropdown keeps it visible.
- 2026-12-05 docs: new `FEATURES.md` - the v0.090 feature list derived directly from
  source inspection (download engine, queueing/scheduling/automation, streaming media,
  browser integration, user interface, packaging/clipboard/tray hygiene), cross-checked
  against the code before every claim. Docs-only; no code or binary changes.
- 2026-12-02 tooling/publishing (recorded with v0.084): the four local releases are on
  GitHub (`origin/master` `77de30d`, tags `v0.080`..`v0.083`), and `checkpoint.ps1` /
  `test-window-drag-profile.ps1` detect any `dmultra*` GUI copy instead of only a process
  named exactly `dmultra`, so a leftover A/B build cannot take the harness's
  single-instance handoff (`PROJECT_STATUS.md` 7.26).
- The manual `chrome://extensions` -> Reload is still the only outstanding user-side
  step: the v0.086 sync rewrote the Chrome-loaded copy to 0.28.5 (service-worker
  manifest parsing, richer rows), but the browser must reload to run the new
  `background.js` / `content.js` and manifest.

## Released history

| Version | Status | Headline |
|---|---|---|
| v0.093 | tagged + zip | A download-link click is only taken over when DM Ultra is running: the content script no longer `preventDefault()`s every download link unconditionally (which cancelled the browser's download and lost it whenever DM Ultra was closed, forcing the user to launch DM Ultra first). A liveness probe (`{"action":"probe"}` -> `guiRunning`, answered by `gui_running()` in `nmh.rs` and `browser::host_loop`) gates the handoff; the service worker caches/broadcasts the state and the content script re-asks on load + every 10 s, so the browser downloads normally when DM Ultra is down and DM Ultra takes over when it is up. Rust 66/66, ext 21/21. |
| v0.092 | tagged + zip | Fixed the v0.091 regression: the "Download this video" pill never appeared in Waterfox/Firefox because the occlusion gating deleted the `visible_browser_contains()` fallback - any heartbeat was rejected while a non-browser window (the terminal) sat over or near the video rect (`hidden: video ... not visible within a browser; fg_exe=Some("opencode.exe")` in the log). The fallback is restored (any visible, non-iconic browser window whose rect contains the video), sample points grew 3 -> 5, and the v0.091 auto-hide-until-hovered behaviour is unchanged. Rust 66/66, ext 18/18; Waterfox's installed xpi verified byte-identical to the embedded 0.28.9 package. |
| v0.090 | tagged + zip | The Waterfox/Firefox extension copy now self-updates exactly like Chrome's: `sync_installed_extension_copies` also parses `%APPDATA%\Mozilla\Firefox` and `%APPDATA%\Waterfox` `profiles.ini` and rewrites each profile's installed `dmultra@dmultra.local.xpi` from the binary's embedded MV2 package when it differs, so a DM Ultra release can never leave Waterfox/Firefox running older scripts (the staleness that made Chrome's copy self-heal in v0.083, D-029). Proven: a deliberately staled Waterfox xpi was refreshed by `dmultra browser` and came back byte-identical to the fresh build. Package 0.28.8; Rust 61/61 (2 new profiles.ini tests), ext 17/17. |
| v0.089 | tagged + zip | HLS AES-128 encrypted segments download (key cache, concurrent fetch/decrypt/append, new `aes` crate); DASH rewritten with a real manifest parser (BaseURL, representations, `$Number$`/`$Time$` templates, segment timelines); the overlay heartbeat now survives tray minimisation (dedicated poller thread) and hit-tests the real browser window; the extension detects MSE/blob players via Resource Timing, click links queue through the panel, and a `dmDebug` channel logs content-script state to `pending\dm-debug.log`; Firefox/Waterfox NM registry paths fixed. Rust 59/59 (was 45), ext 17/17. |
| v0.088 | tagged | `background.js` no longer forwards overlay heartbeats as auto-downloads; the overlay shows the full quality list and waits for a row click. |
| v0.086 | tagged + zip | The dropdown now lists every quality: HLS/DASH manifests are fetched and parsed in the **service worker** (host permissions bypass the page CORS that made the content-script fetch fail on most CDNs, so the list collapsed to the autoplaying preview clip), with variants, bitrates, estimated sizes, fMP4/TS containers and separate audio tracks; 12 panel rows (was 10). Panel polish: the pill no longer jumps sideways when the dropdown opens, header clicks close it, and queued file names are unit-tested (`<title> (1080p).ts`, no doubled extensions). Ext 17/17, Rust 45/45, live probe green. |
| v0.085 | tagged + zip | VDH-style video panel: the dropdown now shows a preview frame of the playing video, the page title/duration/site and one 40 px row per stream with a 4K/FHD/HD/SD/A badge, resolution, bitrate, estimated size and separate audio tracks. `content.js` expands HLS master playlists (`RESOLUTION`/`BANDWIDTH`/`CODECS`/`EXT-X-MEDIA`) and reports DASH as one auto row; `overlay.rs` decodes the JPEG poster and paints it with GDI. Clicking a row queues a human file name (`<title> (1080p).ts`) through `BrowserCapture.filename`, so HLS no longer saves as `index.m3u8`. Extension 14/14, Rust 38/38. |
| v0.085 | tagged + zip | The "Download this video" panel is reliable and lists every stream, like IDM. **Reliability:** the content script no longer requires `document.hasFocus()` (focus sits on the address bar / DevTools / a sibling frame most of the time - the desktop already verifies the foreground window is a browser), the reported rect is converted from CSS to device pixels by `dpr` (scaled displays used to miss the window and never show), the 2 s heartbeat runs while *any* video is known (not only after the button is shown), the per-tab overlay-owner lease expires (`OWNER_TTL_MS`) so a later/iframe video is no longer blocked, and the rescan floor is 1.5 s + 5 s. **Options:** `background.js` now offers every distinct playlist for a tab (a master requested after a variant used to be dropped), plus separate audio tracks (`audio/*` content types) - so the HLS variant list and "Audio" rows appear. The menu is a 420 px IDM-style panel: 92 px header with a captured preview thumbnail, title, site and duration, then up to 10 40-px rows listing `format · resolution · estimated size`, best quality first. `OverlayUpdate` now carries `site`/`duration`/`poster`; `update_overlay(OverlayUpdate)`. Extension 14/14, Rust 38/38. |
| v0.084 | tagged + zip | The "Download this video" panel is back and unmistakable: `overlay.rs` now draws a labelled 190x32 pill (download glyph + text + dropdown chevron) instead of a 26x26 arrow, still a separate topmost Win32 window per D-012. Video detection also reads the response `Content-Type` (`background.js` -> `webRequest.onResponseStarted`), so extensionless/MSE sources (YouTube, DASH, HLS) raise the panel and not just URLs ending in a media extension. The GUI parses `overlay.json` only when it changes (`overlay::poll_file`), which removes the per-frame `OVERLAY ignored update` spam and the lingering button. Probe: the real `DMUVideoOverlay` window was visible at the video's top-right (190x32). |
| v0.083 | tagged + zip | Browser integration self-repair: Chrome was running an unpacked copy of the extension loaded months earlier from `Downloads\browser-extension` (v0.28.0). The extension id is pinned by the manifest `key`, so the old copy stayed accepted by the native host while its scripts silently stopped intercepting link clicks. `browser::sync_installed_extension_copies()` now reads the Chrome/Edge/Brave profile databases (`Secure Preferences`/`Preferences`), finds every `browser-extension` folder a profile points at and refreshes it from the files embedded in the binary - at GUI startup and from `dmultra browser`. D-029. |
| v0.082 | tagged + zip | Saved popout positions are validated against the attached displays before use. A remembered `add-url` spot of `[2627, 436]` on a 1920-wide desktop made the Add URL / File Info window (and therefore every browser capture with "Ask before downloading browser links" on) open off-screen, so it looked like nothing happened; the progress popout had the same hole (`saved_position`, `dl-progress` positions and the Options position now all fall back to centring, with a `WINDOW` log line). New project-memory rule D-028. |
| v0.081 | tagged + zip | The download status window gets the standard minimize / maximize / close caption buttons again: the popout is no longer given `WS_EX_TOOLWINDOW` (a tool window only offers a close button) and its style is forced to carry `WS_MINIMIZEBOX`/`WS_MAXIMIZEBOX` (D-027). New Options -> General -> Behavior -> "Always on top" (`Settings.always_on_top`, `dmultra config always-on-top 1`) keeps the main window above the other applications and is applied live through `ViewportCommand::WindowLevel`. |
| v0.080 | tagged + zip | Queue export/import + ordering (`dmultra queue export/import/order`, File menu, Tasks -> Reorder Queues); `PARITY_PLAN.md` re-synced with `PROGRESS.md`; README RSS/feature drift fixed; 34/34 tests. |
| v0.079 | tagged + zip | The shell's taskbar button is now really removed in `Tray only` mode: an explicit `ITaskbarList::DeleteTab` (D-025) replaces the unreliable `WS_EX_TOOLWINDOW` proxy, with a short re-assert window after Options closes and activation suppression around Apply/OK (D-026). Both GUI suites now assert the real UIA taskbar button: transition 11/11, minimize-modes 16/16. |
| v0.078 | tagged + zip | Switching to `Tray only` while the main window was already parked now removes the taskbar button: the `WS_EX_TOOLWINDOW` change is followed by the hide/show cycle the shell needs, even when the window is already parked. A popout opened while the main window is iconic also honours the selected minimize mode instead of hard-coding "keep the taskbar button". |
| v0.077 | tagged + zip | Clicking the taskbar button of a parked main window shows it again. A parked window is still `WS_VISIBLE`, so the shell sends `SC_MINIMIZE` (not `SC_RESTORE`) on that click and the hook used to park it right back. `test-single-instance.ps1` and `test-window-drag-profile.ps1` also stopped lying: one asserted the pre-D-007 hide semantics, the other could not run against a maximized foreground app. |
| v0.076 | tagged + zip | Window dragging is no longer capped at ~5 fps: the Win32 window sweep is cached and skipped inside the modal move loop. Measured with a progress window open: 402 ms -> 0.6 ms per frame, 3 -> 40 frames during one title-bar drag, popout close latency 288 ms -> 4 ms. |
| v0.075 | tagged + zip | Extension: attach the video observer only once `documentElement` exists, label streams with the playing resolution, send the 2 s overlay heartbeat `overlay.rs` expects; `EXT_VERSION` now comes from `CARGO_PKG_VERSION` (D-014 closed). |
| v0.074 | tagged + zip `385cc3a` | Status window "Open" uses the shell open verb; no stderr writes in a GUI exe; panic hook writes `panic.log`. |
| v0.073 | tagged `dff3be5` | Park the main window off-screen so popouts stay interactive. |
| v0.072 | tagged | Child windows keep working while the main window is out of the way. |
| v0.067 | built | Finish the self-clocking busy-waker (`spawn_busy_waker` takes `frame_seq`); popout close latency 401 ms. |
| v0.066 | tagged | Fix the progress popout freezing when the main window is hidden (unbounded wake queue). |
| v0.065 | built | Popout hooks scan this process' own windows; waker caches the window handle instead of `EnumWindows`. |
| v0.064 | tagged | Instant popout close: wndproc subclass hides on `WM_CLOSE` (30-80 ms, was 300 ms-3.4 s). |
| v0.063, v0.061, v0.060 | tagged | Tray / single-instance / startup work around the v0.051 feature set. |
| v0.051 | built | Wake while any child window is open; minimize-to-tray modes; launch at startup (HKCU Run); one GUI at a time; `--background`. |
| v0.046 | built | Progress repaints while the main window is minimized (synthetic `WM_SIZE`). |
| v0.045 | built | Main window centres on first run; remembers position and size; off-screen spot falls back to centred. |
| v0.044 | built | Browser captures work while minimized; utility windows centre on the work area. |
| v0.043 | built | Fix the inverted "ask before downloading browser links" option and its serde alias. |
| v0.042 | built | Browser clicks start immediately (no File Info window); stale pending entries dropped; NMH starts the app if needed. |
| v0.041 | built | Overlay menu shows the video title plus the resolution/quality list. |
| v0.040 | built | Video overlay driven by the extension heartbeat (`pending\overlay.json`). |
| v0.039 | tagged | Sub-window and Options positions persist after a real move. |
| v0.038 | tagged | FTP/proxy/language audit: PAC URL, proxy-from-IE, FFmpeg path UI, i18n loader + `locales/en.json`; full parity pass. |
| v0.037 | tagged | RTSP recording (interleaved RTP) + MMS HTTP fallback. |
| v0.036 | tagged | DASH (.mpd) download + optional FFmpeg remux. |
| v0.035 | tagged | Browser parity pass: extension + native messaging host robustness. |
| v0.034 | tagged | Cookie header from browser-captured cookies; per-download User-Agent; referer confirmed. |
| v0.033 | tagged | Import/export the download list (JSON); batch URL expansion; per-host connection limits applied. |
| v0.032 | tagged | Completion sound setting; per-host connection limits; refresh-address settings + UI. |
| v0.031 | tagged | Post-download actions (`postdownload.rs`), power actions with countdown, Options UI, `JobOptions`, `state.rs` corruption cleanup. |
| v0.030 | tagged `a1f7f24` | Sub-windows open centred over the main window; only user-moved positions persist. |
| v0.029 | tagged | Native title bars use the app theme colours; Confirm Delete window. |
| v0.001 - v0.028 | tagged | The build-out of the engine, GUI, queues, scheduler, FTP, HLS, clipboard, limiter and browser integration. |

## How to add an entry

When a version is built, add a `### vX.YYY - <headline>` block under **Unreleased**
with what changed, what was tested, and what is still owed (tag, zip, publish). When it
is tagged and published, move the block to the table as one row and set the status.
Then run `checkpoint.ps1 save -Note "vX.YYY <what>"` (from `C:\dmultra\dmultra-base`).
