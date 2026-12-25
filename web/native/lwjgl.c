// The JNI methods of LWJGL that Minecraft uses: org.lwjgl.system and org.lwjgl.stb.
#include "web.h"
#include <unistd.h>
#include <dlfcn.h>
#include <errno.h>
#include <stdlib.h>
#include <stdio.h>

// MemoryAccessJNI has the addresses of the allocator's functions, whose sizes and results have 64 bits.
FOR_JAVA(Address, malloc)(Address size) { return ADDRESS(malloc(size)); }
FOR_JAVA(Address, calloc)(Address count, Address size) { return ADDRESS(calloc(count, size)); }
FOR_JAVA(Address, realloc)(Address at, Address size) { return ADDRESS(realloc(AT(void, at), size)); }
FOR_JAVA(void, free)(Address at) { free(AT(void, at)); }
FOR_JAVA(Address, aligned_alloc)(Address alignment, Address size) { return ADDRESS(aligned_alloc(alignment, size)); }
FOR_JAVA(Address, strlen)(Address text) { return strlen(AT(char, text)); }
FOR_JAVA(int, getpid)(void) { return getpid(); }

JNI(int, system_MemoryAccessJNI_getPointerSize)(ENV) { return 8; }
JNI(Address, system_MemoryAccessJNI_malloc)(ENV) { return ADDRESS(java_malloc); }
JNI(Address, system_MemoryAccessJNI_calloc)(ENV) { return ADDRESS(java_calloc); }
JNI(Address, system_MemoryAccessJNI_realloc)(ENV) { return ADDRESS(java_realloc); }
JNI(Address, system_MemoryAccessJNI_free)(ENV) { return ADDRESS(java_free); }
JNI(Address, system_MemoryAccessJNI_aligned_1alloc)(ENV) { return ADDRESS(java_aligned_alloc); }
JNI(Address, system_MemoryAccessJNI_aligned_1free)(ENV) { return ADDRESS(java_free); }

JNI(int, system_MemoryUtil_ngetPageSize)(ENV) { return 4096; }
JNI(int, system_MemoryUtil_ngetCacheLineSize)(ENV) { return 64; }

JNI(Address, system_libc_LibCStdlib_nmalloc)(ENV, Address size) { return java_malloc(size); }
JNI(Address, system_libc_LibCStdlib_ncalloc)(ENV, Address count, Address size) { return java_calloc(count, size); }
JNI(Address, system_libc_LibCStdlib_nrealloc)(ENV, Address at, Address size) { return java_realloc(at, size); }
JNI(void, system_libc_LibCStdlib_nfree)(ENV, Address at) { java_free(at); }
JNI(Address, system_libc_LibCStdlib_naligned_1alloc)(ENV, Address alignment, Address size) { return java_aligned_alloc(alignment, size); }
JNI(void, system_libc_LibCStdlib_naligned_1free)(ENV, Address at) { java_free(at); }
JNI(Address, system_libc_LibCString_nmemset__JIJ)(ENV, Address at, int value, Address size) { memset(AT(void, at), value, size); return at; }
JNI(Address, system_libc_LibCString_nmemcpy__JJJ)(ENV, Address to, Address from, Address size) { memcpy(AT(void, to), AT(void, from), size); return to; }
JNI(Address, system_libc_LibCString_nmemmove__JJJ)(ENV, Address to, Address from, Address size) { memmove(AT(void, to), AT(void, from), size); return to; }
JNI(Address, system_libc_LibCString_nstrlen)(ENV, Address text) { return java_strlen(text); }
JNI(Address, system_libc_LibCString_nstrerror)(ENV, int number) { return ADDRESS(strerror(number)); }
JNI(int, system_libc_LibCErrno_errno)(ENV) { return errno; }

JNI(Address, system_linux_DynamicLinkLoader_ndlopen)(ENV, Address path, int flags) { return ADDRESS(dlopen(AT(char, path), flags)); }
JNI(Address, system_linux_DynamicLinkLoader_ndlerror)(ENV) { return ADDRESS(dlerror()); }
JNI(Address, system_linux_DynamicLinkLoader_ndlsym)(ENV, Address library, Address name) { return ADDRESS(dlsym(AT(void, library), AT(char, name))); }
JNI(int, system_linux_DynamicLinkLoader_ndlclose)(ENV, Address library) { return dlclose(AT(void, library)); }
JNI(int, system_SharedLibraryUtil_getLibraryPath)(ENV, Address library, Address path, int size) {
    // As dladdr has it, with the 0 at its end; 0 if it isn't known.
    return snprintf(AT(char, path), size, "%s", *AT(const char*, library)) + 1;
}

// LWJGL keeps the functions of the thread's OpenGL context in a copy of the JNI function table, whose
// address it reads at the JNIEnv: both as Java sees them. Ours don't need it (gl.c), but it has to be there.
enum { RESERVED_COUNT = 4 };
static _Thread_local Address* thread_functions;
static _Thread_local Address thread_env;
static Address shared_functions[1024];

JNI(Address, system_ThreadLocalUtil_getThreadJNIEnv)(ENV) {
    if (!thread_env) thread_env = ADDRESS(thread_functions ? thread_functions : shared_functions);
    return ADDRESS(&thread_env);
}
static void function_missing(void) { fprintf(stderr, "[LWJGL] A function that is not available in the current context was called.\n"); abort(); }
JNI(Address, system_ThreadLocalUtil_getFunctionMissingAbort)(ENV) { return ADDRESS(function_missing); }
JNI(Address, system_ThreadLocalUtil_setupEnvData)(ENV, int count) {
    if (!thread_functions) {
        thread_functions = malloc(count * sizeof(Address));
        memcpy(thread_functions, shared_functions, count * sizeof(Address));
    }
    return thread_env = ADDRESS(thread_functions);
}

// ---------------------------------------------------------------------------
// stb
// ---------------------------------------------------------------------------

#define STB_IMAGE_IMPLEMENTATION
#define STB_IMAGE_WRITE_IMPLEMENTATION
#define STB_IMAGE_RESIZE_IMPLEMENTATION
#define STBI_NO_STDIO
#define STBI_WRITE_NO_STDIO
#include "stb_image.h"
#include "stb_image_write.h"
#include "stb_image_resize2.h"

JNI(void, stb_LibSTB_setupMalloc)(ENV, Address a, Address b, Address c, Address d, Address e, Address f) {}

JNI(Address, stb_STBImage_nstbi_1load_1from_1memory__JIJJJI)(ENV, Address data, int size, Address x, Address y, Address channels, int wanted) {
    return ADDRESS(stbi_load_from_memory(AT(stbi_uc, data), size, AT(int, x), AT(int, y), AT(int, channels), wanted));
}
JNI(int, stb_STBImage_nstbi_1info_1from_1memory__JIJJJ)(ENV, Address data, int size, Address x, Address y, Address channels) {
    return stbi_info_from_memory(AT(stbi_uc, data), size, AT(int, x), AT(int, y), AT(int, channels));
}
JNI(Address, stb_STBImage_nstbi_1failure_1reason)(ENV) { return ADDRESS(stbi_failure_reason()); }
JNI(void, stb_STBImage_nstbi_1image_1free)(ENV, Address image) { stbi_image_free(AT(void, image)); }

JNI(Address, stb_STBImageResize_nstbir_1resize_1uint8_1linear)(ENV, Address in, int in_w, int in_h, int in_stride, Address out, int out_w, int out_h, int out_stride, int layout) {
    return ADDRESS(stbir_resize_uint8_linear(AT(unsigned char, in), in_w, in_h, in_stride, AT(unsigned char, out), out_w, out_h, out_stride, layout));
}

typedef struct { Address function, context; } Writer;
static void write_to_java(void* writer, void* data, int size) {
    Writer* to = writer;
    jvmcraft_upcall(to->function, (Address[]){ to->context, ADDRESS(data), size });
}
// The addresses of its settings.
/// A function for zlib instead of stb's. None: Minecraft has none.
JNI(Address, stb_STBImageWrite_nstbi_1zlib_1compress)(ENV) { static Address compress; return ADDRESS(&compress); }
JNI(Address, stb_STBImageWrite_nstbi_1write_1png_1compression_1level)(ENV) { return ADDRESS(&stbi_write_png_compression_level); }
JNI(Address, stb_STBImageWrite_nstbi_1write_1force_1png_1filter)(ENV) { return ADDRESS(&stbi_write_force_png_filter); }
JNI(Address, stb_STBImageWrite_nstbi_1write_1tga_1with_1rle)(ENV) { return ADDRESS(&stbi_write_tga_with_rle); }
JNI(void, stb_STBImageWrite_nstbi_1flip_1vertically_1on_1write)(ENV, int on) { stbi_flip_vertically_on_write(on); }
JNI(int, stb_STBImageWrite_nstbi_1write_1png_1to_1func)(ENV, Address function, Address context, int w, int h, int channels, Address data, int stride) {
    Writer writer = { function, context };
    return stbi_write_png_to_func(write_to_java, &writer, w, h, channels, AT(void, data), stride);
}

// ---------------------------------------------------------------------------
// org.lwjgl.system.JNI: calls with Java arrays. Others go through java.lang.foreign.
// ---------------------------------------------------------------------------

typedef int (*GetVersion)(void* env);
JNI(int, system_jni_JNINativeInterface_GetVersion)(ENV) { return (*AT(GetVersion*, env))[4](AT(void, env)); }
