// What JVMCraft calls in JavaScript.
addToLibrary({
  // src/compiler/asm/wasm.rs. Shared memory can't be compiled from, so it is copied. 0: the browser has no room for more code.
  $codeCache: {},
  jvmcraft_link__deps: ['$codeCache'],
  jvmcraft_link__sig: 'ppp',
  jvmcraft_link: (code, size) => {
    const bytes = HEAPU8.slice(code, code + size);
    let functions, index;
    try {
      functions = Object.values(new WebAssembly.Instance(new WebAssembly.Module(bytes), { e: { m: wasmMemory, t: wasmTable } }).exports);
      index = wasmTable.grow(functions.length);
    } catch (error) {
      if (!WebAssembly.validate(bytes)) throw error;
      if (!codeCache.isFull) console.warn('CodeCache is full: ' + error);
      codeCache.isFull = true;
      return 0;
    }
    functions.forEach((f, i) => wasmTable.set(index + i, f));
    return index;
  },

  jvmcraft_validates__sig: 'ipp',
  jvmcraft_validates: (code, size) => WebAssembly.validate(HEAPU8.slice(code, code + size)),

  // Emscripten's doesn't read sounds above 2 GB.
  alBufferData__deps: ['$AL'],
  alBufferData__proxy: 'sync',
  alBufferData__sig: 'viipii',
  alBufferData: (name, format, data, size, frequency) => {
    const context = AL.currentCtx, buffer = AL.buffers[name];
    if (!context) return;
    // Channels, and bytes of a sample.
    const [channels, bytes] = { 0x1100: [1, 1], 0x1101: [1, 2], 0x1102: [2, 1], 0x1103: [2, 2], 0x10010: [1, 4], 0x10011: [2, 4] }[format] ?? [];
    if (!buffer || !channels || frequency <= 0) { context.err = 0xA003; return; } // AL_INVALID_VALUE
    const length = Math.floor(size / (channels * bytes));
    const samples = { 1: HEAPU8, 2: HEAP16, 4: HEAPF32 }[bytes], from = data / bytes;
    let audio = null;
    if (length) {
      try { audio = context.audioCtx.createBuffer(channels, length, frequency); } catch { context.err = 0xA003; return; }
      for (let c = 0; c < channels; c++) {
        const to = audio.getChannelData(c);
        for (let i = 0; i < length; i++) {
          const sample = samples[from + i * channels + c];
          to[i] = bytes === 1 ? sample / 128 - 1 : bytes === 2 ? sample / 32768 : sample;
        }
      }
    }
    Object.assign(buffer, { bytesPerSample: bytes, channels, length, frequency, audioBuf: audio });
  },

  // web/native/gl.c. The canvas is one of the thread's own: its frames are sent to the page.
  web_gl_new__sig: 'pii',
  web_gl_new__deps: ['$GL'],
  web_gl_new: (width, height) => GL.createContext(new OffscreenCanvas(width, height), {
    majorVersion: 2, minorVersion: 0, alpha: false, depth: false, stencil: false, antialias: false,
    premultipliedAlpha: true, preserveDrawingBuffer: false, powerPreference: 'high-performance', failIfMajorPerformanceCaveat: false,
    enableExtensionsByDefault: true,
  }),
  web_gl_delete__sig: 'vp',
  web_gl_delete__deps: ['$GL'],
  web_gl_delete: (handle) => GL.deleteContext(handle),
  web_gl_set_size__sig: 'vpii',
  web_gl_set_size__deps: ['$GL'],
  web_gl_set_size: (handle, width, height) => {
    const canvas = GL.getContext(handle).GLctx.canvas;
    canvas.width = width;
    canvas.height = height;
  },
  web_gl_read_buffer__sig: 'viipi',
  web_gl_read_buffer__deps: ['$GL'],
  web_gl_read_buffer: (target, offset, to, size) => GLctx.getBufferSubData(target, offset, HEAPU8, to, size),
  // For all buffers: index -1. Returns whether glEnable has to do it.
  web_gl_enable_indexed__deps: ['$GL'],
  web_gl_enable_indexed: (name, index, on) => {
    // What only OpenGL can switch: GL_FRAMEBUFFER_SRGB, GL_MULTISAMPLE, seamless cube maps, GL_DEPTH_CLAMP and more, which WebGL
    // has always on, or not at all.
    const known = [0x0BE2, 0x0B44, 0x0BD0, 0x0B71, 0x8037, 0x809E, 0x80A0, 0x0C11, 0x0B90, 0x8C89];
    if (!known.includes(name)) return 0;
    if (index < 0) return 1;
    const indexed = GLctx.indexed ??= GLctx.getExtension('OES_draw_buffers_indexed') ?? {};
    if (indexed.enableiOES) on ? indexed.enableiOES(name, index) : indexed.disableiOES(name, index);
    else if (!index) on ? GLctx.enable(name) : GLctx.disable(name);
    return 0;
  },
  web_gl_color_mask_indexed__deps: ['$GL'],
  web_gl_color_mask_indexed: (index, r, g, b, a) => {
    const indexed = GLctx.indexed ??= GLctx.getExtension('OES_draw_buffers_indexed') ?? {};
    if (indexed.colorMaskiOES) indexed.colorMaskiOES(index, !!r, !!g, !!b, !!a);
    else if (!index) GLctx.colorMask(!!r, !!g, !!b, !!a);
  },

  // web/native/sdl.c. Module.frame and Module.tell are in web/page.js.
  // The thread of the game never ends its turn by itself, and until then Chromium doesn't free any frame. So it pauses here.
  $turns: {},
  web_send_frame__sig: 'vp',
  web_send_frame__async: true,
  web_send_frame__deps: ['$GL', '$turns'],
  web_send_frame: async (handle) => {
    const frame = GL.getContext(handle).GLctx.canvas.transferToImageBitmap();
    postMessage({ cmd: 'callHandler', handler: 'frame', args: [frame] }, [frame]);
    if (!turns.channel) {
      turns.channel = new MessageChannel();
      turns.channel.port1.onmessage = () => turns.next();
    }
    await new Promise((next) => { turns.next = next; turns.channel.port2.postMessage(null); });
  },
  web_tell__sig: 'vppi',
  web_tell__deps: ['$UTF8ToString'],
  web_tell: (what, text, number) => postMessage({ cmd: 'callHandler', handler: 'tell', args: [UTF8ToString(what), text ? UTF8ToString(text) : null, number] }),
  web_read_clipboard__proxy: 'sync',
  web_read_clipboard__sig: 'j',
  web_read_clipboard__deps: ['$stringToNewUTF8'],
  web_read_clipboard: () => BigInt(stringToNewUTF8(Module.clipboard ?? '')),

  // web/native/start.cpp
  web_fetch__sig: 'ppp',
  web_fetch__deps: ['$UTF8ToString', 'malloc'],
  web_fetch: (url, size) => {
    const request = new XMLHttpRequest();
    request.open('GET', new URL(UTF8ToString(url), self.location.href), false);
    request.responseType = 'arraybuffer';
    request.send();
    if (request.status !== 200) return 0;
    const bytes = new Uint8Array(request.response);
    const at = _malloc(bytes.length || 1);
    HEAPU8.set(bytes, at >>> 0);
    HEAPU32[size >>> 2] = bytes.length;
    return at;
  },
});
