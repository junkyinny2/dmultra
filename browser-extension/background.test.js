const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const test = require('node:test');
const vm = require('node:vm');

const source = fs.readFileSync(path.join(__dirname, 'background.js'), 'utf8');

test('recreates context menus cleanly on every extension install or update', () => {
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
  listeners.installed();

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
