// The page: starts the program, shows its frames, and gives it the keys and the mouse.
'use strict';

const element = (id) => document.getElementById(id);
const canvas = element('canvas'), log = element('log');
const screen_ = canvas.getContext('bitmaprenderer', { alpha: false });

// ---------------------------------------------------------------------------
// `struct Page` of web/native/sdl.c
// ---------------------------------------------------------------------------

const WRITTEN = 0, READ = 1, WIDTH = 2, HEIGHT = 3, SHOWN = 4, REFRESH_RATE = 5, FOCUSED = 6, INPUTS = 32, INPUT_SIZE = 64, EVENTS = 1024;
const KEY_DOWN = 0x300, KEY_UP = 0x301, TEXT_INPUT = 0x303, MOUSE_MOTION = 0x400, MOUSE_DOWN = 0x401, MOUSE_UP = 0x402, MOUSE_WHEEL = 0x403;
let page = null; // Int32Array
let pageAt = 0;

function send(type, { a = 0, b = 0, c = 0, x = 0, y = 0, dx = 0, dy = 0, text = '' }) {
  if (!page) return;
  const written = Atomics.load(page, WRITTEN);
  if (written - Atomics.load(page, READ) >= EVENTS) return;
  const at = pageAt + INPUTS + ((written >>> 0) % EVENTS) * INPUT_SIZE;
  const view = new DataView(page.buffer, at, INPUT_SIZE);
  [type, a, b, c].forEach((value, i) => view.setInt32(4 * i, value, true));
  [x, y, dx, dy].forEach((value, i) => view.setFloat32(16 + 4 * i, value, true));
  const bytes = new TextEncoder().encode(text).subarray(0, 31);
  for (let i = 0; i < 32; i++) view.setUint8(32 + i, bytes[i] ?? 0);
  Atomics.store(page, WRITTEN, written + 1);
}

function resize() {
  const scale = window.devicePixelRatio;
  canvas.width = Math.max(1, Math.round(canvas.clientWidth * scale));
  canvas.height = Math.max(1, Math.round(canvas.clientHeight * scale));
  if (page) { Atomics.store(page, WIDTH, canvas.width); Atomics.store(page, HEIGHT, canvas.height); }
}

function focus() {
  if (!page) return;
  const isFocused = document.hasFocus();
  // Nobody will say that they were released.
  if (!isFocused) for (const input of pressed.values()) send(KEY_UP, input);
  if (!isFocused) pressed.clear();
  Atomics.store(page, FOCUSED, isFocused ? 1 : 0);
}

// ---------------------------------------------------------------------------
// Frames
// ---------------------------------------------------------------------------

let pending = null;
const count = { frames: 0 };
function shown() { Atomics.add(page, SHOWN, 1); Atomics.notify(page, SHOWN); }
function show() {
  if (pending) {
    screen_.transferFromImageBitmap(pending);
    pending = null;
    count.frames++;
    shown();
  }
  requestAnimationFrame(show);
}

// ---------------------------------------------------------------------------
// Keys and mouse
// ---------------------------------------------------------------------------

/// KeyboardEvent.code: SDL's scancodes, which are those of USB.
const SCANCODES = Object.fromEntries([
  ...[...'ABCDEFGHIJKLMNOPQRSTUVWXYZ'].map((c, i) => ['Key' + c, 4 + i]),
  ...[...'1234567890'].map((c, i) => ['Digit' + c, 30 + i]),
  ...['Enter', 'Escape', 'Backspace', 'Tab', 'Space', 'Minus', 'Equal', 'BracketLeft', 'BracketRight', 'Backslash', '', 'Semicolon', 'Quote',
    'Backquote', 'Comma', 'Period', 'Slash', 'CapsLock'].map((c, i) => [c, 40 + i]),
  ...Array.from({ length: 12 }, (_, i) => ['F' + (i + 1), 58 + i]),
  ...['PrintScreen', 'ScrollLock', 'Pause', 'Insert', 'Home', 'PageUp', 'Delete', 'End', 'PageDown', 'ArrowRight', 'ArrowLeft', 'ArrowDown',
    'ArrowUp', 'NumLock', 'NumpadDivide', 'NumpadMultiply', 'NumpadSubtract', 'NumpadAdd', 'NumpadEnter'].map((c, i) => [c, 70 + i]),
  ...[...'1234567890'].map((c, i) => ['Numpad' + c, 89 + i]),
  ['NumpadDecimal', 99], ['IntlBackslash', 100], ['ContextMenu', 101],
  ...['ControlLeft', 'ShiftLeft', 'AltLeft', 'MetaLeft', 'ControlRight', 'ShiftRight', 'AltRight', 'MetaRight'].map((c, i) => [c, 224 + i]),
]);
const NAMED_KEYS = { Enter: 13, Escape: 27, Backspace: 8, Tab: 9, Delete: 127 };
const KEY_OF_SCANCODE = 1 << 30;

const pressed = new Map(); // by scancode

function key(event, type) {
  const scancode = SCANCODES[event.code] ?? 0;
  const isText = [...event.key].length === 1 && !event.code.startsWith('Numpad');
  const code = NAMED_KEYS[event.key] ?? (isText ? event.key.toLowerCase().codePointAt(0) : scancode | KEY_OF_SCANCODE);
  const mod = (event.shiftKey ? 1 : 0) | (event.ctrlKey ? 0x40 : 0) | (event.altKey ? 0x100 : 0) | (event.metaKey ? 0x400 : 0);
  const input = { a: scancode, b: code, c: mod | (event.repeat ? 1 << 16 : 0) };
  if (type === KEY_DOWN) pressed.set(scancode, { ...input, c: 0 }); else pressed.delete(scancode);
  send(type, input);
}

let wantsRelative = false; // the program has taken the mouse
let position = { x: 0, y: 0 };
const isRelative = () => document.pointerLockElement === canvas;
function lock() {
  if (!wantsRelative || isRelative()) return;
  canvas.requestPointerLock({ unadjustedMovement: true })?.catch(() => canvas.requestPointerLock()?.catch(() => {}));
}

function listen() {
  window.addEventListener('keydown', (event) => {
    if (event.ctrlKey && event.code === 'KeyV') return; // `paste` comes first
    event.preventDefault();
    key(event, KEY_DOWN);
    if ([...event.key].length === 1 && !event.ctrlKey && !event.metaKey) send(TEXT_INPUT, { text: event.key });
  });
  window.addEventListener('keyup', (event) => { event.preventDefault(); key(event, KEY_UP); });
  window.addEventListener('paste', (event) => {
    Module.clipboard = event.clipboardData.getData('text');
    send(KEY_DOWN, { a: SCANCODES.KeyV, b: 118, c: 0x40 });
    send(KEY_UP, { a: SCANCODES.KeyV, b: 118, c: 0x40 });
  });
  const move = (event) => {
    const scale = window.devicePixelRatio, dx = event.movementX, dy = event.movementY;
    if (!isRelative()) position = { x: event.offsetX * scale, y: event.offsetY * scale };
    send(MOUSE_MOTION, { ...position, dx, dy });
  };
  canvas.addEventListener('mousemove', move);
  const button = (event) => [1, 2, 3, 4, 5][event.button];
  canvas.addEventListener('mousedown', (event) => { canvas.focus(); lock(); send(MOUSE_DOWN, { a: button(event), b: event.detail, ...position }); });
  window.addEventListener('mouseup', (event) => send(MOUSE_UP, { a: button(event), b: event.detail, ...position }));
  canvas.addEventListener('contextmenu', (event) => event.preventDefault());
  canvas.addEventListener('wheel', (event) => {
    event.preventDefault();
    send(MOUSE_WHEEL, { ...position, dx: Math.sign(event.deltaX), dy: -Math.sign(event.deltaY) });
  }, { passive: false });
  document.addEventListener('pointerlockchange', () => {
    // The browser keeps the key that ends this for itself.
    if (isRelative() || !wantsRelative) return;
    for (const type of [KEY_DOWN, KEY_UP]) send(type, { a: SCANCODES.Escape, b: 27 });
  });
  for (const type of ['focus', 'blur']) window.addEventListener(type, focus);
  window.addEventListener('beforeunload', (event) => event.preventDefault());
}

const CURSORS = ['default', 'text', 'wait', 'crosshair', 'progress', 'nwse-resize', 'nesw-resize', 'ew-resize', 'ns-resize', 'move', 'not-allowed', 'pointer'];

// ---------------------------------------------------------------------------
// The program
// ---------------------------------------------------------------------------

function write(text) {
  log.append(text + '\n');
  while (log.childNodes.length > 300) log.firstChild.remove();
  log.scrollTop = log.scrollHeight;
}

var Module = {
  arguments: [],
  print: (text) => { console.log(text); write(text); },
  printErr: (text) => { console.warn(text); write(text); },
  onRuntimeInitialized() {
    pageAt = Module._web_get_page() >>> 0;
    page = new Int32Array(Module.HEAP32.buffer, pageAt, 8);
    resize();
    focus();
    show();
  },
  onExit(status) { element('status').textContent = `The program has ended (${status}).`; element('start').hidden = false; log.hidden = false; },

  // From the threads of the program (web/library.js).
  frame(bitmap) {
    if (pending) { pending.close(); shown(); }
    pending = bitmap;
    if (!count.frames) { element('start').hidden = true; log.hidden = true; }
  },
  tell(what, text, number) {
    switch (what) {
      case 'title': document.title = text; break;
      case 'relative': wantsRelative = !!number; if (number) lock(); else if (isRelative()) document.exitPointerLock(); break;
      case 'cursor': canvas.style.cursor = CURSORS[number] ?? 'default'; break;
      case 'showCursor': canvas.style.cursor = number ? 'default' : 'none'; break;
      case 'fullscreen': if (number) document.documentElement.requestFullscreen?.().catch(() => {}); else if (document.fullscreenElement) document.exitFullscreen(); break;
      case 'copy': Module.clipboard = text; navigator.clipboard?.writeText(text).catch(() => {}); break;
      case 'open': if (/^https?:/.test(text)) window.open(text, '_blank', 'noopener'); break;
      case 'alert': write(text); log.hidden = false; break;
    }
  },
};

const say = (text) => { element('status').textContent = text; };

/// Without the service worker there is neither shared memory nor a file.
const isFirefox = navigator.userAgent.includes('Firefox/');

async function isReady() {
  if (!navigator.serviceWorker) { say('It needs Chrome, on a page with https.'); return false; }
  if (!window.WebAssembly?.Suspending) { say('It needs a current version of Chrome.'); return false; }
  await navigator.serviceWorker.register('service.js');
  await navigator.serviceWorker.ready;
  if (navigator.serviceWorker.controller && crossOriginIsolated) {
    sessionStorage.removeItem('reloaded');
    if (isFirefox) say('It is made for Chrome. In Firefox it gets slow after some minutes.');
    return true;
  }
  // It only sees what is loaded after it.
  if (sessionStorage.getItem('reloaded')) { sessionStorage.removeItem('reloaded'); say('This browser has no shared memory for this page.'); return false; }
  sessionStorage.setItem('reloaded', 'yes');
  location.reload();
  return false;
}

async function update() {
  const launch = await installed();
  element('choose').hidden = !!launch;
  element('play').hidden = !launch;
  return launch;
}

async function choose(files) {
  element('folder').disabled = true;
  try {
    await install(files, (part) => say(`Keeping the files in this browser: ${Math.floor(part * 100)} %`));
    say('');
  } catch (error) { say(error.message); }
  element('folder').disabled = false;
  await update();
}

async function play() {
  element('play').disabled = true;
  // Two games would write the same worlds.
  const isOnly = await new Promise((resolve) => navigator.locks.request('jvmcraft', { ifAvailable: true }, (lock) => { resolve(!!lock); return lock && new Promise(() => {}); }));
  if (!isOnly) { say('The game runs in another tab.'); element('play').disabled = false; return; }
  say('Starting. This takes a while, and longer the first time.');
  log.hidden = false;
  const launch = await installed();
  // Minecraft has a worker for each processor. In Firefox each thread has its own copy of all compiled
  // code, for which there is a limit.
  const options = isFirefox ? ['-Dmax.bg.threads=6'] : [];
  Module.arguments = [launch.directory, ...options, ...launch.arguments];
  listen();
  document.body.append(Object.assign(document.createElement('script'), { src: 'jvmcraft.js' }));
}

async function main() {
  resize();
  window.addEventListener('resize', resize);
  element('play').addEventListener('click', play);
  element('folder').addEventListener('change', (event) => choose(new Map(Array.from(event.target.files, (file) => [file.webkitRelativePath, file]))));
  if (!await isReady()) return;
  removeOldLibraries();
  if (await update() && location.hash === '#play') play();
}
main();
