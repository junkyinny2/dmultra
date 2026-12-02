# DM Ultra - Changelog

One line per release. `PROGRESS.md` holds the full per-version detail (it is the
source of truth); this file is the index and the place to look first for "what changed
in version X". Newest first. Status column: `released` = tagged and published,
`built` = built and deployed to `C:\dmultra` but never tagged, `tagged` = in git only.

## Unreleased

- 2026-12-02 - tooling and publishing only, no version bump: the four local releases are
  now on GitHub (`origin/master` `77de30d`, tags `v0.080`..`v0.083`; the 2026-11-24 push
  had stopped at `v0.079`), and `checkpoint.ps1` / `test-window-drag-profile.ps1` now
  detect any `dmultra*` GUI copy instead of only a process named exactly `dmultra`, so a
  leftover A/B build (`dmultra-v082-ab.exe`) can no longer take the harness's
  single-instance handoff and turn the suite red (`PROJECT_STATUS.md` 7.26). Re-measured
  green on the deployed v0.083: 35/35 rust, 9/9 extension, 43 drag frames median 0.2 ms.
- The manual `chrome://extensions` -> Reload is still the only outstanding user-side
  step: the v0.084 sync rewrote the Chrome-loaded copy to 0.28.3, but the browser must
  reload to run the new `background.js` (content-type sniffing) and manifest.

## Released history

| Version | Status | Headline |
|---|---|---|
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
