// Atlas Voice Stream Deck plugin.
// Plain Node.js with no dependencies: it speaks the Stream Deck WebSocket
// protocol directly, and talks to Atlas Voice over its local HTTP API.
'use strict';

const net = require('net');
const http = require('http');
const crypto = require('crypto');

const API_PORT = 47830;
const POLL_MS = 350;

const FIELD_BY_ACTION = {
  'com.atlas.voice.mute': 'muted',
  'com.atlas.voice.monitor': 'monitor',
  'com.atlas.voice.stream': 'stream',
  'com.atlas.voice.voice': 'voice',
};
const EFFECT_ACTION = 'com.atlas.voice.effect';
// Stream Deck+ dials
const VOLUME_DIAL = 'com.atlas.voice.volume';
const VOICE_DIAL = 'com.atlas.voice.voicedial';
const GAIN_MIN = -60;
const GAIN_MAX = 12;
const FIELD_LABEL = { muted: 'MUTE', monitor: 'MONITOR', stream: 'STREAM', voice: 'VOICE' };

// ---------- command line ----------
const args = {};
for (let i = 2; i < process.argv.length - 1; i++) {
  const a = process.argv[i];
  if (/^[-‑]/.test(a)) args[a.replace(/^[-‑]+/, '')] = process.argv[i + 1];
}

// ---------- minimal WebSocket client (RFC 6455, text frames) ----------
function connectWebSocket(port, onOpen, onMessage) {
  const key = crypto.randomBytes(16).toString('base64');
  const sock = net.connect(port, '127.0.0.1', () => {
    sock.write(
      `GET / HTTP/1.1\r\nHost: 127.0.0.1:${port}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n` +
        `Sec-WebSocket-Key: ${key}\r\nSec-WebSocket-Version: 13\r\n\r\n`
    );
  });
  let buf = Buffer.alloc(0);
  let open = false;
  let parts = [];

  function sendFrame(payload, opcode) {
    const len = payload.length;
    let header;
    if (len < 126) {
      header = Buffer.alloc(2);
      header[1] = 0x80 | len;
    } else if (len < 65536) {
      header = Buffer.alloc(4);
      header[1] = 0x80 | 126;
      header.writeUInt16BE(len, 2);
    } else {
      header = Buffer.alloc(10);
      header[1] = 0x80 | 127;
      header.writeBigUInt64BE(BigInt(len), 2);
    }
    header[0] = 0x80 | opcode;
    const mask = crypto.randomBytes(4);
    const body = Buffer.alloc(len);
    for (let i = 0; i < len; i++) body[i] = payload[i] ^ mask[i & 3];
    sock.write(Buffer.concat([header, mask, body]));
  }

  sock.on('data', (chunk) => {
    buf = Buffer.concat([buf, chunk]);
    if (!open) {
      const end = buf.indexOf('\r\n\r\n');
      if (end < 0) return;
      const head = buf.subarray(0, end).toString();
      if (!/^HTTP\/1\.1 101/.test(head)) {
        console.error('Stream Deck handshake failed:', head.split('\r\n')[0]);
        sock.destroy();
        return;
      }
      buf = buf.subarray(end + 4);
      open = true;
      onOpen();
    }
    while (buf.length >= 2) {
      const fin = buf[0] & 0x80;
      const opcode = buf[0] & 0x0f;
      const masked = buf[1] & 0x80;
      let len = buf[1] & 0x7f;
      let off = 2;
      if (len === 126) {
        if (buf.length < 4) return;
        len = buf.readUInt16BE(2);
        off = 4;
      } else if (len === 127) {
        if (buf.length < 10) return;
        len = Number(buf.readBigUInt64BE(2));
        off = 10;
      }
      let mask = null;
      if (masked) {
        if (buf.length < off + 4) return;
        mask = buf.subarray(off, off + 4);
        off += 4;
      }
      if (buf.length < off + len) return;
      const payload = Buffer.from(buf.subarray(off, off + len));
      buf = buf.subarray(off + len);
      if (mask) for (let i = 0; i < payload.length; i++) payload[i] ^= mask[i & 3];

      if (opcode === 0x8) {
        sock.end();
        return;
      } else if (opcode === 0x9) {
        sendFrame(payload, 0xa); // pong
      } else if (opcode === 0x1 || opcode === 0x0) {
        parts.push(payload);
        if (fin) {
          const text = Buffer.concat(parts).toString('utf8');
          parts = [];
          onMessage(text);
        }
      }
    }
  });
  // Stream Deck closed the connection: it wants us gone.
  sock.on('close', () => process.exit(0));
  sock.on('error', (e) => {
    console.error('Stream Deck socket error:', e.message);
    process.exit(1);
  });

  return { send: (obj) => sendFrame(Buffer.from(JSON.stringify(obj), 'utf8'), 0x1) };
}

// ---------- Atlas Voice API ----------
function api(path) {
  return new Promise((resolve) => {
    const req = http.get(
      { host: '127.0.0.1', port: API_PORT, path, headers: { 'X-Atlas-Voice': '1' }, timeout: 1000 },
      (res) => {
        let data = '';
        res.on('data', (c) => (data += c));
        res.on('end', () => {
          try {
            resolve(JSON.parse(data));
          } catch {
            resolve(null);
          }
        });
      }
    );
    req.on('error', () => resolve(null));
    req.on('timeout', () => {
      req.destroy();
      resolve(null);
    });
  });
}

// ---------- key images ----------
function esc(s) {
  return String(s).replace(/[&<>"]/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' }[c]));
}

function keySvg({ bg, top, big, ring, ringOn }) {
  const ringEl =
    ring !== undefined
      ? `<circle cx="72" cy="74" r="20" fill="${ringOn ? ring : 'none'}" stroke="${ringOn ? ring : '#7a7a7a'}" stroke-width="6"/>`
      : '';
  const bigEl = big
    ? `<text x="72" y="84" font-family="Segoe UI, Arial, sans-serif" font-size="${big.length > 7 ? 22 : 28}" font-weight="700" fill="#fff" text-anchor="middle">${esc(big)}</text>`
    : '';
  const svg =
    `<svg xmlns="http://www.w3.org/2000/svg" width="144" height="144" viewBox="0 0 144 144">` +
    `<rect width="144" height="144" rx="20" fill="${bg}"/>` +
    `<text x="72" y="36" font-family="Segoe UI, Arial, sans-serif" font-size="20" font-weight="700" fill="#ffffffcc" text-anchor="middle" letter-spacing="1">${esc(top)}</text>` +
    ringEl +
    bigEl +
    `</svg>`;
  return 'data:image/svg+xml;base64,' + Buffer.from(svg).toString('base64');
}

const ACCENT = { muted: '#ff5a5a', monitor: '#4fb3ff', stream: '#b77bff', voice: '#5ad27a' };

// ---------- plugin state ----------
const contexts = new Map(); // context -> { action, settings, sig }
let state = null; // last /api/state response (null = Atlas Voice not running)
let sd = null;

function send(obj) {
  if (sd) sd.send(obj);
}

function mics(st, target) {
  if (!st) return [];
  return st.channels.filter((c) => c.is_mic && (!target || target === 'all' || c.key === target));
}

function defaultChannelKey(st) {
  if (!st || !st.channels.length) return null;
  const mic = st.channels.find((c) => c.is_mic);
  return (mic || st.channels[0]).key;
}

// ---------- dials ----------
// Bar position for a gain: the top 30 dB get most of the travel, like a fader.
function gainToPercent(db) {
  if (db <= GAIN_MIN) return 0;
  const x = db >= -30 ? 25 + ((db + 30) / (GAIN_MAX + 30)) * 75 : ((db - GAIN_MIN) / (-30 - GAIN_MIN)) * 25;
  return Math.round(Math.max(0, Math.min(100, x)));
}

function fmtDb(db) {
  if (db <= GAIN_MIN) return '-inf dB';
  return (db > 0 ? '+' : '') + db.toFixed(1) + ' dB';
}

function renderDial(context, c) {
  const s = c.settings || {};
  let fb;
  if (!state) {
    fb = { title: c.action === VOLUME_DIAL ? 'Volume' : 'Voice FX', value: 'offline', indicator: { value: 0, bar_fill_c: '#555555' } };
  } else if (c.action === VOLUME_DIAL) {
    const ch = state.channels.find((x) => x.key === s.key);
    if (!ch) {
      fb = { title: 'Volume', value: s.key ? 'not found' : 'pick channel', indicator: { value: 0, bar_fill_c: '#555555' } };
    } else {
      fb = {
        title: ch.name,
        value: ch.muted ? 'MUTED' : fmtDb(ch.gain_db),
        indicator: { value: gainToPercent(ch.gain_db), bar_fill_c: ch.muted ? '#ff5a5a' : '#4fb3ff' },
      };
    }
  } else {
    const targets = mics(state, s.target);
    if (!targets.length) {
      fb = { title: 'Voice FX', value: 'no mic', indicator: { value: 0, bar_fill_c: '#555555' } };
    } else {
      const m = targets[0];
      if (m.effect !== 'Clean') c.lastEffect = m.effect;
      const pct = Math.round((m.effect_mix ?? 1) * 100);
      fb = {
        title: c.pressed ? 'Amount' : 'Voice FX',
        value: c.pressed ? `${m.effect} ${pct}%` : m.effect,
        indicator: { value: m.effect === 'Clean' ? 0 : pct, bar_fill_c: '#b77bff' },
      };
    }
  }
  const sig = JSON.stringify(fb);
  if (sig === c.sig) return;
  c.sig = sig;
  send({ event: 'setFeedback', context, payload: fb });
}

function findChannel(key) {
  return state && state.channels.find((x) => x.key === key);
}

// Turning fast sends many events. Add them up and send one request at a time,
// updating the display straight away so it feels instant.
function queueTicks(context, ticks, pressed) {
  const c = contexts.get(context);
  if (!c || !state) return;
  const s = c.settings || {};
  const mode = c.action === VOLUME_DIAL ? (pressed ? 'fine' : 'gain') : pressed ? 'amount' : 'effect';
  if (pressed) c.turnedWhilePressed = true;

  if (mode === 'gain' || mode === 'fine') {
    const ch = findChannel(s.key);
    if (!ch) return send({ event: 'showAlert', context });
    const step = mode === 'fine' ? 0.25 : Number(s.step) || 1;
    // Turning up from -inf jumps to -40 dB so you don't need 20 clicks to hear anything.
    let next = ch.gain_db <= GAIN_MIN && ticks > 0 ? -40 : ch.gain_db + ticks * step;
    next = Math.max(GAIN_MIN, Math.min(GAIN_MAX, Math.round(next * 100) / 100));
    ch.gain_db = next;
    c.pending = { path: `/api/gain?key=${encodeURIComponent(s.key)}&set=${next}` };
  } else if (mode === 'amount') {
    const targets = mics(state, s.target);
    if (!targets.length) return send({ event: 'showAlert', context });
    const next = Math.max(0, Math.min(1, Math.round(((targets[0].effect_mix ?? 1) + ticks * 0.05) * 100) / 100));
    targets.forEach((m) => (m.effect_mix = next));
    c.pending = { path: `/api/amount?key=${encodeURIComponent(s.target || 'all')}&set=${next}` };
  } else {
    const targets = mics(state, s.target);
    if (!targets.length) return send({ event: 'showAlert', context });
    const list = state.effects;
    const i = Math.max(0, list.indexOf(targets[0].effect));
    const next = list[(((i + ticks) % list.length) + list.length) % list.length];
    targets.forEach((m) => (m.effect = next));
    c.pending = { path: `/api/effect?name=${encodeURIComponent(next)}&key=${encodeURIComponent(s.target || 'all')}` };
  }
  renderDial(context, c);
  flush(context);
}

// Sends the latest wanted value. Values are absolute, so only the newest matters.
async function flush(context) {
  const c = contexts.get(context);
  if (!c || c.busy || !c.pending) return;
  c.busy = true;
  while (c.pending) {
    const { path } = c.pending;
    c.pending = null;
    const r = await api(path);
    if (!r || !r.ok) send({ event: 'showAlert', context });
  }
  c.busy = false;
  c.lastSent = Date.now();
}

async function dialPush(context) {
  const c = contexts.get(context);
  if (!c || !state) return;
  const s = c.settings || {};
  let r;
  if (c.action === VOLUME_DIAL) {
    if (!s.key) return send({ event: 'showAlert', context });
    const ch = findChannel(s.key);
    if (ch) ch.muted = !ch.muted;
    renderDial(context, c);
    r = await api(`/api/channel?key=${encodeURIComponent(s.key)}&field=muted&op=toggle`);
  } else {
    const targets = mics(state, s.target);
    if (!targets.length) return send({ event: 'showAlert', context });
    const name = targets[0].effect === 'Clean' ? c.lastEffect || 'Robot' : 'Clean';
    targets.forEach((m) => (m.effect = name));
    renderDial(context, c);
    r = await api(`/api/effect?name=${encodeURIComponent(name)}&key=${encodeURIComponent(s.target || 'all')}`);
  }
  if (!r || !r.ok) send({ event: 'showAlert', context });
  c.lastSent = Date.now();
}

async function dialLongTouch(context) {
  const c = contexts.get(context);
  if (!c || !state) return;
  const s = c.settings || {};
  let r;
  if (c.action === VOLUME_DIAL) {
    if (!s.key) return send({ event: 'showAlert', context });
    const ch = findChannel(s.key);
    if (ch) ch.gain_db = 0;
    renderDial(context, c);
    r = await api(`/api/gain?key=${encodeURIComponent(s.key)}&set=0`);
  } else {
    mics(state, s.target).forEach((m) => (m.effect_mix = 1));
    renderDial(context, c);
    r = await api(`/api/amount?key=${encodeURIComponent(s.target || 'all')}&set=1`);
  }
  if (!r || !r.ok) send({ event: 'showAlert', context });
  c.lastSent = Date.now();
}

function render(context) {
  const c = contexts.get(context);
  if (!c) return;
  if (c.action === VOLUME_DIAL || c.action === VOICE_DIAL) return renderDial(context, c);
  const s = c.settings || {};
  let keyState = 0;
  let title = '';
  let image;

  if (!state) {
    image = keySvg({ bg: '#2b2b2b', top: 'ATLAS', big: 'offline' });
    title = '';
  } else if (c.action === EFFECT_ACTION) {
    const effect = s.effect || 'Robot';
    const targets = mics(state, s.target);
    const active = targets.length > 0 && targets.some((m) => m.effect === effect);
    keyState = active ? 1 : 0;
    image = keySvg({ bg: active ? '#5a2d91' : '#262033', top: active ? 'ACTIVE' : 'EFFECT', big: effect });
    title = targets.length ? '' : 'no mic';
  } else {
    const field = FIELD_BY_ACTION[c.action];
    const ch = state.channels.find((x) => x.key === s.key);
    if (!ch) {
      image = keySvg({ bg: '#2b2b2b', top: FIELD_LABEL[field], ring: '#777', ringOn: false });
      title = s.key ? 'not found' : 'pick channel';
    } else {
      const on = !!ch[field];
      keyState = on ? 1 : 0;
      if (field === 'muted') {
        image = keySvg({ bg: on ? '#7a1f1f' : '#1f3324', top: on ? 'MUTED' : 'LIVE', ring: ACCENT.muted, ringOn: on });
      } else {
        image = keySvg({ bg: on ? '#1d2f45' : '#262626', top: FIELD_LABEL[field], ring: ACCENT[field], ringOn: on });
      }
      title = ch.name;
    }
  }

  const sig = keyState + '|' + title + '|' + image.length + image.slice(-60);
  if (sig === c.sig) return;
  c.sig = sig;
  send({ event: 'setState', context, payload: { state: keyState } });
  send({ event: 'setImage', context, payload: { image, target: 0 } });
  send({ event: 'setTitle', context, payload: { title, target: 0 } });
}

function renderAll() {
  for (const ctx of contexts.keys()) render(ctx);
}

async function poll() {
  if (contexts.size === 0) return;
  const st = await api('/api/state');
  // While a dial is mid-turn, a poll could briefly show an older value. Skip it.
  const now = Date.now();
  for (const c of contexts.values()) if (c.busy || now - (c.lastSent || 0) < 250) return;
  state = st;
  // Give new keys a sensible default channel once we know what exists.
  for (const [context, c] of contexts) {
    if ((FIELD_BY_ACTION[c.action] || c.action === VOLUME_DIAL) && !(c.settings && c.settings.key)) {
      const key = defaultChannelKey(state);
      if (key) {
        c.settings = { ...(c.settings || {}), key };
        send({ event: 'setSettings', context, payload: c.settings });
      }
    }
  }
  renderAll();
}

function channelListPayload() {
  return {
    type: 'channels',
    online: !!state,
    connected: state ? state.connected : false,
    channels: state ? state.channels.map((c) => ({ key: c.key, name: c.name, pc: c.pc, is_mic: c.is_mic })) : [],
    effects: state ? state.effects : ['Clean', 'Deep', 'Chipmunk', 'Robot', 'Radio', 'Demon', 'Alien', 'Echo', 'Cave'],
  };
}

async function onKeyDown(context) {
  const c = contexts.get(context);
  if (!c) return;
  const s = c.settings || {};
  let r;
  if (c.action === EFFECT_ACTION) {
    const effect = s.effect || 'Robot';
    const target = s.target || 'all';
    const active = mics(state, target).some((m) => m.effect === effect);
    const name = active && s.backToClean !== false && effect !== 'Clean' ? 'Clean' : effect;
    r = await api(`/api/effect?name=${encodeURIComponent(name)}&key=${encodeURIComponent(target)}`);
  } else {
    const field = FIELD_BY_ACTION[c.action];
    if (!s.key) {
      send({ event: 'showAlert', context });
      return;
    }
    r = await api(`/api/channel?key=${encodeURIComponent(s.key)}&field=${field}&op=toggle`);
  }
  if (!r || !r.ok) send({ event: 'showAlert', context });
  await poll();
}

let sawDialDown = false;

function onMessage(text) {
  let m;
  try {
    m = JSON.parse(text);
  } catch {
    return;
  }
  handleMessage(m);
}

function handleMessage(m) {
  const { event, context, action, payload } = m;
  switch (event) {
    case 'willAppear':
      contexts.set(context, { action, settings: (payload && payload.settings) || {}, sig: '' });
      render(context);
      poll();
      break;
    case 'willDisappear':
      contexts.delete(context);
      break;
    case 'didReceiveSettings': {
      const c = contexts.get(context);
      if (c) {
        c.settings = (payload && payload.settings) || {};
        c.sig = '';
        render(context);
      }
      break;
    }
    case 'keyDown':
      onKeyDown(context);
      break;
    case 'dialRotate': {
      const c = contexts.get(context);
      if (c && payload) {
        // Some Stream Deck versions don't send dialDown; trust the rotate's own flag.
        if (payload.pressed && !c.pressed) c.pressed = true;
        queueTicks(context, payload.ticks || 0, !!payload.pressed);
      }
      break;
    }
    case 'dialDown': {
      if (!m.fromDialPress) sawDialDown = true;
      const c = contexts.get(context);
      if (c) {
        c.pressed = true;
        c.turnedWhilePressed = false;
        c.sig = '';
        render(context);
      }
      break;
    }
    case 'dialUp': {
      const c = contexts.get(context);
      if (c) {
        const turned = c.turnedWhilePressed;
        c.pressed = false;
        c.turnedWhilePressed = false;
        c.sig = '';
        if (turned) render(context);
        else dialPush(context);
      }
      break;
    }
    case 'dialPress': // older Stream Deck versions: one event with pressed true/false
      if (sawDialDown) break; // newer versions may send both; dialDown/dialUp win
      handleMessage({ ...m, fromDialPress: true, event: payload && payload.pressed ? 'dialDown' : 'dialUp' });
      break;
    case 'touchTap':
      if (payload && payload.hold) dialLongTouch(context);
      else dialPush(context);
      break;
    case 'propertyInspectorDidAppear':
      send({ event: 'sendToPropertyInspector', context, payload: channelListPayload() });
      break;
    case 'sendToPlugin':
      if (payload && payload.type === 'getChannels') {
        api('/api/state').then((st) => {
          state = st;
          send({ event: 'sendToPropertyInspector', context, payload: channelListPayload() });
        });
      }
      break;
  }
}

// ---------- start ----------
if (!args.port || !args.pluginUUID || !args.registerEvent) {
  console.error('This is a Stream Deck plugin; Stream Deck starts it.');
  process.exit(1);
}
sd = connectWebSocket(
  Number(args.port),
  () => send({ event: args.registerEvent, uuid: args.pluginUUID }),
  onMessage
);
setInterval(poll, POLL_MS);
