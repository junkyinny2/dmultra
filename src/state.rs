//! Persistent download state (records, settings, trash), stored as JSON
//! under the app data directory.
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// One download segment ("chunk" / "connection").
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChunkRec {
    /// Registry record id.
    pub id: u32,
    /// Byte offset in the final file where this chunk starts (inclusive).
    pub start: u64,
    /// Byte offset where this chunk ends (exclusive).
    pub end: u64,
    /// Connection index that owns it (`conn=%ld`).
    pub conn: u32,
    /// Contiguous bytes already downloaded from `start` (`dwnl` in dumps).
    pub downloaded: u64,
    /// Chunk finished (`isCompl=%ld`).
    pub is_compl: bool,
    /// Unix timestamp when the chunk started downloading (`sttm=%ld`).
    pub sttm: i64,
    /// Unix timestamp when the chunk finished (`etm=%ld`).
    pub etm: i64,
}

impl ChunkRec {
    pub fn new(id: u32, start: u64, end: u64, conn: u32) -> Self {
        ChunkRec {
            id,
            start,
            end,
            conn,
            downloaded: 0,
            is_compl: false,
            sttm: unix_now() as i64,
            etm: 0,
        }
    }
    pub fn len(&self) -> u64 {
        self.end.saturating_sub(self.start)
    }
    pub fn remaining(&self) -> u64 {
        self.len().saturating_sub(self.downloaded)
    }
}

/// Status of a download record
/// ("Stopped", "Downloading", "Pause", "Resume", "Complete",
/// "Download complete", "Download failed").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    /// Queued for later processing ("Download later" / in queue).
    Queued,
    /// Actively downloading.
    Downloading,
    /// Paused by user or scheduler; resumable state on disk.
    Paused,
    /// Finished and assembled.
    Complete,
    /// Terminally failed (e.g. server does not allow resume).
    Failed,
}

impl Status {
    pub fn as_str(&self) -> &'static str {
        match self {
            Status::Queued => "Queued",
            Status::Downloading => "Downloading",
            Status::Paused => "Paused",
            Status::Complete => "Complete",
            Status::Failed => "Failed",
        }
    }
}

/// A persisted download record.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DownloadRec {
    /// Numeric id (`Software\DownloadManager\<id>`; allocated via `maxID`).
    pub id: u64,
    /// Original URL (`sourceURL`).
    pub url: String,
    /// Final local path (`LocalNameForSave`).
    pub save_path: PathBuf,
    /// Known total size in bytes, 0 = unknown (`FileSize`, 8-byte registry value).
    pub file_size: u64,
    /// Whether the server supports byte ranges.
    pub resumable: bool,
    /// `ETag` observed at probe time, used with If-Range on resume.
    pub etag: Option<String>,
    /// `Last-Modified` observed at probe time (`LastModified`).
    pub last_modified: Option<String>,
    /// Segment state (`...\ChList` records).
    pub chunks: Vec<ChunkRec>,
    pub status: Status,
    /// Error text of the last failure (`lastResult`).
    pub last_error: Option<String>,
    /// Seconds of download time accumulated.
    pub downloaded_secs: u64,
    /// `dateAdded` / `lastTryDate` (unix timestamps).
    pub date_added: i64,
    pub last_try_date: i64,
    /// Queue name this download belongs to (`queueID`).
    pub queue: Option<String>,
    /// Logical group / label for organizing downloads.
    #[serde(default)]
    pub group: Option<String>,
    /// User-provided description.
    #[serde(default)]
    pub description: String,
    /// Per-download connection override (engine falls back to the
    /// global `max_connections` setting when `None`).
    #[serde(default)]
    pub max_connections: Option<u32>,
    /// Per-host connection override (IDM `MCN\\<host>\\number`).
    #[serde(default)]
    pub host_connections: Option<u32>,
    /// Referer sent with this download (per-download override).
    #[serde(default)]
    pub referer: Option<String>,
    /// Cookie header captured from the browser for this download.
    #[serde(default)]
    pub cookies: Option<String>,
    /// Per-download User-Agent override.
    #[serde(default)]
    pub user_agent: Option<String>,
    /// Per-download post-completion action override (`none`/`program`/
    /// `exit`/`shutdown`/`restart`/`sleep`/`hibernate`); `None` = use global.
    #[serde(default)]
    pub post_action: Option<String>,
    /// URLs tried so far (refresh-address history).
    #[serde(default)]
    pub url_history: Vec<String>,
    /// Selected video quality label (DASH/HLS).
    #[serde(default)]
    pub quality: Option<String>,
    /// Selected mux/container (e.g. `mp4`, `mkv`).
    #[serde(default)]
    pub mux: Option<String>,
    /// Alternate mirror URLs; the engine rotates to the next one for
    /// new connections after a connection failure (IDM "Mirrors").
    #[serde(default)]
    pub mirrors: Vec<String>,
    /// Temporary part-file directory.
    pub temp_dir: PathBuf,
    /// "File size has changed on the server" restart marker.
    pub restarted: bool,
}

impl DownloadRec {
    pub fn total_downloaded(&self) -> u64 {
        self.chunks.iter().map(|c| c.downloaded).sum()
    }

    /// Directory + prefix for chunk part files of this download.
    pub fn part_prefix(&self) -> PathBuf {
        self.temp_dir.join(format!("d{}", self.id))
    }
}

/// Root persistent state: download list + settings, stored as JSON.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct State {
    /// `Software\DownloadManager\maxID` analogue.
    pub max_id: u64,
    pub downloads: Vec<DownloadRec>,
    pub settings: Settings,
    /// Named queues (`Software\DownloadManager\Queue` analogue).
    #[serde(default)]
    pub queues: Vec<String>,
    /// Scheduler definitions (`Software\DownloadManager\Scheduler` +
    /// `%s\Scheduler\s_*.dt` analogue).
    #[serde(default)]
    pub schedules: Vec<crate::queue::Schedule>,
    /// Deleted-but-restorable downloads (Trash list).
    #[serde(default)]
    pub trash: Vec<DownloadRec>,
    /// User-defined download groups (labels).
    #[serde(default)]
    pub groups: Vec<String>,
    /// Webhook endpoints notified on task state changes.
    #[serde(default)]
    pub webhooks: Vec<Webhook>,
    /// Saved per-site credentials (auto-applied by the engine).
    #[serde(default)]
    pub site_logins: Vec<SiteLogin>,
}

impl Default for State {
    fn default() -> Self {
        State {
            max_id: 1,
            downloads: Vec::new(),
            settings: Settings::default(),
            queues: vec![crate::queue::MAIN_QUEUE.to_string()],
            schedules: Vec::new(),
            trash: Vec::new(),
            groups: Vec::new(),
            webhooks: Vec::new(),
            site_logins: Vec::new(),
        }
    }
}

/// A webhook endpoint: POSTs a JSON event body when a task changes state.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Webhook {    /// Display name.
    pub name: String,
    /// Destination URL (http/https).
    pub url: String,
    /// Subscribed events (`started`, `completed`, `failed`, `added`).
    /// Empty = all events.
    pub events: Vec<String>,
    pub enabled: bool,
}

/// One per-site proxy route for manual proxy mode.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AutoProxyRule {
    /// Wildcard pattern matched against the URL host (`*.example.com`).
    pub pattern: String,
    /// Proxy URL (`http://host:port`, `socks5://host:port`, `none`).
    pub proxy: String,
}

/// A saved site login (IDM "Site Login"): credentials auto-applied to
/// downloads whose URL host matches `pattern`. Stored in plain text,
/// exactly like IDM's own registry-stored credentials.
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct SiteLogin {
    /// Host or `*.domain` pattern the login applies to.
    pub pattern: String,
    pub user: String,
    pub pass: String,
}

impl Default for AutoProxyRule {
    fn default() -> Self {
        AutoProxyRule { pattern: String::new(), proxy: String::new() }
    }
}

/// Global settings
/// config values.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Schema version for settings migration.
    #[serde(default)]
    pub schema: u32,
    /// `MaxConnectionsNumber` - default max connections per download.
    /// Evidence: FUN_004ff0c0 falls back to **8** when the registry value
    /// is missing.
    pub max_connections: u32,
    /// `bUseSpeedLimiter` - global speed limiter toggle.
    pub use_speed_limiter: bool,
    /// `psnSpeedLimit` - session limit in bytes/second (8-byte value).
    /// `sls_maxSpeed` is stored in KB and multiplied by 0x400 to bytes
    /// (FUN_00538100); the internal fallback default is 0x2800 = 10240 B/s.
    pub speed_limit_bps: u64,
    /// `MonitorUrlClipboard` - clipboard monitoring toggle.
    pub monitor_clipboard: bool,
    /// `TempPath` - where chunk part files are stored.
    pub temp_path: PathBuf,
    /// Default "Save To" folder.
    pub save_path: PathBuf,
    /// `Downloaded file types` capture list (string @ 0x6a1508).
    pub file_types: String,
    /// Default User-Agent (string @ 0x69d060).
    pub user_agent: String,
    /// Dark theme.
    #[serde(default)]
    pub theme_dark: bool,
    /// Download quota ("Download limits").
    pub quota: Quota,
    /// Per-protocol proxy presets (scheme -> url), e.g. socks5://host:port.
    pub proxies: Proxies,

    // ----- VoltDown-style settings (settings dialog) --------------------
    /// Theme mode: `system` | `light` | `dark`.
    pub theme_mode: String,
    /// Light theme style: `defaultLight` | `warmLight`.
    pub light_theme: String,
    /// Dark theme style: `defaultDark` | `midnightBlue` | `nord`.
    pub dark_theme: String,
    /// Accent color: `blue` | `green` | `violet` | `rose` | `custom`.
    pub accent: String,
    /// Interface scale in percent (80..=150).
    pub ui_scale: u32,
    /// Body font size in points (9..=24).
    pub font_size: f32,
    /// UI language (only `system`/`en` are shipped).
    pub language: String,
    /// Launch at system startup (HKCU Run entry).
    pub auto_startup: bool,
    /// Minimize behaviour: `taskbar` | `taskbar_tray` | `tray`.
    pub minimize_mode: String,
    /// Probe extensionless clipboard links with a HEAD request.
    pub clipboard_probe: bool,
    /// Extra clipboard-watched extensions (comma/space separated).
    pub clipboard_extensions: String,
    /// Keep the system awake while downloads are active.
    pub keep_awake: bool,
    /// Show a completion notification for finished downloads.
    pub notify_on_complete: bool,
    /// Remember the last used save location for new downloads.
    pub remember_last_save_dir: bool,
    /// Show the per-download progress window.
    pub show_progress_window: bool,
    /// Show the "download complete" window.
    pub show_completion_window: bool,
    /// Resume unfinished downloads when the app starts.
    pub auto_resume_on_start: bool,
    /// Default queue id for new downloads (`""` = main queue / ask).
    pub default_queue: String,
    /// Show the status filter section in the main sidebar.
    pub show_sidebar_status: bool,
    /// Show the queues section in the main sidebar.
    pub show_sidebar_queues: bool,
    /// Show the file-category section in the main sidebar.
    pub show_sidebar_category: bool,
    /// Proxy mode: `none` | `system` | `manual`.
    pub proxy_mode: String,
    /// PAC (proxy auto-config) URL, used when proxy mode is `pac`.
    #[serde(default)]
    pub pac_url: String,
    /// Import proxy settings from Internet Explorer / system.
    #[serde(default)]
    pub proxy_from_ie: bool,
    /// Manual proxy scheme: `http` | `https` | `socks4` | `socks5`.
    pub proxy_type: String,
    /// Bypass list (comma separated hosts) for manual proxy mode.
    pub proxy_no_list: String,
    /// Per-site proxy routes applied in manual proxy mode.
    pub auto_proxy_rules: Vec<AutoProxyRule>,
    /// Show the groups section in the main sidebar.
    pub show_sidebar_groups: bool,
    /// Write a rotating diagnostic log file.
    pub log_to_file: bool,
    /// Save each file category into its own subfolder.
    pub category_dirs: bool,
    /// Periodically re-check completed files while the window is focused.
    pub idle_file_scan: bool,
    /// Main downloads list column widths in px (File Name, Queue, Size,
    /// Status, Time left, Transfer rate, Last Try, Description). Empty =
    /// use defaults.
    pub list_col_widths: Vec<f32>,
    /// Visibility of the main downloads list columns (File Name, Queue,
    /// Size, Status, Time left, Transfer rate, Last Try, Description).
    #[serde(default)]
    pub list_col_visible: Vec<bool>,
    /// Restore the main window and secondary dialogs to their last known
    /// positions on launch.
    pub remember_window_pos: bool,
    /// Keep the main window above all other application windows
    /// (Options -> General -> Behavior -> "Always on top").
    #[serde(default)]
    pub always_on_top: bool,
    /// Last known outer positions for secondary OS windows, keyed by a
    /// stable dialog name (for example `add-url` or `dl-progress`).
    #[serde(default)]
    pub window_positions: std::collections::BTreeMap<String, [f32; 2]>,
    /// Show the File Info (Add URL) window for browser link clicks instead
    /// of starting the download straight away. Off by default: a browser
    /// click starts downloading and only the progress window appears.
    ///
    /// Deliberately *not* aliased onto the old `browser_auto_download`
    /// field: that flag meant "start immediately" and carried the opposite
    /// meaning, so inheriting it brought the dialog back for existing users.
    #[serde(default)]
    pub browser_show_file_info: bool,
    /// Play a system sound when a download completes (IDM "Sounds").
    pub play_completion_sound: bool,
    /// Completion sound alias or path to a .wav file.
    #[serde(default)]
    pub completion_sound: String,
    /// Set the downloaded file's modification time from the server's
    /// Last-Modified header.
    pub use_server_file_time: bool,
    /// What to do when the target file already exists: "rename" (save
    /// with a different name) or "overwrite".
    pub file_exists_mode: String,
    /// Last main-window outer position, in points ([x, y]).
    pub window_pos: Option<[f32; 2]>,
    /// Last main-window inner size, in points ([w, h]).
    pub window_size: Option<[f32; 2]>,
    /// Per-host connection limits (IDM `MCN\\<host>\\number`).
    #[serde(default)]
    pub host_connection_limits: std::collections::BTreeMap<String, u32>,

    // ----- Post-download actions (IDM "After downloading" / "Antivirus") -----
    /// Global action after a download completes: `none` | `program` |
    /// `exit` | `shutdown` | `restart` | `sleep` | `hibernate`.
    #[serde(default)]
    pub post_action: String,
    /// Program to launch after a download completes (supports `%file%`,
    /// `%folder%`, `%filename%`, `%url%`).
    #[serde(default)]
    pub post_program: String,
    /// Arguments passed to `post_program`.
    #[serde(default)]
    pub post_program_args: String,
    /// Wait for the whole queue to finish before running the post action.
    #[serde(default)]
    pub post_wait_queue: bool,
    /// Enable antivirus scan after a download completes.
    #[serde(default)]
    pub virus_enabled: bool,
    /// Antivirus executable to launch.
    #[serde(default)]
    pub virus_program: String,
    /// Arguments passed to the antivirus (`%file%` etc.).
    #[serde(default)]
    pub virus_args: String,
    /// Seconds to wait before a power action executes (cancellable).
    #[serde(default)]
    pub power_delay_secs: u32,

    // ----- Video / external tools -----
    /// Optional path to a user-supplied FFmpeg executable (never bundled).
    #[serde(default)]
    pub ffmpeg_path: String,

    // ----- Refresh download address -----
    /// Re-probe a completed/failed download's URL when it changes.
    #[serde(default)]
    pub refresh_address_enabled: bool,
    #[serde(default)]
    pub refresh_address_secs: u32,
}

/// Download quota - "Download limits"
/// "From %d:%02d to %d:%02d you downloaded %ld MB. All
/// downloads have been stopped at %d:%02d because you had exceeded your
/// download limits set in the Scheduler (or 'Options->Connections')!
/// All stopped downloads will be resumed automatically at %02d:%02d...")
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Quota {
    /// `isLimitEnabled`
    pub enabled: bool,
    /// Megabytes allowed within the window.
    pub mb: u64,
    /// Window start hour (0-23).
    pub start_hour: u32,
    /// Window end hour (0-23).
    pub end_hour: u32,
}

impl Default for Quota {
    fn default() -> Self {
        Quota { enabled: false, mb: 500, start_hour: 0, end_hour: 23 }
    }
}

/// Proxy configuration (per-protocol `HttpProxy`, `FtpProxy`,
/// `HttpsProxy`, plus `socks4://` / `socks5://` URLs, `SocksHost/Port`).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Proxies {
    pub http: Option<String>,
    pub https: Option<String>,
    pub ftp: Option<String>,
    pub user: Option<String>,
    pub password: Option<String>,
}

impl Default for Proxies {
    fn default() -> Self {
        Proxies { http: None, https: None, ftp: None, user: None, password: None }
    }
}

impl Default for Settings {
    fn default() -> Self {
        let temp = std::env::temp_dir().join("dmultra");
        let save = dirs::download_dir()
            .or_else(dirs::home_dir)
            .unwrap_or_else(|| PathBuf::from("."));
        Settings {
            schema: 1,
            max_connections: 8,
            use_speed_limiter: false,
            speed_limit_bps: 10240,
            monitor_clipboard: false,
            temp_path: temp,
            save_path: save,
            file_types: crate::filetypes::DEFAULT_FILE_TYPES.to_string(),
            user_agent: "Mozilla/5.0 (compatible; MSIE 10.0; Windows NT 6.1; Trident/6.0)"
                .to_string(),
            theme_dark: false, // Windows 11 light theme by default
            quota: Quota::default(),
            proxies: Proxies::default(),
            theme_mode: "system".into(),
            light_theme: "defaultLight".into(),
            dark_theme: "dmUltra".into(),
            accent: "blue".into(),
            ui_scale: 100,
            font_size: 13.0,
            language: "system".into(),
            auto_startup: false,
            minimize_mode: "taskbar_tray".into(),
            clipboard_probe: false,
            clipboard_extensions: String::new(),
            keep_awake: false,
            notify_on_complete: true,
            remember_last_save_dir: false,
            show_progress_window: true,
            show_completion_window: true,
            auto_resume_on_start: false,
            default_queue: String::new(),
            show_sidebar_status: true,
            show_sidebar_queues: true,
            show_sidebar_category: true,
            proxy_mode: "none".into(),
            pac_url: String::new(),
            proxy_from_ie: false,
            proxy_type: "http".into(),
            proxy_no_list: String::new(),
            auto_proxy_rules: Vec::new(),
            show_sidebar_groups: true,
            log_to_file: true,
            category_dirs: false,
            idle_file_scan: false,
            list_col_widths: Vec::new(),
            list_col_visible: vec![true; 8],
            remember_window_pos: true,
            always_on_top: false,
            window_positions: std::collections::BTreeMap::new(),
            browser_show_file_info: false,
            play_completion_sound: true,
            completion_sound: "SystemExclamation".into(),
            use_server_file_time: false,
            file_exists_mode: "rename".into(),
            window_pos: None,
            window_size: None,

            host_connection_limits: std::collections::BTreeMap::new(),

            post_action: "none".into(),
            post_program: String::new(),
            post_program_args: String::new(),
            post_wait_queue: true,
            virus_enabled: false,
            virus_program: String::new(),
            virus_args: String::new(),
            power_delay_secs: 60,

            ffmpeg_path: String::new(),

            refresh_address_enabled: false,
            refresh_address_secs: 0,
        }
    }
}

pub fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

pub fn state_dir() -> PathBuf {
    let dir = dirs::data_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("dmultra");
    // One-time migration from the legacy data folder.
    if !dir.exists() {
        let legacy = dirs::data_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("idm-rs");
        if legacy.exists() {
            if let Some(parent) = dir.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let _ = std::fs::rename(&legacy, &dir);
        }
    }
    let _ = std::fs::create_dir_all(&dir);
    dir
}

pub fn state_path() -> PathBuf {
    state_dir().join("state.json")
}

/// Serializable bundle used to export/import the queue list and its schedules.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct QueueBundle {
    pub queues: Vec<String>,
    pub schedules: Vec<crate::queue::Schedule>,
}

impl State {
    pub fn load() -> Result<State> {
        let path = state_path();
        if !path.exists() {
            let st = State::default();
            st.save()?;
            return Ok(st);
        }
        let data = std::fs::read_to_string(&path)
            .with_context(|| format!("reading {}", path.display()))?;
        // Tolerate a UTF-8 BOM (tools that rewrite the file may add one).
        let data = data.trim_start_matches('\u{FEFF}').to_string();
        match serde_json::from_str::<State>(&data) {
            Ok(mut st) => {
                st.migrate();
                // Crash recovery: a freshly started process cannot have
                // active downloads; records left in `downloading` (e.g.
                // after a hard kill) are shown as `paused` so they can
                // be resumed. In-memory only - an engine in another
                // process keeps writing its own status and wins on disk.
                for d in &mut st.downloads {
                    if d.status == Status::Downloading {
                        d.status = Status::Paused;
                    }
                }
                Ok(st)
            }
            Err(e) => {
                // Corrupt state: quarantine it and start fresh rather
                // than crash-looping.
                let _ = std::fs::rename(&path, state_dir().join("state.json.corrupt"));
                crate::logfile::log(
                    "STATE",
                    &format!("state.json was corrupt ({e}); it was moved to state.json.corrupt"),
                );
                let st = State::default();
                st.save()?;
                Ok(st)
            }
        }
    }

    pub fn save(&self) -> Result<()> {
        let dir = state_dir();
        std::fs::create_dir_all(&dir)?;
        let path = state_path();
        let tmp = dir.join("state.json.tmp");
        let data = serde_json::to_string_pretty(self)?;
        std::fs::write(&tmp, data.as_bytes())?;
        std::fs::rename(&tmp, &path)?;
        Ok(())
    }

    pub fn next_id(&mut self) -> u64 {
        let id = self.max_id;
        self.max_id += 1;
        id
    }

    pub fn get(&self, id: u64) -> Option<&DownloadRec> {
        self.downloads.iter().find(|d| d.id == id)
    }

    pub fn get_mut(&mut self, id: u64) -> Option<&mut DownloadRec> {
        self.downloads.iter_mut().find(|d| d.id == id)
    }

    /// Apply schema migrations to a freshly loaded state. Safe to call on
    /// every load; idempotent.
    pub fn migrate(&mut self) {
        if self.settings.schema < 1 {
            self.settings.schema = 1;
        }
        // Back-fill per-record defaults that older state files may lack
        // (serde already fills missing keys, but records loaded from
        // hand-edited files get a second chance here).
        for d in &mut self.downloads {
            if d.url_history.is_empty() && !d.url.is_empty() && d.url_history.capacity() == 0 {
                // no-op marker: history is populated at download time
            }
        }
        let _ = &mut self.trash;
    }

    /// Export the queue list + schedules as a JSON bundle (queue order preserved).
    pub fn export_queues_json(&self) -> Result<String> {
        let bundle = QueueBundle {
            queues: self.queues.clone(),
            schedules: self.schedules.clone(),
        };
        Ok(serde_json::to_string_pretty(&bundle)?)
    }

    /// Merge a JSON queue bundle into this state. Existing names are kept;
    /// new queues are appended in file order. A schedule replaces any
    /// same-named one. Returns the number of newly added queues, and always
    /// ensures the main queue exists.
    pub fn import_queues_json(&mut self, json: &str) -> Result<usize> {
        let bundle: QueueBundle = serde_json::from_str(json).context("parsing queue bundle")?;
        let mut added = 0usize;
        for q in bundle.queues {
            let q = q.trim().to_string();
            if q.is_empty() || self.queues.iter().any(|x| x == &q) {
                continue;
            }
            self.queues.push(q);
            added += 1;
        }
        for sch in bundle.schedules {
            self.schedules.retain(|x| x.queue != sch.queue);
            self.schedules.push(sch);
        }
        if !self.queues.iter().any(|q| q == crate::queue::MAIN_QUEUE) {
            self.queues.insert(0, crate::queue::MAIN_QUEUE.to_string());
        }
        Ok(added)
    }

    /// Move the named queue one step earlier (`delta < 0`) or later
    /// (`delta > 0`) in the stored order. Returns true when it moved.
    pub fn move_queue(&mut self, name: &str, delta: isize) -> bool {
        let Some(i) = self.queues.iter().position(|q| q == name) else {
            return false;
        };
        let j = i as isize + delta;
        if j < 0 || j as usize >= self.queues.len() {
            return false;
        }
        self.queues.swap(i, j as usize);
        true
    }
}

#[cfg(test)]
mod queue_bundle_tests {
    use super::*;

    #[test]
    fn export_import_roundtrip_preserves_order_and_dedupes() {
        let mut a = State::default();
        a.queues = vec![
            crate::queue::MAIN_QUEUE.to_string(),
            "Night".to_string(),
            "Day".to_string(),
        ];
        let json = a.export_queues_json().unwrap();

        let mut b = State::default();
        b.queues = vec![
            crate::queue::MAIN_QUEUE.to_string(),
            "Day".to_string(),
        ];
        let added = b.import_queues_json(&json).unwrap();
        assert_eq!(added, 1, "only the missing queue (Night) is added");
        assert_eq!(b.queues.len(), 3);
        assert!(b.queues.iter().any(|q| q == "Night"));
    }

    #[test]
    fn import_ensures_main_queue_and_parses_minimal_bundle() {
        let mut s = State::default();
        s.queues.clear();
        let added = s.import_queues_json(r#"{"queues":["Only"]}"#).unwrap();
        assert_eq!(added, 1);
        assert_eq!(
            s.queues.first().map(String::as_str),
            Some(crate::queue::MAIN_QUEUE)
        );
        assert!(s.queues.iter().any(|q| q == "Only"));
    }

    #[test]
    fn move_queue_reorders_and_stops_at_edges() {
        let mut s = State::default();
        s.queues = vec!["A".to_string(), "B".to_string(), "C".to_string()];
        assert!(s.move_queue("B", -1));
        assert_eq!(s.queues, vec!["B", "A", "C"]);
        assert!(s.move_queue("A", 1));
        assert_eq!(s.queues, vec!["B", "C", "A"]);
        assert!(!s.move_queue("B", -1), "already first");
        assert!(!s.move_queue("nope", 1), "unknown queue");
    }
}

/// Derive the default save path for a URL, mirroring the
/// Content-Disposition / URL-segment naming behavior.
pub fn derive_save_path(settings: &Settings, url: &str, content_disposition: Option<&str>, content_type: Option<&str>) -> PathBuf {
    let mut name = content_disposition
        .and_then(parse_content_disposition)
        .unwrap_or_else(|| crate::filetypes::url_last_segment(url));
    if name.is_empty() {
        // Fall back to a page/document name when the URL has none.
        let htmlish = content_type.map(|ct| ct.contains("html")).unwrap_or(false);
        name = if htmlish { "index.html".into() } else { "download.bin".into() };
    }
    uniquify(settings.save_path.join(sanitize(&name)))
}

fn sanitize(name: &str) -> String {
    name.chars()
        .map(|c| match c {
            '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
            _ => c,
        })
        .collect()
}

fn uniquify(mut path: PathBuf) -> PathBuf {
    if !path.exists() {
        return path;
    }
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("file")
        .to_string();
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| format!(".{e}"))
        .unwrap_or_default();
    let dir = path.parent().map(Path::to_path_buf).unwrap_or_default();
    for n in 1..1000 {
        path = dir.join(format!("{stem} ({n}){ext}"));
        if !path.exists() {
            return path;
        }
    }
    path
}

/// Parse `filename=` / `filename*=UTF-8''...` from a Content-Disposition
/// header (simplified parser).
pub fn parse_content_disposition(header: &str) -> Option<String> {
    let lower = header.to_ascii_lowercase();
    let idx = lower.find("filename")?;
    let rest = &header[idx + "filename".len()..];
    let rest = rest.trim_start_matches(|c: char| c == '*' || c == '=' || c.is_whitespace());
    // RFC 5987: prefix "UTF-8''"
    let value = if let Some(pos) = rest.find("''") {
        &rest[pos + 2..]
    } else {
        rest
    };
    let end = value
        .find(['"', ';', '\r', '\n'])
        .unwrap_or(value.len());
    let name = value[..end].trim();
    if name.is_empty() {
        None
    } else {
        Some(crate::filetypes::url_last_segment(name))
    }
}
