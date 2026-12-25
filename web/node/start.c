// The start of the program in Node.
// Rust's `main` has another name than that of C compilers for WebAssembly, which Emscripten calls.
int rust_main(int argc, char** argv) __asm__("main");
int start(int argc, char** argv) __asm__("__main_argc_argv");
int start(int argc, char** argv) { return rust_main(argc, argv); }
