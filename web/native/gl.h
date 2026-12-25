#pragma once
#include "web.h"

/// What WebGL 2 doesn't keep for OpenGL 3.3 (gl.c), of one context.
typedef struct Context Context;
Context* web_gl_create_context(int width, int height);
void web_gl_destroy_context(Context* context);
void web_gl_make_current(Context* context);
Context* web_gl_current(void);
void web_gl_resize(Context* context, int width, int height);
/// The canvas of the context, for library.js.
int web_gl_handle(Context* context);
