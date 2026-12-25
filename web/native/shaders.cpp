// shaderc, SPIRV-Tools and SPIRV-Cross, with which Minecraft compiles its shaders.
#include "web.h"
#include <stdlib.h>
#include <shaderc/shaderc.h>
#include <spirv-tools/libspirv.h>
#include <spirv_cross_c.h>

// ---------------------------------------------------------------------------
// shaderc
// ---------------------------------------------------------------------------

/// shaderc_include_result, as Java makes it.
struct IncludeResult { Address source_name, source_name_length, content, content_length, user_data; };

/// What Java gave for #include. One set is in use, by the one compiler; it stays.
struct Includes { Address resolve, release, user_data; };

static shaderc_include_result* resolve(void* data, const char* requested, int type, const char* requesting, size_t depth) {
    auto includes = (Includes*)data;
    Address args[] = { includes->user_data, ADDRESS(requested), (Address)type, ADDRESS(requesting), depth };
    Address from = jvmcraft_upcall(includes->resolve, args);
    auto java = AT(IncludeResult, from);
    return new shaderc_include_result {
        AT(char, java->source_name), (size_t)java->source_name_length, AT(char, java->content), (size_t)java->content_length, java,
    };
}

static void release(void* data, shaderc_include_result* result) {
    auto includes = (Includes*)data;
    Address args[] = { includes->user_data, ADDRESS(result->user_data) };
    jvmcraft_upcall(includes->release, args);
    delete result;
}

#define COMPILER(a) AT(struct shaderc_compiler, a)
#define OPTIONS(a) AT(struct shaderc_compile_options, a)
#define RESULT(a) AT(struct shaderc_compilation_result, a)

FOR_JAVA(Address, shaderc_compiler_initialize)() { return ADDRESS(shaderc_compiler_initialize()); }
FOR_JAVA(void, shaderc_compiler_release)(Address compiler) { shaderc_compiler_release(COMPILER(compiler)); }
FOR_JAVA(Address, shaderc_compile_options_initialize)() { return ADDRESS(shaderc_compile_options_initialize()); }
FOR_JAVA(void, shaderc_compile_options_release)(Address options) { shaderc_compile_options_release(OPTIONS(options)); }
FOR_JAVA(void, shaderc_compile_options_add_macro_definition)(Address options, Address name, Address name_length, Address value, Address value_length) {
    shaderc_compile_options_add_macro_definition(OPTIONS(options), AT(char, name), name_length, AT(char, value), value_length);
}
FOR_JAVA(void, shaderc_compile_options_set_auto_bind_uniforms)(Address options, int on) { shaderc_compile_options_set_auto_bind_uniforms(OPTIONS(options), on); }
FOR_JAVA(void, shaderc_compile_options_set_preserve_bindings)(Address options, int on) { shaderc_compile_options_set_preserve_bindings(OPTIONS(options), on); }
FOR_JAVA(void, shaderc_compile_options_set_generate_debug_info)(Address options) { shaderc_compile_options_set_generate_debug_info(OPTIONS(options)); }
FOR_JAVA(void, shaderc_compile_options_set_optimization_level)(Address options, int level) {
    shaderc_compile_options_set_optimization_level(OPTIONS(options), (shaderc_optimization_level)level);
}
FOR_JAVA(void, shaderc_compile_options_set_target_env)(Address options, int target, int version) {
    shaderc_compile_options_set_target_env(OPTIONS(options), (shaderc_target_env)target, version);
}
FOR_JAVA(void, shaderc_compile_options_set_include_callbacks)(Address options, Address resolver, Address releaser, Address user_data) {
    shaderc_compile_options_set_include_callbacks(OPTIONS(options), resolve, release, new Includes { resolver, releaser, user_data });
}
FOR_JAVA(Address, shaderc_compile_into_spv)(Address compiler, Address source, Address size, int kind, Address file, Address entry, Address options) {
    return ADDRESS(shaderc_compile_into_spv(COMPILER(compiler), AT(char, source), size, (shaderc_shader_kind)kind, AT(char, file), AT(char, entry), OPTIONS(options)));
}
FOR_JAVA(void, shaderc_result_release)(Address result) { shaderc_result_release(RESULT(result)); }
FOR_JAVA(Address, shaderc_result_get_length)(Address result) { return shaderc_result_get_length(RESULT(result)); }
FOR_JAVA(Address, shaderc_result_get_bytes)(Address result) { return ADDRESS(shaderc_result_get_bytes(RESULT(result))); }
FOR_JAVA(Address, shaderc_result_get_error_message)(Address result) { return ADDRESS(shaderc_result_get_error_message(RESULT(result))); }
FOR_JAVA(int, shaderc_result_get_compilation_status)(Address result) { return shaderc_result_get_compilation_status(RESULT(result)); }

// ---------------------------------------------------------------------------
// The validator
// ---------------------------------------------------------------------------

FOR_JAVA(Address, spvContextCreate)(int env) { return ADDRESS(spvContextCreate((spv_target_env)env)); }
FOR_JAVA(void, spvContextDestroy)(Address context) { spvContextDestroy(AT(spv_context_t, context)); }
FOR_JAVA(int, spvValidateBinary)(Address context, Address words, Address count, Address diagnostic) {
    spv_diagnostic made = nullptr;
    int result = spvValidateBinary(AT(spv_context_t, context), AT(uint32_t, words), count, diagnostic ? &made : nullptr);
    // spv_diagnostic_t: the position, the text, and whether it was one.
    struct Diagnostic { uint64_t position[3]; Address error; bool is_text; };
    if (made) {
        auto java = new Diagnostic { { made->position.line, made->position.column, made->position.index }, ADDRESS(made->error), made->isTextSource };
        *AT(Address, diagnostic) = ADDRESS(java);
    }
    return result;
}

// ---------------------------------------------------------------------------
// SPIRV-Cross. It is asked for GLSL 3.30, and writes that of WebGL 2.
// ---------------------------------------------------------------------------

#define CONTEXT(a) AT(struct spvc_context_s, a)
#define CROSS(a) AT(struct spvc_compiler_s, a)
#define TYPE(a) AT(const struct spvc_type_s, a)

/// Calls `function(..., pointer to a result)` and stores the result with 64 bits.
template <typename T, typename F> static int with_result(Address to, F function) {
    T value {};
    int error = function(&value);
    if (to) *AT(Address, to) = (Address)(uintptr_t)value;
    return error;
}

FOR_JAVA(int, spvc_context_create)(Address context) { return with_result<spvc_context>(context, [&](auto to) { return spvc_context_create(to); }); }
FOR_JAVA(void, spvc_context_destroy)(Address context) { spvc_context_destroy(CONTEXT(context)); }
FOR_JAVA(Address, spvc_context_get_last_error_string)(Address context) { return ADDRESS(spvc_context_get_last_error_string(CONTEXT(context))); }
FOR_JAVA(int, spvc_context_parse_spirv)(Address context, Address words, Address count, Address ir) {
    return with_result<spvc_parsed_ir>(ir, [&](auto to) { return spvc_context_parse_spirv(CONTEXT(context), AT(SpvId, words), count, to); });
}
FOR_JAVA(int, spvc_context_create_compiler)(Address context, int backend, Address ir, int mode, Address compiler) {
    return with_result<spvc_compiler>(compiler, [&](auto to) {
        return spvc_context_create_compiler(CONTEXT(context), (spvc_backend)backend, AT(struct spvc_parsed_ir_s, ir), (spvc_capture_mode)mode, to);
    });
}
FOR_JAVA(int, spvc_compiler_create_compiler_options)(Address compiler, Address options) {
    return with_result<spvc_compiler_options>(options, [&](auto to) { return spvc_compiler_create_compiler_options(CROSS(compiler), to); });
}
FOR_JAVA(int, spvc_compiler_options_set_bool)(Address options, int option, int value) {
    return spvc_compiler_options_set_bool(AT(struct spvc_compiler_options_s, options), (spvc_compiler_option)option, value);
}
FOR_JAVA(int, spvc_compiler_options_set_uint)(Address address, int option, int value) {
    auto options = AT(struct spvc_compiler_options_s, address);
    if (option == SPVC_COMPILER_OPTION_GLSL_VERSION) {
        spvc_compiler_options_set_bool(options, SPVC_COMPILER_OPTION_GLSL_ES, true);
        spvc_compiler_options_set_bool(options, SPVC_COMPILER_OPTION_GLSL_ES_DEFAULT_FLOAT_PRECISION_HIGHP, true);
        value = 300;
    }
    return spvc_compiler_options_set_uint(options, (spvc_compiler_option)option, value);
}
FOR_JAVA(int, spvc_compiler_install_compiler_options)(Address compiler, Address options) {
    return spvc_compiler_install_compiler_options(CROSS(compiler), AT(struct spvc_compiler_options_s, options));
}
FOR_JAVA(int, spvc_compiler_compile)(Address compiler, Address source) {
    return with_result<const char*>(source, [&](auto to) { return spvc_compiler_compile(CROSS(compiler), to); });
}
FOR_JAVA(int, spvc_compiler_set_entry_point)(Address compiler, Address name, int model) {
    return spvc_compiler_set_entry_point(CROSS(compiler), AT(char, name), (SpvExecutionModel)model);
}
FOR_JAVA(int, spvc_compiler_create_shader_resources)(Address compiler, Address resources) {
    return with_result<spvc_resources>(resources, [&](auto to) { return spvc_compiler_create_shader_resources(CROSS(compiler), to); });
}
FOR_JAVA(int, spvc_resources_get_resource_list_for_type)(Address resources, int type, Address list, Address size) {
    // spvc_reflected_resource. It stays, as the context that owns the list isn't known here: some hundred bytes for each shader.
    struct Resource { uint32_t id, base_type_id, type_id; Address name; };
    const spvc_reflected_resource* from = nullptr;
    size_t count = 0;
    int error = spvc_resources_get_resource_list_for_type(AT(struct spvc_resources_s, resources), (spvc_resource_type)type, &from, &count);
    auto to = (Resource*)calloc(count, sizeof(Resource));
    for (size_t i = 0; i < count; i++) to[i] = { from[i].id, from[i].base_type_id, from[i].type_id, ADDRESS(from[i].name) };
    *AT(Address, list) = ADDRESS(to);
    *AT(Address, size) = count;
    return error;
}
FOR_JAVA(int, spvc_compiler_get_decoration)(Address compiler, int id, int decoration) { return spvc_compiler_get_decoration(CROSS(compiler), id, (SpvDecoration)decoration); }
FOR_JAVA(int, spvc_compiler_get_binary_offset_for_decoration)(Address compiler, int id, int decoration, Address offset) {
    return spvc_compiler_get_binary_offset_for_decoration(CROSS(compiler), id, (SpvDecoration)decoration, AT(unsigned, offset));
}
FOR_JAVA(Address, spvc_compiler_get_name)(Address compiler, int id) { return ADDRESS(spvc_compiler_get_name(CROSS(compiler), id)); }
FOR_JAVA(void, spvc_compiler_set_name)(Address compiler, int id, Address name) { spvc_compiler_set_name(CROSS(compiler), id, AT(char, name)); }
FOR_JAVA(Address, spvc_compiler_get_type_handle)(Address compiler, int id) { return ADDRESS(spvc_compiler_get_type_handle(CROSS(compiler), id)); }
FOR_JAVA(int, spvc_compiler_get_declared_struct_size)(Address compiler, Address type, Address size) {
    return with_result<size_t>(size, [&](auto to) { return spvc_compiler_get_declared_struct_size(CROSS(compiler), TYPE(type), to); });
}
FOR_JAVA(int, spvc_type_get_array_dimension)(Address type, int dimension) { return spvc_type_get_array_dimension(TYPE(type), dimension); }
FOR_JAVA(int, spvc_type_get_num_array_dimensions)(Address type) { return spvc_type_get_num_array_dimensions(TYPE(type)); }
FOR_JAVA(int, spvc_type_get_basetype)(Address type) { return spvc_type_get_basetype(TYPE(type)); }
FOR_JAVA(int, spvc_type_get_vector_size)(Address type) { return spvc_type_get_vector_size(TYPE(type)); }
FOR_JAVA(int, spvc_type_get_image_dimension)(Address type) { return spvc_type_get_image_dimension(TYPE(type)); }
