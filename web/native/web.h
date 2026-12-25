// What the native side of the page has in common.
//
// To Java this is Linux on x86-64: addresses have 64 bits, in arguments, results and structs. A function
// NAME of a C library is defined as `FOR_JAVA(type, NAME)(...)`, and found by `dlsym` (libraries.c).
#pragma once
#include <stdint.h>
#include <stdbool.h>
#include <string.h>

typedef uint64_t Address;

#ifdef __cplusplus
#define FOR_JAVA(type, name) extern "C" type java_##name
#define JNI(type, name) extern "C" type Java_org_lwjgl_##name
#else
#define FOR_JAVA(type, name) type java_##name
#define JNI(type, name) type Java_org_lwjgl_##name
#endif

/// The first two parameters of a static native method. References have 64 bits, too.
#define ENV Address env, Address class

#define AT(type, address) ((type*)(uintptr_t)(address))
#define ADDRESS(pointer) ((Address)(uintptr_t)(pointer))

#ifdef __cplusplus
extern "C"
#endif
/// Calls a function pointer that Java made. The arguments are numbers of 64 bits.
Address jvmcraft_upcall(Address stub, const Address* args);
