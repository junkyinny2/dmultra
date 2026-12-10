# DM Ultra - Tasks

Rule: tick a box only when its proof command has actually run. `PROJECT_STATUS.md`
holds the state snapshot, `CHANGELOG.md` the release index, `PROGRESS.md` the full
per-version detail. Add new work under **Todo**, newest P0 first.

## Done

### v0.093 - a download click is only taken over when DM Ultra is running (done 2026-12-09)

- [x] User report: with DM Ultra closed, clicking a download link lost the download -
      the browser's own download was cancelled and nothing downloaded unless DM Ultra
      had been launched first.
- [x] Root cause: `content.js` called `preventDefault()` on **every** download-link
      click and handed the URL to the native host unconditionally, so the browser's
      download was always swallowed; the handoff only worked if DM Ultra was already up.
- [x] `src/nmh.rs` + `src/browser.rs` (`host_loop`): a `probe` action replies
      `{"ok":true,"guiRunning":<bool>}` from `gui_running()` (the EnumWindows check for
      the "DM Ultra"/"DM Ultra v*" window) - no pending file, no auto-launch.
- [x] `browser-extension/background.js`: caches the liveness state, probes the host on
      install/startup and on a page's `dmultraState?` request, and broadcasts
      `{action:'dmultraState', loaded}` to every tab; an unreachable host is treated as
      "not loaded" so the browser always falls back.
- [x] `browser-extension/content.js`: caches `dmultraLoaded`, re-asks on load and every
      10 s, and only `preventDefault()`s + forwards a download click when DM Ultra is
      actually running; otherwise the click is left alone and the browser downloads
      normally. The context-menu "Download with DM Ultra" stays unconditional.
- [x] Tests: 3 new content tests (not-loaded fallback, takes-over-when-up, harness
      liveness) + 1 background probe test; Rust **66/66**, extension **21/21**.
- [x] Live proof: a native-messaging `probe` frame into the deployed `dmultra-nmh.exe`
      returns `guiRunning:false` with the GUI down, `true` with it running, `false`
      again after it is stopped.
- [x] Release: VERSION 0.093, package 0.28.10, both exes deployed to `C:\dmultra`
      (ACL grants re-applied), `dmultra.exe browser` regenerated the extension + NM
      manifests, tagged `v0.093`, zipped as `C:\dmultra\dmultra-v0.093.zip`.
- [ ] Human step: `chrome://extensions` -> Reload so the browser runs the new
      content/background scripts; then confirm a download-link click downloads normally
      with DM Ultra closed and is taken over only when DM Ultra is running.

### v0.090 - the Waterfox/Firefox extension copy self-updates like Chrome's (done 2026-12-04)

- [x] User report: the Waterfox/Firefox extension must work just like the Chrome one.
      Chrome's loaded copy self-heals at every GUI start (`sync_installed_extension_copies`,
      v0.083/D-029) because the scan only covered the six Chromium `User Data` folders;
      Waterfox's installed `.xpi` was a frozen snapshot inside the profile, so every DM
      Ultra release left Waterfox on older scripts until a manual reinstall.
- [x] `src/browser.rs`: `GECKO_DATA_DIRS` (`Mozilla\Firefox`, `Waterfox`) +
      `gecko_profile_paths()` (tolerant `profiles.ini` parser: only `[Profile*]`
      sections, `IsRelative=0` honoured, empty `Path=` skipped) +
      `refresh_gecko_extension_copy()`; `sync_installed_extension_copies` now also
      rewrites each profile's `extensions\dmultra@dmultra.local.xpi` from
      `firefox_xpi_bytes()` (the embedded MV2 package) when the bytes differ, and
      logs `refreshed stale installed Firefox extension copy ... (restart the
      browser to run it)`. `GECKO_EXT_ID` is now the single source of the add-on id
      used by both manifests and the NM host manifest.
- [x] Tests: 2 new profiles.ini parsing tests (section filtering, relative/absolute
      resolution, empty-path skip); Rust **61/61**, extension **17/17**, drag harness
      green (`checkpoint.ps1 test -StopApp`, 51 drag frames median 0.1 ms).
- [x] Proof of the self-heal: the Waterfox xpi was deliberately stale'd, then
      `dmultra browser` logged the refresh and the file came back byte-identical to
      the freshly built `dmultra-firefox.xpi` (SHA256 `33E0252C...`). The v0.090
      package bump (0.28.8) also refreshed the Chrome-loaded copy the same run.
- [x] Release: VERSION 0.090, package 0.28.8, both exes deployed to `C:\dmultra`,
      tagged `v0.090`, zipped as `C:\dmultra\dmultra-v0.090.zip`.
- [ ] Human step: restart Waterfox so it runs the refreshed 0.28.8 copy (the log
      line says so); Chrome needs its usual `chrome://extensions` -> Reload.

### v0.086 - full quality lists (service-worker manifest parsing) + panel polish (done 2026-12-02)

- [x] User feedback on v0.085: the dropdown had few options (often only the autoplaying
      preview clip) because the playlist fetch ran in the content script, where page
      CORS blocks most CDNs.
- [x] `browser-extension/background.js`: `parseManifest` in the service worker - fetches
      HLS/DASH with `<all_urls>` permissions (cookies first, cookieless retry), parses
      variants (`RESOLUTION`/`BANDWIDTH`/`CODECS`), `EXT-X-MEDIA` audio, media-playlist
      duration, DASH representations, and replies with structured `manifestParsed` rows.
- [x] `browser-extension/content.js`: manifests now go to the background
      (`requestManifest`, deduped per URL); the local parser remains the fallback when
      the background reports failure; rows merge through `addVideo`.
- [x] Row caps raised: content sends 14, the panel lists 12 (best-first, audio last).
- [x] `src/overlay.rs`: the dropdown grows leftward so the pill stays put; header clicks
      close the panel; `menu open`/`preview frame decoded` log lines;
      `suggested_filename()` extracted with unit tests (title stem, `1080p` tag, audio,
      container, no doubled extension); `quality_short_label` no longer dumps raw labels
      into file names.
- [x] Tests: extension **17/17**, Rust **45/45**, `checkpoint.ps1 test -StopApp` green.
- [x] Live proof (`C:\tmp\probe_overlay_v086.ps1` on the deployed exes): pill 190x32
      visible, preview decoded, menu 420x244, row click logged
      `queued: M3U8 - 1920x1080 -> Overlay probe (1080p).ts`; foreground rule re-proved
      (panel refuses to show while the console owns the foreground).
- [ ] Human step: `chrome://extensions` -> Reload (the sync already wrote 0.28.5 to
      `Downloads\browser-extension`), then on a streaming site confirm the dropdown
      lists every quality of the real show, not just the preview.

### v0.085 - Video DownloadHelper-style media list, preview and file names (done 2026-12-02)

- [x] Studied the installed VDH extension with REA (`rea analyze-javascript-application`):
      MV3 JS/HTML + WebAssembly, so Ghidra (12.1.3, below REA's 12.2 floor) does not
      apply; WASM internals were not verified. Used its media-list UX as the reference.
- [x] `browser-extension/content.js`: richer `addVideo` records (`label`, `detail`,
      `kind`, `height`, `bandwidth`, `size`, `codecs`, `container`); `parseHLS` parses
      master-playlist variants (resolution/bandwidth/frame rate/codecs) and
      `EXT-X-MEDIA` audio tracks; `parseDASH` reports the best representation as one
      auto row (dash.rs only handles the first representation); direct files show the
      response `Content-Length`; poster frame captured via canvas (cached 8 s).
- [x] `browser-extension/background.js`: passes response size to the content script and
      recognises audio content types as selectable streams.
- [x] `src/overlay.rs`: 420-wide VDH-style panel - preview thumbnail, title, duration,
      site, 40 px rows with 4K/FHD/HD/SD/A badges, quality + detail ("HLS - 5.0 Mbps -
      84 MB"), audio rows, best-first order, 10-row cap; new `OverlayUpdate`/
      `QualityRow`/`Poster` model; base64 JPEG decode + GDI `StretchDIBits`.
- [x] Human file names: `queue_video_download` sends `filename` (`<title> (1080p).ts`,
      real container); `browser::take_pending` returns `BrowserCapture`; `gui.rs`
      applies the suggested name once and falls back to the URL segment.
- [x] Tests: extension **14/14** (HLS master expansion, page metadata, poster guard),
      Rust **38/38** (`capture_from_payload` filename/referer/batch/blank cases),
      `checkpoint.ps1 test -StopApp` green (drag median 0.2 ms).
- [x] Release: VERSION 0.085, package 0.28.4; both exes deployed; `dmultra browser`
      regenerated the 0.28.4 extension and refreshed the Chrome-loaded copy.
- [ ] Human step: `chrome://extensions` -> Reload, then play a video and confirm the
      dropdown shows the preview, per-quality rows and audio tracks, and that a
      queued HLS row saves as `<title> (1080p).ts` rather than `index.m3u8`.

### v0.084 - the "Download this video" panel is visible and detection is broadened (done 2026-12-02)

- [x] Root-caused the missing popup: the overlay had shrunk to a 26x26 arrow icon
      (present but unnoticeable) and detection only matched media file extensions, so
      MSE/`blob:` videos (YouTube, many DASH/HLS players) never raised it. The Ghidra
      material in `reference/idm-ghidra-decompile` was checked first - it is IDM's
      download engine (chunk lists, header parser, temp files), not the video popup.
- [x] `src/overlay.rs`: labelled 190x32 pill (download glyph + "Download this video" +
      dropdown chevron) with a 320-wide quality menu, `WS_EX_LAYERED` added; still a
      separate topmost `WS_EX_NOACTIVATE` window (D-002/D-012/D-031).
- [x] `overlay::poll_file()` parses `pending\overlay.json` only on a changed mtime,
      hides immediately on `videoOverlayHide` or a stale file, and `gui.rs` now just
      calls it. The old per-frame parse and its `OVERLAY ignored update` spam are gone.
- [x] `browser-extension/background.js`: `webRequest.onResponseStarted` with
      `['responseHeaders']` sniffs the response `Content-Type`, maps `video/*` /
      mpegurl / dash+xml to a format, ranks manifests > whole files > segments, and
      never offers `.ts`/`.m4s` segments.
- [x] Tests: extension **10/10** (new content-type case), Rust **35/35**,
      `build.ps1 check` 0 errors / 80 warnings; release build OK; both exes deployed to
      `C:\dmultra` with the AppContainer `(RX)` grants; `dmultra browser` regenerated
      `C:\dmultra\browser-extension` (0.28.3) and refreshed the Chrome-loaded copy.
- [x] Live proof: a fake heartbeat with a rect inside the foreground Chrome window
      created the real `DMUVideoOverlay`, **visible**, at the video's top-right
      (190x32, `(1098,185)-(1288,217)`); the log shows one `OVERLAY show candidate`
      and one `OVERLAY hidden` and no spam. Probe: `C:\tmp\probe_overlay.ps1`.
- [ ] Human step: `chrome://extensions` -> Reload so Chrome runs the 0.28.3 scripts,
      then play a video and confirm the "Download this video" pill appears.

### Persistent memory system (the `agents2.md` request) - built 2026-11-18

- [x] Inspected the whole project (25 modules in `src/`, extension, build, deploy, git, runtime state).
- [x] `AGENTS.md` - permanent rules (already existed; kept as-is, only the checkpoint-tool section was added).
- [x] `PROJECT_STATUS.md` - current state, architecture map, error/solution table, exact next steps.
- [x] `TASKS.md` - this file.
- [x] `DECISIONS.md` - locked decisions D-001 .. D-016 with the reason each exists.
- [x] `CHANGELOG.md` - one-line release index + an `Unreleased` section for v0.074.
- [x] `checkpoint.ps1` - the checkpoint system: `status` (resume briefing), `verify`
      (memory files complete and fresh), `save -Note "..."` (stamp a checkpoint).
- [x] Checkpoint discipline recorded in `AGENTS.md`: save at milestones and before compaction.
- [x] Repaired the git worktree pointer that the folder cleanup broke (`PROJECT_STATUS.md` 7.9).
- [x] Proof run: `cd C:\dmultra\dmultra-base; .\checkpoint.ps1 verify` -> exit 0
      (at the time the tree was at `C:\dmultra-base`; it now lives at
      `C:\dmultra\dmultra-base`)
      ("PASS memory system is complete and current", measured 2026-11-19).

### v0.076 follow-up - the three stale GUI scripts + a one-command milestone check (done 2026-11-19)

- [x] `test-minimize-modes.ps1`, `test-minimized-progress.ps1` and
      `test-minimized-capture.ps1` now assert the D-007 contract instead of an
      iconic minimize. Each gained `IsParkedOffScreen` / `IsOutOfSight` /
      `HasTaskbarButton` helpers (built on `GetWindowRect` and
      `WS_EX_TOOLWINDOW`) and prints `iconic= visible= at= taskbar=` on every
      check. Proof run against the deployed v0.076, each in a fresh shell:
      minimize-modes 13 PASS / 0 FAIL (exit 0), minimized-progress 6 PASS /
      0 FAIL (exit 0, bar painted 94 %, popout close latency 2 ms),
      minimized-capture exit 0 reporting `main still out of sight: True`.
- [x] Proven that the scripts were wrong and not the app: before the change the
      same three scripts failed only their iconic checks (modes 6/8/12, progress
      2 of its 6, capture threw at its minimize step) while every real behaviour
      passed - popout opened while out of sight, transfer completed, progress bar
      painted 94 %, popout close latency 3 ms.
- [x] `test-minimize-modes.ps1` now counts the app's own popout windows before
      the minimize and expects a genuine iconic minimize only when none are open,
      because `gui.rs:2348` parks the window in *any* mode while a popout is
      open. That is why one run parked in "taskbar" mode and the next did not: a
      leftover download in `state.json` had its progress window open at startup.
      Proof: `unused\probe-taskbar.ps1` prints the app's titled top-level windows
      before and after the minimize (`Download status - minimized-progress-test.bin`
      was open; with the leftover removed, popouts=0 and the minimize is iconic).
- [x] `checkpoint.ps1` has a `test` mode: cargo test + the extension's
      `node --test` suite + `test-window-drag-profile.ps1`, one pass/fail line per
      suite, exit code = number of red suites, and the dragging median asserted
      against `-DragMaxMs` (default 1.0 ms) so the D-021 fast path cannot regress
      silently. `-SkipGui` drops the desktop-dependent harness, `-StopApp` stops a
      running instance first and restarts it afterwards, and a red suite dumps its
      full output to `unused\checkpoint-<suite>.txt`. Proof run:
      `.\checkpoint.ps1 test -StopApp` -> `ok rust unit tests - 29 passed, 0
      failed`, `ok extension tests - 9 of 9 pass, 0 fail`, `ok gui frame cost -
      34 idle frames median 0.6 ms, 40 drag frames median 0.1 ms`,
      `PASS every suite ran green (14 s)`, exit 0. `.\checkpoint.ps1 test -SkipGui`
      -> same two suites green in 3 s, exit 0.
- [x] No app code changed, so `VERSION` stays 0.076 and no tag or zip is due
      (D-015). `.\checkpoint.ps1 verify` still exits 0.

### v0.077 - the taskbar button of a parked window (done 2026-11-19)

- [x] Found the real cause of "clicking the taskbar icon does nothing": a parked window is
      still `WS_VISIBLE` and non-iconic (that is what keeps its taskbar button and keeps
      eframe painting the popouts), so the shell believes it is open and its click arrives as
      `SC_MINIMIZE`, not `SC_RESTORE` - which the hook intercepted as a minimize and parked
      again. Proof before the change: `unused\probe-uia-taskbar.ps1` invoking the shell's own
      UIA taskbar button left the window at `(-32000,-32000)` with only a `main window parked`
      log line (`unused\fix-winlines.txt`).
- [x] `src/browser.rs` + `src/gui.rs` fix: treat either syscommand (and any activation) while
      parked as "show it", restore it, wake the GUI in the same frame so its safety net stops
      re-parking it. Proof after the change: the same UIA click moved the window to
      `(589,231)` and the next click parked it again (`unused\probe-uia-after2-sum.txt`), and
      `test-minimize-modes.ps1` -> 16 PASS / 0 FAIL, exit 0 against the deployed 0.077,
      including its two new checks (`taskbar click shows the parked window`,
      `clicking the icon again parks it again`). Recorded as D-023.
- [x] Proved `test-single-instance.ps1` was wrong and not the app: `unused\probe-bg.ps1`
      samples the window state over 10 s against both the deployed 0.077 and the saved
      `C:\dmultra\unused\dmultra-v0076.exe`, and both binaries settle into the identical
      `visible=True iconic=False toolwindow=True at=(-32000,-32000)`; the not-visible state
      lasts only 230-350 ms after the window is created, so the old `NOT IsWindowVisible`
      check passed only by racing that transient. The script now asserts the D-007 contract
      (settled out-of-sight, genuine on-screen reveal, one process left, request consumed):
      4 PASS / 0 FAIL exit 0, run twice in a row. Proof:
      `pwsh -NoProfile -File .\test-single-instance.ps1`.
- [x] `test-window-drag-profile.ps1` now runs even when a maximized app owns the foreground
      (VS Code covers the work area here and both `SetForegroundWindow` and
      `SwitchToThisWindow` are refused): it escalates into the topmost band and leaves it
      again before reporting. Proof: it measured 259 drag frames at 0.1 ms median with VS
      Code maximized, exit 0, where the run before the change threw "our window will not come
      to the top of the Z-order".
- [x] Re-measured everything against the deployed 0.077: `.\build.ps1 check` 0 errors /
      80 warnings, `.\checkpoint.ps1 test -StopApp` exit 0 (29 rust, 9 extension, drag median
      0.1 ms), placement 7/7, startup-registry 6/6, single-instance 4/4, minimize-modes 16/16,
      minimized-progress 6/6, minimized-capture exit 0. Release build 0 errors, both exes
      deployed with their `ALL APPLICATION PACKAGES` grant verified afterwards (D-018),
      `VERSION` 0.077, tag `v0.077` and the release zip.

### v0.078 - tray-only taskbar button (done 2026-11-24)

- [x] Reproduced the report's starting state (`minimize_mode: tray`) and proved a fresh
      close already parks correctly (`toolwindow=true`, `taskbar=False`, process alive).
      The fault is the transition: changing Options while the window is already parked.
- [x] `src/browser.rs`: removed the `&& !already` guard around the show/hide cycle in
      `park`, added `needs_taskbar_refresh(no_taskbar, has_tool)` + a unit test, and made
      `wake_for_popouts` honour `MAIN_MODE` instead of always parking with the taskbar
      button. Recorded as D-024.
- [x] Rebuilt, deployed both exes, re-ran the compile check, the unit/extension/frame-cost
      suites and the GUI minimize-mode script; tagged, pushed and zipped v0.078 with both
      binaries. See `PROGRESS.md` for the measured results.
- [x] Added `test-tray-only-transition.ps1` after the tag: starts in `taskbar_tray`, parks
      the main window with its taskbar button via `SC_MINIMIZE`, changes Minimize behavior
      to `Tray only` in the real Options dialog, presses Apply then OK, and closes the
      window. 8/8 checks pass against the released v0.078 binaries (`taskbar=False`,
      process alive). No source change, so no new version was cut.

### v0.079 - the real taskbar button (done 2026-11-24)

- [x] Proved the v0.078 verification was invalid: the user could still see the button, and
      a UI Automation probe of the shell's `Shell_TrayWnd` showed `dmultra - 1 running
      window` after Apply, OK and `WM_CLOSE` while `WS_EX_TOOLWINDOW` was set. The old
      suites only asserted the style bit. Recorded as D-025.
- [x] Proved the mechanism live with a COM probe: `ITaskbarList::DeleteTab` takes the real
      UIA button from 1 to 0, `AddTab` puts it back. Added a hand-written vtable in
      `src/browser.rs::wakeup` and wired `DeleteTab` into `park(true)` / `unpark` and
      `AddTab` into `park(false)`. Calls are deduplicated and throttled (200 ms); the
      one-shot re-apply at Options-close was too early, so `reassert_taskbar_tab_hidden()`
      opens a 2 s window of re-deletes (D-025).
- [x] `src/gui.rs` applies the new mode when Options saves it and suppresses the Apply/OK
      activation of the parked main window (D-026), then re-applies the hidden state when
      Options closes so the shell cannot resurrect the group button.
- [x] Rewrote both GUI suites to query the shell's own UIA buttons instead of the style
      proxy: `test-tray-only-transition.ps1` **11/11 PASS** (main window leaves the group
      at Apply, zero buttons after OK and after `WM_CLOSE`) and `test-minimize-modes.ps1`
      **16/16 PASS**. The stage-by-stage UIA trace is in `PROGRESS.md` v0.079.
- [x] Re-measured on the deployed v0.079 binaries: `build.ps1 check` 0 errors / 80 warnings,
      `checkpoint.ps1 test -StopApp` exit 0 (31 rust, 9 extension, 44 drag frames median
      0.1 ms), minimized-progress 6/6, minimized-capture exit 0, single-instance 4/4,
      `checkpoint.ps1 verify` exit 0. Version bumped to 0.079; tag, zip and push below.

### P0 - tree green, v0.074 and v0.075 landed - done 2026-11-19

- [x] Version drift killed and made permanent: `EXT_VERSION = env!("CARGO_PKG_VERSION")`
      in `src/browser.rs`; `Cargo.toml` 0.28.2 = generated and on-disk extension manifest
      0.28.2. Proof run: `.\build.ps1 test` -> 29 passed; 0 failed (D-014 closed).
- [x] The three failing extension tests fixed in `browser-extension/content.js`: observer
      attached only once `documentElement` exists, stream labels carry the playing
      resolution, 2 s overlay heartbeat added. Proof run: `node --test
      browser-extension/background.test.js browser-extension/content.test.js` -> 9 pass, 0 fail.
- [x] v0.074 landed in git: `git checkout --ignore-other-worktrees master` (the branch was
      locked to the stale `C:/dmultra/unused` worktree - plain checkout refused), code
      commit `1fa7935`, memory/docs commit `385cc3a`, tag `v0.074`,
      `C:\dmultra\unused\releases\dmultra-v0.074-20261119.zip` (105 entries, both exes).
- [x] v0.075 released: extension fixes + `EXT_VERSION` change + `VERSION` 0.075, release
      build 0 errors / 80 warnings, both exes copied to `C:\dmultra` (new extension code
      verified inside the deployed exe), tag + zip.
- [x] `unused/` and `reference/` git-ignored; the six GUI end-to-end `test-*.ps1` scripts
      restored to the repo root and tracked again (D-019).
- [x] Published: `git push origin master` moved `9ed1e8a -> de04574` and the 16 tags that
      were missing (`v0.041` .. `v0.075`) are now on GitHub. Proof run:
      `git --no-pager ls-remote --tags origin` lists `v0.075`.
- [x] Re-created `C:\dmultra\browser-extension` (the folder cleanup had archived it away) by
      running `C:\dmultra\dmultra.exe browser`; the deployed `content.js` is 15,325 B -
      byte-identical to the fixed repo copy - and the generated manifest is 0.28.2.
- [x] `checkpoint.ps1` understands the derived version: `status` resolves
      `EXT_VERSION = env!("CARGO_PKG_VERSION")` to the package version and only complains
      when the two really differ (it used to print the literal macro name and claim the
      three versions disagreed). Proof run: `.\checkpoint.ps1 status` prints
      `version (extension): 0.28.2 (follows CARGO_PKG_VERSION)` and `.\checkpoint.ps1 verify`
      exits 0.

### v0.076 - window dragging and click latency (done 2026-11-19)

- [x] Found the real cause of the choppy dragging: `apply_titlebar_theme` ran
      `EnumWindows` once per frame (~200 ms per sweep on this machine), so every frame
      cost ~200 ms (~5 fps) and ~400 ms while a progress popout was open. Proof run:
      `pwsh -NoProfile -File .\test-window-drag-profile.ps1` against the deployed
      v0.075 - idle avg 207.9 ms (median 200.6), a 675 ms drag produced 5 frames at
      200.5 ms; with a progress window open 402 ms per frame and 3 drag frames.
- [x] Cached the sweep (`ChromeCache`: window list + per-window theme signature + last
      scan, pruned with `IsWindow`) and skipped it, the popout hook sweep and every
      file / registry / clipboard / state read while a window of ours is inside the
      modal move loop. Proof run: the same script on v0.076 - drag 40 frames @ 0.2 ms
      plain and 40 @ 0.6 ms with the progress window open, idle median 0.7 ms, live
      median 0.8 ms. Decision D-021.
- [x] Double-clicking a download row opens its status window at the user's own speed
      (`GetDoubleClickTime`, 500 ms default) instead of egui's 300 ms between-frames
      rule, which a 200-400 ms frame always rejected (D-022).
- [x] `test-window-drag-profile.ps1` is tracked and reliable: it finds the caption with
      `WM_NCHITTEST`, verifies with `WindowFromPoint` + `GetAncestor`, raises our window
      first, escalates to `SwitchToThisWindow` when `SetForegroundWindow` is refused, and
      throws if the window never moved instead of reporting zero drag frames. The earlier "no drag frames"
      runs were the harness, not the app - Excel's window was over the caption and took
      the synthesized click (proved with `unused\probe-hwnd.ps1`).
- [x] Popout close latency in the same run: 288 ms (v0.075) -> 4 ms (v0.076).
- [x] v0.076 released: `VERSION` 0.076, release build 0 errors / 80 warnings,
      `dmultra.exe` 16,652,288 B + `dmultra-nmh.exe` 519,680 B deployed to `C:\dmultra`,
      tagged and zipped with both exes.
- [x] Suites re-run after the change: `.\build.ps1 check` 0 errors / 80 warnings,
      `.\build.ps1 test` 29 passed / 0 failed, `node --test` 9 pass / 0 fail,
      `.\checkpoint.ps1 verify` exit 0.

### Application work shipped (v0.029 -> v0.074)

- [x] v0.029-0.031 - themed native title bars, centred sub-windows, `PARITY_PLAN.md`,
      repair of the 770 KB of byte noise in `src/state.rs`, `Settings.schema` +
      `State::migrate()`, `DownloadRec` extra fields, `engine::JobOptions` threaded
      through every caller, `src/postdownload.rs` (program / antivirus / power actions
      with cancellable countdown), Options "After download" + "Antivirus" sections.
      Tagged and released as `v0.031`.
- [x] v0.032-0.038 - parity phases 2-8: completion sound setting, per-host connection
      limits, refresh-address settings, JSON import/export of the download list, batch
      URL expansion, browser-captured cookies + per-download User-Agent + referer,
      extension/NMH robustness, DASH `.mpd` + optional FFmpeg remux, RTSP recording +
      MMS HTTP fallback, PAC URL + proxy-from-IE + FFmpeg path UI, i18n loader +
      `locales/en.json`.
- [x] v0.039-0.048 - sub-window position persistence after a real move, video overlay
      driven by the extension heartbeat, overlay menu with title + quality list,
      browser clicks start the download without the File Info window, repaints while
      minimized, main window centring + remembered position/size, launch-at-startup
      (HKCU Run), single-instance handoff, minimize-to-tray modes.
- [x] v0.060-0.067 - instant popout close (wndproc subclass hides on `WM_CLOSE`),
      hook install scans this process' own windows instead of `EnumWindows`, wake while
      any child window is open, self-clocking busy-waker (bounded to one wake in
      flight; measured `WM_CLOSE` in ~190 ms, CPU ~2% of a core, was ~45%).
- [x] v0.072-0.073 - child windows keep working while the main window is parked
      off-screen. Last tag in the repo: `v0.073` (`dff3be5`).
- [x] v0.074 (built + deployed, still uncommitted) - Open buttons use the shell open
      verb instead of `explorer.exe <path>`, `open_action_blocker` + status-bar
      reporting + `OPEN` log lines, `gui::open_action_tests` (3 tests), no `println!`
      left in `state.rs`, panic hook writes `panic.log`, v0.067 waker finished.

## Doing

- Nothing in flight. v0.080 .. v0.083 are all committed, tagged, zipped and now
  **pushed**: `origin/master` is `77de30d` and `v0.080`..`v0.083` are on GitHub
  (pushed 2026-12-02; the 2026-11-24 push had stopped at `v0.079`, so the release
  procedure was four versions behind). The deployed `dmultra.exe` /
  `dmultra-nmh.exe` in `C:\dmultra` are from the v0.083 build (FileVersion
  0.28.2.0, SHA256 `65533AEE...` / `1E6B6AAE...`).
- Next up is the first unchecked P1 item below (notifications/toast parity) or
  whatever the user picks; nothing is half-finished in the tree.

### v0.081 - download status caption buttons + always on top (done 2026-12-02)

- [x] The download status window now offers minimize / maximize / close. Cause: the
      popout hook added `WS_EX_TOOLWINDOW` (to keep it out of the taskbar), and a tool
      window is drawn with a small caption that only has a close button.
      `browser::wakeup::make_unowned` now strips the bit, forces
      `WS_SYSMENU | WS_MINIMIZEBOX | WS_MAXIMIZEBOX` and asks for one
      `SWP_FRAMECHANGED` frame refresh; the window stays un-owned. D-027.
- [x] The maximize button does expand the popout: the popouts stay topmost, and
      `ShowWindow(SW_MAXIMIZE)` (DefWindowProc's answer to `SC_MAXIMIZE`) cannot
      expand a topmost window on this shell. `subclass_proc` serves `SC_MAXIMIZE`
      with `SetWindowPlacement(SW_SHOWMAXIMIZED)`; minimize and restore were
      already fine. `record_popout_move` ignores maximized windows.
- [x] Options -> General -> Behavior -> "Always on top" (`Settings.always_on_top`).
      Applied at creation (`with_window_level`) and live via
      `ViewportCommand::WindowLevel`, only when the saved value changes.
      CLI: `dmultra config always-on-top 1|0`.
- [x] Proof: `build.ps1 check` 0 errors / 80 warnings; `build.ps1 test`
      34 passed, 0 failed. `unused\probe-popout-caption.ps1` against the deployed
      binary: 13/13 PASS - caption style bits (min/max/close, no toolwindow),
      minimize -> iconic -> restore, maximize -> `IsZoomed`, main window topmost
      with the option on and not topmost with it off.

### v0.082 - remember-where-it-was could hide a dialog (done 2026-12-02)

- [x] Real report: Add URL opened no dialog and browser links did not start a
      download. Cause: the saved `window_positions."add-url"` was `[2627, 436]`
      (off the 1920-wide desktop), so the File Info window opened off-screen;
      browser captures with "Ask before downloading browser links" enabled open that
      same window, so the download never started. The log line
      `[BROWSER] capture opened File Info (...)` in the user's session proved the
      capture itself was received.
- [x] Every remembered popout position is now checked with `monitor_bounds_ok`
      before use (`DmApp::saved_position`, the progress popout's per-ID and
      `dl-progress-last` positions, `SettingsDialog::open_with`); a rejected spot
      falls back to centring and logs `WINDOW ignoring off-screen saved position`
      once per key/position (the dialog rebuilds its builder every frame, so the
      guard needs the dedupe). D-028.
- [x] Proof: `unused\probe-popout-onscreen.ps1` seeds both positions at (3000,300)
      and asserts the real windows open on screen; `unused\probe-popout-caption.ps1`
      re-run. `build.ps1 check` 0 errors / 80 warnings.

### v0.083 - Chrome was running a stale copy of the extension (done 2026-12-02)

- [x] Report: Chrome link clicks did nothing, clipboard worked. Proved the GUI and
      host: `unused\probe-nmh.ps1` pipes one native-messaging frame into
      `dmultra-nmh.exe` and the GUI opened File Info on screen (host replied, pending
      consumed). `nm-trace.log` was last written at 11:01:42, so Chrome was not
      calling the host at all.
- [x] Chrome's `Secure Preferences` showed the loaded copy at
      `C:\Users\Stewball\Downloads\browser-extension`, version 0.28.0 (2026-10-29),
      while the deployed copy is 0.28.2. The manifest `key` pins the extension id, so
      the old copy stays allowed by the native host.
- [x] `browser::sync_installed_extension_copies()` refreshes every installed
      `browser-extension` folder found in the Chrome/Beta/SxS/Edge/Brave/Chromium
      profile databases; runs at GUI startup and from `dmultra browser`. Unit test
      for the folder-name predicate. D-029.
- [x] Synced the user's copy manually (backup `browser-extension.bak-20261202`);
      Chrome needs a Reload or restart to run the refreshed service worker.
- [ ] Confirm in Chrome after the reload: clicking a download link must show the
      progress window / File Info without touching the clipboard. (Needs a human at the
      browser; the code path is proved by `unused\probe-nmh.ps1` and
      `unused\probe-ext-sync.ps1` 4/4.)
- [x] Re-ran the drag harness on an idle desktop (2026-12-02). It had been failing not
      because of the app: a leftover A/B build (`%TEMP%\dmultra-v082-ab.exe`, pid 20332,
      window "DM Ultra v0.082") was still running, and the app's single-instance check
      (`browser::gui_window`) matches *any* window titled "DM Ultra v...", so the
      freshly started v0.083 handed off to it and exited - the harness then threw
      "could not find a visible 'DM Ultra v0.083' window". `checkpoint.ps1` and
      `test-window-drag-profile.ps1` only looked for a process named exactly `dmultra`,
      so neither saw the stale copy. Both now select `ProcessName -like 'dmultra*'`
      (minus `dmultra-nmh`), and the harness names the offending process, pid, window
      title and path instead of failing later. Proof: 135 drag frames median 0.2 ms
      (max 0.5), idle median 1.2 ms; `checkpoint.ps1 test -StopApp` -> 35/35 rust,
      9/9 extension, 43 drag frames median 0.2 ms, exit 0.

## Todo

### P0 - verify the shipped fixes end-to-end

- [x] Ran the six GUI end-to-end scripts against the deployed v0.076 (2026-11-19):
      `test-main-window-placement.ps1` 7/7, `test-startup-registry.ps1` 6/6,
      `test-single-instance.ps1` 4/4 (after pointing it at `C:\dmultra\dmultra.exe` -
      it still looked in the repo root), `test-minimize-modes.ps1` 8 pass / 3 fail,
      `test-minimized-progress.ps1` 3 pass / 3 fail, `test-minimized-capture.ps1`
      throws at its minimize step. Proof: `pwsh -NoProfile -File .\<script>`.
- [x] Fix the three scripts that still assert an *iconic* minimize - done, see
      the "v0.076 follow-up" section above: they now assert out-of-sight plus the
      taskbar button, and all three exit 0 against the deployed v0.076.
- [ ] Reload the browser extension (chrome://extensions -> Reload) so the 0.28.3
      `content.js`/`background.js` in `C:\dmultra\browser-extension` are the running
      ones (the v0.084 sync already rewrote the Chrome-loaded copy), then play a video
      and confirm the labelled "Download this video" pill appears and disappears within
      ~6 s of pausing or hiding the video - that is the 2 s heartbeat plus `STALE_AFTER`.

### P1 - remaining IDM parity gaps (from `PARITY_PLAN.md` phases 2-8; that file's
checkboxes are stale, so this list is the live version)

- [ ] Notifications: toast parity (click focuses the download, actions in place).
- [ ] "Download complete" dialog parity beyond the current Open / Open Folder / Close.
- [ ] Refresh download address: re-probe changed URLs and keep `url_history` usable.
- [ ] Clipboard parity: per-site exclusion ("do not monitor this site"), paste-and-go.
- [x] Queue export/import and queue ordering parity - implemented 2026-11-30:
      `State::export_queues_json` / `import_queues_json` / `move_queue`, File menu
      Export/Import Queues, Tasks -> Reorder Queues, and
      `dmultra queue export|import|order`; `build.ps1 test` 34/34 green.
- [ ] Temp-directory control + "move temp files" maintenance (`engine.rs` part files).
- [ ] FTP: directory listing and active-mode fallback (resume + PASV already work).
- [ ] HTTP: HTTP/2 and keep-alive tuning, `Range` fallbacks, 416 recovery.
- [ ] Extension panel: per-link actions, "Download all links", media list.
- [~] Video sniffing: MSE/`blob:` detection shipped in v0.084 (response `Content-Type`
      sniffing via `onResponseStarted`); the v0.085 panel now lists per-quality streams
      with a preview and audio tracks. Per-site rules and the adaptive audio+video merge
      are still missing.
- [ ] Native messaging: reconnect, multi-profile support, Firefox manifest install path.
- [ ] Options -> Doctor: browser-integration self-check (extension, NM host, registry).
- [ ] DASH: built-in fMP4 remux without FFmpeg; representation selection UI.
- [ ] Site Grabber: crawl depth, filter set, project save/resume.
- [ ] Scheduler: several schedule windows, queue chaining, richer on-finish actions.
- [ ] Dial-up: connection selection, auto-dial, hang-up after completion.
- [ ] `locales/en.json`: finish the string coverage (loader exists, English only).

### P2 - hygiene

- [ ] Reduce the 80-warning baseline (`cargo check` warnings are stable, not growing).
- [x] `README.md` no longer advertises RSS (there is no RSS code - D-010); the
      toolbar and "Not implemented" sections were corrected to match the code -
      done 2026-11-30.
- [x] Re-sync `PARITY_PLAN.md` checkboxes with what `PROGRESS.md` says shipped -
      done 2026-11-30: phases 2-8 marks and the parity matrix now reflect
      v0.032-v0.038 (pre-change snapshot at `C:\dmultra-backup-20261130-192602`).
      Marks are `[x]` shipped / `[~]` partial / `[ ]` still missing per `TASKS.md` P1.
- [x] Give `checkpoint.ps1` a `test` mode that runs `cargo test` + `node --test` and
      prints one pass/fail line, so a milestone check is one command - done, and it
      runs the drag harness too (`.\checkpoint.ps1 test -StopApp`, exit 0 = green).
- [x] The six regression scripts are back in the repo root and tracked (D-019);
      `test-window-drag-profile.ps1` was added as the seventh in v0.076.

## How to verify anything in this file

| Suite | Command | Today |
|---|---|---|
| Compile | `cd C:\dmultra\dmultra-base; .\build.ps1 check` | 0 errors, 80 warnings |
| Rust tests | `cd C:\dmultra\dmultra-base; .\build.ps1 test` | 35 passed, 0 failed (measured 2026-12-02) |
| Extension tests | `cd C:\dmultra\dmultra-base; node --test browser-extension/background.test.js browser-extension/content.test.js` | 9 pass, 0 fail (measured 2026-12-02) |
| Release build | `cd C:\dmultra\dmultra-base; .\build.ps1 build --release` | ok (kill any running dmultra first) |
| Memory files | `cd C:\dmultra\dmultra-base; .\checkpoint.ps1 verify` | must exit 0 |
| Everything at once | `cd C:\dmultra\dmultra-base; .\checkpoint.ps1 test -StopApp` | exit 0 (measured 2026-12-02 on the deployed v0.083): rust 35/35, extension 9/9, 43 drag frames median 0.2 ms, 37 idle frames median 1.0 ms. `-SkipGui` drops the cursor-dependent harness |
| GUI end-to-end | `pwsh -NoProfile -File .\test-<name>.ps1` (fresh process each: `Add-Type` collides in a reused shell), and stop the running instance before **each** script - they start their own and several leave one running | measured 2026-11-24 on the deployed v0.079 binaries with **real UIA taskbar buttons**: minimize-modes 16/16, tray-only-transition 11/11, minimized-progress 6/6, minimized-capture exit 0, single-instance 4/4; placement 7/7 and startup-registry 6/6 were last measured 2026-11-19 on v0.077 |
| Frame cost by mode | `pwsh -NoProfile -File .\test-window-drag-profile.ps1` (add `-ChildUrl <url>` to drag with a progress window open) | v0.078: 44 drag frames median 0.1 ms, idle median 0.6 ms. v0.077: 259 drag frames median 0.1 ms (max 1.4), idle median 0.7 ms - works with a maximized app in the foreground via topmost-band escalation. v0.076: drag 0.2 ms plain / 0.6 ms with a popout, idle median 0.7 ms. v0.075 measured 200.5 / 402.7 / 200.6 / 402.2 ms |

Deploy after a release build: copy `target\release\dmultra.exe` AND
`target\release\dmultra-nmh.exe` to `C:\dmultra` (Defender exclusion lives there).

