const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const test = require('node:test');
const vm = require('node:vm');

const source = fs.readFileSync(path.join(__dirname, 'background.js'), 'utf8');

test('parses an HLS master playlist in the service worker and replies with variant rows', async () => {
  const messageListeners = [];
  const pageMessages = [];
  const fetchCalls = [];
  const manifestText = [
    '#EXTM3U',
    '#EXT-X-MEDIA:TYPE=AUDIO,NAME="English",LANGUAGE="en",URI="audio/en.m3u8"',
    '#EXT-X-STREAM-INF:BANDWIDTH=5000000,RESOLUTION=1920x1080,CODECS="avc1.640028,mp4a.40.2"',
    'v1080/index.m3u8',
    '#EXT-X-STREAM-INF:BANDWIDTH=2500000,RESOLUTION=1280x720',
    'v720/index.m3u8',
  ].join('\n');
  const chrome = {
    runtime: {
      lastError: null,
      onMessage: {
        addListener(listener) {
          messageListeners.push(listener);
        },
      },
      onInstalled: { addListener() {} },
      sendNativeMessage(_host, _message, callback) { callback(); },
    },
    contextMenus: {
      onClicked: { addListener() {} },
      removeAll(callback) { callback(); },
      create(_menu, callback) { callback(); },
    },
    tabs: {
      sendMessage(_tabId, message) { pageMessages.push(message); },
      onRemoved: { addListener() {} },
    },
    webRequest: {
      onBeforeRequest: { addListener() {} },
      onResponseStarted: { addListener() {} },
    },
  };

  vm.runInNewContext(source, {
    chrome,
    console,
    Map,
    Set,
    URL,
    fetch: async (url, init) => {
      fetchCalls.push({ url, credentials: init && init.credentials });
      return { text: async () => manifestText };
    },
  });

  assert.equal(messageListeners.length >= 2, true, 'manifest listener is registered');
  for (const listener of messageListeners) {
    listener(
      { action: 'parseManifest', url: 'https://cdn.test/master.m3u8' },
      { tab: { id: 3 } }
    );
  }
  for (let i = 0; i < 5; i++) {
    await new Promise((resolve) => setImmediate(resolve));
  }

  const reply = pageMessages.find((m) => m.action === 'manifestParsed');
  assert.ok(reply, 'the parsed rows are sent back to the tab');
  assert.equal(reply.ok, true);
  assert.equal(reply.url, 'https://cdn.test/master.m3u8');
  assert.equal(reply.rows.length, 3, 'two video variants plus one audio track');
  assert.equal(reply.rows[0].url, 'https://cdn.test/v1080/index.m3u8');
  assert.equal(reply.rows[0].height, 1080);
  assert.match(reply.rows[0].detail, /5\.0 Mbps/);
  assert.equal(reply.rows[2].kind, 'audio');
  assert.equal(reply.rows[2].url, 'https://cdn.test/audio/en.m3u8');
  assert.equal(fetchCalls[0].credentials, 'include', 'cookies are offered first');
});

test('recreates context menus cleanly on every extension install, startup, or update', () => {
  const listeners = {};
  const menus = new Map();
  let clearCount = 0;
  const runtime = {
    lastError: null,
    onMessage: { addListener() {} },
    onInstalled: {
      addListener(listener) {
        listeners.installed = listener;
      },
    },
    onStartup: {
      addListener(listener) {
        listeners.startup = listener;
      },
    },
  };
  const contextMenus = {
    onClicked: { addListener() {} },
    removeAll(callback) {
      clearCount += 1;
      menus.clear();
      callback();
    },
    create(menu, callback) {
      if (menus.has(menu.id)) {
        runtime.lastError = { message: `duplicate menu id: ${menu.id}` };
      } else {
        menus.set(menu.id, menu);
      }
      callback();
      runtime.lastError = null;
    },
  };
  const chrome = {
    runtime,
    contextMenus,
    tabs: {
      sendMessage() {},
      onRemoved: { addListener() {} },
    },
    webRequest: {
      onBeforeRequest: { addListener() {} },
    },
  };

  vm.runInNewContext(source, { chrome, console, Map, Set });
  listeners.installed();
  listeners.startup();

  assert.equal(clearCount, 2);
  assert.deepEqual([...menus.keys()], [
    'dmultra-link',
    'dmultra-grab',
    'dmultra-video',
  ]);
});

test('only the active video frame can hide the overlay', () => {
  const messageListeners = [];
  const nativeMessages = [];
  const runtime = {
    lastError: null,
    onMessage: {
      addListener(listener) {
        messageListeners.push(listener);
      },
    },
    onInstalled: { addListener() {} },
    sendNativeMessage(_host, message, callback) {
      nativeMessages.push(message);
      callback();
    },
  };
  const chrome = {
    runtime,
    contextMenus: {
      onClicked: { addListener() {} },
      removeAll(callback) { callback(); },
      create(_menu, callback) { callback(); },
    },
    tabs: {
      sendMessage() {},
      onRemoved: { addListener() {} },
    },
    webRequest: {
      onBeforeRequest: { addListener() {} },
    },
  };

  vm.runInNewContext(source, { chrome, console, Map, Set });
  messageListeners[0](
    { action: 'videoOverlay', url: 'https://video.test/main.mp4', w: 800, h: 450 },
    { tab: { id: 1 }, frameId: 2 }
  );
  messageListeners[0](
    { action: 'videoOverlayHide' },
    { tab: { id: 1 }, frameId: 0 }
  );
  messageListeners[0](
    { action: 'videoOverlayHide' },
    { tab: { id: 1 }, frameId: 2 }
  );

  assert.deepEqual(nativeMessages.map(({ action }) => action), [
    'videoOverlay',
    'videoOverlayHide',
  ]);
});

test('detects extensionless media from the response content-type and skips segments', () => {
  let responseListener;
  const pageMessages = [];
  const chrome = {
    runtime: {
      lastError: null,
      onMessage: { addListener() {} },
      onInstalled: { addListener() {} },
      sendNativeMessage(_host, _message, callback) { callback(); },
    },
    contextMenus: {
      onClicked: { addListener() {} },
      removeAll(callback) { callback(); },
      create(_menu, callback) { callback(); },
    },
    tabs: {
      sendMessage(_tabId, message) { pageMessages.push(message); },
      onRemoved: { addListener() {} },
    },
    webRequest: {
      onBeforeRequest: { addListener() {} },
      onResponseStarted: {
        addListener(listener) { responseListener = listener; },
      },
    },
  };

  vm.runInNewContext(source, { chrome, console, Map, Set });
  assert.equal(typeof responseListener, 'function', 'response sniffer is registered');

  // YouTube/DASH: the URL has no media extension, only the content type says video.
  responseListener({
    tabId: 7,
    url: 'https://rr1.googlevideo.com/videoplayback?itag=137',
    responseHeaders: [{ name: 'Content-Type', value: 'video/mp4; charset=utf-8' }],
  });
  assert.equal(pageMessages.length, 1);
  assert.equal(pageMessages[0].action, 'videoUrlFound');
  assert.equal(pageMessages[0].url, 'https://rr1.googlevideo.com/videoplayback?itag=137');
  assert.equal(pageMessages[0].format, 'mp4');

  // A single HLS segment must not be offered as the video.
  responseListener({
    tabId: 8,
    url: 'https://cdn.test/stream/seg-0042.ts',
    responseHeaders: [{ name: 'content-type', value: 'video/mp2t' }],
  });
  assert.equal(pageMessages.length, 1);
});

test('offers every playlist for a tab so all HLS variants are discovered', () => {
  let requestListener;
  const pageMessages = [];
  const chrome = {
    runtime: {
      lastError: null,
      onMessage: { addListener() {} },
      onInstalled: { addListener() {} },
      sendNativeMessage(_host, _message, callback) { callback(); },
    },
    contextMenus: {
      onClicked: { addListener() {} },
      removeAll(callback) { callback(); },
      create(_menu, callback) { callback(); },
    },
    tabs: {
      sendMessage(_tabId, message) { pageMessages.push(message); },
      onRemoved: { addListener() {} },
    },
    webRequest: {
      onBeforeRequest: { addListener(listener) { requestListener = listener; } },
      onResponseStarted: { addListener() {} },
    },
  };

  vm.runInNewContext(source, { chrome, console, Map, Set });
  assert.equal(typeof requestListener, 'function', 'request sniffer is registered');

  // A player usually requests a variant playlist first and the master playlist
  // (same priority) second. Both must reach the content script, otherwise the
  // quality list only ever shows that single variant. This was the "the
  // dropdown is missing options" bug.
  requestListener({ tabId: 3, url: 'https://cdn.test/chunklist.m3u8' });
  requestListener({ tabId: 3, url: 'https://cdn.test/master.m3u8' });
  requestListener({ tabId: 3, url: 'https://cdn.test/chunklist.m3u8' });

  const urls = Array.from(pageMessages, (m) => m.url);
  assert.deepEqual(urls, [
    'https://cdn.test/chunklist.m3u8',
    'https://cdn.test/master.m3u8',
  ]);
});

test('reports whether DM Ultra is running so pages can fall back to browser downloads', () => {
  const messageListeners = [];
  const pageMessages = [];
  let guiRunning = true;
  const chrome = {
    runtime: {
      lastError: null,
      onMessage: { addListener(listener) { messageListeners.push(listener); } },
      onInstalled: { addListener() {} },
      sendNativeMessage(_host, message, callback) {
        assert.equal(message.action, 'probe', 'the liveness ping is a probe');
        callback({ ok: true, guiRunning });
      },
    },
    contextMenus: {
      onClicked: { addListener() {} },
      removeAll(callback) { callback(); },
      create(_menu, callback) { callback(); },
    },
    tabs: {
      sendMessage(_tabId, message) { pageMessages.push(message); },
      query(_info, callback) { callback([{ id: 5 }]); },
      onRemoved: { addListener() {} },
    },
    webRequest: {
      onBeforeRequest: { addListener() {} },
      onResponseStarted: { addListener() {} },
    },
  };

  vm.runInNewContext(source, { chrome, console, Map, Set });
  // A page asks for the liveness state; the background probes the native host
  // and answers with whether the DM Ultra GUI window exists.
  for (const listener of messageListeners) {
    listener({ action: 'dmultraState?' }, { tab: { id: 5 } });
  }
  const state = pageMessages.find((m) => m.action === 'dmultraState');
  assert.ok(state, 'the page is told DM Ultra is loaded');
  assert.equal(state.loaded, true);
});
