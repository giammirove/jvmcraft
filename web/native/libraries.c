// The native libraries: all are part of the module, so dlopen only knows their names, and dlsym
// has one table for all (made by web/build.sh from the names of our functions).
#include "web.h"
#include <stdlib.h>
#include <dlfcn.h>

typedef struct { const char* name; void* function; } Function;
extern const Function web_functions[];
extern const int web_function_count;

static const char* const LIBRARIES[] = {
    "liblwjgl.so", "liblwjgl_opengl.so", "liblwjgl_stb.so", "libSDL3.so", "libopenal.so", "libfreetype.so",
    "libshaderc.so", "libspirv-cross.so", "libGLX.so.0", "libjnidispatch.so", "libsyslookup.so",
};

static _Thread_local const char* error;

void* dlopen(const char* path, int flags) {
    if (!path) return (void*)web_functions;
    const char* slash = strrchr(path, '/');
    const char* file = slash ? slash + 1 : path;
    for (size_t i = 0; i < sizeof LIBRARIES / sizeof *LIBRARIES; i++)
        if (!strcmp(file, LIBRARIES[i])) return (void*)&LIBRARIES[i];
    error = "no such library in the page";
    return NULL;
}

static int compare(const void* name, const void* function) { return strcmp(name, ((const Function*)function)->name); }

void* dlsym(void* restrict library, const char* restrict name) {
    const Function* found = bsearch(name, web_functions, web_function_count, sizeof(Function), compare);
    if (!found) { error = "no such function in the page"; return NULL; }
    return found->function;
}

int dlclose(void* library) { return 0; }
char* dlerror(void) { const char* last = error; error = NULL; return (char*)last; }
// The rest of what the C library has together with dlerror, so that its own stays out.
void __dl_seterr(const char* text, const void* arguments) { error = text; }
void __dl_thread_cleanup(void) {}
