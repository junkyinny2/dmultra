// Native messaging bridge to DM Ultra.
const HOST = 'com.dmultra.nm';
// Which frame may drive the floating panel. A frame keeps ownership only
// while it keeps reporting; after OWNER_TTL_MS the floor is open again so a
// video that appears later (an iframe player after an SPA route change, say)
// can take the panel over. Previously the first frame that ever reported
// blocked every other frame until the tab itself was closed.
let activeOverlayOwner = null;
const OWNER_TTL_MS = 2500;

function send(msg) {
  chrome.runtime.sendNativeMessage(HOST, msg, () => {
    if (chrome.runtime.lastError) {
      console.warn('DM Ultra:', chrome.runtime.lastError.message);
    }
  });
}
// ---------------------------------------------------------------------------
// DM Ultra liveness. A download click is only taken over when the DM Ultra GUI
// is actually running; otherwise the page must be left alone so the browser
// downloads the file normally instead of losing it. The native host answers a
// lightweight "probe" with whether its main window exists. The result is cached
// and pushed to every page so the content script can decide synchronously.
// ---------------------------------------------------------------------------
let dmultraLoaded = false;
let dmultraLoadedAt = 0;
let probing = false;
const PROBE_FRESH_MS = 5000;

function broadcastDmultraState() {
  if (!chrome.tabs || !chrome.tabs.query) return;
  chrome.tabs.query({}, (tabs) => {
    for (const t of tabs) {
      chrome.tabs.sendMessage(t.id, { action: 'dmultraState', loaded: dmultraLoaded }, () => {
        void chrome.runtime.lastError;
      });
    }
  });
}

function probeDmultra(force) {
  if (probing) return;
  if (!chrome.runtime || typeof chrome.runtime.sendNativeMessage !== 'function') return;
  if (!force && Date.now() - dmultraLoadedAt < PROBE_FRESH_MS) return;
  probing = true;
  chrome.runtime.sendNativeMessage(HOST, { action: 'probe' }, (resp) => {
    probing = false;
    if (chrome.runtime.lastError) {
      // Native host unreachable: treat DM Ultra as not loaded so the browser
      // downloads normally instead of the click being swallowed.
      dmultraLoaded = false;
    } else {
      dmultraLoaded = !!(resp && resp.guiRunning);
    }
    dmultraLoadedAt = Date.now();
    broadcastDmultraState();
  });
}
chrome.runtime.onMessage.addListener((msg, sender) => {
  // Forward video overlay updates directly to the native host.
  if (msg && msg.action === 'videoOverlay') {
    const owner = {
      tabId: sender.tab ? sender.tab.id : -1,
      frameId: sender.frameId || 0,
      area: Math.max(0, Number(msg.w) || 0) * Math.max(0, Number(msg.h) || 0),
    };
    owner.at = Date.now();
    if (
      activeOverlayOwner &&
      activeOverlayOwner.tabId === owner.tabId &&
      activeOverlayOwner.frameId !== owner.frameId &&
      owner.area <= activeOverlayOwner.area &&
      owner.at - (activeOverlayOwner.at || 0) < OWNER_TTL_MS
    ) {
      return;
    }
    activeOverlayOwner = owner;
    send(msg);
    return;
  }
  if (msg && msg.action === 'videoOverlayHide') {
    const tabId = sender.tab ? sender.tab.id : -1;
    const frameId = sender.frameId || 0;
    if (
      activeOverlayOwner &&
      activeOverlayOwner.tabId === tabId &&
      activeOverlayOwner.frameId === frameId
    ) {
      activeOverlayOwner = null;
      send(msg);
    }
    return;
  }
  // Only forward to native host if this is a download request, NOT an
  // overlay/control message. Overlay messages have 'action' set.
  const isOverlayAction = msg && msg.action && (
    msg.action === 'videoOverlay' ||
    msg.action === 'videoOverlayHide' ||
    msg.action === 'parseManifest' ||
    msg.action === 'manifestParsed'
  );
  if (!isOverlayAction && msg && typeof msg.url === 'string' && msg.url) send(msg);
  if (!isOverlayAction && msg && Array.isArray(msg.urls) && msg.urls.length > 0) {
    send({ urls: msg.urls, referer: msg.referer || '' });
  }
});
function requestFromPage(action, tab) {
  if (tab && tab.id != null) {
    chrome.tabs.sendMessage(tab.id, { action }, () => {
      void chrome.runtime.lastError;
    });
  }
}
// ---------------------------------------------------------------------------
// Network-level video detection (IDM-style): intercept media URLs from
// network requests, not just DOM attributes. This catches videos that
// use MSE, blob: URLs, or lazy-loaded players.
// ---------------------------------------------------------------------------
const NET_MEDIA_RE = /\.(m3u8|mpd|mp4|webm|mkv|flv|mp3|m4a|mpg|mpeg|wav|ogg|aac)(\?|#|$)/i;
// Per-tab media bookkeeping. `best` drives the button label/URL, `notified`
// remembers every URL already handed to the content script (so a stream is
// never offered twice), and `manifests` re-sends the HLS/DASH playlists on a
// query so the quality list stays complete after a content-script reload.
const tabVideos = new Map(); // tabId -> {best, notified:Set, manifests:Map}
const MAX_NOTIFIED = 24;
const AUDIO_FORMATS = ['mp3', 'm4a', 'aac', 'wav', 'ogg', 'opus', 'flac'];
function videoPriority(fmt) {
  if (fmt === 'm3u8' || fmt === 'mp4') return 3;
  if (fmt === 'mpd' || fmt === 'webm' || fmt === 'mkv') return 2;
  if (AUDIO_FORMATS.indexOf(fmt) >= 0) return 1;
  return 1;
}
function noteVideo(tabId, url, format, prio, size) {
  if (tabId < 0 || prio < 1 || !url) return;
  let entry = tabVideos.get(tabId);
  if (!entry) {
    entry = { best: null, notified: new Set(), manifests: new Map() };
    tabVideos.set(tabId, entry);
  }
  const isManifest = format === 'm3u8' || format === 'mpd';
  const isAudio = AUDIO_FORMATS.indexOf(format) >= 0;
  const better = !entry.best || prio > entry.best.priority;
  if (better) entry.best = { url, format, priority: prio };
  if (isManifest) entry.manifests.set(url, format);
  // Offer a stream the first time it is seen when it is a new best, a
  // playlist (whose variants become the quality list) or an audio track.
  const shouldSend = !entry.notified.has(url) && (better || isManifest || isAudio);
  if (!shouldSend) return;
  if (entry.notified.size >= MAX_NOTIFIED) entry.notified.clear();
  entry.notified.add(url);
  const message = { action: 'videoUrlFound', url, format };
  if (Number(size) > 0) message.size = Number(size);
  chrome.tabs.sendMessage(tabId, message, () => {
    void chrome.runtime.lastError;
  });
}
chrome.webRequest.onBeforeRequest.addListener(
  (details) => {
    if (details.tabId < 0) return;
    const url = details.url || '';
    if (!/^https?:/i.test(url)) return;
    const m = url.match(NET_MEDIA_RE);
    if (!m) return;
    const format = m[1].toLowerCase();
    noteVideo(details.tabId, url, format, videoPriority(format));
  },
  { urls: ['<all_urls>'] },
  []
);
// ---------------------------------------------------------------------------
// Response content-type sniffing: many players (YouTube, MSE/`blob:` sources,
// DASH/HLS players) never expose a media file name in the URL, so a URL-extension
// match alone misses them. Reading the response `Content-Type` catches the real
// media request and hands its URL to the content script, which then shows the
// floating "Download this video" panel over the playing <video>.
// ---------------------------------------------------------------------------
function contentTypeOf(headers) {
  if (!Array.isArray(headers)) return '';
  for (const header of headers) {
    if (header && String(header.name).toLowerCase() === 'content-type') {
      return String(header.value || '');
    }
  }
  return '';
}
function contentLengthOf(headers) {
  if (!Array.isArray(headers)) return 0;
  for (const header of headers) {
    if (header && String(header.name).toLowerCase() === 'content-length') {
      const n = parseInt(String(header.value || ''), 10);
      if (Number.isFinite(n) && n > 0) return n;
    }
  }
  return 0;
}
function formatFromContentType(value) {
  const type = String(value || '').split(';')[0].trim().toLowerCase();
  switch (type) {
    case 'video/mp4': return 'mp4';
    case 'video/webm': return 'webm';
    case 'video/x-matroska': return 'mkv';
    case 'video/quicktime': return 'mov';
    case 'video/x-msvideo': return 'avi';
    case 'video/ogg':
    case 'application/ogg': return 'ogv';
    case 'application/vnd.apple.mpegurl':
    case 'application/x-mpegurl':
    case 'audio/mpegurl':
    case 'audio/x-mpegurl': return 'm3u8';
    case 'application/dash+xml': return 'mpd';
    case 'video/mp2t': return 'ts';
    // Audio tracks: IDM lists these as separate options so the audio of a
    // video can be saved on its own (decompile: "Save audio as separate file").
    case 'audio/mpeg': return 'mp3';
    case 'audio/mp4':
    case 'audio/x-m4a':
    case 'audio/m4a': return 'm4a';
    case 'audio/aac':
    case 'audio/aacp': return 'aac';
    case 'audio/wav':
    case 'audio/x-wav':
    case 'audio/wave': return 'wav';
    case 'audio/flac':
    case 'audio/x-flac': return 'flac';
    case 'audio/opus':
    case 'audio/ogg': return 'ogg';
    default: return '';
  }
}
// A manifest is worth more than a whole file, which is worth more than an
// individual segment. Segments (HLS `.ts`, DASH `.m4s`) are never offered.
function sniffPriority(format) {
  if (format === 'm3u8') return 5;
  if (format === 'mpd') return 4;
  if (format === 'mp4' || format === 'webm' || format === 'mkv' || format === 'mov') return 3;
  if (format === 'ts' || format === 'm4s') return 0;
  return 2;
}
if (chrome.webRequest.onResponseStarted &&
    chrome.webRequest.onResponseStarted.addListener) {
  chrome.webRequest.onResponseStarted.addListener(
    (details) => {
      if (details.tabId < 0) return;
      const url = details.url || '';
      if (!/^https?:/i.test(url)) return;
      const format = formatFromContentType(contentTypeOf(details.responseHeaders));
      if (!format) return;
      const prio = sniffPriority(format);
      if (prio <= 0) return;
      noteVideo(details.tabId, url, format, prio, contentLengthOf(details.responseHeaders));
    },
    { urls: ['<all_urls>'] },
    ['responseHeaders']
  );
}
// Clean up on tab close.
chrome.tabs.onRemoved.addListener((tabId) => {
  tabVideos.delete(tabId);
  if (activeOverlayOwner && activeOverlayOwner.tabId === tabId) {
    activeOverlayOwner = null;
    send({ action: 'videoOverlayHide' });
  }
});
// Handle "what videos do you know about" queries from the content script.
chrome.runtime.onMessage.addListener((msg, sender) => {
  if (msg && msg.action === 'queryVideos' && sender.tab && sender.tab.id != null) {
    const entry = tabVideos.get(sender.tab.id);
    if (!entry) return;
    const send = (url, format) => chrome.tabs.sendMessage(sender.tab.id, {
      action: 'videoUrlFound',
      url,
      format,
    }, () => { void chrome.runtime.lastError; });
    // Re-send the best stream plus every playlist so the content script can
    // rebuild the full quality list after it was reloaded.
    if (entry.best) send(entry.best.url, entry.best.format);
    for (const [url, format] of entry.manifests) {
      if (!entry.best || url !== entry.best.url) send(url, format);
    }
  }
});

// ---------------------------------------------------------------------------
// Manifest parsing (HLS / DASH) in the service worker. The background has
// <all_urls> host permissions, so its fetch reads cross-origin playlists that
// the page's CORS policy blocks for the content script - which is why the
// quality list used to collapse to the single manifest row (often just the
// preview clip that autoplayed). This mirrors Video DownloadHelper, which
// parses playlists in its background worker for the same reason.
// ---------------------------------------------------------------------------
const manifestParsing = new Set();

function parseAttributeList(text) {
  const attrs = {};
  const re = /([A-Za-z0-9-]+)=("[^"]*"|[^,]*)/g;
  let match;
  while ((match = re.exec(String(text || '')))) {
    attrs[match[1].toUpperCase()] = match[2].replace(/^"|"$/g, '').trim();
  }
  return attrs;
}

function manifestHumanBytes(bytes) {
  const n = Number(bytes);
  if (!Number.isFinite(n) || n <= 0) return '';
  if (n >= 1024 * 1024 * 1024) return `${(n / (1024 * 1024 * 1024)).toFixed(1)} GB`;
  if (n >= 1024 * 1024) return `${Math.round(n / (1024 * 1024))} MB`;
  if (n >= 1024) return `${Math.round(n / 1024)} KB`;
  return `${Math.round(n)} B`;
}

function manifestHumanRate(bitsPerSecond) {
  const n = Number(bitsPerSecond);
  if (!Number.isFinite(n) || n <= 0) return '';
  if (n >= 1e6) return `${(n / 1e6).toFixed(1)} Mbps`;
  if (n >= 1e3) return `${Math.round(n / 1e3)} kbps`;
  return `${Math.round(n)} bps`;
}

function manifestDuration(seconds) {
  const n = Number(seconds);
  if (!Number.isFinite(n) || n <= 0) return '';
  const total = Math.round(n);
  const h = Math.floor(total / 3600);
  const m = Math.floor((total % 3600) / 60);
  const s = total % 60;
  const pad = (v) => String(v).padStart(2, '0');
  return h > 0 ? `${h}:${pad(m)}:${pad(s)}` : `${m}:${pad(s)}`;
}

function manifestRowsFromHLS(text, baseUrl) {
  const lines = text.split(/\r?\n/);
  const variants = [];
  const audio = [];
  let duration = 0;
  let container = '';
  for (let i = 0; i < lines.length; i++) {
    const line = lines[i].trim();
    if (line.startsWith('#EXT-X-STREAM-INF')) {
      const attrs = parseAttributeList(line.slice(line.indexOf(':') + 1));
      let j = i + 1;
      while (j < lines.length && (!lines[j].trim() || lines[j].trim().startsWith('#'))) j++;
      const next = lines[j] && lines[j].trim();
      if (next && !next.startsWith('#')) {
        const res = /(\d{2,5})\s*x\s*(\d{2,5})/.exec(attrs.RESOLUTION || '');
        variants.push({
          url: new URL(next, baseUrl).href,
          width: res ? parseInt(res[1], 10) : 0,
          height: res ? parseInt(res[2], 10) : 0,
          bandwidth: parseInt(attrs.BANDWIDTH, 10) || 0,
        });
      }
    } else if (line.startsWith('#EXT-X-MEDIA')) {
      const attrs = parseAttributeList(line.slice(line.indexOf(':') + 1));
      if (String(attrs.TYPE || '').toUpperCase() === 'AUDIO' && attrs.URI) {
        audio.push({
          url: new URL(attrs.URI, baseUrl).href,
          name: attrs.NAME || attrs.LANGUAGE || 'Audio',
        });
      }
    } else if (line.startsWith('#EXT-X-MAP')) {
      container = 'mp4';
    } else if (line.startsWith('#EXTINF')) {
      const n = parseFloat(line.slice(8));
      if (Number.isFinite(n)) duration += n;
    }
  }
  const rows = [];
  for (const v of variants) {
    const estimated = v.bandwidth && duration ? Math.round((v.bandwidth * duration) / 8) : 0;
    const quality = v.height
      ? `${v.width}x${v.height}`
      : (v.bandwidth ? `${Math.round(v.bandwidth / 1000)} kbps` : 'auto');
    rows.push({
      url: v.url,
      format: 'm3u8',
      quality,
      detail: ['HLS', manifestHumanRate(v.bandwidth), manifestHumanBytes(estimated)]
        .filter(Boolean)
        .join(' · '),
      kind: 'video',
      height: v.height,
      bandwidth: v.bandwidth,
      size: estimated,
      container,
    });
  }
  if (variants.length === 0 && duration > 0) {
    // A media playlist (no variants) is itself the download.
    rows.push({
      url: baseUrl,
      format: 'm3u8',
      quality: '',
      detail: ['HLS', manifestDuration(duration)].filter(Boolean).join(' · '),
      kind: 'video',
      height: 0,
      bandwidth: 0,
      size: 0,
      container,
    });
  }
  for (const a of audio) {
    rows.push({
      url: a.url,
      format: 'm3u8',
      quality: a.name,
      detail: 'Audio',
      kind: 'audio',
      height: 0,
      bandwidth: 0,
      size: 0,
      container,
    });
  }
  return rows;
}

function manifestRowsFromDASH(text, baseUrl) {
  let bestWidth = 0;
  let bestHeight = 0;
  let bestBandwidth = 0;
  let duration = 0;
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
  const dur = /mediaPresentationDuration="([^"]+)"/i.exec(text);
  if (dur) {
    const p = /P(?:(\d+)D)?T(?:(\d+)H)?(?:(\d+)M)?(?:([\d.]+)S)?/i.exec(dur[1]);
    if (p) {
      duration = (parseInt(p[1] || '0', 10) * 86400)
        + (parseInt(p[2] || '0', 10) * 3600)
        + (parseInt(p[3] || '0', 10) * 60)
        + parseFloat(p[4] || '0');
    }
  }
  const estimated = bestBandwidth && duration ? Math.round((bestBandwidth * duration) / 8) : 0;
  return [{
    url: baseUrl,
    format: 'mpd',
    quality: bestHeight ? `${bestWidth}x${bestHeight}` : 'auto',
    detail: ['DASH', duration ? manifestDuration(duration) : '', manifestHumanBytes(estimated)]
      .filter(Boolean)
      .join(' · '),
    kind: 'video',
    height: bestHeight,
    bandwidth: bestBandwidth,
    size: estimated,
    container: 'mp4',
  }];
}

async function parseManifest(url, tabId) {
  if (manifestParsing.has(url)) return;
  manifestParsing.add(url);
  const reply = (ok, rows) => {
    chrome.tabs.sendMessage(tabId, { action: 'manifestParsed', url, ok, rows: rows || [] }, () => {
      void chrome.runtime.lastError;
    });
  };
  try {
    let text = '';
    // Cookies first (many CDNs gate playlists); a CORS-with-credentials
    // failure falls back to a cookieless request.
    for (const credentials of ['include', 'omit']) {
      try {
        const resp = await fetch(url, { credentials });
        text = await resp.text();
        if (text) break;
      } catch (e) { /* try the next mode */ }
    }
    if (!text) {
      reply(false, []);
      return;
    }
    if (text.includes('#EXTM3U')) {
      reply(true, manifestRowsFromHLS(text, url));
    } else if (text.includes('<Representation')) {
      reply(true, manifestRowsFromDASH(text, url));
    } else {
      reply(false, []);
    }
  } catch (e) {
    reply(false, []);
  } finally {
    manifestParsing.delete(url);
  }
}

chrome.runtime.onMessage.addListener((msg, sender) => {
  if (msg && msg.action === 'parseManifest' && msg.url && sender.tab && sender.tab.id >= 0) {
    parseManifest(msg.url, sender.tab.id);
  }
});
function ensureContextMenus() {
  chrome.contextMenus.removeAll(() => {
    if (chrome.runtime.lastError) {
      console.error('DM Ultra: could not refresh context menus:', chrome.runtime.lastError.message);
      return;
    }
    for (const menu of [
      {
        id: 'dmultra-link',
        title: 'Download with DM Ultra',
        contexts: ['link'],
      },
      {
        id: 'dmultra-grab',
        title: 'Grab download links from this page',
        contexts: ['page'],
      },
      {
        id: 'dmultra-video',
        title: 'Download videos from this page',
        contexts: ['page'],
      },
    ]) {
      chrome.contextMenus.create(menu, () => {
        if (chrome.runtime.lastError) {
          console.error('DM Ultra: could not create context menu:', chrome.runtime.lastError.message);
        }
      });
    }
  });
}
function onBrowserReady() {
  ensureContextMenus();
  probeDmultra(true);
}
chrome.runtime.onInstalled.addListener(onBrowserReady);
if (chrome.runtime.onStartup && chrome.runtime.onStartup.addListener) {
  chrome.runtime.onStartup.addListener(onBrowserReady);
}
chrome.contextMenus.onClicked.addListener((info, tab) => {
  if (info.menuItemId === 'dmultra-link' && info.linkUrl &&
      /^https?:/i.test(info.linkUrl)) {
    send({
      url: info.linkUrl,
      referer: (tab && tab.url) || '',
      filename: '',
    });
  }
  if (info.menuItemId === 'dmultra-grab') {
    requestFromPage('grabLinks', tab);
  }
  if (info.menuItemId === 'dmultra-video') {
    requestFromPage('grabVideos', tab);
  }
});

// A page asks whether DM Ultra is running (on load and periodically) so its
// click handler can decide whether to take a download over or let the browser
// download normally. Answer with the cached state; a stale cache triggers a
// fresh probe whose result is broadcast to every page.
chrome.runtime.onMessage.addListener((msg, sender) => {
  if (msg && msg.action === 'dmultraState?') {
    probeDmultra(false);
    if (sender.tab && sender.tab.id != null) {
      chrome.tabs.sendMessage(sender.tab.id, { action: 'dmultraState', loaded: dmultraLoaded }, () => {
        void chrome.runtime.lastError;
      });
    }
  }
});

// DM Ultra debug channel: forward content-script diagnostics to the native host.
chrome.runtime.onMessage.addListener((m) => {
  if (m && m.action === 'dmDebug') { send(m); }
});