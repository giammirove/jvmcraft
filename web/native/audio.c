// OpenAL, which Emscripten has on top of Web Audio.
#include "web.h"
#include <AL/al.h>
#include <AL/alc.h>
#include <stdio.h>
#include <string.h>

/// OpenAL has this list without a device too, Emscripten doesn't.
#define ALC_EXTENSION_LIST "ALC_SOFT_pause_device ALC_SOFT_HRTF"
/// Emscripten has it, but not in its list.
#define LINEAR_DISTANCE "AL_EXT_LINEAR_DISTANCE"
enum { HRTF_SOFT = 0x1992, HRTF_ID_SOFT = 0x1996 };

FOR_JAVA(Address, alcOpenDevice)(Address name) {
    ALCdevice* device = alcOpenDevice(AT(char, name));
    if (device) alcGetError(device); // it would have earlier errors, which weren't about this device
    return ADDRESS(device);
}
FOR_JAVA(int, alcCloseDevice)(Address device) { return alcCloseDevice(AT(ALCdevice, device)); }
FOR_JAVA(Address, alcCreateContext)(Address device, Address attributes) {
    // OpenAL skips those it doesn't know, for Emscripten they are errors. It also doesn't read them above 2 GB, where static data isn't.
    static ALCint known[16];
    int count = 0;
    for (ALCint* at = AT(ALCint, attributes); at && *at && count < 14; at += 2) switch (*at) {
        case ALC_FREQUENCY: case ALC_MONO_SOURCES: case ALC_STEREO_SOURCES: case HRTF_SOFT: case HRTF_ID_SOFT:
            known[count++] = at[0], known[count++] = at[1];
    }
    known[count] = 0;
    return ADDRESS(alcCreateContext(AT(ALCdevice, device), known));
}
FOR_JAVA(int, alcMakeContextCurrent)(Address context) { return alcMakeContextCurrent(AT(ALCcontext, context)); }
FOR_JAVA(void, alcProcessContext)(Address context) { alcProcessContext(AT(ALCcontext, context)); }
FOR_JAVA(void, alcSuspendContext)(Address context) { alcSuspendContext(AT(ALCcontext, context)); }
FOR_JAVA(void, alcDestroyContext)(Address context) { alcDestroyContext(AT(ALCcontext, context)); }
FOR_JAVA(Address, alcGetCurrentContext)(void) { return ADDRESS(alcGetCurrentContext()); }
FOR_JAVA(Address, alcGetContextsDevice)(Address context) { return ADDRESS(alcGetContextsDevice(AT(ALCcontext, context))); }
FOR_JAVA(int, alcIsExtensionPresent)(Address device, Address name) { return alcIsExtensionPresent(AT(ALCdevice, device), AT(char, name)); }
FOR_JAVA(int, alcGetEnumValue)(Address device, Address name) { return alcGetEnumValue(AT(ALCdevice, device), AT(char, name)); }
FOR_JAVA(int, alcGetError)(Address device) { return alcGetError(AT(ALCdevice, device)); }
FOR_JAVA(Address, alcGetString)(Address device, int name) {
    if (!device && name == ALC_EXTENSIONS) return ADDRESS(ALC_EXTENSION_LIST);
    // ALC_ENUMERATE_ALL_EXT: there is only one device.
    if (name == ALC_DEFAULT_ALL_DEVICES_SPECIFIER) name = ALC_DEFAULT_DEVICE_SPECIFIER;
    if (name == ALC_ALL_DEVICES_SPECIFIER) name = ALC_DEVICE_SPECIFIER;
    return ADDRESS(alcGetString(AT(ALCdevice, device), name));
}
FOR_JAVA(void, alcGetIntegerv)(Address device, int name, int size, Address values) { alcGetIntegerv(AT(ALCdevice, device), name, size, AT(int, values)); }

FOR_JAVA(int, alGetError)(void) { return alGetError(); }
FOR_JAVA(Address, alGetString)(int name) {
    static char extensions[1024];
    if (name != AL_EXTENSIONS) return ADDRESS(alGetString(name));
    snprintf(extensions, sizeof extensions, "%s " LINEAR_DISTANCE, alGetString(name));
    return ADDRESS(extensions);
}
FOR_JAVA(int, alIsExtensionPresent)(Address name) { return !strcmp(AT(char, name), LINEAR_DISTANCE) || alIsExtensionPresent(AT(char, name)); }
FOR_JAVA(int, alGetEnumValue)(Address name) { return alGetEnumValue(AT(char, name)); }
FOR_JAVA(int, alGetInteger)(int name) { return alGetInteger(name); }
FOR_JAVA(void, alGetIntegerv)(int name, Address values) { alGetIntegerv(name, AT(int, values)); }
FOR_JAVA(void, alEnable)(int name) { alEnable(name); }
FOR_JAVA(void, alDistanceModel)(int model) { alDistanceModel(model); }
FOR_JAVA(void, alGenBuffers)(int count, Address names) { alGenBuffers(count, AT(ALuint, names)); }
FOR_JAVA(void, alDeleteBuffers)(int count, Address names) { alDeleteBuffers(count, AT(ALuint, names)); }
FOR_JAVA(void, alBufferData)(int buffer, int format, Address data, int size, int frequency) { alBufferData(buffer, format, AT(void, data), size, frequency); }
FOR_JAVA(void, alGenSources)(int count, Address names) { alGenSources(count, AT(ALuint, names)); }
FOR_JAVA(void, alDeleteSources)(int count, Address names) { alDeleteSources(count, AT(ALuint, names)); }
FOR_JAVA(void, alSourcePlay)(int source) { alSourcePlay(source); }
FOR_JAVA(void, alSourcePause)(int source) { alSourcePause(source); }
FOR_JAVA(void, alSourceStop)(int source) { alSourceStop(source); }
FOR_JAVA(void, alSourceRewind)(int source) { alSourceRewind(source); }
FOR_JAVA(void, alSourceQueueBuffers)(int source, int count, Address names) { alSourceQueueBuffers(source, count, AT(ALuint, names)); }
FOR_JAVA(void, alSourceUnqueueBuffers)(int source, int count, Address names) { alSourceUnqueueBuffers(source, count, AT(ALuint, names)); }
FOR_JAVA(void, alSourcei)(int source, int name, int value) { alSourcei(source, name, value); }
FOR_JAVA(void, alSourcef)(int source, int name, float value) { alSourcef(source, name, value); }
FOR_JAVA(void, alSource3f)(int source, int name, float x, float y, float z) { alSource3f(source, name, x, y, z); }
FOR_JAVA(void, alSourcefv)(int source, int name, Address values) { alSourcefv(source, name, AT(float, values)); }
FOR_JAVA(void, alGetSourcei)(int source, int name, Address value) { alGetSourcei(source, name, AT(int, value)); }
FOR_JAVA(void, alGetSourcef)(int source, int name, Address value) { alGetSourcef(source, name, AT(float, value)); }
FOR_JAVA(void, alListenerf)(int name, float value) { alListenerf(name, value); }
FOR_JAVA(void, alListener3f)(int name, float x, float y, float z) { alListener3f(name, x, y, z); }
FOR_JAVA(void, alListenerfv)(int name, Address values) { alListenerfv(name, AT(float, values)); }
FOR_JAVA(Address, alGetProcAddress)(Address name) { extern void* dlsym(void*, const char*); return ADDRESS(dlsym(0, AT(char, name))); }
FOR_JAVA(Address, alcGetProcAddress)(Address device, Address name) { return java_alGetProcAddress(name); }

// Minecraft needs none of these, but LWJGL wants all of OpenAL 1.1 to be there.
FOR_JAVA(void, alBufferf)(int buffer, int param, float value) { alBufferf(buffer, param, value); }
FOR_JAVA(void, alBufferi)(int buffer, int param, int value) { alBufferi(buffer, param, value); }
FOR_JAVA(void, alDisable)(int capability) { alDisable(capability); }
FOR_JAVA(void, alDopplerFactor)(float value) { alDopplerFactor(value); }
FOR_JAVA(void, alDopplerVelocity)(float value) { alDopplerVelocity(value); }
FOR_JAVA(int, alGetBoolean)(int param) { return alGetBoolean(param); }
FOR_JAVA(void, alGetBooleanv)(int param, Address values) { alGetBooleanv(param, AT(ALboolean, values)); }
FOR_JAVA(void, alGetBuffer3f)(int buffer, int param, Address value1, Address value2, Address value3) { alGetBuffer3f(buffer, param, AT(ALfloat, value1), AT(ALfloat, value2), AT(ALfloat, value3)); }
FOR_JAVA(void, alGetBuffer3i)(int buffer, int param, Address value1, Address value2, Address value3) { alGetBuffer3i(buffer, param, AT(ALint, value1), AT(ALint, value2), AT(ALint, value3)); }
FOR_JAVA(void, alGetBufferf)(int buffer, int param, Address value) { alGetBufferf(buffer, param, AT(ALfloat, value)); }
FOR_JAVA(void, alGetBufferfv)(int buffer, int param, Address values) { alGetBufferfv(buffer, param, AT(ALfloat, values)); }
FOR_JAVA(void, alGetBufferi)(int buffer, int param, Address value) { alGetBufferi(buffer, param, AT(ALint, value)); }
FOR_JAVA(void, alGetBufferiv)(int buffer, int param, Address values) { alGetBufferiv(buffer, param, AT(ALint, values)); }
FOR_JAVA(double, alGetDouble)(int param) { return alGetDouble(param); }
FOR_JAVA(void, alGetDoublev)(int param, Address values) { alGetDoublev(param, AT(ALdouble, values)); }
FOR_JAVA(void, alGetFloatv)(int param, Address values) { alGetFloatv(param, AT(ALfloat, values)); }
FOR_JAVA(void, alGetListener3f)(int param, Address value1, Address value2, Address value3) { alGetListener3f(param, AT(ALfloat, value1), AT(ALfloat, value2), AT(ALfloat, value3)); }
FOR_JAVA(void, alGetListener3i)(int param, Address value1, Address value2, Address value3) { alGetListener3i(param, AT(ALint, value1), AT(ALint, value2), AT(ALint, value3)); }
FOR_JAVA(void, alGetListenerf)(int param, Address value) { alGetListenerf(param, AT(ALfloat, value)); }
FOR_JAVA(void, alGetListenerfv)(int param, Address values) { alGetListenerfv(param, AT(ALfloat, values)); }
FOR_JAVA(void, alGetListeneri)(int param, Address value) { alGetListeneri(param, AT(ALint, value)); }
FOR_JAVA(void, alGetListeneriv)(int param, Address values) { alGetListeneriv(param, AT(ALint, values)); }
FOR_JAVA(void, alGetSource3f)(int source, int param, Address value1, Address value2, Address value3) { alGetSource3f(source, param, AT(ALfloat, value1), AT(ALfloat, value2), AT(ALfloat, value3)); }
FOR_JAVA(void, alGetSource3i)(int source, int param, Address value1, Address value2, Address value3) { alGetSource3i(source, param, AT(ALint, value1), AT(ALint, value2), AT(ALint, value3)); }
FOR_JAVA(void, alGetSourcefv)(int source, int param, Address values) { alGetSourcefv(source, param, AT(ALfloat, values)); }
FOR_JAVA(void, alGetSourceiv)(int source, int param, Address values) { alGetSourceiv(source, param, AT(ALint, values)); }
FOR_JAVA(int, alIsEnabled)(int capability) { return alIsEnabled(capability); }
FOR_JAVA(void, alListener3i)(int param, int value1, int value2, int value3) { alListener3i(param, value1, value2, value3); }
FOR_JAVA(void, alListeneri)(int param, int value) { alListeneri(param, value); }
FOR_JAVA(void, alListeneriv)(int param, Address values) { alListeneriv(param, AT(ALint, values)); }
FOR_JAVA(void, alSourcePausev)(int n, Address sources) { alSourcePausev(n, AT(ALuint, sources)); }
FOR_JAVA(void, alSourcePlayv)(int n, Address sources) { alSourcePlayv(n, AT(ALuint, sources)); }
FOR_JAVA(void, alSourceRewindv)(int n, Address sources) { alSourceRewindv(n, AT(ALuint, sources)); }
FOR_JAVA(void, alSourceStopv)(int n, Address sources) { alSourceStopv(n, AT(ALuint, sources)); }
FOR_JAVA(void, alSpeedOfSound)(float value) { alSpeedOfSound(value); }
FOR_JAVA(int, alcCaptureCloseDevice)(Address device) { return alcCaptureCloseDevice(AT(ALCdevice, device)); }
FOR_JAVA(Address, alcCaptureOpenDevice)(Address devicename, int frequency, int format, int buffersize) { return ADDRESS(alcCaptureOpenDevice(AT(ALCchar, devicename), frequency, format, buffersize)); }
FOR_JAVA(void, alcCaptureSamples)(Address device, Address buffer, int samples) { alcCaptureSamples(AT(ALCdevice, device), AT(ALCvoid, buffer), samples); }
FOR_JAVA(void, alcCaptureStart)(Address device) { alcCaptureStart(AT(ALCdevice, device)); }
FOR_JAVA(void, alcCaptureStop)(Address device) { alcCaptureStop(AT(ALCdevice, device)); }
