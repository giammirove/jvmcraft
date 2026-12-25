// OpenGL 3.3 on WebGL 2, as far as Minecraft uses it. What isn't here is only in OpenGL:
// mapped buffers, buffer textures, base vertices, and binding a buffer to any target.
#include "gl.h"
#include <GLES3/gl3.h>
#include <emscripten.h>
#include <emscripten/html5.h>
#include <stdio.h>
#include <stdlib.h>
#include <dlfcn.h>

#define GL(type, version, name) type Java_org_lwjgl_opengl_##version##_##name
/// Both for its native method, and for its address.
#define BOTH(type, version, method, name, parameters, arguments) \
    FOR_JAVA(type, name) parameters; \
    GL(type, version, method)(ENV, REMOVE_PARENTHESES parameters) { return java_##name arguments; } \
    FOR_JAVA(type, name) parameters
#define REMOVE_PARENTHESES(...) __VA_ARGS__

enum {
    GL_LINE_WIDTH_BIAS = 0x8501, GL_TEXTURE_BUFFER_ = 0x8C2A, GL_MAX_TEXTURE_BUFFER_SIZE_ = 0x8C2B, GL_PROXY_TEXTURE_2D = 0x8064,
    GL_TEXTURE_WIDTH = 0x1000, GL_CONTEXT_PROFILE_MASK = 0x9126, GL_CONTEXT_CORE_PROFILE_BIT = 1, GL_CONTEXT_FLAGS = 0x821E,
    GL_TIMESTAMP = 0x8E28, GL_QUERY_RESULT_ = 0x8866,
    MAX_NAME = 1 << 20, UNITS = 32, ATTRIBUTES = 16, FETCH_WIDTH_SHIFT = 11,
};

extern int web_gl_new(int width, int height);
extern void web_gl_delete(int handle);
extern void web_gl_set_size(int handle, int width, int height);
extern void web_gl_read_buffer(int target, int offset, void* to, int size);
extern int web_gl_enable_indexed(int name, int index, int on);
extern void web_gl_color_mask_indexed(int index, int r, int g, int b, int a);

// ---------------------------------------------------------------------------
// State
// ---------------------------------------------------------------------------

enum { CHANGES = 32 };
typedef struct {
    int64_t size;
    /// glMapBufferRange: our copy of the range.
    char* mapped; int64_t offset, length; int access;
    /// Goes up with each change of the contents. The last ones: `changes[version % CHANGES]`.
    unsigned version;
    struct { int64_t from, to; } changes[CHANGES];
    /// Was bound for indices.
    bool has_indices;
    /// The contents once more, if they were needed here.
    char* copy;
} Buffer;

typedef struct { int buffer, size, type, stride; int64_t offset; bool on, normalized, integer; int divisor; } Attribute;
typedef struct { Attribute attributes[ATTRIBUTES]; int base; } VertexArray;

/// A buffer texture is a 2D texture with a copy of the buffer.
typedef struct { int buffer, format, height; unsigned version; } BufferTexture;

enum { MAX_FETCHED = 4 };
typedef struct { bool fetches; bool uses_vertex_id; char names[MAX_FETCHED][64]; int count; } Shader;
typedef struct { Shader shaders[2]; int shader_count; int locations[MAX_FETCHED], units[MAX_FETCHED], count; int base_vertex; } Program;

/// By name: they are small numbers, which all contexts share.
typedef struct { void** entries; int count; } Table;

struct Context {
    int handle, width, height;
    int array_buffer, copy_read_buffer, copy_write_buffer, uniform_buffer, other_buffer;
    int pack_buffer, unpack_buffer;
    Table buffers, vertex_arrays, buffer_textures, shaders, programs;
    int vertex_array, program, active_unit;
    int texture_2d[UNITS], texture_buffer[UNITS], samplers[UNITS];
    int proxy_width, proxy_height;
    Table element_buffers;
};

static _Thread_local Context* gl;

static void* entry(Table* table, int name, size_t size) {
    if (name >= table->count) {
        int count = (name + 256) & ~255;
        table->entries = realloc(table->entries, count * sizeof(void*));
        memset(table->entries + table->count, 0, (count - table->count) * sizeof(void*));
        table->count = count;
    }
    if (!table->entries[name]) table->entries[name] = calloc(1, size);
    return table->entries[name];
}
static void* existing(Table* table, int name) { return name > 0 && name < table->count ? table->entries[name] : NULL; }
static void drop(Table* table, int name) { if (existing(table, name)) { free(table->entries[name]); table->entries[name] = NULL; } }

static Buffer* buffer_of(int name) { return entry(&gl->buffers, name, sizeof(Buffer)); }
static VertexArray* vertex_array(void) { return entry(&gl->vertex_arrays, gl->vertex_array, sizeof(VertexArray)); }
static int* element_buffer(void) { return entry(&gl->element_buffers, gl->vertex_array, sizeof(int)); }

Context* web_gl_create_context(int width, int height) {
    int handle = web_gl_new(width, height);
    if (!handle) return NULL; // an address, which can be above 2 GB
    Context* context = calloc(1, sizeof *context);
    context->handle = handle, context->width = width, context->height = height;
    return context;
}
void web_gl_make_current(Context* context) { emscripten_webgl_make_context_current(context ? context->handle : 0); gl = context; }
void web_gl_destroy_context(Context* context) {
    if (gl == context) web_gl_make_current(NULL);
    web_gl_delete(context->handle);
    free(context);
}
void web_gl_resize(Context* context, int width, int height) {
    if (context->width == width && context->height == height) return;
    context->width = width, context->height = height;
    web_gl_set_size(context->handle, width, height);
}
Context* web_gl_current(void) { return gl; }
int web_gl_handle(Context* context) { return context->handle; }

// ---------------------------------------------------------------------------
// Buffers. WebGL refuses one that was bound for indices at other targets, and the other way round,
// except at those for copies. So a target is only noted, and changes of the contents go through those.
// ---------------------------------------------------------------------------

static int* binding(int target) {
    switch (target) {
        case GL_ARRAY_BUFFER: return &gl->array_buffer;
        case GL_ELEMENT_ARRAY_BUFFER: return element_buffer();
        case GL_COPY_READ_BUFFER: return &gl->copy_read_buffer;
        case GL_COPY_WRITE_BUFFER: return &gl->copy_write_buffer;
        case GL_UNIFORM_BUFFER: return &gl->uniform_buffer;
        case GL_PIXEL_PACK_BUFFER: return &gl->pack_buffer;
        case GL_PIXEL_UNPACK_BUFFER: return &gl->unpack_buffer;
        default: return &gl->other_buffer;
    }
}

/// WebGL wants uniform blocks to be there up to a multiple of 16 bytes, OpenGL only up to the last member.
/// All buffers have such a size, as any may be used for uniforms.
static int64_t uniform_size(int64_t size) { return (size + 15) & ~(int64_t)15; }

/// Binds what is at `target` for a change.
static Buffer* for_change(int target) {
    int name = *binding(target);
    glBindBuffer(GL_COPY_WRITE_BUFFER, name);
    return buffer_of(name);
}

static void changed(Buffer* buffer, int64_t from, int64_t size) {
    buffer->version++;
    buffer->changes[buffer->version % CHANGES].from = from, buffer->changes[buffer->version % CHANGES].to = from + size;
}
static void forget_copy(Buffer* buffer) { free(buffer->copy); buffer->copy = NULL; }
/// Writes into the buffer that is bound for a change.
static void write_to(Buffer* buffer, int64_t offset, int64_t size, const void* data) {
    changed(buffer, offset, size);
    glBufferSubData(GL_COPY_WRITE_BUFFER, offset, size, data);
    if (buffer->copy && offset >= 0 && offset + size <= buffer->size) memcpy(buffer->copy + offset, data, size);
}

GL(void, GL15C, glBindBuffer)(ENV, int target, int name) {
    *binding(target) = name;
    if (target == GL_ELEMENT_ARRAY_BUFFER && name) buffer_of(name)->has_indices = true;
    if (target == GL_ELEMENT_ARRAY_BUFFER || target == GL_PIXEL_PACK_BUFFER || target == GL_PIXEL_UNPACK_BUFFER) glBindBuffer(target, name);
}
GL(void, GL30C, glBindBufferRange)(ENV, int target, int index, int name, int64_t offset, int64_t size) {
    *binding(target) = name;
    glBindBufferRange(target, index, name, offset, uniform_size(size));
}
BOTH(void, GL15C, nglGenBuffers, glGenBuffers, (int count, Address names), (count, names)) { glGenBuffers(count, AT(GLuint, names)); }
BOTH(void, GL15C, nglDeleteBuffers, glDeleteBuffers, (int count, Address names), (count, names)) {
    for (int i = 0; i < count; i++) {
        int name = AT(int, names)[i];
        Buffer* buffer = existing(&gl->buffers, name);
        if (buffer) free(buffer->mapped), free(buffer->copy);
        drop(&gl->buffers, name);
        int* bound[] = { &gl->array_buffer, &gl->copy_read_buffer, &gl->copy_write_buffer, &gl->uniform_buffer, &gl->pack_buffer, &gl->unpack_buffer, &gl->other_buffer, element_buffer() };
        for (size_t j = 0; j < sizeof bound / sizeof *bound; j++) if (*bound[j] == name) *bound[j] = 0;
    }
    glDeleteBuffers(count, AT(GLuint, names));
}
GL(void, GL15C, nglBufferData)(ENV, int target, int64_t size, Address data, int usage) {
    Buffer* buffer = for_change(target);
    buffer->size = size;
    changed(buffer, 0, size);
    forget_copy(buffer);
    glBufferData(GL_COPY_WRITE_BUFFER, uniform_size(size), NULL, usage);
    if (data) glBufferSubData(GL_COPY_WRITE_BUFFER, 0, size, AT(void, data));
}
GL(void, GL15C, nglBufferSubData)(ENV, int target, int64_t offset, int64_t size, Address data) {
    write_to(for_change(target), offset, size, AT(void, data));
}
GL(void, GL31C, glCopyBufferSubData)(ENV, int from, int to, int64_t from_offset, int64_t to_offset, int64_t size) {
    Buffer* source = buffer_of(*binding(from));
    glBindBuffer(GL_COPY_READ_BUFFER, *binding(from));
    Buffer* buffer = for_change(to);
    if (source->has_indices != buffer->has_indices && from_offset >= 0 && from_offset + size <= source->size) {
        // WebGL doesn't copy between buffers with indices and others. What such copies come from is read only once.
        if (!source->copy && (source->copy = malloc(source->size))) web_gl_read_buffer(GL_COPY_READ_BUFFER, 0, source->copy, source->size);
        if (source->copy) write_to(buffer, to_offset, size, source->copy + from_offset);
        return;
    }
    changed(buffer, to_offset, size);
    forget_copy(buffer);
    glCopyBufferSubData(GL_COPY_READ_BUFFER, GL_COPY_WRITE_BUFFER, from_offset, to_offset, size);
}
GL(Address, GL30C, nglMapBufferRange)(ENV, int target, int64_t offset, int64_t length, int access) {
    Buffer* buffer = for_change(target);
    if (buffer->mapped || offset < 0 || offset + length > buffer->size) return 0;
    char* at = malloc(length ? length : 1);
    if (!at) return 0;
    // What isn't written stays as it was, unless the caller doesn't care or says what it writes.
    bool is_kept = !(access & (GL_MAP_INVALIDATE_RANGE_BIT | GL_MAP_INVALIDATE_BUFFER_BIT | GL_MAP_FLUSH_EXPLICIT_BIT | GL_MAP_UNSYNCHRONIZED_BIT));
    if (access & GL_MAP_READ_BIT || is_kept) web_gl_read_buffer(GL_COPY_WRITE_BUFFER, offset, at, length);
    buffer->mapped = at, buffer->offset = offset, buffer->length = length, buffer->access = access;
    return ADDRESS(at);
}
GL(void, GL30C, glFlushMappedBufferRange)(ENV, int target, int64_t offset, int64_t length) {
    Buffer* buffer = for_change(target);
    if (!buffer->mapped) return;
    write_to(buffer, buffer->offset + offset, length, buffer->mapped + offset);
}
GL(int, GL15C, glUnmapBuffer)(ENV, int target) {
    Buffer* buffer = for_change(target);
    if (!buffer->mapped) return false;
    if (buffer->access & GL_MAP_WRITE_BIT && !(buffer->access & GL_MAP_FLUSH_EXPLICIT_BIT)) write_to(buffer, buffer->offset, buffer->length, buffer->mapped);
    free(buffer->mapped);
    buffer->mapped = NULL;
    return true;
}

// ---------------------------------------------------------------------------
// Vertices, and draws with a base vertex
// ---------------------------------------------------------------------------

static void point(int index, const Attribute* a, int base) {
    glBindBuffer(GL_ARRAY_BUFFER, a->buffer);
    void* at = (void*)(uintptr_t)(a->offset + (int64_t)base * a->stride);
    if (a->integer) glVertexAttribIPointer(index, a->size, a->type, a->stride, at);
    else glVertexAttribPointer(index, a->size, a->type, a->normalized, a->stride, at);
}
static int size_of_type(int type) {
    switch (type) {
        case GL_BYTE: case GL_UNSIGNED_BYTE: return 1;
        case GL_SHORT: case GL_UNSIGNED_SHORT: case GL_HALF_FLOAT: return 2;
        default: return 4;
    }
}
static void set_pointer(int index, int size, int type, bool normalized, bool integer, int stride, int64_t offset) {
    VertexArray* array = vertex_array();
    Attribute* a = &array->attributes[index];
    a->buffer = gl->array_buffer, a->size = size, a->type = type, a->normalized = normalized, a->integer = integer, a->offset = offset;
    a->stride = stride ? stride : type == GL_INT_2_10_10_10_REV || type == GL_UNSIGNED_INT_2_10_10_10_REV ? 4 : size * size_of_type(type);
    point(index, a, a->divisor ? 0 : array->base);
}
GL(void, GL20C, nglVertexAttribPointer)(ENV, int index, int size, int type, int normalized, int stride, Address offset) {
    set_pointer(index, size, type, normalized, false, stride, offset);
}
GL(void, GL30C, nglVertexAttribIPointer)(ENV, int index, int size, int type, int stride, Address offset) { set_pointer(index, size, type, false, true, stride, offset); }
GL(void, GL20C, glEnableVertexAttribArray)(ENV, int index) { vertex_array()->attributes[index].on = true; glEnableVertexAttribArray(index); }
GL(void, GL20C, glDisableVertexAttribArray)(ENV, int index) { vertex_array()->attributes[index].on = false; glDisableVertexAttribArray(index); }
GL(void, GL33C, glVertexAttribDivisor)(ENV, int index, int divisor) { vertex_array()->attributes[index].divisor = divisor; glVertexAttribDivisor(index, divisor); }
BOTH(void, GL30C, nglGenVertexArrays, glGenVertexArrays, (int count, Address names), (count, names)) { glGenVertexArrays(count, AT(GLuint, names)); }
BOTH(void, GL30C, nglDeleteVertexArrays, glDeleteVertexArrays, (int count, Address names), (count, names)) {
    for (int i = 0; i < count; i++) { int name = AT(int, names)[i]; drop(&gl->vertex_arrays, name); drop(&gl->element_buffers, name); if (gl->vertex_array == name) gl->vertex_array = 0; }
    glDeleteVertexArrays(count, AT(GLuint, names));
}
GL(void, GL30C, glBindVertexArray)(ENV, int name) { gl->vertex_array = name; glBindVertexArray(name); }

static void set_base_vertex(int base) {
    VertexArray* array = vertex_array();
    if (array->base != base) {
        array->base = base;
        for (int i = 0; i < ATTRIBUTES; i++) if (array->attributes[i].on && !array->attributes[i].divisor) point(i, &array->attributes[i], base);
    }
    Program* program = existing(&gl->programs, gl->program);
    if (program && program->base_vertex >= 0) glUniform1i(program->base_vertex, base);
}

static int format_of(int internal, int* type, int* bytes) {
    switch (internal) {
        case GL_R8: *type = GL_UNSIGNED_BYTE, *bytes = 1; return GL_RED;
        case GL_R8I: *type = GL_BYTE, *bytes = 1; return GL_RED_INTEGER;
        case GL_R8UI: *type = GL_UNSIGNED_BYTE, *bytes = 1; return GL_RED_INTEGER;
        case GL_RG8UI: *type = GL_UNSIGNED_BYTE, *bytes = 2; return GL_RG_INTEGER;
        case GL_RGBA8: *type = GL_UNSIGNED_BYTE, *bytes = 4; return GL_RGBA;
        case GL_RGBA8UI: *type = GL_UNSIGNED_BYTE, *bytes = 4; return GL_RGBA_INTEGER;
        case GL_RGBA8I: *type = GL_BYTE, *bytes = 4; return GL_RGBA_INTEGER;
        case GL_R16I: *type = GL_SHORT, *bytes = 2; return GL_RED_INTEGER;
        case GL_R16UI: *type = GL_UNSIGNED_SHORT, *bytes = 2; return GL_RED_INTEGER;
        case GL_RGBA16UI: *type = GL_UNSIGNED_SHORT, *bytes = 8; return GL_RGBA_INTEGER;
        case GL_R32I: *type = GL_INT, *bytes = 4; return GL_RED_INTEGER;
        case GL_R32UI: *type = GL_UNSIGNED_INT, *bytes = 4; return GL_RED_INTEGER;
        case GL_RG32UI: *type = GL_UNSIGNED_INT, *bytes = 8; return GL_RG_INTEGER;
        case GL_RGBA32UI: *type = GL_UNSIGNED_INT, *bytes = 16; return GL_RGBA_INTEGER;
        case GL_RGBA32I: *type = GL_INT, *bytes = 16; return GL_RGBA_INTEGER;
        case GL_R32F: *type = GL_FLOAT, *bytes = 4; return GL_RED;
        case GL_RGBA32F: *type = GL_FLOAT, *bytes = 16; return GL_RGBA;
        default: fprintf(stderr, "[WebGL] buffer texture of format 0x%x\n", internal); *type = GL_UNSIGNED_BYTE, *bytes = 4; return GL_RGBA;
    }
}

/// Copies what changed of the buffer into its texture, which is bound. All within the GPU.
static void update_buffer_texture(BufferTexture* texture) {
    Buffer* buffer = buffer_of(texture->buffer);
    if (texture->version == buffer->version) return;
    unsigned changes = buffer->version - texture->version;
    texture->version = buffer->version;
    int type, bytes, format = format_of(texture->format, &type, &bytes), width = 1 << FETCH_WIDTH_SHIFT, row = width * bytes;
    int rows = (buffer->size + row - 1) / row;
    int64_t from = 0, to = buffer->size;
    glBindBuffer(GL_PIXEL_UNPACK_BUFFER, 0);
    if (texture->height != rows) {
        texture->height = rows;
        glTexImage2D(GL_TEXTURE_2D, 0, texture->format, width, rows, 0, format, type, NULL);
        glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, GL_NEAREST);
        glTexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, GL_NEAREST);
    } else if (changes <= CHANGES) {
        from = buffer->size, to = 0;
        for (unsigned i = 0; i < changes; i++) {
            unsigned at = (buffer->version - i) % CHANGES;
            if (buffer->changes[at].from < from) from = buffer->changes[at].from;
            if (buffer->changes[at].to > to) to = buffer->changes[at].to;
        }
    }
    int saved[4], names[4] = { GL_UNPACK_ALIGNMENT, GL_UNPACK_ROW_LENGTH, GL_UNPACK_SKIP_ROWS, GL_UNPACK_SKIP_PIXELS };
    for (int i = 0; i < 4; i++) { glGetIntegerv(names[i], &saved[i]); glPixelStorei(names[i], i ? 0 : 1); }
    glBindBuffer(GL_PIXEL_UNPACK_BUFFER, texture->buffer);
    // Whole rows, and what is in the last one.
    int first = from / row, last = to / row, rest = (buffer->size - (int64_t)last * row) / bytes;
    if (last > first) glTexSubImage2D(GL_TEXTURE_2D, 0, 0, first, width, last - first, format, type, (void*)(uintptr_t)((int64_t)first * row));
    if (rest > width) rest = width;
    if (rest > 0 && to > (int64_t)last * row) glTexSubImage2D(GL_TEXTURE_2D, 0, 0, last, rest, 1, format, type, (void*)(uintptr_t)((int64_t)last * row));
    glBindBuffer(GL_PIXEL_UNPACK_BUFFER, gl->unpack_buffer);
    for (int i = 0; i < 4; i++) glPixelStorei(names[i], saved[i]);
}

/// Before (or after) a draw: the buffer textures take the place of the 2D ones in their units.
static void bind_buffer_textures(bool before) {
    Program* program = existing(&gl->programs, gl->program);
    if (!program || !program->count) return;
    for (int i = 0; i < program->count; i++) {
        int unit = program->units[i], name = gl->texture_buffer[unit];
        glActiveTexture(GL_TEXTURE0 + unit);
        glBindTexture(GL_TEXTURE_2D, before ? name : gl->texture_2d[unit]);
        // Samplers aren't for buffer textures: one that filters would make the 2D texture unreadable.
        glBindSampler(unit, before ? 0 : gl->samplers[unit]);
        BufferTexture* texture = existing(&gl->buffer_textures, name);
        if (before && texture) update_buffer_texture(texture);
    }
    glActiveTexture(GL_TEXTURE0 + gl->active_unit);
}

GL(void, GL31C, glDrawArraysInstanced)(ENV, int mode, int first, int count, int instances) {
    set_base_vertex(0);
    bind_buffer_textures(true);
    glDrawArraysInstanced(mode, first, count, instances);
    bind_buffer_textures(false);
}
GL(void, GL32C, nglDrawElementsInstancedBaseVertex)(ENV, int mode, int count, int type, Address indices, int instances, int base) {
    set_base_vertex(base);
    bind_buffer_textures(true);
    glDrawElementsInstanced(mode, count, type, AT(void, indices), instances);
    bind_buffer_textures(false);
}
GL(void, GL14C, nglMultiDrawArrays)(ENV, int mode, Address first, Address count, int draws) {
    set_base_vertex(0);
    bind_buffer_textures(true);
    for (int i = 0; i < draws; i++) if (AT(int, count)[i]) glDrawArrays(mode, AT(int, first)[i], AT(int, count)[i]);
    bind_buffer_textures(false);
}
GL(void, GL32C, nglMultiDrawElementsBaseVertex)(ENV, int mode, Address count, int type, Address indices, int draws, Address base) {
    bind_buffer_textures(true);
    for (int i = 0; i < draws; i++) {
        if (!AT(int, count)[i]) continue;
        set_base_vertex(AT(int, base)[i]);
        glDrawElements(mode, AT(int, count)[i], type, AT(void, AT(Address, indices)[i]));
    }
    bind_buffer_textures(false);
}

// ---------------------------------------------------------------------------
// Textures
// ---------------------------------------------------------------------------

GL(void, GL13C, glActiveTexture)(ENV, int unit) { gl->active_unit = unit - GL_TEXTURE0; glActiveTexture(unit); }
GL(void, GL11C, glBindTexture)(ENV, int target, int name) {
    if (target == GL_TEXTURE_BUFFER_) { gl->texture_buffer[gl->active_unit] = name; return; }
    if (target == GL_TEXTURE_2D) gl->texture_2d[gl->active_unit] = name;
    glBindTexture(target, name);
}
BOTH(void, GL11C, nglGenTextures, glGenTextures, (int count, Address names), (count, names)) { glGenTextures(count, AT(GLuint, names)); }
BOTH(void, GL11C, nglDeleteTextures, glDeleteTextures, (int count, Address names), (count, names)) {
    for (int i = 0; i < count; i++) {
        int name = AT(int, names)[i];
        drop(&gl->buffer_textures, name);
        for (int unit = 0; unit < UNITS; unit++) {
            if (gl->texture_2d[unit] == name) gl->texture_2d[unit] = 0;
            if (gl->texture_buffer[unit] == name) gl->texture_buffer[unit] = 0;
        }
    }
    glDeleteTextures(count, AT(GLuint, names));
}
GL(void, GL31C, glTexBuffer)(ENV, int target, int format, int buffer) {
    BufferTexture* texture = entry(&gl->buffer_textures, gl->texture_buffer[gl->active_unit], sizeof(BufferTexture));
    if (texture->buffer == buffer && texture->format == format) return;
    *texture = (BufferTexture){ buffer, format, 0, buffer_of(buffer)->version - 1 };
}

/// WebGL wants a format and type that fit the internal format, also where there is no data.
static void fit_format(int internal, int* format, int* type) {
    switch (internal) {
        case GL_DEPTH_COMPONENT16: *format = GL_DEPTH_COMPONENT, *type = GL_UNSIGNED_SHORT; break;
        case GL_DEPTH_COMPONENT24: *format = GL_DEPTH_COMPONENT, *type = GL_UNSIGNED_INT; break;
        case GL_DEPTH_COMPONENT32F: *format = GL_DEPTH_COMPONENT, *type = GL_FLOAT; break;
        case GL_DEPTH24_STENCIL8: *format = GL_DEPTH_STENCIL, *type = GL_UNSIGNED_INT_24_8; break;
        case GL_DEPTH32F_STENCIL8: *format = GL_DEPTH_STENCIL, *type = GL_FLOAT_32_UNSIGNED_INT_24_8_REV; break;
        case GL_RGBA16F: *format = GL_RGBA, *type = GL_HALF_FLOAT; break;
        case GL_R11F_G11F_B10F: *format = GL_RGB, *type = GL_UNSIGNED_INT_10F_11F_11F_REV; break;
        case GL_RGB10_A2: *format = GL_RGBA, *type = GL_UNSIGNED_INT_2_10_10_10_REV; break;
        default: { int bytes; *format = format_of(internal, type, &bytes); }
    }
}
GL(void, GL11C, nglTexImage2D)(ENV, int target, int level, int internal, int width, int height, int border, int format, int type, Address data) {
    if (target == GL_PROXY_TEXTURE_2D) {
        int max;
        glGetIntegerv(GL_MAX_TEXTURE_SIZE, &max);
        bool fits = width <= max && height <= max;
        gl->proxy_width = fits ? width : 0, gl->proxy_height = fits ? height : 0;
        return;
    }
    if (!data && !gl->unpack_buffer && internal != GL_RGBA) fit_format(internal, &format, &type);
    glTexImage2D(target, level, internal, width, height, border, format, type, AT(void, data));
}
GL(void, GL11C, nglTexSubImage2D)(ENV, int target, int level, int x, int y, int width, int height, int format, int type, Address data) {
    glTexSubImage2D(target, level, x, y, width, height, format, type, AT(void, data));
}
/// Only of the proxy, for which Minecraft asks.
GL(void, GL11C, nglGetTexLevelParameteriv)(ENV, int target, int level, int name, Address value) {
    *AT(int, value) = target != GL_PROXY_TEXTURE_2D ? 0 : name == GL_TEXTURE_WIDTH ? gl->proxy_width : gl->proxy_height;
}
static bool is_parameter(int name) { return name != GL_LINE_WIDTH_BIAS; }
GL(void, GL11C, glTexParameteri)(ENV, int target, int name, int value) {
    if (target != GL_TEXTURE_BUFFER_ && is_parameter(name)) glTexParameteri(target, name, value);
}
GL(void, GL33C, glSamplerParameteri)(ENV, int sampler, int name, int value) { if (is_parameter(name)) glSamplerParameteri(sampler, name, value); }
GL(void, GL33C, glSamplerParameterf)(ENV, int sampler, int name, float value) { if (is_parameter(name)) glSamplerParameterf(sampler, name, value); }

// ---------------------------------------------------------------------------
// Shaders. They come from SPIRV-Cross in GLSL ES 3.00 (shaders.cpp), except for buffer textures.
// ---------------------------------------------------------------------------

typedef struct { char* text; size_t length, capacity; } Text;
static void add(Text* to, const char* from, size_t length) {
    if (to->length + length + 1 > to->capacity) { to->capacity = 2 * (to->length + length) + 256; to->text = realloc(to->text, to->capacity); }
    memcpy(to->text + to->length, from, length);
    to->text[to->length += length] = 0;
}
static bool is_word(char c) { return c == '_' || (c >= '0' && c <= '9') || (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z'); }

/// Writes texelFetch of buffer textures as one of 2D textures, and adds the base vertex to gl_VertexID.
static char* translate(const char* source, Shader* shader) {
    Text out = { 0 };
    char kind = 0;
    for (const char* at = source; *at;) {
        size_t line = strcspn(at, "\n");
        if (!strncmp(at, "#extension GL_EXT_texture_buffer", 32) || !strncmp(at, "#extension GL_OES_texture_buffer", 32)) { at += line; continue; }
        const char* end = at + line;
        while (at < end) {
            size_t length = 0;
            while (at + length < end && is_word(at[length])) length++;
            if (!length) { add(&out, at++, 1); continue; }
            #define IS(word) (length == sizeof word - 1 && !strncmp(at, word, length))
            if (IS("samplerBuffer") || IS("usamplerBuffer") || IS("isamplerBuffer")) {
                kind = *at == 's' ? ' ' : *at;
                add(&out, kind == ' ' ? "sampler2D" : *at == 'u' ? "usampler2D" : "isampler2D", kind == ' ' ? 9 : 10);
                const char* name = at + length;
                while (*name == ' ') name++;
                size_t size = 0;
                while (is_word(name[size])) size++;
                if (shader->count < MAX_FETCHED && size < 64) memcpy(shader->names[shader->count++], name, size);
            } else if (IS("texelFetch") && at[length] == '(') {
                bool of_buffer = false;
                for (int i = 0; i < shader->count; i++) {
                    size_t size = strlen(shader->names[i]);
                    if (!strncmp(at + length + 1, shader->names[i], size) && !is_word(at[length + 1 + size])) of_buffer = true;
                }
                add(&out, of_buffer ? "web_fetch" : "texelFetch", of_buffer ? 9 : 10);
            } else if (IS("gl_VertexID")) { shader->uses_vertex_id = true; add(&out, "(gl_VertexID + web_base_vertex)", 31); }
            else add(&out, at, length);
            at += length;
        }
        if (*at) add(&out, at++, 1);
    }
    if (!kind && !shader->uses_vertex_id) return out.text;
    // Behind the precisions, which are the last of the first lines that begin with #, or `precision`.
    char* place = out.text;
    for (char* at = out.text; *at;) {
        size_t line = strcspn(at, "\n");
        if (*at != '#' && *at != '\n' && strncmp(at, "precision", 9)) break;
        at += line + (at[line] != 0);
        place = at;
    }
    Text result = { 0 };
    add(&result, out.text, place - out.text);
    if (shader->uses_vertex_id) add(&result, "uniform int web_base_vertex;\n", 29);
    if (kind) {
        char function[200], prefix[2] = { kind == ' ' ? 0 : kind, 0 };
        int size = snprintf(function, sizeof function, "highp %svec4 web_fetch(highp %ssampler2D from, int i) { return texelFetch(from, ivec2(i & %d, i >> %d), 0); }\n",
            prefix, prefix, (1 << FETCH_WIDTH_SHIFT) - 1, FETCH_WIDTH_SHIFT);
        add(&result, function, size);
    }
    add(&result, place, strlen(place));
    free(out.text);
    return result.text;
}

GL(int, GL20C, glCreateShader)(ENV, int type) { return glCreateShader(type); }
GL(void, GL20C, nglShaderSource)(ENV, int name, int count, Address strings, Address lengths) {
    Text source = { 0 };
    for (int i = 0; i < count; i++) {
        const char* part = AT(char, AT(Address, strings)[i]);
        add(&source, part, lengths && AT(int, lengths)[i] >= 0 ? (size_t)AT(int, lengths)[i] : strlen(part));
    }
    drop(&gl->shaders, name);
    const char* text = translate(source.text, entry(&gl->shaders, name, sizeof(Shader)));
    glShaderSource(name, 1, &text, NULL);
    free(source.text);
    free((void*)text);
}
GL(void, GL20C, glCompileShader)(ENV, int name) {
    glCompileShader(name);
    int is_compiled;
    glGetShaderiv(name, GL_COMPILE_STATUS, &is_compiled);
    if (!is_compiled) {
        static char text[1 << 16];
        glGetShaderSource(name, sizeof text, NULL, text);
        fprintf(stderr, "[WebGL] this shader doesn't compile:\n%s\n", text);
    }
}
GL(void, GL20C, glDeleteShader)(ENV, int name) { drop(&gl->shaders, name); glDeleteShader(name); }
GL(int, GL20C, glCreateProgram)(ENV) {
    int name = glCreateProgram();
    Program* program = entry(&gl->programs, name, sizeof(Program));
    memset(program, 0, sizeof *program);
    program->base_vertex = -1;
    return name;
}
GL(void, GL20C, glAttachShader)(ENV, int name, int shader) {
    Program* program = entry(&gl->programs, name, sizeof(Program));
    Shader* attached = existing(&gl->shaders, shader);
    // A copy, as the shader may be gone when the program is linked.
    if (attached && program->shader_count < 2) program->shaders[program->shader_count++] = *attached;
    glAttachShader(name, shader);
}
GL(void, GL20C, glLinkProgram)(ENV, int name) {
    glLinkProgram(name);
    Program* program = entry(&gl->programs, name, sizeof(Program));
    for (int i = 0; i < program->shader_count; i++) {
        Shader* shader = &program->shaders[i];
        for (int j = 0; j < shader->count && program->count < MAX_FETCHED; j++) {
            int location = glGetUniformLocation(name, shader->names[j]);
            if (location >= 0) { program->locations[program->count] = location; program->units[program->count++] = 0; }
        }
        if (shader->uses_vertex_id) program->base_vertex = glGetUniformLocation(name, "web_base_vertex");
    }
}
GL(void, GL20C, glUseProgram)(ENV, int name) { gl->program = name; glUseProgram(name); }
GL(void, GL20C, glDeleteProgram)(ENV, int name) { drop(&gl->programs, name); glDeleteProgram(name); }
GL(void, GL20C, glUniform1i)(ENV, int location, int value) {
    Program* program = existing(&gl->programs, gl->program);
    if (program) for (int i = 0; i < program->count; i++) if (program->locations[i] == location) program->units[i] = value;
    glUniform1i(location, value);
}
GL(int, GL20C, nglGetUniformLocation)(ENV, int program, Address name) { return glGetUniformLocation(program, AT(char, name)); }
GL(int, GL31C, nglGetUniformBlockIndex)(ENV, int program, Address name) { return glGetUniformBlockIndex(program, AT(char, name)); }
GL(void, GL31C, glUniformBlockBinding)(ENV, int program, int block, int at) { glUniformBlockBinding(program, block, at); }
GL(void, GL20C, nglGetProgramiv)(ENV, int program, int name, Address value) { glGetProgramiv(program, name, AT(int, value)); }
GL(void, GL20C, nglGetShaderiv)(ENV, int shader, int name, Address value) { glGetShaderiv(shader, name, AT(int, value)); }
GL(void, GL20C, nglGetProgramInfoLog)(ENV, int program, int size, Address length, Address text) { glGetProgramInfoLog(program, size, AT(int, length), AT(char, text)); }
GL(void, GL20C, nglGetShaderInfoLog)(ENV, int shader, int size, Address length, Address text) { glGetShaderInfoLog(shader, size, AT(int, length), AT(char, text)); }

// ---------------------------------------------------------------------------
// Fences and timers. WebGL only tells whether the GPU is ready after a return to the browser, which a
// thread of Java's never does. Nobody has to wait: the buffers that are mapped are copies.
// ---------------------------------------------------------------------------

GL(int64_t, GL32C, glFenceSync)(ENV, int condition, int flags) { glFlush(); return 1; }
GL(int, GL32C, nglClientWaitSync)(ENV, int64_t sync, int flags, int64_t timeout) { return GL_ALREADY_SIGNALED; }
GL(void, GL32C, glDeleteSync)(ENV, int64_t sync) {}

static int64_t now(void) { return (int64_t)(emscripten_get_now() * 1e6); }
static int64_t timers[1 << 12];
static int last_timer;
/// The time of the processor, as WebGL doesn't have one of the GPU.
GL(void, GL33C, glQueryCounter)(ENV, int name, int target) { timers[name % (1 << 12)] = now(); }
BOTH(void, GL15C, nglGenQueries, glGenQueries, (int count, Address names), (count, names)) { for (int i = 0; i < count; i++) AT(int, names)[i] = ++last_timer; }
BOTH(void, GL15C, nglDeleteQueries, glDeleteQueries, (int count, Address names), (count, names)) {}
GL(void, GL15C, nglGetQueryObjectiv)(ENV, int query, int name, Address value) { *AT(int, value) = name == GL_QUERY_RESULT_ ? (int)timers[query % (1 << 12)] : 1; }
GL(void, GL33C, nglGetQueryObjectui64v)(ENV, int query, int name, Address value) { *AT(int64_t, value) = timers[query % (1 << 12)]; }

// ---------------------------------------------------------------------------
// What is asked of the context
// ---------------------------------------------------------------------------

FOR_JAVA(void, glGetIntegerv)(int name, Address values) {
    int* to = AT(int, values);
    switch (name) {
        case GL_MAJOR_VERSION: case GL_MINOR_VERSION: *to = 3; break;
        case GL_CONTEXT_PROFILE_MASK: *to = GL_CONTEXT_CORE_PROFILE_BIT; break;
        case GL_CONTEXT_FLAGS: case GL_NUM_EXTENSIONS: *to = 0; break;
        case GL_MAX_TEXTURE_BUFFER_SIZE_: glGetIntegerv(GL_MAX_TEXTURE_SIZE, to); *to <<= FETCH_WIDTH_SHIFT; break;
        default: glGetIntegerv(name, to);
    }
}
GL(void, GL11C, nglGetIntegerv)(ENV, int name, Address values) { java_glGetIntegerv(name, values); }
GL(void, GL32C, nglGetInteger64v)(ENV, int name, Address value) { if (name == GL_TIMESTAMP) *AT(int64_t, value) = now(); else glGetInteger64v(name, AT(GLint64, value)); }
GL(void, GL11C, nglGetFloatv)(ENV, int name, Address values) { glGetFloatv(name, AT(float, values)); }
FOR_JAVA(Address, glGetString)(int name) {
    if (name == GL_VERSION) return ADDRESS("3.3.0 (Core Profile) WebGL 2");
    if (name == GL_SHADING_LANGUAGE_VERSION) return ADDRESS("3.30");
    return ADDRESS(glGetString(name));
}
GL(Address, GL11C, nglGetString)(ENV, int name) { return java_glGetString(name); }
FOR_JAVA(Address, glGetStringi)(int name, int index) { return 0; }
GL(Address, GL30C, nglGetStringi)(ENV, int name, int index) { return 0; }
FOR_JAVA(int, glGetError)(void) { return glGetError(); }
GL(int, GL11C, glGetError)(ENV) { return glGetError(); }

// ---------------------------------------------------------------------------
// The same in both
// ---------------------------------------------------------------------------

GL(void, GL11C, glEnable)(ENV, int name) { if (web_gl_enable_indexed(name, -1, 1)) glEnable(name); }
GL(void, GL11C, glDisable)(ENV, int name) { if (web_gl_enable_indexed(name, -1, 0)) glDisable(name); }
GL(void, GL30C, glEnablei)(ENV, int name, int index) { web_gl_enable_indexed(name, index, 1); }
GL(void, GL30C, glDisablei)(ENV, int name, int index) { web_gl_enable_indexed(name, index, 0); }
GL(void, GL30C, glColorMaski)(ENV, int index, int r, int g, int b, int a) { web_gl_color_mask_indexed(index, r, g, b, a); }
GL(void, GL11C, glClear)(ENV, int mask) { glClear(mask); }
GL(void, GL11C, glClearColor)(ENV, float r, float g, float b, float a) { glClearColor(r, g, b, a); }
GL(void, GL11C, glClearDepth)(ENV, double depth) { glClearDepthf(depth); }
GL(void, GL11C, glClearStencil)(ENV, int value) { glClearStencil(value); }
BOTH(void, GL30C, nglClearBufferfv, glClearBufferfv, (int buffer, int index, Address value), (buffer, index, value)) { glClearBufferfv(buffer, index, AT(float, value)); }
GL(void, GL20C, glBlendEquationSeparate)(ENV, int rgb, int alpha) { glBlendEquationSeparate(rgb, alpha); }
GL(void, GL14C, glBlendFuncSeparate)(ENV, int a, int b, int c, int d) { glBlendFuncSeparate(a, b, c, d); }
GL(void, GL11C, glDepthFunc)(ENV, int function) { glDepthFunc(function); }
GL(void, GL11C, glDepthMask)(ENV, int on) { glDepthMask(on); }
GL(void, GL11C, glStencilMask)(ENV, int mask) { glStencilMask(mask); }
GL(void, GL20C, glStencilMaskSeparate)(ENV, int face, int mask) { glStencilMaskSeparate(face, mask); }
GL(void, GL20C, glStencilFuncSeparate)(ENV, int face, int function, int value, int mask) { glStencilFuncSeparate(face, function, value, mask); }
GL(void, GL20C, glStencilOpSeparate)(ENV, int face, int a, int b, int c) { glStencilOpSeparate(face, a, b, c); }
/// Lines and points instead of areas, which only its debug screens ask for, aren't there.
GL(void, GL11C, glPolygonMode)(ENV, int face, int mode) {}
GL(void, GL11C, glPolygonOffset)(ENV, float factor, float units) { glPolygonOffset(factor, units); }
GL(void, GL11C, glScissor)(ENV, int x, int y, int width, int height) { glScissor(x, y, width, height); }
GL(void, GL11C, glViewport)(ENV, int x, int y, int width, int height) { glViewport(x, y, width, height); }
GL(void, GL11C, glFinish)(ENV) { glFinish(); }
GL(void, GL11C, glPixelStorei)(ENV, int name, int value) { glPixelStorei(name, value); }
GL(void, GL11C, nglReadPixels)(ENV, int x, int y, int width, int height, int format, int type, Address to) { glReadPixels(x, y, width, height, format, type, AT(void, to)); }
GL(void, GL33C, glBindSampler)(ENV, int unit, int sampler) { gl->samplers[unit] = sampler; glBindSampler(unit, sampler); }
BOTH(void, GL33C, nglGenSamplers, glGenSamplers, (int count, Address names), (count, names)) { glGenSamplers(count, AT(GLuint, names)); }
BOTH(void, GL33C, nglDeleteSamplers, glDeleteSamplers, (int count, Address names), (count, names)) {
    for (int i = 0; i < count; i++) for (int unit = 0; unit < UNITS; unit++) if (gl->samplers[unit] == AT(int, names)[i]) gl->samplers[unit] = 0;
    glDeleteSamplers(count, AT(GLuint, names));
}
GL(void, GL30C, glBindFramebuffer)(ENV, int target, int name) { glBindFramebuffer(target, name); }
BOTH(void, GL30C, nglGenFramebuffers, glGenFramebuffers, (int count, Address names), (count, names)) { glGenFramebuffers(count, AT(GLuint, names)); }
BOTH(void, GL30C, nglDeleteFramebuffers, glDeleteFramebuffers, (int count, Address names), (count, names)) { glDeleteFramebuffers(count, AT(GLuint, names)); }
GL(void, GL30C, glFramebufferTexture2D)(ENV, int target, int attachment, int texture_target, int texture, int level) { glFramebufferTexture2D(target, attachment, texture_target, texture, level); }
GL(void, GL30C, glBlitFramebuffer)(ENV, int a, int b, int c, int d, int e, int f, int g, int h, int mask, int filter) { glBlitFramebuffer(a, b, c, d, e, f, g, h, mask, filter); }
BOTH(void, GL20C, nglDrawBuffers, glDrawBuffers, (int count, Address buffers), (count, buffers)) { glDrawBuffers(count, AT(GLenum, buffers)); }
GL(void, GL11C, glDrawBuffer)(ENV, int buffer) { glDrawBuffers(1, (GLenum*)&buffer); }

/// Any other name gets an address too, as with glXGetProcAddress.
static void not_available(void) { fprintf(stderr, "[WebGL] A function of OpenGL that isn't available was called.\n"); abort(); }
FOR_JAVA(Address, SDL_GL_GetProcAddress)(Address name) {
    void* found = dlsym(NULL, AT(char, name));
    return found ? ADDRESS(found) : strncmp(AT(char, name), "gl", 2) ? 0 : ADDRESS(not_available);
}

FOR_JAVA(Address, glXGetProcAddress)(Address name) { return java_SDL_GL_GetProcAddress(name); }
