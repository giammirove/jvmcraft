// SDL 3, as far as Minecraft uses it: one display, whose window is the canvas of the page.
#include "gl.h"
#include <emscripten.h>
#include <emscripten/threading.h>
#include <stdatomic.h>
#include <stdlib.h>
#include <stdio.h>
#include <stddef.h>

// ---------------------------------------------------------------------------
// What the page writes (web/page.js), for the thread that has the window
// ---------------------------------------------------------------------------

/// SDL_Event of x86-64, as far as Minecraft reads it.
typedef union {
    uint32_t type;
    struct { uint32_t type, reserved; uint64_t time; uint32_t window; int32_t data1, data2; } window;
    struct { uint32_t type, reserved; uint64_t time; uint32_t window, which, scancode, key; uint16_t mod, raw; bool down, repeat; } key;
    struct { uint32_t type, reserved; uint64_t time; uint32_t window; Address text; } text;
    struct { uint32_t type, reserved; uint64_t time; uint32_t window, which, state; float x, y, dx, dy; } motion;
    struct { uint32_t type, reserved; uint64_t time; uint32_t window, which; uint8_t button; bool down; uint8_t clicks, padding; float x, y; } button;
    struct { uint32_t type, reserved; uint64_t time; uint32_t window, which; float x, y; uint32_t direction; float mouse_x, mouse_y; int32_t whole_x, whole_y; } wheel;
    char bytes[128];
} Event;
_Static_assert(offsetof(Event, text.text) == 24 && sizeof(Event) == 128, "as on x86-64");

enum {
    WINDOW_RESIZED = 0x206, WINDOW_PIXEL_SIZE_CHANGED = 0x207, WINDOW_FOCUS_GAINED = 0x20E, WINDOW_FOCUS_LOST = 0x20F, KEY_DOWN = 0x300, KEY_UP = 0x301, TEXT_INPUT = 0x303,
    MOUSE_MOTION = 0x400, MOUSE_BUTTON_DOWN = 0x401, MOUSE_BUTTON_UP = 0x402, MOUSE_WHEEL = 0x403, WINDOW = 1, EVENTS = 1024,
};

/// One event of the page: what its numbers are depends on the type. page.js knows this layout.
typedef struct { int type, a, b, c; float x, y, dx, dy; char text[32]; } Input;
struct Page {
    /// How many were written, and how many read.
    _Atomic uint32_t written, read;
    /// The size of the canvas in pixels.
    _Atomic int width, height;
    /// How many frames the page has shown.
    _Atomic uint32_t shown;
    float refresh_rate;
    _Atomic int is_focused, reserved;
    Input inputs[EVENTS];
};
_Static_assert(offsetof(struct Page, inputs) == 32, "page.js knows it");
struct Page web_page = { .width = 854, .height = 480, .refresh_rate = 60 };
EMSCRIPTEN_KEEPALIVE struct Page* web_get_page(void) { return &web_page; }

extern void web_send_frame(int handle);
extern void web_tell(const char* what, const char* text, int number);
extern Address web_read_clipboard(void);

static struct {
    bool is_open, is_shown, is_fullscreen, is_focused, takes_text, is_relative;
    int width, height, swap_interval;
    uint32_t sent;
    float x, y;
    uint32_t buttons;
    uint16_t mod;
    bool keys[512];
    char texts[64][32];
    int next_text;
} state = { .swap_interval = 1 };
static _Thread_local char error[256];

/// Since the first call: emscripten_get_now counts from 1970 if there are threads.
static uint64_t nanoseconds(void) {
    static _Atomic double start;
    double now = emscripten_get_now(), none = 0;
    atomic_compare_exchange_strong(&start, &none, now);
    return (uint64_t)((now - start) * 1e6);
}

// ---------------------------------------------------------------------------
// Events
// ---------------------------------------------------------------------------

static bool next_event(Event* to) {
    static bool size_is_new;
    memset(to, 0, sizeof *to);
    to->window.time = nanoseconds();
    to->window.window = WINDOW;
    if (size_is_new) {
        size_is_new = false;
        to->type = WINDOW_PIXEL_SIZE_CHANGED, to->window.data1 = state.width, to->window.data2 = state.height;
        return true;
    }
    if (state.width != web_page.width || state.height != web_page.height) {
        state.width = web_page.width, state.height = web_page.height;
        size_is_new = true;
        to->type = WINDOW_RESIZED, to->window.data1 = state.width, to->window.data2 = state.height;
        return true;
    }
    if (state.is_focused != web_page.is_focused) {
        state.is_focused = web_page.is_focused;
        to->type = state.is_focused ? WINDOW_FOCUS_GAINED : WINDOW_FOCUS_LOST;
        return true;
    }
    while (web_page.read != web_page.written) {
        Input in = web_page.inputs[web_page.read % EVENTS];
        web_page.read++;
        to->type = in.type;
        switch (in.type) {
            case KEY_DOWN: case KEY_UP: {
                to->key.scancode = in.a, to->key.key = in.b, to->key.mod = state.mod = in.c & 0xffff;
                to->key.down = in.type == KEY_DOWN, to->key.repeat = in.c >> 16;
                state.keys[in.a & 511] = to->key.down;
                return true;
            }
            case TEXT_INPUT: {
                if (!state.takes_text) continue;
                char* text = state.texts[state.next_text++ % 64];
                memcpy(text, in.text, 32);
                to->text.text = ADDRESS(text);
                return true;
            }
            case MOUSE_MOTION:
                state.x = in.x, state.y = in.y;
                to->motion.state = state.buttons, to->motion.x = in.x, to->motion.y = in.y, to->motion.dx = in.dx, to->motion.dy = in.dy;
                return true;
            case MOUSE_BUTTON_DOWN: case MOUSE_BUTTON_UP: {
                bool down = in.type == MOUSE_BUTTON_DOWN;
                state.buttons = down ? state.buttons | 1u << (in.a - 1) : state.buttons & ~(1u << (in.a - 1));
                to->button.button = in.a, to->button.down = down, to->button.clicks = in.b, to->button.x = in.x, to->button.y = in.y;
                return true;
            }
            case MOUSE_WHEEL:
                to->wheel.x = in.dx, to->wheel.y = in.dy, to->wheel.mouse_x = in.x, to->wheel.mouse_y = in.y;
                return true;
            default:
                return true;
        }
    }
    return false;
}
FOR_JAVA(int, SDL_PollEvent)(Address event) { return next_event(AT(Event, event)); }
FOR_JAVA(void, SDL_PumpEvents)(void) {}
/// Only input waits; what happens to the window is found out when asked for.
FOR_JAVA(void, SDL_FlushEvents)(int first, int last) { if (first <= KEY_DOWN && last >= MOUSE_WHEEL) web_page.read = web_page.written; }
FOR_JAVA(Address, SDL_GetWindowFromEvent)(Address event) { return WINDOW; }

// ---------------------------------------------------------------------------
// The keyboard. Its layout is that of the USA for names; the page sends the keys of the user's.
// ---------------------------------------------------------------------------

enum { KEY_OF_SCANCODE = 1 << 30 };

static int key_of(int scancode) {
    if (scancode >= 4 && scancode <= 29) return 'a' + scancode - 4;
    if (scancode >= 30 && scancode <= 39) return "1234567890"[scancode - 30];
    if (scancode >= 40 && scancode <= 56) return "\r\x1b\b\t -=[]\\#;'`,./"[scancode - 40];
    return scancode == 76 ? 127 : scancode ? scancode | KEY_OF_SCANCODE : 0;
}
FOR_JAVA(int, SDL_GetKeyFromScancode)(int scancode, int mod, int for_event) { return key_of(scancode); }
FOR_JAVA(Address, SDL_GetKeyName)(int key) {
    static const struct { int scancode; const char* name; } NAMES[] = {
        { 57, "CapsLock" }, { 58, "F1" }, { 59, "F2" }, { 60, "F3" }, { 61, "F4" }, { 62, "F5" }, { 63, "F6" }, { 64, "F7" }, { 65, "F8" }, { 66, "F9" },
        { 67, "F10" }, { 68, "F11" }, { 69, "F12" }, { 70, "PrintScreen" }, { 71, "ScrollLock" }, { 72, "Pause" }, { 73, "Insert" }, { 74, "Home" },
        { 75, "PageUp" }, { 77, "End" }, { 78, "PageDown" }, { 79, "Right" }, { 80, "Left" }, { 81, "Down" }, { 82, "Up" }, { 83, "Numlock" },
        { 84, "Keypad /" }, { 85, "Keypad *" }, { 86, "Keypad -" }, { 87, "Keypad +" }, { 88, "Keypad Enter" }, { 89, "Keypad 1" }, { 90, "Keypad 2" },
        { 91, "Keypad 3" }, { 92, "Keypad 4" }, { 93, "Keypad 5" }, { 94, "Keypad 6" }, { 95, "Keypad 7" }, { 96, "Keypad 8" }, { 97, "Keypad 9" },
        { 98, "Keypad 0" }, { 99, "Keypad ." }, { 101, "Application" }, { 224, "Left Ctrl" }, { 225, "Left Shift" }, { 226, "Left Alt" }, { 227, "Left GUI" },
        { 228, "Right Ctrl" }, { 229, "Right Shift" }, { 230, "Right Alt" }, { 231, "Right GUI" },
    };
    static _Thread_local char name[8];
    if (key & KEY_OF_SCANCODE) {
        for (size_t i = 0; i < sizeof NAMES / sizeof *NAMES; i++) if (NAMES[i].scancode == (key & ~KEY_OF_SCANCODE)) return ADDRESS(NAMES[i].name);
        return ADDRESS("");
    }
    switch (key) {
        case '\r': return ADDRESS("Return");
        case 27: return ADDRESS("Escape");
        case '\b': return ADDRESS("Backspace");
        case '\t': return ADDRESS("Tab");
        case ' ': return ADDRESS("Space");
        case 127: return ADDRESS("Delete");
    }
    if (key >= 'a' && key <= 'z') key -= 32;
    int size = 0;
    if (key < 0x80) name[size++] = key;
    else if (key < 0x800) { name[size++] = 0xC0 | key >> 6; name[size++] = 0x80 | (key & 63); }
    else { name[size++] = 0xE0 | (key >> 12 & 15); name[size++] = 0x80 | (key >> 6 & 63); name[size++] = 0x80 | (key & 63); }
    name[size] = 0;
    return ADDRESS(name);
}
FOR_JAVA(Address, SDL_GetKeyboardState)(Address count) { if (count) *AT(int, count) = 512; return ADDRESS(state.keys); }
FOR_JAVA(int, SDL_GetModState)(void) { return state.mod; }
FOR_JAVA(int, SDL_StartTextInput)(Address window) { return state.takes_text = true; }
FOR_JAVA(int, SDL_StopTextInput)(Address window) { state.takes_text = false; return true; }
FOR_JAVA(int, SDL_ClearComposition)(Address window) { return true; }
FOR_JAVA(int, SDL_SetTextInputArea)(Address window, Address rectangle, int cursor) { return true; }

// ---------------------------------------------------------------------------
// The mouse
// ---------------------------------------------------------------------------

static int mouse_state(Address x, Address y) {
    if (x) *AT(float, x) = state.x;
    if (y) *AT(float, y) = state.y;
    return state.buttons;
}
FOR_JAVA(int, SDL_GetMouseState)(Address x, Address y) { return mouse_state(x, y); }
FOR_JAVA(int, SDL_GetGlobalMouseState)(Address x, Address y) { return mouse_state(x, y); }
FOR_JAVA(int, SDL_SetWindowRelativeMouseMode)(Address window, int on) { state.is_relative = on; web_tell("relative", NULL, on); return true; }
/// A page can't move the pointer.
FOR_JAVA(void, SDL_WarpMouseInWindow)(Address window, float x, float y) { state.x = x, state.y = y; }
/// A cursor is its number in the page.
FOR_JAVA(Address, SDL_CreateSystemCursor)(int number) { return number + 1; }
FOR_JAVA(Address, SDL_GetDefaultCursor)(void) { return 1; }
FOR_JAVA(int, SDL_SetCursor)(Address cursor) { web_tell("cursor", NULL, cursor ? cursor - 1 : 0); return true; }
FOR_JAVA(int, SDL_ShowCursor)(void) { web_tell("showCursor", NULL, 1); return true; }
FOR_JAVA(int, SDL_HideCursor)(void) { web_tell("showCursor", NULL, 0); return true; }

// ---------------------------------------------------------------------------
// The display and the window
// ---------------------------------------------------------------------------

enum { XRGB8888 = 0x16161804, OPENGL_WINDOW = 2, FULLSCREEN = 1, HIDDEN = 8, RESIZABLE = 32, INPUT_FOCUS = 0x200, MOUSE_FOCUS = 0x400 };

typedef struct { int display, format, w, h; float density, rate; int rate_numerator, rate_denominator; Address internal; } DisplayMode;
_Static_assert(sizeof(DisplayMode) == 40, "as on x86-64");
static DisplayMode* mode(void) {
    static DisplayMode mode;
    mode = (DisplayMode){ 1, XRGB8888, web_page.width, web_page.height, 1, web_page.refresh_rate, (int)web_page.refresh_rate, 1, 0 };
    return &mode;
}
FOR_JAVA(Address, SDL_GetDisplays)(Address count) {
    int* displays = calloc(2, sizeof(int));
    displays[0] = 1;
    if (count) *AT(int, count) = 1;
    return ADDRESS(displays);
}
FOR_JAVA(int, SDL_GetPrimaryDisplay)(void) { return 1; }
FOR_JAVA(int, SDL_GetDisplayForWindow)(Address window) { return 1; }
FOR_JAVA(Address, SDL_GetDisplayName)(int display) { return ADDRESS("Page"); }
FOR_JAVA(int, SDL_GetDisplayBounds)(int display, Address rectangle) {
    memcpy(AT(int, rectangle), (int[]){ 0, 0, web_page.width, web_page.height }, 16);
    return true;
}
FOR_JAVA(Address, SDL_GetCurrentDisplayMode)(int display) { return ADDRESS(mode()); }
FOR_JAVA(Address, SDL_GetDesktopDisplayMode)(int display) { return ADDRESS(mode()); }
FOR_JAVA(Address, SDL_GetFullscreenDisplayModes)(int display, Address count) {
    struct { Address modes[2]; DisplayMode mode; }* list = calloc(1, sizeof *list);
    list->mode = *mode(), list->modes[0] = ADDRESS(&list->mode);
    if (count) *AT(int, count) = 1;
    return ADDRESS(list);
}
FOR_JAVA(int, SDL_GetClosestFullscreenDisplayMode)(int display, int w, int h, float rate, int high_density, Address result) { *AT(DisplayMode, result) = *mode(); return true; }
FOR_JAVA(Address, SDL_GetPixelFormatDetails)(int format) {
    static const struct { int format; uint8_t bits, bytes, padding[2]; uint32_t masks[4]; uint8_t sizes[4], shifts[4]; } DETAILS =
        { XRGB8888, 24, 4, { 0 }, { 0xff0000, 0xff00, 0xff, 0 }, { 8, 8, 8, 0 }, { 16, 8, 0, 0 } };
    return ADDRESS(&DETAILS);
}

FOR_JAVA(Address, SDL_CreateWindow)(Address title, int w, int h, int64_t flags) {
    state.is_open = true, state.is_shown = !(flags & HIDDEN);
    // The page decides about the size, which the next event tells.
    state.width = w, state.height = h;
    return WINDOW;
}
FOR_JAVA(void, SDL_DestroyWindow)(Address window) { state.is_open = false; }
FOR_JAVA(int, SDL_ShowWindow)(Address window) { state.is_shown = true; web_tell("show", NULL, 1); return true; }
FOR_JAVA(int64_t, SDL_GetWindowFlags)(Address window) {
    return OPENGL_WINDOW | RESIZABLE | (web_page.is_focused ? INPUT_FOCUS | MOUSE_FOCUS : 0) | (state.is_shown ? 0 : HIDDEN) | (state.is_fullscreen ? FULLSCREEN : 0);
}
FOR_JAVA(int, SDL_GetWindowSizeInPixels)(Address window, Address w, Address h) {
    if (w) *AT(int, w) = web_page.width;
    if (h) *AT(int, h) = web_page.height;
    return true;
}
FOR_JAVA(int, SDL_GetWindowSize)(Address window, Address w, Address h) { return java_SDL_GetWindowSizeInPixels(window, w, h); }
FOR_JAVA(int, SDL_GetWindowPosition)(Address window, Address x, Address y) {
    if (x) *AT(int, x) = 0;
    if (y) *AT(int, y) = 0;
    return true;
}
FOR_JAVA(float, SDL_GetWindowPixelDensity)(Address window) { return 1; }
FOR_JAVA(Address, SDL_GetWindowFullscreenMode)(Address window) { return 0; }
FOR_JAVA(int, SDL_GetWindowProperties)(Address window) { return 1; }
FOR_JAVA(Address, SDL_GetPointerProperty)(int properties, Address name, Address otherwise) { return otherwise; }
FOR_JAVA(int, SDL_SetWindowTitle)(Address window, Address title) { web_tell("title", AT(char, title), 0); return true; }
FOR_JAVA(int, SDL_SetWindowFullscreen)(Address window, int on) { state.is_fullscreen = on; web_tell("fullscreen", NULL, on); return true; }
// The page decides about these.
FOR_JAVA(int, SDL_SetWindowFullscreenMode)(Address window, Address mode) { return true; }
FOR_JAVA(int, SDL_SetWindowSize)(Address window, int w, int h) { return true; }
FOR_JAVA(int, SDL_SetWindowPosition)(Address window, int x, int y) { return true; }
FOR_JAVA(int, SDL_SetWindowMinimumSize)(Address window, int w, int h) { return true; }
FOR_JAVA(int, SDL_SetWindowMaximumSize)(Address window, int w, int h) { return true; }
FOR_JAVA(int, SDL_SetWindowBordered)(Address window, int on) { return true; }
FOR_JAVA(int, SDL_SetWindowMouseGrab)(Address window, int on) { return true; }
FOR_JAVA(int, SDL_SetWindowIcon)(Address window, Address icon) { return true; }
FOR_JAVA(int, SDL_RestoreWindow)(Address window) { return true; }
FOR_JAVA(int, SDL_SyncWindow)(Address window) { return true; }

typedef struct { int flags, format, w, h, pitch; Address pixels; int references; Address reserved; } Surface;
_Static_assert(offsetof(Surface, pixels) == 24, "as on x86-64");
FOR_JAVA(Address, SDL_CreateSurfaceFrom)(int w, int h, int format, Address pixels, int pitch) {
    Surface* surface = calloc(1, sizeof *surface);
    *surface = (Surface){ 1, format, w, h, pitch, pixels, 1, 0 };
    return ADDRESS(surface);
}
FOR_JAVA(void, SDL_DestroySurface)(Address surface) { free(AT(void, surface)); }
FOR_JAVA(int, SDL_AddSurfaceAlternateImage)(Address surface, Address image) { return true; }

// ---------------------------------------------------------------------------
// OpenGL
// ---------------------------------------------------------------------------

static int attributes[64];
FOR_JAVA(int, SDL_GL_LoadLibrary)(Address path) { return true; }
FOR_JAVA(void, SDL_GL_UnloadLibrary)(void) {}
FOR_JAVA(int, SDL_GL_SetAttribute)(int name, int value) { attributes[name & 63] = value; return true; }
FOR_JAVA(int, SDL_GL_GetAttribute)(int name, Address value) { *AT(int, value) = attributes[name & 63]; return true; }
FOR_JAVA(Address, SDL_GL_CreateContext)(Address window) {
    Context* context = web_gl_create_context(web_page.width, web_page.height);
    if (!context) snprintf(error, sizeof error, "The browser has no WebGL 2");
    else web_gl_make_current(context);
    return ADDRESS(context);
}
FOR_JAVA(int, SDL_GL_DestroyContext)(Address context) { web_gl_destroy_context(AT(Context, context)); return true; }
FOR_JAVA(int, SDL_GL_MakeCurrent)(Address window, Address context) { web_gl_make_current(AT(Context, context)); return true; }
FOR_JAVA(int, SDL_GL_SetSwapInterval)(int interval) { state.swap_interval = interval; return true; }
/// Sends the frame to the page. No more than two are on their way.
FOR_JAVA(int, SDL_GL_SwapWindow)(Address window) {
    if (!state.is_shown) return true;
    Context* context = web_gl_current();
    web_send_frame(web_gl_handle(context));
    state.sent++;
    for (int waits = 0; waits < 50; waits++) {
        uint32_t shown = web_page.shown;
        if ((int32_t)(state.sent - shown) < 2) break;
        // In a tab that isn't visible nothing is shown.
        emscripten_futex_wait(&web_page.shown, shown, 20);
    }
    web_gl_resize(context, web_page.width, web_page.height);
    return true;
}

// ---------------------------------------------------------------------------
// The rest
// ---------------------------------------------------------------------------

FOR_JAVA(int, SDL_Init)(int flags) { return true; }
FOR_JAVA(void, SDL_Quit)(void) {}
FOR_JAVA(int, SDL_SetAppMetadataProperty)(Address name, Address value) { return true; }
FOR_JAVA(int, SDL_SetHint)(Address name, Address value) { return true; }
FOR_JAVA(Address, SDL_GetError)(void) { return ADDRESS(error); }
FOR_JAVA(void, SDL_free)(Address at) { free(AT(void, at)); }
FOR_JAVA(int64_t, SDL_GetTicksNS)(void) { return nanoseconds(); }
FOR_JAVA(Address, SDL_GetPlatform)(void) { return ADDRESS("Emscripten"); }
FOR_JAVA(Address, SDL_GetCurrentVideoDriver)(void) { return ADDRESS("emscripten"); }
FOR_JAVA(int, SDL_OpenURL)(Address url) { web_tell("open", AT(char, url), 0); return true; }
FOR_JAVA(int, SDL_SetClipboardText)(Address text) { web_tell("copy", AT(char, text), 0); return true; }
FOR_JAVA(Address, SDL_GetClipboardText)(void) { return web_read_clipboard(); }
/// Nothing here logs through SDL.
FOR_JAVA(void, SDL_SetLogOutputFunction)(Address function, Address data) {}
FOR_JAVA(void, SDL_SetLogPriorities)(int priority) {}
FOR_JAVA(int, SDL_ShowSimpleMessageBox)(int flags, Address title, Address message, Address window) { web_tell("alert", AT(char, message), 0); return true; }
/// SDL_MessageBoxData: flags, window, title, message, ...; the first button is taken as pressed.
FOR_JAVA(int, SDL_ShowMessageBox)(Address data, Address button) {
    web_tell("alert", AT(char, AT(Address, data)[3]), 0);
    if (button) *AT(int, button) = 0;
    return true;
}
