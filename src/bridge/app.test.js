// 运行 node --test src/bridge/app.test.js。使用实际页面脚本，不需要浏览器、真实凭证或网络。
'use strict';

const assert = require('node:assert/strict');
const { readFileSync } = require('node:fs');
const { join } = require('node:path');
const { test } = require('node:test');
const vm = require('node:vm');
const source = readFileSync(join(__dirname, 'assets/app.js'), 'utf8');

function page(url, stored = '') {
  const elements = {};
  const sockets = [];
  const requests = [];
  const timers = new Map();
  let nextTimer = 0;
  const location = new URL(url);
  function element(id) {
    if (!elements[id]) {
      const classes = new Set();
      elements[id] = {
        value: '',
        textContent: '',
        classList: {
          add: (name) => classes.add(name),
          remove: (name) => classes.delete(name),
          contains: (name) => classes.has(name),
          toggle: (name, enabled) => enabled ? classes.add(name) : classes.delete(name),
        },
        addEventListener(event, callback) { this[event] = callback; },
      };
    }
    return elements[id];
  }
  class Socket {
    constructor(url) {
      this.url = url;
      this.frames = [];
      sockets.push(this);
    }
    close() { this.onclose?.(); }
    send(raw) { this.frames.push(JSON.parse(raw)); }
    receive(message) { this.onmessage?.({ data: JSON.stringify(message) }); }
  }
  vm.runInNewContext(source, {
    WebSocket: Socket, URL, URLSearchParams, location,
    history: { replaceState: (_, __, path) => { location.href = new URL(path, location).href; } },
    document: { readyState: 'complete', getElementById: element },
    window: element('window'),
    localStorage: {
      getItem: () => stored,
      setItem: (_, value) => { stored = value; },
      removeItem: () => { stored = ''; },
    },
    fetch: async (url, options) => {
      requests.push({ url, method: options.method, body: JSON.parse(options.body) });
      return { ok: true, json: async () => ({ token: 'device-token' }) };
    },
    setInterval: () => 1,
    clearInterval() {},
    setTimeout(callback) { timers.set(++nextTimer, callback); return nextTimer; },
    clearTimeout(id) { timers.delete(id); },
  });
  return {
    elements, sockets, requests, location,
    token: () => stored,
    tick() {
      for (const [id, callback] of [...timers]) {
        timers.delete(id);
        callback();
      }
    },
  };
}

test('一次性凭证使用片段及 POST，长期凭证只出现在 hello 帧', async () => {
  const p = page('https://localhost/join#token=one-time');
  assert.equal(p.location.href, 'https://localhost/');
  assert.equal(p.elements['join-token'].value, 'one-time');
  p.elements['join-form'].submit({ preventDefault() {} });
  await new Promise(setImmediate);
  assert.deepEqual(p.requests, [{ url: 'api/join', method: 'POST', body: { token: 'one-time', name: '手机' } }]);
  assert.equal(p.token(), 'device-token');
  const ws = p.sockets[0];
  assert.equal(ws.url, 'wss://localhost/ws');
  ws.onopen();
  assert.deepEqual(ws.frames, [{ type: 'hello', token: 'device-token' }]);
});

test('手动粘贴带片段的加入链接也能提取凭证', async () => {
  const p = page('https://localhost/');
  p.elements['join-token'].value = 'https://localhost/join#token=manual';
  p.elements['join-form'].submit({ preventDefault() {} });
  await new Promise(setImmediate);
  assert.equal(p.requests[0].body.token, 'manual');
});

test('断线、重连、清空与撤销均清屏，服务重启后序号可复用', () => {
  const p = page('https://localhost/', 'stored-token');
  const text = p.elements['clip-text'];
  const origin = p.elements['clip-origin'];
  const copy = p.elements['copy-button'];
  const first = p.sockets[0];
  first.onopen();
  first.receive({ type: 'welcome' });
  first.receive({ type: 'clip', text: '旧文字', id: 'c_1' });
  assert.equal(text.textContent, '旧文字');
  first.close();
  assert.equal(text.textContent, '');
  assert.equal(copy.disabled, true);
  p.tick();
  const second = p.sockets[1];
  second.onopen();
  second.receive({ type: 'welcome' });
  second.receive({ type: 'clip', text: '新文字', id: 'c_1', origin: 'phone' });
  assert.equal(text.textContent, '新文字');
  assert.equal(origin.textContent, '来自手机');
  assert.equal(copy.disabled, false);
  second.receive({ type: 'clear' });
  assert.equal(text.textContent, '');
  assert.equal(origin.textContent, '');
  assert.equal(copy.disabled, true);
  second.receive({ type: 'clip', text: '第三条', id: 'c_2' });
  assert.equal(text.textContent, '第三条');
  assert.equal(origin.textContent, '来自电脑');
  second.receive({ type: 'error', message: 'revoked' });
  assert.equal(text.textContent, '');
  assert.equal(copy.disabled, true);
  assert.equal(p.token(), '');
  p.tick();
  assert.equal(p.sockets.length, 2);
});
