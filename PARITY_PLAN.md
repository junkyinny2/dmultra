# DM Ultra — Internet Download Manager parity plan

Goal: every user-visible IDM setting and feature exists in DM Ultra, implemented
mostly in Rust, with one GitHub release per phase. Reference material lives in
`reference/idm-ghidra-decompile/` (registry layout, per-host `MCN` limits,
command-line tables, proxy settings, speed limiter keys).

> **Re-synced 2026-11-30** against `PROGRESS.md` (the source of truth for what
> shipped) plus targeted code checks. Before this pass the phase checkboxes and
> matrix below were badly stale: phases 2-8 were all unchecked though
> v0.032-v0.038 shipped most of that work. Marks now: `[x]` shipped, `[~]`
> partial, `[ ]` still missing (the live work list is `TASKS.md` P1).

Legend: `[x]` done · `[~]` partial · `[ ]` missing.

## Decisions locked in

| Question | Decision |
|---|---|
| Video muxing | Built-in fMP4 remux by default; optional user-supplied FFmpeg for TS/audio (`Settings.ffmpeg_path`); FFmpeg is never bundled |
| `mms://` | Try HTTP/HTTPS fallback, otherwise a clear "not supported" error (no true MMS stack) |
| Languages | English only; localisation loader + `locales/en.json` shipped |
| Power actions | Included (exit / shutdown / restart / sleep / hibernate), cancellable countdown, `DMULTRA_TEST_NO_POWER=1` test guard |
| Releases | One release per phase, starting at `v0.031` |

## Phase map

| Phase | Release | Theme |
|---|---|---|
| 0 | (with 1) | Foundation: schema migration, `JobOptions`, record fields, logging |
| 1 | v0.031 | Post-download actions: program, antivirus, power actions, Options UI |
| 2 | v0.032 | Finishing touches: sounds, notifications, completion window, refresh address, clipboard parity |
| 3 | v0.033 | Data + batch: import/export, batch wildcards, per-host connection limits, temp dir |
| 4 | v0.034 | Connection parity: cookies, referer, UA per download, FTP/proxy refinements |
| 5 | v0.035 | Browser parity: extension panel, site grabber parity, video sniffing, link capture |
| 6 | v0.036 | Video/DASH: fMP4 remux, DASH manifest, FFmpeg hook, quality selection |
| 7 | v0.037 | RTSP / live streams, scheduler parity, dial-up |
| 8 | v0.038 | FTP/proxy/language audit + full parity audit |

---

## Phase 0 — Foundation (shipped inside v0.031)

- [x] `Settings.schema: u32` + `State::migrate()` called from `State::load`
- [x] New `Settings` fields (all `#[serde(default)]`-safe, non-breaking):
  `post_action`, `post_program`, `post_program_args`, `post_wait_queue`,
  `virus_enabled`, `virus_program`, `virus_args`, `power_delay_secs`,
  `ffmpeg_path`, `refresh_address_enabled`, `refresh_address_secs`
- [x] New `DownloadRec` fields (per-record overrides, all defaulted):
  `referer`, `cookies`, `user_agent`, `post_action`, `url_history`,
  `quality`, `mux`, `host_connections`
- [x] `engine::JobOptions` introduced; `Manager::start`, queue processing,
  CLI download and scheduler all thread it through to `engine::run`
- [x] Cleaning: 7 lines in `src/state.rs` had ~770 KB of corrupted byte
  noise embedded inside doc comments; repaired (file 1.7 MB → 22 KB)

## Phase 1 — Post-download actions (v0.031)

- [x] `src/postdownload.rs`
  - Program launch with `%file%`, `%folder%`, `%filename%`, `%url%` tokens
  - Antivirus scan launch (independent of the program hook)
  - Power actions: exit / shutdown / restart / sleep / hibernate
  - Cancellable countdown (`power_pending`, `cancel_power`), default 60 s
  - `DMULTRA_TEST_NO_POWER=1` suppresses real execution but keeps the flow
  - Every outcome written to the diagnostic log (`POSTDL` tag)
- [x] Hook in `Manager::start` and queue processing: engine outcome is captured
  and handed to `postdownload::on_complete`
- [x] Main-window banner with live countdown + Cancel while a power action waits
- [x] Options → Download: new "After download" and "Antivirus" sections
- [x] `Settings` defaults: `post_action = "none"`, `post_wait_queue = true`

## Phase 2 — Finishing touches (v0.032)

- [x] Completion sound selection (system scheme + custom `.wav` path) - v0.032
- [ ] Toast/notification parity: click focuses the download, actions in-place
- [~] "Download complete" dialog parity (Open / Open Folder / Close shipped v0.074; richer actions owed)
- [~] Refresh download address (settings + UI shipped v0.032; automatic re-probe of changed URLs still owed)
- [~] Clipboard parity (file-type + HEAD capture done; per-site exclusion and paste-and-go owed)
- [x] Auto-shutdown queue drain ("wait for queue" semantics for power actions) - `post_wait_queue`, v0.031

## Phase 3 — Data, batch, per-host limits (v0.033)

- [~] Import/export download list (JSON shipped v0.033; `.dlc`-style text format still owed)
- [x] Batch download with wildcards (`file[01-20].zip`, `{a,b}` alternation) - v0.033
- [x] Per-host connection limits (`HKCU\...\MCN\<host>` -> `host_connections`) - v0.032/v0.033
- [~] Global/per-download temp directory (`temp-dir` config exists); "move temp files" maintenance owed
- [x] Queue export/import parity + queue ordering (2026-11-30: File menu + `dmultra queue export|import|order`)

## Phase 4 — Connection + protocol parity (v0.034)

- [x] Cookie handoff from the browser extension (`DownloadRec.cookies`) - v0.034
- [x] Referer + per-download User-Agent applied by the engine - v0.034
- [~] Proxy: PAC URL + proxy-from-IE (`CSystemProxySettings2`) shipped v0.038; auth persistence owed
- [~] FTP parity: resume + PASV done; directory listing and active-mode switch owed
- [~] HTTP/1.x resume (`Range`/`If-Range`) done; HTTP/2 and keep-alive tuning owed

## Phase 5 — Browser parity (v0.035)

- [~] Extension panel: link + media capture done (v0.035); per-link actions and "Download all links" owed
- [~] Site Grabber parity: basic crawl (`grabber.rs`); depth, filters, project save/resume owed
- [~] Video sniffing parity: overlay + heartbeat done (v0.040/v0.075); MSE segment capture, per-site rules owed
- [~] Native messaging robustness (v0.035); reconnect, multi-profile, Firefox manifest owed
- [~] Options -> Doctor: integration install/remove + diagnostics present (`options.rs`); full self-check (extension / NM host / registry status) owed

## Phase 6 — Video / DASH (v0.036)

- [~] DASH (`.mpd`) manifest parsing + download done (v0.036, `dash.rs`); representation-selection UI owed
- [ ] Built-in fMP4 remux (separate audio+video -> single MP4) - only the FFmpeg path exists today
- [x] Optional FFmpeg path for TS/audio conversion (`Settings.ffmpeg_path`) - v0.036/v0.038
- [~] Quality/mux fields partly surfaced in File Info / progress window
- [ ] Subtitle/audio track selection parity

## Phase 7 — RTSP / live / scheduler / dial-up (v0.037)

- [x] RTSP (`rtsp://`, `rtsps://`) receive + write (interleaved RTP over TCP) - v0.037, `rtsp.rs`
- [~] Live stream recording: recording works; richer stop conditions (size/time/manual) owed
- [~] Scheduler parity: single-window scheduling + on-finish done (v0.031, `queue.rs`); multiple windows, queue chaining owed
- [ ] Dial-up: connection selection, auto-dial, hang-up after completion
- [x] `mms://` -> HTTP fallback with the documented "not supported" error - v0.037

## Phase 8 — FTP/proxy/language + audit (v0.038)

- [~] Localisation loader + `locales/en.json` shipped (v0.038); full string coverage owed (English only)
- [x] Full settings audit: every IDM registry key mapped or explicitly declined - v0.038
- [~] Parity matrix verification pass (this document, re-synced 2026-11-30); screenshots + regression sweep owed
- [ ] Documentation: user guide + settings reference generated from code

---

## Parity matrix (current, re-synced 2026-11-30)

| IDM feature | DM Ultra today | Owed / target |
|---|---|---|
| Multi-connection download | Yes (up to 32) | — |
| Per-host connection limit | Yes (`host_connections`) | — |
| Speed limiter | Yes | — |
| Scheduler / queues | Yes (single window + on-finish) | multiple windows, chaining (7) |
| Post-download program | Yes (`postdownload.rs`) | — |
| Antivirus integration | Yes | — |
| Shutdown/hibernate/sleep/exit | Yes (countdown, `DMULTRA_TEST_NO_POWER`) | — |
| Completion sounds | Yes (scheme + custom `.wav`) | — |
| Import/export list | Yes (JSON) | `.dlc` text format (3) |
| Batch wildcards | Yes | — |
| Cookies/referer/UA | Yes (cookies + referer + per-download UA) | — |
| PAC / IE proxy | Yes (PAC URL + proxy-from-IE) | auth persistence (4) |
| FTP download | Yes (resume + PASV) | directory listing, active mode (4) |
| Site Grabber | Yes (basic crawl) | depth, filters, save/resume (5) |
| Browser extension | Yes (link + media, NMH) | panel actions, MSE sniffing (5) |
| HLS VOD | Yes | — |
| DASH | Yes (`.mpd` download) | selection UI, built-in remux (6) |
| fMP4 remux | Partial (FFmpeg path only) | built-in remux (6) |
| RTSP | Yes (interleaved RTP over TCP) | — |
| MMS | Yes (HTTP fallback only) | — |
| Localisation | Yes (loader + `en.json`) | full coverage, English only (8) |

## Risks

1. **Power actions are destructive.** Mitigations: 60 s countdown, visible
   cancel, `DMULTRA_TEST_NO_POWER=1`, log every step, never fire from a test run.
2. **State schema drift.** Every new field is `#[serde(default)]`; `schema`
   gates explicit migrations so old `state.json` files keep loading.
3. **Engine is a single 300 KB file.** New behaviour goes into separate modules
   and is wired through `JobOptions`/manager hooks to avoid destabilising it.
4. **FTP/RTSP/DASH are large.** Each gets its own module and its own phase so a
   regression is isolated to one release.
5. **Defender ASR / AppContainer.** All new binaries and helpers stay under
   `C:\dmultra`; no new executables are bundled.

## Verification per release

1. `.\build.ps1 check` — zero errors.
2. `.\build.ps1 build --release` after killing any running `dmultra`.
3. Copy both `dmultra.exe` and `dmultra-nmh.exe` to `C:\dmultra\`.
4. Manual smoke test of the phase's UI, then commit, tag, publish release.
5. Update `PROGRESS.md`.
