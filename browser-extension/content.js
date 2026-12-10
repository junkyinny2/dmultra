// DM Ultra content script: link interception + video detection.
// Videos are detected by 3 layers, then the Win32 overlay (in the DM Ultra
// GUI process) draws the floating button — NO DOM button is created.
const EXT_RE = /\.(3gp|7z|aac|ace|aif|apk|arj|asf|avi|bin|bz2|doc|docx|exe|flv|gz|gzip|img|iso|lzh|m4a|m4v|mkv|mov|mp3|mp4|mpa|mpe|mpeg|mpg|msi|msu|ogg|ogv|pdf|plj|pps|ppt|qt|ra|rar|rm|rmvb|sea|sit|sitx|tar|tif|tiff|wav|webm|wma|wmv|z|zip|r0\d?|r1\d?)(\?|#|$)/i;
const MEDIA_RE = /\.(m3u8|mpd|mp4|webm|mkv|flv|mp3|m4a|ts|mpg|mpeg|wmv|wav|ogg|aac|opus|mov|avi)(\?|#|$)/i;

const __dmDbg = (function () {
  let last = 0;
  return function (s, force) {
    const now = Date.now();
    if (!force && now - last < 2500) return;
    last = now;
    try { chrome.runtime.sendMessage({ action: 'dmDebug', msg: String(s) }); } catch (e) {}
  };
})();
function dmDebugState() {
  let r = null;
  try { r = getVideoRect(); } catch (e) {}
  let resp = -1;
  try {
    resp = performance.getEntriesByType('resource').filter(function (e) {
      return /\.(m3u8|mpd)(\?|#|$)/i.test((e && e.name) || '');
    }).length;
  } catch (e) {}
  const dv = detectedVideos.slice(0, 4).map(function (v) {
    return (v.format || '') + ':' + String(v.url || '').slice(0, 60);
  }).join(' || ');
  __dmDbg('t vis=' + document.visibilityState +
    ' rect=' + (r ? (r.x + ',' + r.y + ' ' + r.w + 'x' + r.h) : 'null') +
    ' nvids=' + detectedVideos.length + ' resp=' + resp + ' dv=' + dv);
}
__dmDbg('!start ' + location.href, true);

// ---------------------------------------------------------------------------
// Human-readable metadata shared by the overlay menu rows (quality, bitrate,
// size) - the same information IDM/Video DownloadHelper print next to each
// stream so the choice is obvious before the download starts.
// ---------------------------------------------------------------------------
function humanBytes(bytes) {
  const n = Number(bytes);
  if (!isFinite(n) || n <= 0) return '';
  if (n >= 1024 * 1024 * 1024) return `${(n / (1024 * 1024 * 1024)).toFixed(1)} GB`;
  if (n >= 1024 * 1024) return `${Math.round(n / (1024 * 1024))} MB`;
  if (n >= 1024) return `${Math.round(n / 1024)} KB`;
  return `${Math.round(n)} B`;
}

function humanRate(bitsPerSecond) {
  const n = Number(bitsPerSecond);
  if (!isFinite(n) || n <= 0) return '';
  if (n >= 1e6) return `${(n / 1e6).toFixed(1)} Mbps`;
  if (n >= 1e3) return `${Math.round(n / 1e3)} kbps`;
  return `${Math.round(n)} bps`;
}

function formatDuration(seconds) {
  const n = Number(seconds);
  if (!isFinite(n) || n <= 0) return '';
  const total = Math.round(n);
  const h = Math.floor(total / 3600);
  const m = Math.floor((total % 3600) / 60);
  const s = total % 60;
  const pad = (v) => String(v).padStart(2, '0');
  return h > 0 ? `${h}:${pad(m)}:${pad(s)}` : `${m}:${pad(s)}`;
}

function parseResolution(value) {
  const m = /^(\d{2,5})\s*x\s*(\d{2,5})$/.exec(String(value || '').trim());
  return m ? { width: parseInt(m[1], 10), height: parseInt(m[2], 10) } : null;
}

// HLS attribute lists are comma separated `KEY=value` / `KEY="value"` pairs.
function parseAttributeList(text) {
  const attrs = {};
  const re = /([A-Za-z0-9-]+)=("[^"]*"|[^,]*)/g;
  let match;
  while ((match = re.exec(String(text || '')))) {
    attrs[match[1].toUpperCase()] = match[2].replace(/^"|"$/g, '').trim();
  }
  return attrs;
}

function pageHost() {
  try {
    if (location.hostname) return location.hostname;
    return new URL(location.href).hostname || '';
  } catch (e) { return ''; }
}

function pageUrl() {
  try { return location.href || ''; } catch (e) { return ''; }
}

function isDownloadLink(anchor, url) {
  if (anchor.hasAttribute('download')) return true;
  const name = (anchor.getAttribute('download') || '').trim();
  if (EXT_RE.test(name)) return true;
  try {
    const parsed = new URL(url);
    if (!/^https?:$/.test(parsed.protocol)) return false;
    let path = parsed.pathname;
    try { path = decodeURIComponent(path); } catch (_) {}
    if (EXT_RE.test(path)) return true;
    for (const key of ['filename', 'fileName', 'downloadName']) {
      const value = parsed.searchParams.get(key);
      if (value && EXT_RE.test(value)) return true;
    }
  } catch (_) {}
  return false;
}

function forward(url, filename) {
  // Queue the link through the overlay panel so the user picks quality/format,
  // instead of auto-downloading. The panel's row click writes a pending file
  // with the suggested filename, which the GUI then downloads (or opens File Info).
  try {
    chrome.runtime.sendMessage({
      action: 'videoOverlay',
      url,
      referer: location.href,
      title: document.title || '',
      format: fmtFromUrl(url) || 'video',
      // Use the click location as a rough rect so the panel appears near the cursor
      x: 0, y: 0, w: 320, h: 180,
      dpr: window.devicePixelRatio || 1,
      qualities: [{ label: 'Auto', detail: '', url, kind: 'video', height: 0, bandwidth: 0, size: 0, format: '', container: '' }],
    });
  } catch(e) {}
}
function forwardBatch(urls) {
  // For batch grabs, open the panel with all URLs as "Auto" rows.
  // The user can then pick one. This mirrors the "Download videos" context menu.
  try {
    const qualities = urls.slice(0, 14).map((u) => ({
      label: 'Auto',
      detail: '',
      url: u,
      kind: 'video',
      height: 0,
      bandwidth: 0,
      size: 0,
      format: '',
      container: '',
    }));
    chrome.runtime.sendMessage({
      action: 'videoOverlay',
      url: qualities[0]?.url || '',
      referer: location.href,
      title: document.title || '',
      format: 'video',
      x: 0, y: 0, w: 320, h: 180,
      dpr: window.devicePixelRatio || 1,
      qualities,
    });
  } catch(e) {}
}

// ---------------------------------------------------------------------------
// DM Ultra liveness. The click handler below only takes a download over when
// the DM Ultra GUI is actually running; otherwise the click is left alone so
// the browser downloads the file normally. The background probes the native
// host and pushes the result here (on load and every 10 s).
// ---------------------------------------------------------------------------
let dmultraLoaded = false;
function requestDmultraState() {
  try {
    chrome.runtime.sendMessage({ action: 'dmultraState?' }, () => { void chrome.runtime.lastError; });
  } catch (e) {}
}
chrome.runtime.onMessage.addListener((msg) => {
  if (msg && msg.action === 'dmultraState') { dmultraLoaded = !!msg.loaded; }
});
requestDmultraState();
setInterval(requestDmultraState, 10000);

// Click interception for downloadable links.
document.addEventListener('click', (e) => {
  if (e.button !== 0) return;
  if (e.altKey || e.ctrlKey || e.metaKey || e.shiftKey) return;
  const path = typeof e.composedPath === 'function' ? e.composedPath() : [];
  let a = path.find((node) =>
    node && node.localName === 'a' && (node.href || node.getAttribute('href'))
  );
  if (!a) {
    const target = e.target && e.target.nodeType === 1 ? e.target : e.target && e.target.parentElement;
    a = target && target.closest ? target.closest('a[href]') : null;
  }
  if (!a) return;
  const url = a.href || '';
  if (!/^https?:/i.test(url)) return;
  const name = (a.getAttribute('download') || '').trim();
  if (isDownloadLink(a, url)) {
    if (dmultraLoaded) {
      e.preventDefault(); e.stopPropagation();
      forward(url, name);
    }
    // DM Ultra is not running: leave the click alone so the browser downloads
    // the file normally instead of the download being swallowed.
  }
}, true);

// Background requests (grabLinks / grabVideos).
chrome.runtime.onMessage.addListener((msg) => {
  if (!msg || !msg.action) return;
  const urls = new Set();
  if (msg.action === 'grabLinks') {
    document.querySelectorAll('a[href]').forEach((a) => {
      const u = a.href || '';
      if (/^https?:/i.test(u) && (EXT_RE.test(u) || MEDIA_RE.test(u) || a.hasAttribute('download'))) urls.add(u.split('#')[0]);
    });
  } else if (msg.action === 'grabVideos') {
    document.querySelectorAll('video, audio, source, iframe').forEach((el) => {
      const u = el.currentSrc || el.src || '';
      if (/^https?:/i.test(u) && MEDIA_RE.test(u)) urls.add(u.split('#')[0]);
    });
    document.querySelectorAll('a[href]').forEach((a) => {
      const u = a.href || '';
      if (/^https?:/i.test(u) && /\.(m3u8|mpd)(\?|#|$)/i.test(u)) urls.add(u.split('#')[0]);
    });
  }
  if (urls.size > 0) forwardBatch(Array.from(urls).slice(0, 200));
});

// ---------------------------------------------------------------------------
// Video detection — Win32 overlay (no DOM button; the DM Ultra GUI process
// draws a native floating button over the video, like IDMan.exe does).
// The extension sends the video URL + format + screen coordinates to the
// native messaging host, which passes them to the overlay module.
// ---------------------------------------------------------------------------

let detectedVideos = [];
let currentBestUrl = '';
let currentBestFormat = '';
let overlayShown = false;
let lastSentPoster = '';

// Performance: throttle MutationObserver and periodic scans.
let scanScheduled = false;
let lastScanTime = 0;
const MIN_SCAN_INTERVAL = 1500; // ms between scans

// Tell the desktop overlay to go away (video paused/ended, tab hidden,
// page unloading). The desktop also has a heartbeat timeout, so a missed
// hide can never leave the button stuck on screen.
function sendOverlayHide() {
  if (!overlayShown) return;
  overlayShown = false;
  lastSentPoster = '';
  try { chrome.runtime.sendMessage({ action: 'videoOverlayHide' }); } catch (e) {}
}

function fmtFromUrl(url) {
  const m = url.match(MEDIA_RE);
  return m ? m[1].toLowerCase() : '';
}

// The intrinsic resolution of the element actually playing this URL is the
// quality label for a single-representation stream - IDM shows
// "MP4 - 1920x1080" rather than a bare "MP4". Explicit qualities (the HLS
// variant list) always win over this.
function playingResolution(url) {
  let best = '';
  let bestArea = 0;
  try {
    document.querySelectorAll('video').forEach((el) => {
      const src = el.currentSrc || el.src || (el.getAttribute ? el.getAttribute('src') : '') || '';
      if (src !== url) return;
      const w = el.videoWidth || 0;
      const h = el.videoHeight || 0;
      if (w > 0 && h > 0 && w * h > bestArea) {
        bestArea = w * h;
        best = `${w}x${h}`;
      }
    });
  } catch (e) {}
  return best;
}

function playingDuration(url) {
  try {
    let best = 0;
    document.querySelectorAll('video').forEach((el) => {
      const src = el.currentSrc || el.src || (el.getAttribute ? el.getAttribute('src') : '') || '';
      if (url && src !== url) return;
      const d = Number(el.duration);
      if (isFinite(d) && d > best) best = d;
    });
    return best;
  } catch (e) {
    return 0;
  }
}

// Largest visible, playing <video>. Used for the rect AND the preview frame,
// so the panel always previews the element it is floating above.
function bestPlayingVideo() {
  let best = null;
  let bestArea = 0;
  try {
    document.querySelectorAll('video').forEach((el) => {
      if (el.readyState < 2) return;
      const r = el.getBoundingClientRect();
      const left = Math.max(r.left, 0);
      const top = Math.max(r.top, 0);
      const right = Math.min(r.right, window.innerWidth);
      const bottom = Math.min(r.bottom, window.innerHeight);
      const w = Math.max(0, right - left);
      const h = Math.max(0, bottom - top);
      if (w * h > bestArea && w >= 200 && h >= 100) {
        best = el;
        bestArea = w * h;
      }
    });
  } catch (e) {}
  return best;
}

const AUDIO_EXTS = ['mp3', 'm4a', 'aac', 'wav', 'ogg', 'opus', 'flac'];

function addVideo(url, format, quality, extra) {
  if (!url || !/^https?:/i.test(url)) return;
  const meta = extra || {};
  const fmt = (format || fmtFromUrl(url) || 'video').toLowerCase();
  const q = quality || playingResolution(url);
  const label = q ? `${fmt.toUpperCase()} - ${q}` : `${fmt.toUpperCase()}`;
  const isAudio = meta.kind === 'audio' || (meta.kind !== 'video' && AUDIO_EXTS.indexOf(fmt) >= 0);
  const existing = detectedVideos.find((v) => v.url === url);
  if (existing) {
    // A variant the network sniffer saw first can be upgraded once the master
    // playlist or the DASH manifest supplies height/bitrate/size information.
    if (!existing.quality && q) existing.quality = q;
    if (!existing.label || existing.label.length < label.length) existing.label = label;
    if (!existing.detail && meta.detail) existing.detail = meta.detail;
    if (!existing.detail && meta.size) existing.detail = humanBytes(meta.size);
    if (!existing.height && meta.height) existing.height = meta.height;
    if (!existing.bandwidth && meta.bandwidth) existing.bandwidth = meta.bandwidth;
    if (!existing.size && meta.size) existing.size = meta.size;
    if (!existing.container && meta.container) existing.container = meta.container;
    if (!existing.codecs && meta.codecs) existing.codecs = meta.codecs;
    if (existing.kind === 'video' && meta.kind === 'audio') existing.kind = 'audio';
    scheduleOverlayUpdate();
    return;
  }
  detectedVideos.push({
    url,
    format: fmt,
    quality: q,
    label,
    detail: meta.detail || (meta.size > 0 ? humanBytes(meta.size) : ''),
    kind: isAudio ? 'audio' : 'video',
    height: meta.height || 0,
    bandwidth: meta.bandwidth || 0,
    size: meta.size || 0,
    codecs: meta.codecs || '',
    container: meta.container || '',
  });
  // Don't send update immediately; let the throttle batch it.
  scheduleOverlayUpdate();
}

// Parse m3u8 master playlist for variant resolutions, bitrates and the
// separate audio renditions players fetch alongside the video.
//
// This local parser is the FALLBACK: the normal path asks the background
// service worker to fetch and parse the playlist, because the background has
// <all_urls> host permissions and reads cross-origin playlists that the page's
// CORS policy blocks here. When the background cannot parse it (network error,
// 403, unknown body), the content script tries the same fetch itself.
const hlsParsing = new Set();
const manifestRequested = new Set();
function requestManifest(url) {
  if (manifestRequested.has(url)) return;
  manifestRequested.add(url);
  try {
    chrome.runtime.sendMessage({ action: 'parseManifest', url });
    return;
  } catch (e) {
    manifestRequested.delete(url);
  }
  // No background reachable - parse here (subject to page CORS).
  parseHLS(url);
}

function applyManifestRows(url, rows) {
  for (const row of rows || []) {
    if (!row || !row.url) continue;
    addVideo(row.url, row.format || 'm3u8', row.quality || '', {
      detail: row.detail || '',
      kind: row.kind || 'video',
      height: Number(row.height) || 0,
      bandwidth: Number(row.bandwidth) || 0,
      size: Number(row.size) || 0,
      container: row.container || '',
    });
  }
  // Manifest variants are high-value - push them to the panel immediately
  // instead of waiting for the 1.5s throttle. This ensures the dropdown
  // updates before the user clicks the pill.
  lastScanTime = 0;
  scheduleOverlayUpdate();
}
async function parseHLS(url) {
  if (hlsParsing.has(url)) return;
  hlsParsing.add(url);
  try {
    const resp = await fetch(url, { credentials: 'include' });
    const text = await resp.text();
    if (!text || text.indexOf('#EXTM3U') < 0) {
      addVideo(url, 'm3u8', '');
      return;
    }
    const lines = text.split(/\r?\n/);
    const variants = [];
    const audio = [];
    let playlistDuration = 0;
    let container = '';
    for (let i = 0; i < lines.length; i++) {
      const line = lines[i].trim();
      if (line.startsWith('#EXT-X-STREAM-INF')) {
        const attrs = parseAttributeList(line.slice(line.indexOf(':') + 1));
        let j = i + 1;
        while (j < lines.length && (!lines[j].trim() || lines[j].trim().startsWith('#'))) j++;
        const next = lines[j] && lines[j].trim();
        if (next && !next.startsWith('#')) {
          const res = parseResolution(attrs.RESOLUTION);
          variants.push({
            url: new URL(next, url).href,
            width: res ? res.width : 0,
            height: res ? res.height : 0,
            bandwidth: parseInt(attrs.BANDWIDTH, 10) || 0,
            codecs: attrs.CODECS || '',
            frameRate: attrs['FRAME-RATE'] || '',
          });
        }
      } else if (line.startsWith('#EXT-X-MEDIA')) {
        const attrs = parseAttributeList(line.slice(line.indexOf(':') + 1));
        if (String(attrs.TYPE || '').toUpperCase() === 'AUDIO' && attrs.URI) {
          audio.push({
            url: new URL(attrs.URI, url).href,
            name: attrs.NAME || attrs.LANGUAGE || 'Audio',
            language: attrs.LANGUAGE || '',
          });
        }
      } else if (line.startsWith('#EXT-X-MAP')) {
        container = 'mp4';
      } else if (line.startsWith('#EXTINF')) {
        const n = parseFloat(line.slice(8));
        if (isFinite(n)) playlistDuration += n;
      }
    }
    const duration = playlistDuration || playingDuration(url);
    if (variants.length > 0) {
      detectedVideos = detectedVideos.filter((v) => v.url !== url);
      for (const v of variants) {
        const estimated = v.bandwidth && duration
          ? Math.round((v.bandwidth * duration) / 8)
          : 0;
        const quality = v.height ? `${v.width}x${v.height}` : (v.bandwidth ? `${Math.round(v.bandwidth / 1000)} kbps` : 'auto');
        const detail = ['HLS', humanRate(v.bandwidth), humanBytes(estimated)]
          .filter(Boolean)
          .join(' · ');
        addVideo(v.url, 'm3u8', quality, {
          detail,
          height: v.height,
          bandwidth: v.bandwidth,
          size: estimated,
          codecs: v.codecs,
          container,
        });
      }
      for (const a of audio) {
        addVideo(a.url, 'm3u8', a.name, {
          detail: ['Audio', a.language ? a.language.toUpperCase() : ''].filter(Boolean).join(' · '),
          kind: 'audio',
          container,
        });
      }
    } else {
      addVideo(url, 'm3u8', '', {
        detail: ['HLS', formatDuration(duration)].filter(Boolean).join(' · '),
        container,
      });
    }
  } catch (e) {
    addVideo(url, 'm3u8', '');
  } finally {
    hlsParsing.delete(url);
  }
}

// DASH manifests expose one Representation per quality. DM Ultra's DASH
// downloader picks a representation itself, so the panel offers a single
// "DASH" row but labels it with the best resolution and duration found in the
// manifest - the same information IDM shows before the download.
const dashParsing = new Set();
async function parseDASH(url) {
  if (dashParsing.has(url)) return;
  dashParsing.add(url);
  try {
    const resp = await fetch(url, { credentials: 'include' });
    const text = await resp.text();
    let bestWidth = 0;
    let bestHeight = 0;
    let bestBandwidth = 0;
    const re = /<Representation\b([^>]*)>/gi;
    let match;
    while ((match = re.exec(text))) {
      const attrs = parseAttributeList(match[1]);
      const w = parseInt(attrs.WIDTH, 10) || 0;
      const h = parseInt(attrs.HEIGHT, 10) || 0;
      const bw = parseInt(attrs.BANDWIDTH, 10) || 0;
      if (h > bestHeight) {
        bestHeight = h;
        bestWidth = w;
      }
      if (bw > bestBandwidth) bestBandwidth = bw;
    }
    let duration = 0;
    const dur = /mediaPresentationDuration="([^"]+)"/i.exec(text);
    if (dur) {
      const m = /P(?:(\d+)D)?T(?:(\d+)H)?(?:(\d+)M)?(?:([\d.]+)S)?/i.exec(dur[1]);
      if (m) {
        duration = (parseInt(m[1] || '0', 10) * 86400)
          + (parseInt(m[2] || '0', 10) * 3600)
          + (parseInt(m[3] || '0', 10) * 60)
          + parseFloat(m[4] || '0');
      }
    }
    const estimated = bestBandwidth && duration ? Math.round((bestBandwidth * duration) / 8) : 0;
    addVideo(url, 'mpd', bestHeight ? `${bestWidth}x${bestHeight}` : '', {
      detail: ['DASH', duration ? formatDuration(duration) : '', humanBytes(estimated)]
        .filter(Boolean)
        .join(' · '),
      height: bestHeight,
      bandwidth: bestBandwidth,
      size: estimated,
      container: 'mp4',
    });
  } catch (e) {
    addVideo(url, 'mpd', '');
  } finally {
    dashParsing.delete(url);
  }
}

// Find the largest visible, *playing* video element and get its screen
// coordinates. Paused/ended videos (and plain <object>/<iframe> boxes)
// never get the overlay, so the button cannot appear on a dead player.
function getVideoRect() {
  let best = null, bestArea = 0;
  document.querySelectorAll('video').forEach((el) => {
    if (el.readyState < 2) return;
    const r = el.getBoundingClientRect();
    // Only the part inside the viewport counts as "on screen".
    const left = Math.max(r.left, 0);
    const top = Math.max(r.top, 0);
    const right = Math.min(r.right, window.innerWidth);
    const bottom = Math.min(r.bottom, window.innerHeight);
    const w = Math.max(0, right - left);
    const h = Math.max(0, bottom - top);
    if (w * h > bestArea && w >= 200 && h >= 100) {
      best = { left, top, width: w, height: h };
      bestArea = w * h;
    }
  });
  if (!best) return null;
  // Firefox/Waterfox expose exact CSS-pixel screen coordinates for the
  // current frame viewport (accurate with sidebars, vertical tabs, DevTools,
  // and even inside cross-origin iframes where parent traversal is blocked).
  if (typeof window.mozInnerScreenX === 'number' && typeof window.mozInnerScreenY === 'number') {
    return {
      x: Math.round(best.left + window.mozInnerScreenX),
      y: Math.round(best.top + window.mozInnerScreenY),
      w: Math.round(best.width),
      h: Math.round(best.height),
    };
  }
  // Convert to screen coords. In a same-origin iframe the video rect is
  // relative to the frame viewport, so add the cumulative frame offsets and
  // use the top window's outer/inner chrome dimensions.
  let ox = 0, oy = 0;
  let win = window;
  try {
    while (win !== win.parent) {
      const fe = win.frameElement;
      if (!fe) return null;
      const fr = fe.getBoundingClientRect();
      ox += fr.left;
      oy += fr.top;
      win = win.parent;
    }
  } catch (e) {
    return null; // cross-origin ancestor: screen coords are unknowable here
  }
  const sx = Math.round(ox + best.left + win.screenX + (win.outerWidth - win.innerWidth) / 2);
  const sy = Math.round(oy + best.top + win.screenY + (win.outerHeight - win.innerHeight));
  return { x: sx, y: sy, w: Math.round(best.width), h: Math.round(best.height) };
}

// Throttled overlay update: only send if enough time passed since last send.
function scheduleOverlayUpdate() {
  const now = Date.now();
  if (now - lastScanTime >= MIN_SCAN_INTERVAL) {
    sendOverlayUpdateNow();
  } else if (!scanScheduled) {
    scanScheduled = true;
    setTimeout(() => {
      scanScheduled = false;
      sendOverlayUpdateNow();
    }, MIN_SCAN_INTERVAL - (now - lastScanTime));
  }
} 

// Rank a stream so the highest resolution/bitrate sorts first and audio-only
// tracks sit below the video. The player's own variant list may be unordered;
// IDM always puts the best on top and on the main button.
function videoRank(item) {
  let height = item.height || 0;
  if (!height) {
    const res = parseResolution(item.quality);
    if (res) height = res.height;
  }
  if (!height) {
    const m = /(\d{3,4})\s*x\s*(\d{3,4})/i.exec(item.label || '');
    if (m) height = parseInt(m[2], 10);
    else {
      const p = /(\d{3,4})\s*p\b/i.exec(item.label || '');
      if (p) height = parseInt(p[1], 10);
    }
  }
  let bandwidth = item.bandwidth || 0;
  if (!bandwidth) {
    const m = /(\d+)\s*kbps/i.exec(item.label || '');
    if (m) bandwidth = parseInt(m[1], 10) * 1000;
  }
  const kindRank = item.kind === 'audio' ? 0 : 1;
  return kindRank * 1e15 + height * 1e7 + Math.min(bandwidth, 9_999_999);
}

// Preview frame: the panel shows a small thumbnail of what is playing, like
// Video DownloadHelper's media list. Capture at 320 px wide, JPEG, and reuse
// it for a few seconds so the 2 s heartbeat does not re-encode every tick.
let posterCache = { key: '', at: 0, data: '' };
function capturePoster() {
  const video = bestPlayingVideo();
  if (!video || !document.createElement) return posterCache.data || '';
  try {
    const sw = video.videoWidth || 0;
    const sh = video.videoHeight || 0;
    if (!sw || !sh) return posterCache.data || '';
    const src = video.currentSrc || video.src || '';
    // Refresh the frame every few seconds (so it follows the playhead) but not
    // on every 2 s heartbeat - JPEG encoding is the expensive part here.
    if (posterCache.key === src && Date.now() - posterCache.at < 8000) {
      return posterCache.data;
    }
    const width = 320;
    const height = Math.max(1, Math.round((width * sh) / sw));
    const canvas = document.createElement('canvas');
    canvas.width = width;
    canvas.height = height;
    const ctx = canvas.getContext && canvas.getContext('2d');
    if (!ctx) return posterCache.data || '';
    ctx.drawImage(video, 0, 0, width, height);
    const data = canvas.toDataURL('image/jpeg', 0.72);
    if (data && data.length > 32) {
      posterCache = { key: src, at: Date.now(), data };
      return data;
    }
  } catch (e) {}
  return posterCache.data || '';
}

function sendOverlayUpdateNow() {
  dmDebugState();
  lastScanTime = Date.now();
  // Only a *visible* page may drive the overlay. We deliberately do NOT test
  // document.hasFocus(): focus is on the address bar / DevTools / a sibling
  // frame most of the time, and the desktop side already refuses to show the
  // button unless the foreground window is a browser that still contains the
  // reported rect. That over-strict focus test was why the panel "didn't
  // always show".
  if (document.visibilityState !== 'visible') {
    sendOverlayHide();
    return;
  }
  const rect = getVideoRect();
  if (!rect || detectedVideos.length === 0) { sendOverlayHide(); return; }
  // Highest quality first, so both the main button and the top menu row are
  // the best stream (IDM labels its button with the top quality).
  const ordered = detectedVideos
    .slice()
    .sort((a, b) => videoRank(b) - videoRank(a));
  const best = ordered.find((v) => v.kind !== 'audio' && (v.format === 'mp4' || v.format === 'm3u8'))
    || ordered.find((v) => v.kind !== 'audio')
    || ordered[0];
  const playing = bestPlayingVideo();
  const duration = playing ? formatDuration(playing.duration) : '';
  const poster = capturePoster();
  const sendPoster = poster && poster !== lastSentPoster ? poster : '';
  if (sendPoster) lastSentPoster = sendPoster;
  currentBestUrl = best.url;
  currentBestFormat = best.format;
  overlayShown = true;
  try {
    chrome.runtime.sendMessage({
      action: 'videoOverlay',
      url: best.url,
      title: document.title || '',
      referer: pageUrl(),
      site: pageHost(),
      duration,
      format: best.format,
      x: rect.x,
      y: rect.y,
      w: rect.w,
      h: rect.h,
      // CSS pixels -> physical pixels. On a scaled display (125 %, 150 % ...)
      // the extension rect is in CSS px while Win32 works in device px; without
      // this the rectangle misses the browser window and the panel never shows.
      dpr: window.devicePixelRatio || 1,
      poster: sendPoster,
      qualities: ordered.slice(0, 14).map((v) => ({
        label: v.label,
        detail: v.detail || '',
        url: v.url,
        kind: v.kind || 'video',
        height: v.height || 0,
        bandwidth: v.bandwidth || 0,
        size: v.size || 0,
        format: v.format || '',
        container: v.container || '',
      })),
    });
  } catch (e) {}
}

// Layer 1: Background webRequest detection, plus the service worker's parsed
// manifest rows (variants, bitrates, audio tracks).
chrome.runtime.onMessage.addListener((msg) => {
  if (msg && msg.action === 'manifestParsed' && msg.url) {
    if (!msg.ok) {
      // The background could not read the playlist - fall back to a fetch
      // from the page context (same-origin playlists still work there).
      manifestRequested.delete(msg.url);
      parseHLS(msg.url);
      return;
    }
    applyManifestRows(msg.url, msg.rows);
    return;
  }
  if (msg && msg.action === 'videoUrlFound' && msg.url) {
    const fmt = msg.format || '';
    const size = Number(msg.size) || 0;
    if (fmt === 'm3u8' || fmt === 'mpd') requestManifest(msg.url);
    else addVideo(msg.url, fmt || fmtFromUrl(msg.url), '', { size });
  }
});

// Layer 2: DOM scan — throttled.
function scanForVideo() {
  // Capture MSE/blob players (xHamster, YouTube, etc.) whose <video> src is a
  // blob: URL and whose playlist fetch cannot be hooked from an isolated content
  // script: read the HLS/DASH playlist URLs the page actually fetched from the
  // Resource Timing API.
  try {
    performance.getEntriesByType('resource').forEach((e) => {
      const u = (e && e.name) || '';
      if (!/\.(m3u8|mpd)(\?|#|$)/i.test(u)) return;
      const f = fmtFromUrl(u);
      if (f === 'm3u8' || f === 'mpd') requestManifest(u);
      else addVideo(u, f, '');
    });
  } catch (e) {}
  document.querySelectorAll('video, object, embed').forEach((el) => {
    const src = el.currentSrc || el.src || el.getAttribute('src') || '';
    if (/^https?:/i.test(src) && MEDIA_RE.test(src)) {
      if (fmtFromUrl(src) === 'm3u8' || fmtFromUrl(src) === 'mpd') requestManifest(src);
      else addVideo(src, fmtFromUrl(src), '');
    }
    el.querySelectorAll('source').forEach((s) => {
      const u = s.src || s.getAttribute('src') || '';
      if (/^https?:/i.test(u) && MEDIA_RE.test(u)) {
        if (fmtFromUrl(u) === 'm3u8' || fmtFromUrl(u) === 'mpd') requestManifest(u);
        else addVideo(u, fmtFromUrl(u), '');
      }
    });
  });
  if (detectedVideos.length === 0) {
    try { chrome.runtime.sendMessage({ action: 'queryVideos' }); } catch(e) {}
  }
  scheduleOverlayUpdate();
}

// Layer 3: Hook fetch/XHR for JS-loaded media.
try {
  const origFetch = window.fetch;
  window.fetch = function(...args) {
    const result = origFetch.apply(this, args);
    const url = typeof args[0] === 'string' ? args[0] : (args[0] && args[0].url) || '';
    if (url && MEDIA_RE.test(url)) {
      if (fmtFromUrl(url) === 'm3u8' || fmtFromUrl(url) === 'mpd') requestManifest(url);
      else addVideo(url, fmtFromUrl(url), '');
    }
    return result;
  };
} catch(e) {}
try {
  const origOpen = XMLHttpRequest.prototype.open;
  XMLHttpRequest.prototype.open = function(method, url, ...rest) {
    if (url && MEDIA_RE.test(String(url))) {
      const fmt = fmtFromUrl(String(url));
      if (fmt === 'm3u8' || fmt === 'mpd') requestManifest(String(url));
      else addVideo(String(url), fmt, '');
    }
    return origOpen.apply(this, [method, url, ...rest]);
  };
} catch(e) {}

// Observers + periodic rescan — heavily throttled to avoid main-thread jank.
// MutationObserver: debounce to max once per 3s.
// The script runs at document_start in every frame, and a frame can be
// injected before document.documentElement exists; observing a null root
// throws, so the observer is attached only once the root is there.
let mutationDebounce = 0;
const videoObserver = new MutationObserver(() => {
  if (mutationDebounce) return;
  mutationDebounce = 1;
  setTimeout(() => {
    mutationDebounce = 0;
    scanForVideo();
  }, 3000);
});
function attachVideoObserver() {
  if (!document.documentElement) return false;
  videoObserver.observe(document.documentElement, { childList: true, subtree: true });
  return true;
}
if (!attachVideoObserver()) {
  document.addEventListener('DOMContentLoaded', attachVideoObserver);
}

// Scroll/resize: only update position if we already have videos (cheap).
let scrollResizeScheduled = false;
function scheduleScrollResizeUpdate() {
  if (scrollResizeScheduled || detectedVideos.length === 0) return;
  scrollResizeScheduled = true;
  requestAnimationFrame(() => {
    scrollResizeScheduled = false;
    sendOverlayUpdateNow();
  });
}
window.addEventListener('scroll', scheduleScrollResizeUpdate, { passive: true });
window.addEventListener('resize', scheduleScrollResizeUpdate, { passive: true });

// Video element events: only scan when media actually loads/starts.
document.addEventListener('loadeddata', () => { setTimeout(scanForVideo, 200); }, true);
document.addEventListener('canplay', () => { setTimeout(scanForVideo, 200); }, true);
document.addEventListener('play', () => { setTimeout(scanForVideo, 200); }, true);

// The button belongs to a *playing* video only. Pausing, ending, hiding
// the tab or leaving the page removes it immediately.
const hideOnStop = () => setTimeout(sendOverlayHide, 0);
// pause no longer hides the overlay (show on loaded videos)
// ended no longer hides the overlay
document.addEventListener('emptied', hideOnStop, true);
document.addEventListener('visibilitychange', () => {
  if (document.visibilityState === 'visible') scanForVideo();
  else sendOverlayHide();
}, true);
window.addEventListener('pagehide', sendOverlayHide);
window.addEventListener('beforeunload', sendOverlayHide);

// Initial scan.
if (document.readyState === 'loading') {
  document.addEventListener('DOMContentLoaded', () => setTimeout(scanForVideo, 300));
} else {
  setTimeout(scanForVideo, 300);
}
// Periodic full rescan — every 5 s to catch late-loading players and to
// recover quickly when a player swaps its source without firing events.
setInterval(scanForVideo, 5000);
// Heartbeat: the desktop button hides itself when updates stop arriving
// (overlay.rs STALE_AFTER is 6 s), so while any video is known its position
// and quality list are re-sent on a fixed 2 s beat. This bypasses the scan
// throttle on purpose — a throttled heartbeat is not a heartbeat. It is keyed
// on "a video is known" rather than "the button is shown" so a newly-playing
// video raises the panel within 2 s instead of waiting for the next scan.
setInterval(() => {
  if (detectedVideos.length > 0) sendOverlayUpdateNow();
}, 2000);