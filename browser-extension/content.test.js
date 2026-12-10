const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const test = require('node:test');
const vm = require('node:vm');

const source = fs.readFileSync(path.join(__dirname, 'content.js'), 'utf8');

function createClickHarness({ documentElement = {}, videos = [], dmultraLoaded = false } = {}) {
  let clickHandler;
  const sent = [];
  const fetchCalls = [];
  const intervals = [];
  const documentHandlers = new Map();
  const runtimeListeners = [];
  let observedRoot;
  const fetch = async (url) => {
    fetchCalls.push(url);
    return { text: async () => '' };
  };
  const document = {
    addEventListener(type, handler) {
      if (type === 'click') clickHandler = handler;
      const handlers = documentHandlers.get(type) || [];
      handlers.push(handler);
      documentHandlers.set(type, handlers);
    },
    documentElement,
    visibilityState: 'visible',
    readyState: 'complete',
    title: 'Example video',
    hasFocus: () => true,
    querySelectorAll: (selector) => (
      selector === 'video' || selector === 'video, object, embed' ? videos : []
    ),
  };
  class MutationObserver {
    observe(root) {
      if (!root) throw new TypeError('MutationObserver root is not a Node');
      observedRoot = root;
    }
  };
  const window = {
    addEventListener() {},
    fetch,
    innerWidth: 1200,
    innerHeight: 800,
    screenX: 0,
    screenY: 0,
    outerWidth: 1200,
    outerHeight: 850,
    parent: null,
  };
  window.parent = window;
  const context = {
    document,
    location: { href: 'https://page.test/' },
    window,
    chrome: {
      runtime: {
        sendMessage: (message) => {
          // The content script's dmDebug channel fires at load time (and from
          // every overlay refresh), and it pings for DM Ultra liveness on load
          // and every 10 s. Tests assert on the overlay/parse protocol, so those
          // housekeeping pings are not recorded here.
          if (message && message.action !== 'dmDebug' && message.action !== 'dmultraState?') {
            sent.push(message);
          }
        },
        onMessage: { addListener(listener) { runtimeListeners.push(listener); } },
      },
    },
    MutationObserver,
    URL,
    setTimeout: () => 1,
    setInterval: (callback, delay) => {
      intervals.push({ callback, delay });
      return intervals.length;
    },
    requestAnimationFrame() {},
    fetch,
    XMLHttpRequest: function () {},
    console,
  };
  Object.defineProperty(context, 'fetch', {
    configurable: true,
    get: () => window.fetch,
    set: (value) => { window.fetch = value; },
  });
  context.XMLHttpRequest.prototype.open = function () {};
  vm.runInNewContext(source, context);

  // Push a DM Ultra liveness state into the content script (as the background
  // would). Every runtime listener receives it; only the liveness listener acts.
  function setDmultraLoaded(loaded) {
    for (const listener of runtimeListeners) {
      listener({ action: 'dmultraState', loaded });
    }
  }
  if (dmultraLoaded) setDmultraLoaded(true);

  return {
    sent,
    fetchCalls,
    intervals,
    window,
    document,
    context,
    documentHandlers,
    setDmultraLoaded,
    get observedRoot() { return observedRoot; },
    click({ anchor, target = anchor, path = [anchor, document], ...modifiers }) {
      let prevented = false;
      clickHandler({
        button: 0,
        target,
        composedPath: () => path,
        altKey: false,
        ctrlKey: false,
        metaKey: false,
        shiftKey: false,
        ...modifiers,
        preventDefault() {
          prevented = true;
        },
        stopPropagation() {},
      });
      return prevented;
    },
  };
}

function anchor(href, download = '', hasDownload = false) {
  return {
    localName: 'a',
    href,
    getAttribute: (name) => (name === 'download' ? download : 'href'),
    hasAttribute: (name) => name === 'download' && hasDownload,
  };
}

test('intercepts encoded file links inside composed event paths', () => {
  const harness = createClickHarness({ dmultraLoaded: true });
  const link = anchor('https://host.test/files/archive%2Ezip?token=abc');
  const host = { nodeType: 1 };
  assert.equal(harness.click({ anchor: link, target: host, path: [link, host] }), true);
  assert.equal(harness.sent[0].url, link.href);
});

test('intercepts file links whose name is in the query string', () => {
  const harness = createClickHarness({ dmultraLoaded: true });
  const link = anchor('https://host.test/get?id=42&filename=archive.zip');
  assert.equal(harness.click({ anchor: link }), true);
  assert.equal(harness.sent[0].url, link.href);
});

test('leaves ordinary web navigation alone', () => {
  const harness = createClickHarness();
  const link = anchor('https://host.test/about');
  assert.equal(harness.click({ anchor: link }), false);
  assert.equal(harness.sent.length, 0);
});

test('lets the browser download normally when DM Ultra is not running', () => {
  // dmultraLoaded defaults to false: the GUI is not up, so a download-link click
  // must NOT be intercepted - the browser handles the download itself.
  const harness = createClickHarness();
  const link = anchor('https://host.test/files/archive.zip');
  assert.equal(harness.click({ anchor: link }), false, 'the click is not prevented');
  assert.equal(harness.sent.length, 0, 'nothing is handed to DM Ultra');
});

test('takes a download over once DM Ultra starts running', () => {
  const harness = createClickHarness();
  const link = anchor('https://host.test/files/archive.zip');
  assert.equal(harness.click({ anchor: link }), false, 'not intercepted while DM Ultra is down');
  harness.setDmultraLoaded(true);
  assert.equal(harness.click({ anchor: link }), true, 'intercepted once DM Ultra is up');
  assert.equal(harness.sent[0].url, link.href);
});

test('hands manifest URLs to the service worker instead of fetching them locally', async () => {
  const harness = createClickHarness();
  // The player itself fetches the playlist twice (the fetch hook sees both).
  await harness.window.fetch('https://host.test/video.m3u8');
  await harness.window.fetch('https://host.test/video.m3u8');
  await new Promise((resolve) => setImmediate(resolve));
  // Exactly one parseManifest request - the parser never refetches the
  // playlist from the page context.
  const requests = harness.sent.filter((m) => m.action === 'parseManifest');
  assert.deepEqual(
    Array.from(requests, (m) => m.url),
    ['https://host.test/video.m3u8']
  );
  assert.deepEqual(harness.fetchCalls, [
    'https://host.test/video.m3u8',
    'https://host.test/video.m3u8',
  ]);
});

test('waits for documentElement before observing early-injected frames', () => {
  const harness = createClickHarness({ documentElement: null });
  assert.equal(harness.observedRoot, undefined);
  harness.document.documentElement = {};
  for (const handler of harness.documentHandlers.get('DOMContentLoaded') || []) {
    handler();
  }
  assert.equal(harness.observedRoot, harness.document.documentElement);
});

test('labels the detected stream with the playing video resolution', () => {
  const video = {
    paused: false,
    ended: false,
    readyState: 2,
    videoWidth: 1920,
    videoHeight: 1080,
    currentSrc: 'https://host.test/movie.mp4',
    getBoundingClientRect: () => ({
      left: 20,
      top: 30,
      right: 820,
      bottom: 480,
    }),
  };
  const harness = createClickHarness({ videos: [video] });
  harness.context.addVideo(video.currentSrc, 'mp4', '');

  assert.equal(harness.sent[0].qualities[0].label, 'MP4 - 1920x1080');
});

test('refreshes the native overlay before its stale heartbeat timeout', () => {
  const video = {
    paused: false,
    ended: false,
    readyState: 2,
    videoWidth: 1280,
    videoHeight: 720,
    currentSrc: 'https://host.test/movie.mp4',
    getBoundingClientRect: () => ({
      left: 20,
      top: 30,
      right: 820,
      bottom: 480,
    }),
  };
  const harness = createClickHarness({ videos: [video] });
  harness.context.addVideo(video.currentSrc, 'mp4', '');
  const heartbeat = harness.intervals.find(({ delay }) => delay === 2000);

  assert.ok(heartbeat, 'overlay heartbeat interval is registered');
  heartbeat.callback();
  assert.equal(
    harness.sent.filter(({ action }) => action === 'videoOverlay').length,
    2
  );
});

test('expands an HLS master playlist into variants and audio tracks', async () => {
  const video = {
    paused: false,
    ended: false,
    readyState: 2,
    videoWidth: 1920,
    videoHeight: 1080,
    currentSrc: 'https://host.test/player.mp4',
    getBoundingClientRect: () => ({
      left: 0,
      top: 0,
      right: 640,
      bottom: 360,
    }),
  };
  const harness = createClickHarness({ videos: [video] });
  harness.window.fetch = async (url) => {
    if (url.endsWith('master.m3u8')) {
      return {
        text: async () => [
          '#EXTM3U',
          '#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID="aac",NAME="English",LANGUAGE="en",URI="audio/en.m3u8"',
          '#EXT-X-STREAM-INF:BANDWIDTH=5000000,RESOLUTION=1920x1080,CODECS="avc1.640028,mp4a.40.2"',
          'v1080/index.m3u8',
          '#EXT-X-STREAM-INF:BANDWIDTH=2500000,RESOLUTION=1280x720',
          'v720/index.m3u8',
          '#EXT-X-STREAM-INF:BANDWIDTH=800000,RESOLUTION=640x360',
          'v360/index.m3u8',
        ].join('\n'),
      };
    }
    return { text: async () => '' };
  };
  await harness.context.parseHLS('https://host.test/master.m3u8');
  const heartbeat = harness.intervals.find(({ delay }) => delay === 2000);
  heartbeat.callback();

  const overlay = harness.sent
    .filter(({ action }) => action === 'videoOverlay')
    .pop();
  const rows = Array.from(overlay.qualities, (q) => ({
    label: q.label,
    detail: q.detail,
    kind: q.kind,
    height: q.height,
    url: q.url,
  }));
  assert.equal(rows.length, 4, 'three video variants plus one audio track');
  assert.equal(rows[0].label, 'M3U8 - 1920x1080', 'best variant is first');
  assert.equal(rows[0].height, 1080);
  assert.match(rows[0].detail, /HLS/, 'rows carry the stream kind');
  assert.match(rows[0].detail, /5\.0 Mbps/, 'rows carry the bitrate');
  assert.equal(rows[0].url, 'https://host.test/v1080/index.m3u8');
  assert.equal(rows[3].kind, 'audio');
  assert.equal(rows[3].url, 'https://host.test/audio/en.m3u8');
});

test('applies manifest rows parsed by the service worker', () => {
  const video = {
    paused: false,
    ended: false,
    readyState: 2,
    videoWidth: 1920,
    videoHeight: 1080,
    currentSrc: 'https://host.test/player.mp4',
    getBoundingClientRect: () => ({
      left: 0,
      top: 0,
      right: 640,
      bottom: 360,
    }),
  };
  const harness = createClickHarness({ videos: [video] });
  harness.context.applyManifestRows('https://host.test/master.m3u8', [
    {
      url: 'https://host.test/v1080/index.m3u8',
      format: 'm3u8',
      quality: '1920x1080',
      detail: 'HLS · 5.0 Mbps · 84 MB',
      kind: 'video',
      height: 1080,
      bandwidth: 5000000,
      size: 0,
      container: '',
    },
    {
      url: 'https://host.test/audio/en.m3u8',
      format: 'm3u8',
      quality: 'English',
      detail: 'Audio',
      kind: 'audio',
      height: 0,
      bandwidth: 0,
      size: 0,
      container: '',
    },
  ]);
  const heartbeat = harness.intervals.find(({ delay }) => delay === 2000);
  heartbeat.callback();

  const overlay = harness.sent
    .filter(({ action }) => action === 'videoOverlay')
    .pop();
  const rows = Array.from(overlay.qualities, (q) => ({
    label: q.label,
    detail: q.detail,
    kind: q.kind,
  }));
  assert.deepEqual(rows, [
    { label: 'M3U8 - 1920x1080', detail: 'HLS · 5.0 Mbps · 84 MB', kind: 'video' },
    { label: 'M3U8 - English', detail: 'Audio', kind: 'audio' },
  ]);
});

test('asks the service worker to parse a manifest once per URL', () => {
  const harness = createClickHarness();
  harness.context.requestManifest('https://host.test/master.m3u8');
  harness.context.requestManifest('https://host.test/master.m3u8');

  const requests = harness.sent.filter((m) => m.action === 'parseManifest');
  assert.deepEqual(
    Array.from(requests, (m) => m.url),
    ['https://host.test/master.m3u8'],
    'duplicate manifest requests are suppressed'
  );
});

test('sends page metadata and survives a missing canvas preview', () => {
  const video = {
    paused: false,
    ended: false,
    readyState: 2,
    duration: 754,
    videoWidth: 1280,
    videoHeight: 720,
    currentSrc: 'https://host.test/movie.mp4',
    getBoundingClientRect: () => ({
      left: 20,
      top: 30,
      right: 820,
      bottom: 480,
    }),
  };
  const harness = createClickHarness({ videos: [video] });
  harness.context.addVideo(video.currentSrc, 'mp4', '');
  const heartbeat = harness.intervals.find(({ delay }) => delay === 2000);
  heartbeat.callback();

  const overlay = harness.sent
    .filter(({ action }) => action === 'videoOverlay')
    .pop();
  assert.equal(overlay.site, 'page.test');
  assert.equal(overlay.referer, 'https://page.test/', 'referer is the page URL');
  assert.equal(overlay.duration, '12:34', 'playing duration is reported');
  assert.equal(overlay.poster, '', 'no preview when the canvas API is absent');
});

test('lists every detected stream with the best quality first', () => {
  const video = {
    paused: false,
    ended: false,
    readyState: 2,
    videoWidth: 1920,
    videoHeight: 1080,
    currentSrc: 'https://host.test/player.mp4',
    getBoundingClientRect: () => ({
      left: 0,
      top: 0,
      right: 640,
      bottom: 360,
    }),
  };
  const harness = createClickHarness({ videos: [video] });
  // A typical HLS player exposes several variants plus a separate audio track;
  // IDM's dropdown lists all of them, not just the single "best" one.
  harness.context.addVideo('https://host.test/720.m3u8', 'm3u8', '1280x720');
  harness.context.addVideo('https://host.test/1080.m3u8', 'm3u8', '1920x1080');
  harness.context.addVideo('https://host.test/audio.m4a', 'm4a', 'Audio');
  // The per-scan throttle batches the first two addVideo calls; the 2 s
  // heartbeat flushes the full list.
  const heartbeat = harness.intervals.find(({ delay }) => delay === 2000);
  heartbeat.callback();

  const overlay = harness.sent
    .filter(({ action }) => action === 'videoOverlay')
    .pop();
  const labels = Array.from(overlay.qualities, (q) => q.label);
  assert.equal(labels.length, 3, 'all detected streams are offered');
  assert.deepEqual(labels.slice(0, 2), ['M3U8 - 1920x1080', 'M3U8 - 1280x720']);
  assert.ok(labels.includes('M4A - Audio'), 'the audio track is offered too');
});

test('uses mozInnerScreenX/Y in Firefox and Waterfox including cross-origin iframes', () => {
  const video = {
    paused: false,
    ended: false,
    readyState: 2,
    videoWidth: 1280,
    videoHeight: 720,
    currentSrc: 'https://host.test/embed.mp4',
    getBoundingClientRect: () => ({
      left: 50,
      top: 40,
      right: 850,
      bottom: 490,
    }),
  };
  const harness = createClickHarness({ videos: [video] });
  // Simulate a cross-origin iframe in Firefox/Waterfox where accessing
  // window.parent throws, and a sidebar shifted the frame viewport.
  Object.defineProperty(harness.window, 'parent', {
    get() {
      throw new Error('Permission denied to access property "frameElement"');
    },
  });
  harness.window.mozInnerScreenX = 320;
  harness.window.mozInnerScreenY = 140;
  harness.context.addVideo(video.currentSrc, 'mp4', '');

  const overlay = harness.sent
    .filter(({ action }) => action === 'videoOverlay')
    .pop();
  assert.ok(overlay, 'overlay update is sent from a cross-origin Gecko frame');
  assert.equal(overlay.x, 370);
  assert.equal(overlay.y, 180);
  assert.equal(overlay.w, 800);
  assert.equal(overlay.h, 450);
});
