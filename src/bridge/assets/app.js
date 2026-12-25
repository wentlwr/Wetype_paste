(() => {
  'use strict';

  const TOKEN_KEY = 'wetype_phone_token';
  const MAX_TEXT_BYTES = 2 * 1024 * 1024;
  const RECONNECT_BASE_MS = 1000;
  const RECONNECT_MAX_MS = 10000;
  const SEND_TIMEOUT_MS = 15000;
  const PING_INTERVAL_MS = 25000;

  const STATUS_LABELS = {
    idle: '未加入',
    connecting: '连接中…',
    online: '已连接',
    reconnecting: '重连中…',
  };

  const els = {};
  const state = {
    longToken: '',
    phoneId: '',
    pcName: '',
    ws: null,
    status: 'idle',
    reconnectAttempt: 0,
    reconnectTimer: 0,
    pingTimer: 0,
    sendClearTimer: 0,
    copyResetTimer: 0,
    manuallyClosed: false,
    joining: false,
    pendingSend: null,
    msgCounter: 0,
    latestClip: '',
    lastClipId: '',
  };

  // ── 小工具 ──────────────────────────────────────────────

  function readStoredToken() {
    try {
      return localStorage.getItem(TOKEN_KEY) || '';
    } catch (error) {
      return '';
    }
  }

  function storeToken(token) {
    try {
      localStorage.setItem(TOKEN_KEY, token);
    } catch (error) {
      // 无痕模式或存储被禁用：本次会话仍然可用
    }
  }

  function forgetToken() {
    try {
      localStorage.removeItem(TOKEN_KEY);
    } catch (error) {
      // 忽略
    }
  }

  function extractToken(input) {
    const raw = String(input || '').trim();
    if (!raw) return '';
    if (raw.includes('://')) {
      try {
        const url = new URL(raw);
        const token = new URLSearchParams(url.hash.slice(1)).get('token');
        return token ? token.trim() : '';
      } catch (error) {
        // 不像合法 URL，继续按令牌/片段解析
      }
    }
    const match = raw.match(/[#&]token=([^&#\s]+)/);
    if (match) {
      try {
        return decodeURIComponent(match[1]).trim();
      } catch (error) {
        return match[1].trim();
      }
    }
    if (/\s/.test(raw)) return '';
    return raw;
  }

  function formatTime(ts) {
    const date = new Date(ts);
    if (Number.isNaN(date.getTime())) return '';
    const now = new Date();
    const hh = String(date.getHours()).padStart(2, '0');
    const mm = String(date.getMinutes()).padStart(2, '0');
    const ss = String(date.getSeconds()).padStart(2, '0');
    const sameDay =
      date.getFullYear() === now.getFullYear() &&
      date.getMonth() === now.getMonth() &&
      date.getDate() === now.getDate();
    if (sameDay) return `${hh}:${mm}:${ss}`;
    return `${date.getMonth() + 1}月${date.getDate()}日 ${hh}:${mm}`;
  }

  // ── 状态与界面切换 ──────────────────────────────────────

  function setStatus(kind) {
    state.status = kind;
    els.statusBadge.className = `badge badge-${kind}`;
    els.statusText.textContent = STATUS_LABELS[kind] || STATUS_LABELS.idle;
    updateSendButton();
  }

  function updateSendButton() {
    const online = state.status === 'online';
    const printable = els.sendText.value.length > 0;
    els.sendButton.disabled = !(online && !state.pendingSend && printable);
  }

  function showJoinError(message) {
    els.joinError.textContent = message || '';
    els.joinError.classList.toggle('hidden', !message);
  }

  function setJoinBusy(busy) {
    els.joinButton.disabled = busy;
    els.joinButton.textContent = busy ? '正在加入…' : '加入这台电脑';
  }

  function resetClipView() {
    if (state.copyResetTimer) {
      clearTimeout(state.copyResetTimer);
      state.copyResetTimer = 0;
    }
    state.latestClip = '';
    state.lastClipId = '';
    els.clipText.textContent = '';
    els.clipText.classList.add('hidden');
    els.clipEmpty.classList.remove('hidden');
    els.clipOrigin.textContent = '';
    els.clipOrigin.classList.add('hidden');
    els.clipTime.textContent = '';
    els.copyButton.disabled = true;
    els.copyButton.textContent = '复制';
  }

  function showJoin(message) {
    closeSocket();
    if (state.pendingSend) {
      clearTimeout(state.pendingSend.timer);
      state.pendingSend = null;
    }
    els.mainPanel.classList.add('hidden');
    els.joinPanel.classList.remove('hidden');
    showJoinError(message || '');
    setStatus('idle');
    updateSendButton();
  }

  function showMain() {
    els.joinPanel.classList.add('hidden');
    els.mainPanel.classList.remove('hidden');
    els.pcName.textContent = state.pcName || '电脑';
    updateSendButton();
  }

  // ── 发送状态提示 ────────────────────────────────────────

  function clearSendStatus() {
    if (state.sendClearTimer) {
      clearTimeout(state.sendClearTimer);
      state.sendClearTimer = 0;
    }
    els.sendStatus.textContent = '';
    els.sendStatus.className = 'send-status';
  }

  function setSendStatus(text, kind) {
    clearSendStatus();
    els.sendStatus.textContent = text || '';
    els.sendStatus.className = 'send-status' + (kind ? ` ${kind}` : '');
    if (text && kind === 'ok') {
      state.sendClearTimer = setTimeout(() => {
        state.sendClearTimer = 0;
        els.sendStatus.textContent = '';
        els.sendStatus.className = 'send-status';
      }, 4000);
    }
  }

  function failPendingSend(message) {
    const pending = state.pendingSend;
    if (!pending) return;
    clearTimeout(pending.timer);
    state.pendingSend = null;
    clearSendStatus();
    setSendStatus(message, 'error');
    updateSendButton();
  }

  // ── 加入流程 ────────────────────────────────────────────

  function joinErrorMessage(status, code) {
    const messages = {
      invalid_token:
        '加入链接无效或已被使用。请在电脑上重新执行 wetype-paste phone，再扫描新的二维码。',
      token_expired:
        '加入链接已过期（有效期 5 分钟）。请在电脑上重新执行 wetype-paste phone 刷新。',
      too_many_phones:
        '这台电脑绑定的手机已达上限（32 台）。请先在电脑上吊销不用的手机，再重新生成加入链接。',
    };
    if (code && messages[code]) return messages[code];
    if (status === 401) return messages.invalid_token;
    if (status === 410) return messages.token_expired;
    if (status === 409) return messages.too_many_phones;
    if (status === 400) return '请求格式有误，请重新扫描电脑上的二维码。';
    return '加入失败，请稍后重试。';
  }

  async function joinWithToken(token, name) {
    state.joining = true;
    setJoinBusy(true);
    showJoinError('');
    try {
      const response = await fetch('api/join', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ token, name }),
      });
      let payload = null;
      try {
        payload = await response.json();
      } catch (error) {
        payload = null;
      }
      if (!response.ok || !payload || typeof payload.token !== 'string' || !payload.token) {
        const code = payload && typeof payload.error === 'string' ? payload.error : '';
        showJoinError(joinErrorMessage(response.status, code));
        return;
      }
      state.longToken = payload.token;
      state.phoneId = typeof payload.phone_id === 'string' ? payload.phone_id : '';
      state.pcName =
        typeof payload.pc_name === 'string' && payload.pc_name ? payload.pc_name : '电脑';
      storeToken(state.longToken);
      els.joinToken.value = '';
      els.joinName.value = '';
      resetClipView();
      clearSendStatus();
      state.reconnectAttempt = 0;
      showMain();
      openSocket();
    } catch (error) {
      showJoinError('无法连接电脑：请确认手机与电脑在同一个局域网，且电脑上的手机桥接正在运行。');
    } finally {
      state.joining = false;
      setJoinBusy(false);
    }
  }

  function submitJoinForm() {
    if (state.joining) return;
    const token = extractToken(els.joinToken.value);
    if (!token) {
      showJoinError('请输入电脑上显示的一次性加入链接或令牌。');
      return;
    }
    const name = els.joinName.value.trim() || '手机';
    joinWithToken(token, name);
  }

  // ── WebSocket 连接 ──────────────────────────────────────

  function stopPing() {
    if (state.pingTimer) {
      clearInterval(state.pingTimer);
      state.pingTimer = 0;
    }
  }

  function startPing(ws) {
    stopPing();
    state.pingTimer = setInterval(() => {
      if (state.ws === ws && ws.readyState === WebSocket.OPEN) {
        try {
          ws.send(JSON.stringify({ type: 'ping' }));
        } catch (error) {
          // 连接已经不可用，等待 onclose 触发重连
        }
      }
    }, PING_INTERVAL_MS);
  }

  function closeSocket() {
    if (state.reconnectTimer) {
      clearTimeout(state.reconnectTimer);
      state.reconnectTimer = 0;
    }
    stopPing();
    const ws = state.ws;
    state.ws = null;
    if (ws) {
      ws.onopen = null;
      ws.onmessage = null;
      ws.onclose = null;
      ws.onerror = null;
      try {
        ws.close();
      } catch (error) {
        // 忽略
      }
    }
  }

  function scheduleReconnect() {
    if (state.manuallyClosed || !state.longToken) return;
    state.reconnectAttempt += 1;
    const delay = Math.min(
      RECONNECT_BASE_MS * Math.pow(2, state.reconnectAttempt - 1),
      RECONNECT_MAX_MS
    );
    setStatus('reconnecting');
    if (state.reconnectTimer) clearTimeout(state.reconnectTimer);
    state.reconnectTimer = setTimeout(() => {
      state.reconnectTimer = 0;
      if (state.manuallyClosed || !state.longToken) return;
      openSocket();
    }, delay);
  }

  function openSocket() {
    closeSocket();
    if (!state.longToken) return;
    state.manuallyClosed = false;
    const scheme = location.protocol === 'https:' ? 'wss:' : 'ws:';
    const url = `${scheme}//${location.host}/ws`;
    let ws;
    try {
      ws = new WebSocket(url);
    } catch (error) {
      scheduleReconnect();
      return;
    }
    state.ws = ws;
    setStatus(state.reconnectAttempt > 0 ? 'reconnecting' : 'connecting');

    ws.onopen = () => {
      if (state.ws !== ws) return;
      try {
        ws.send(JSON.stringify({ type: 'hello', token: state.longToken }));
      } catch (error) {
        ws.close();
        return;
      }
      startPing(ws);
    };
    ws.onmessage = (event) => {
      if (state.ws !== ws) return;
      handleServerMessage(typeof event.data === 'string' ? event.data : '');
    };
    ws.onclose = () => {
      if (state.ws !== ws) return;
      state.ws = null;
      stopPing();
      failPendingSend('与电脑的连接已断开，本次发送未确认。');
      resetClipView();
      if (!state.manuallyClosed && state.longToken) {
        scheduleReconnect();
      }
    };
    ws.onerror = () => {
      // onclose 会随后触发并负责重连
    };
  }

  function handleAuthFailure() {
    state.longToken = '';
    state.phoneId = '';
    els.sendText.value = '';
    forgetToken();
    resetClipView();
    showJoin(
      '本机保存的加入凭证已失效（可能已在电脑上被吊销）。请重新扫描电脑上的二维码，或粘贴新的加入链接。'
    );
  }

  // ── 服务端消息 ──────────────────────────────────────────

  function handleServerMessage(data) {
    if (!data) return;
    let msg;
    try {
      msg = JSON.parse(data);
    } catch (error) {
      return;
    }
    if (!msg || typeof msg !== 'object') return;

    switch (msg.type) {
      case 'welcome': {
        // 重连后的服务可能已重启，剪贴板序号也会重新计数。
        resetClipView();
        state.phoneId = typeof msg.phone_id === 'string' ? msg.phone_id : '';
        state.pcName =
          typeof msg.pc_name === 'string' && msg.pc_name ? msg.pc_name : '电脑';
        state.reconnectAttempt = 0;
        els.pcName.textContent = state.pcName;
        setStatus('online');
        break;
      }
      case 'clear':
        resetClipView();
        break;
      case 'clip': {
        if (state.status !== 'online' || typeof msg.text !== 'string') return;
        if (!msg.text) return resetClipView();
        showClip(
          msg.text,
          typeof msg.id === 'string' ? msg.id : '',
          msg.origin === 'phone' ? 'phone' : 'pc',
          Number(msg.ts) || Date.now()
        );
        break;
      }
      case 'ack': {
        handleAck(msg);
        break;
      }
      case 'error': {
        handleServerError(typeof msg.message === 'string' ? msg.message : '');
        break;
      }
      case 'pong':
      default:
        break;
    }
  }

  function handleServerError(message) {
    if (message === 'unauthorized' || message === 'revoked') {
      handleAuthFailure();
      return;
    }
    if (state.pendingSend) {
      failPendingSend(message || '发送失败');
    } else {
      clearSendStatus();
      setSendStatus(message ? `服务提示：${message}` : '服务提示：操作失败', 'error');
    }
  }

  function handleAck(msg) {
    const pending = state.pendingSend;
    const id = typeof msg.id === 'string' ? msg.id : '';
    if (!pending || pending.id !== id) return;
    clearTimeout(pending.timer);
    state.pendingSend = null;
    if (msg.ok === true) {
      if (els.sendText.value === pending.text) {
        els.sendText.value = '';
      }
      setSendStatus('已发送到电脑', 'ok');
    } else {
      const reason =
        typeof msg.error === 'string' && msg.error ? msg.error : '写入电脑剪贴板失败';
      clearSendStatus();
      setSendStatus(reason, 'error');
    }
    updateSendButton();
  }

  function sendText() {
    if (state.pendingSend) return;
    if (state.status !== 'online' || !state.ws || state.ws.readyState !== WebSocket.OPEN) {
      clearSendStatus();
      setSendStatus('尚未连接电脑，请等待重连完成后再发送。', 'error');
      return;
    }
    const text = els.sendText.value;
    if (!text) {
      clearSendStatus();
      setSendStatus('请输入要发送的文本。', 'error');
      return;
    }
    const bytes = new TextEncoder().encode(text).length;
    if (bytes > MAX_TEXT_BYTES) {
      clearSendStatus();
      setSendStatus('文本超过 2 MiB 上限，无法发送。', 'error');
      return;
    }
    state.msgCounter += 1;
    const id = `m_${Date.now().toString(36)}_${state.msgCounter}`;
    try {
      state.ws.send(JSON.stringify({ type: 'send', id, text }));
    } catch (error) {
      clearSendStatus();
      setSendStatus('发送失败，请检查与电脑的连接。', 'error');
      return;
    }
    const timer = setTimeout(() => {
      if (state.pendingSend && state.pendingSend.id === id) {
        state.pendingSend = null;
        clearSendStatus();
        setSendStatus('电脑未确认收到，请重试。', 'error');
        updateSendButton();
      }
    }, SEND_TIMEOUT_MS);
    state.pendingSend = { id, text, timer };
    setSendStatus('正在发送…', 'pending');
    updateSendButton();
  }

  // ── 剪贴板展示与复制 ────────────────────────────────────

  function showClip(text, id, origin, ts) {
    if (id && id === state.lastClipId) return;
    state.lastClipId = id;
    state.latestClip = text;
    els.clipText.textContent = text;
    els.clipText.classList.remove('hidden');
    els.clipEmpty.classList.add('hidden');
    els.clipOrigin.textContent = origin === 'phone' ? '来自手机' : '来自电脑';
    els.clipOrigin.classList.remove('hidden');
    els.clipTime.textContent = formatTime(ts);
    els.copyButton.disabled = false;
    els.copyButton.textContent = '复制';
    if (state.copyResetTimer) {
      clearTimeout(state.copyResetTimer);
      state.copyResetTimer = 0;
    }
    const panel = els.clipPanel;
    panel.classList.remove('flash');
    void panel.offsetWidth;
    panel.classList.add('flash');
  }

  function fallbackCopyTextarea(text) {
    const helper = document.createElement('textarea');
    helper.value = text;
    helper.setAttribute('readonly', '');
    helper.setAttribute('aria-hidden', 'true');
    helper.style.position = 'fixed';
    helper.style.top = '0';
    helper.style.left = '-9999px';
    helper.style.opacity = '0';
    helper.style.fontSize = '16px';
    document.body.appendChild(helper);
    helper.focus();
    helper.select();
    helper.setSelectionRange(0, helper.value.length);
    let copied = false;
    try {
      copied = document.execCommand('copy');
    } catch (error) {
      copied = false;
    }
    document.body.removeChild(helper);
    return copied;
  }

  function flashCopyButton(label) {
    els.copyButton.textContent = label;
    if (state.copyResetTimer) {
      clearTimeout(state.copyResetTimer);
      state.copyResetTimer = 0;
    }
    state.copyResetTimer = setTimeout(() => {
      state.copyResetTimer = 0;
      els.copyButton.textContent = '复制';
    }, 1600);
  }

  async function copyLatestClip() {
    const text = state.latestClip;
    if (!text) return;
    let copied = false;
    if (navigator.clipboard && typeof navigator.clipboard.writeText === 'function') {
      try {
        await navigator.clipboard.writeText(text);
        copied = true;
      } catch (error) {
        copied = false;
      }
    }
    if (state.latestClip !== text) return;
    if (!copied) copied = fallbackCopyTextarea(text);
    flashCopyButton(copied ? '已复制' : '复制失败');
  }

  // ── 退出本机 ────────────────────────────────────────────

  function leaveDevice() {
    const confirmed = window.confirm(
      '退出后需要重新扫描电脑上的二维码或输入新的加入链接才能再次连接。确定退出本机吗？'
    );
    if (!confirmed) return;
    state.manuallyClosed = true;
    state.longToken = '';
    state.phoneId = '';
    state.pcName = '';
    state.pendingSend = null;
    forgetToken();
    els.sendText.value = '';
    els.joinToken.value = '';
    clearSendStatus();
    resetClipView();
    showJoin('');
  }

  // ── 初始化 ──────────────────────────────────────────────

  function bindEvents() {
    els.joinForm.addEventListener('submit', (event) => {
      event.preventDefault();
      submitJoinForm();
    });
    els.sendButton.addEventListener('click', sendText);
    els.sendText.addEventListener('input', () => {
      updateSendButton();
      if (
        !state.pendingSend &&
        (els.sendStatus.classList.contains('ok') ||
          els.sendStatus.classList.contains('error'))
      ) {
        clearSendStatus();
      }
    });
    els.sendText.addEventListener('keydown', (event) => {
      if ((event.ctrlKey || event.metaKey) && event.key === 'Enter') {
        event.preventDefault();
        sendText();
      }
    });
    els.copyButton.addEventListener('click', copyLatestClip);
    els.leaveButton.addEventListener('click', leaveDevice);

    window.addEventListener('pagehide', () => {
      state.manuallyClosed = true;
      resetClipView();
      closeSocket();
    });
    window.addEventListener('pageshow', (event) => {
      if (event.persisted && state.longToken && !state.ws) {
        state.manuallyClosed = false;
        openSocket();
      }
    });
  }

  function init() {
    els.statusBadge = document.getElementById('status-badge');
    els.statusText = document.getElementById('status-text');
    els.joinPanel = document.getElementById('join-panel');
    els.joinForm = document.getElementById('join-form');
    els.joinToken = document.getElementById('join-token');
    els.joinName = document.getElementById('join-name');
    els.joinError = document.getElementById('join-error');
    els.joinButton = document.getElementById('join-button');
    els.mainPanel = document.getElementById('main-panel');
    els.pcName = document.getElementById('pc-name');
    els.leaveButton = document.getElementById('leave-button');
    els.clipPanel = document.getElementById('clip-panel');
    els.clipEmpty = document.getElementById('clip-empty');
    els.clipText = document.getElementById('clip-text');
    els.clipOrigin = document.getElementById('clip-origin');
    els.clipTime = document.getElementById('clip-time');
    els.copyButton = document.getElementById('copy-button');
    els.sendText = document.getElementById('send-text');
    els.sendStatus = document.getElementById('send-status');
    els.sendButton = document.getElementById('send-button');

    bindEvents();

    const params = new URLSearchParams(location.hash.slice(1));
    const urlToken = params.get('token');
    const stored = readStoredToken();

    if (urlToken) {
      // URL 片段不会随 HTTP 请求发送。尽早从浏览器历史中移除凭证。
      try {
        history.replaceState(null, '', '/');
      } catch (error) {
        // 忽略
      }
      els.joinPanel.classList.remove('hidden');
      els.mainPanel.classList.add('hidden');
      els.joinToken.value = urlToken;
      els.joinName.value = '';
      showJoinError('');
      setStatus('idle');
      updateSendButton();
      return;
    }

    if (location.pathname === '/join') {
      try {
        history.replaceState(null, '', '/');
      } catch (error) {
        // 忽略
      }
    }

    if (stored) {
      state.longToken = stored;
      showMain();
      openSocket();
      return;
    }

    els.joinPanel.classList.remove('hidden');
    els.mainPanel.classList.add('hidden');
    setStatus('idle');
  }

  if (document.readyState === 'loading') {
    document.addEventListener('DOMContentLoaded', init);
  } else {
    init();
  }
})();
