/* The native half of tests/classes/TestJniFunctions.java: calls the functions of JNIEnv. */
#include <jni.h>
#include <pthread.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

static JavaVM *vm;
static jobject global;
static jweak weak;

#define F(ret, name) JNIEXPORT ret JNICALL Java_TestJniFunctions_##name
#define CLASS "TestJniFunctions"

JNIEXPORT jint JNICALL JNI_OnLoad(JavaVM *v, void *reserved) {
    JNIEnv *env;
    vm = v;
    if ((*v)->GetEnv(v, (void **)&env, JNI_VERSION_1_8) != JNI_OK) return JNI_ERR;
    /* Sees the class of the library's user, which isn't initialized by the boot loader. */
    if (!(*env)->FindClass(env, CLASS "$Point")) return JNI_ERR;
    return JNI_VERSION_1_8;
}

/* All kinds of arguments, more than fit in registers. */
F(jstring, arguments)(JNIEnv *env, jclass c, jboolean z, jbyte b, jchar ch, jshort s, jint i, jlong j, jfloat f, jdouble d,
        jobject o, jfloat f2, jfloat f3, jfloat f4, jfloat f5, jfloat f6, jfloat f7, jfloat f8, jdouble d2, jint i2, jlong j2) {
    char buf[300];
    snprintf(buf, sizeof buf, "%d %d %d %d %d %lld %g %g %d %g %g %g %g %g %g %g %g %d %lld", z, b, ch, s, i, (long long)j, f, d,
        o != NULL, f2, f3, f4, f5, f6, f7, f8, d2, i2, (long long)j2);
    return (*env)->NewStringUTF(env, buf);
}

/* A small result: garbage in the other bits of the register doesn't count. */
F(jboolean, returnBoolean)(JNIEnv *env, jclass c, jint i) { return (jboolean)i; }
F(jbyte, returnByte)(JNIEnv *env, jclass c, jint i) { return (jbyte)i; }
F(jchar, returnChar)(JNIEnv *env, jclass c, jint i) { return (jchar)i; }
F(jshort, returnShort)(JNIEnv *env, jclass c, jint i) { return (jshort)i; }
F(jfloat, returnFloat)(JNIEnv *env, jclass c, jfloat f) { return f * 2; }
F(jdouble, returnDouble)(JNIEnv *env, jclass c, jdouble d) { return d * 2; }

static jobject callV(JNIEnv *env, jobject o, jmethodID m, ...) {
    va_list args;
    va_start(args, m);
    jobject r = (*env)->CallObjectMethodV(env, o, m, args);
    va_end(args);
    return r;
}

/* Calls join(...) in three ways, virtual and not. */
F(jobjectArray, calls)(JNIEnv *env, jclass c, jobject o, jobject arg) {
    const char *sig = "(ZBCSIJFDLjava/lang/Object;D)Ljava/lang/String;";
    jclass base = (*env)->FindClass(env, CLASS "$Base");
    jmethodID m = (*env)->GetMethodID(env, base, "join", sig);
    jmethodID st = (*env)->GetStaticMethodID(env, c, "join", sig);
    jobjectArray r = (*env)->NewObjectArray(env, 5, (*env)->FindClass(env, "java/lang/String"), NULL);
    jvalue a[10];
    a[0].z = 5; a[1].b = -3; a[2].c = 0xfffe; a[3].s = -300; a[4].i = -70000; a[5].j = 1LL << 40; a[6].f = 1.5f; a[7].d = -2.25;
    a[8].l = arg; a[9].d = 1e100;
#define ARGS (jboolean)5, (jbyte)-3, (jchar)0xfffe, (jshort)-300, (jint)-70000, (jlong)1 << 40, 1.5f, -2.25, arg, 1e100
    (*env)->SetObjectArrayElement(env, r, 0, (*env)->CallObjectMethod(env, o, m, ARGS));
    (*env)->SetObjectArrayElement(env, r, 1, callV(env, o, m, ARGS));
    (*env)->SetObjectArrayElement(env, r, 2, (*env)->CallObjectMethodA(env, o, m, a));
    (*env)->SetObjectArrayElement(env, r, 3, (*env)->CallNonvirtualObjectMethod(env, o, base, m, ARGS));
    (*env)->SetObjectArrayElement(env, r, 4, (*env)->CallStaticObjectMethodA(env, c, st, a));
    return r;
}

/* The method of each type that a call can have. */
F(jstring, results)(JNIEnv *env, jclass c, jobject o) {
    char buf[300];
    jclass k = (*env)->GetObjectClass(env, o);
#define M(n, t) (*env)->GetMethodID(env, k, n, "()" t)
#define S(n, t) (*env)->GetStaticMethodID(env, k, n, "()" t)
    (*env)->CallVoidMethod(env, o, M("v", "V"));
    snprintf(buf, sizeof buf, "%d %d %d %d %d %lld %g %g | %d %lld %g %g %d",
        (*env)->CallBooleanMethod(env, o, M("z", "Z")), (*env)->CallByteMethod(env, o, M("b", "B")),
        (*env)->CallCharMethod(env, o, M("c", "C")), (*env)->CallShortMethod(env, o, M("s", "S")),
        (*env)->CallIntMethod(env, o, M("i", "I")), (long long)(*env)->CallLongMethod(env, o, M("j", "J")),
        (*env)->CallFloatMethod(env, o, M("f", "F")), (*env)->CallDoubleMethod(env, o, M("d", "D")),
        (*env)->CallStaticIntMethod(env, k, S("si", "I")), (long long)(*env)->CallStaticLongMethod(env, k, S("sj", "J")),
        (*env)->CallStaticFloatMethod(env, k, S("sf", "F")), (*env)->CallStaticDoubleMethod(env, k, S("sd", "D")),
        (*env)->CallStaticBooleanMethod(env, k, S("sz", "Z")));
    return (*env)->NewStringUTF(env, buf);
}

/* Adds one to each field of an object and each static one of its class. */
F(void, fields)(JNIEnv *env, jclass c, jobject o) {
    jclass k = (*env)->GetObjectClass(env, o);
    jfieldID f;
#define INC(T, n, sig) \
    f = (*env)->GetFieldID(env, k, n, sig); (*env)->Set##T##Field(env, o, f, (*env)->Get##T##Field(env, o, f) + 1); \
    f = (*env)->GetStaticFieldID(env, k, "s" n, sig); (*env)->SetStatic##T##Field(env, k, f, (*env)->GetStatic##T##Field(env, k, f) + 1);
    INC(Boolean, "z", "Z") INC(Byte, "b", "B") INC(Char, "c", "C") INC(Short, "s", "S")
    INC(Int, "i", "I") INC(Long, "j", "J") INC(Float, "f", "F") INC(Double, "d", "D")
    f = (*env)->GetFieldID(env, k, "o", "Ljava/lang/Object;");
    jobject v = (*env)->GetObjectField(env, o, f);
    jfieldID g = (*env)->GetStaticFieldID(env, k, "so", "Ljava/lang/Object;");
    (*env)->SetObjectField(env, o, f, (*env)->GetStaticObjectField(env, k, g));
    (*env)->SetStaticObjectField(env, k, g, v);
}

/* Constants of an interface are found through the class. */
F(jint, interfaceConstant)(JNIEnv *env, jclass c, jclass k) {
    return (*env)->GetStaticIntField(env, k, (*env)->GetStaticFieldID(env, k, "CONSTANT", "I"));
}

F(jobject, construct)(JNIEnv *env, jclass c, jint x, jlong y) {
    jclass k = (*env)->FindClass(env, CLASS "$Point");
    return (*env)->NewObject(env, k, (*env)->GetMethodID(env, k, "<init>", "(IJ)V"), x, y);
}
F(jobject, allocate)(JNIEnv *env, jclass c, jclass k) { return (*env)->AllocObject(env, k); }

F(void, lookUp)(JNIEnv *env, jclass c, jint kind, jclass k, jstring name, jstring sig) {
    const char *n = (*env)->GetStringUTFChars(env, name, NULL), *s = sig ? (*env)->GetStringUTFChars(env, sig, NULL) : NULL;
    switch (kind) {
        case 0: (*env)->GetMethodID(env, k, n, s); break;
        case 1: (*env)->GetStaticMethodID(env, k, n, s); break;
        case 2: (*env)->GetFieldID(env, k, n, s); break;
        case 3: (*env)->GetStaticFieldID(env, k, n, s); break;
        case 4: (*env)->FindClass(env, n); break;
    }
    (*env)->ReleaseStringUTFChars(env, name, n);
    if (s) (*env)->ReleaseStringUTFChars(env, sig, s);
}
F(jclass, findClass)(JNIEnv *env, jclass c, jstring name) {
    const char *n = (*env)->GetStringUTFChars(env, name, NULL);
    jclass r = (*env)->FindClass(env, n);
    (*env)->ReleaseStringUTFChars(env, name, n);
    return r;
}

F(jstring, classes)(JNIEnv *env, jclass c, jclass a, jclass b, jobject o) {
    char buf[100];
    snprintf(buf, sizeof buf, "%d %d %d %d %d", (*env)->IsAssignableFrom(env, a, b), (*env)->IsAssignableFrom(env, b, a),
        (*env)->IsInstanceOf(env, o, a), (*env)->IsInstanceOf(env, NULL, a), (*env)->IsSameObject(env, (*env)->GetObjectClass(env, o), a));
    return (*env)->NewStringUTF(env, buf);
}
F(jclass, superclass)(JNIEnv *env, jclass c, jclass k) { return (*env)->GetSuperclass(env, k); }
F(jobject, module)(JNIEnv *env, jclass c, jclass k) { return (*env)->GetModule(env, k); }
F(jclass, define)(JNIEnv *env, jclass c, jstring name, jobject loader, jbyteArray bytes) {
    const char *n = (*env)->GetStringUTFChars(env, name, NULL);
    jbyte *b = (*env)->GetByteArrayElements(env, bytes, NULL);
    jclass r = (*env)->DefineClass(env, n, loader, b, (*env)->GetArrayLength(env, bytes));
    (*env)->ReleaseByteArrayElements(env, bytes, b, JNI_ABORT);
    (*env)->ReleaseStringUTFChars(env, name, n);
    return r;
}

/* Exceptions. Returns what native code sees of them. */
F(jstring, exceptions)(JNIEnv *env, jclass c, jobject thrower) {
    char buf[200];
    jmethodID m = (*env)->GetMethodID(env, (*env)->GetObjectClass(env, thrower), "run", "()V");
    int before = (*env)->ExceptionCheck(env);
    (*env)->CallVoidMethod(env, thrower, m);
    int during = (*env)->ExceptionCheck(env);
    jthrowable t = (*env)->ExceptionOccurred(env);
    /* Allowed with an exception pending, and it stays. */
    jobject local = (*env)->NewLocalRef(env, t);
    (*env)->DeleteLocalRef(env, local);
    int still = (*env)->ExceptionCheck(env);
    (*env)->ExceptionClear(env);
    int after = (*env)->ExceptionCheck(env);
    jstring s = (*env)->CallObjectMethod(env, t, (*env)->GetMethodID(env, (*env)->GetObjectClass(env, t), "toString", "()Ljava/lang/String;"));
    const char *chars = (*env)->GetStringUTFChars(env, s, NULL);
    snprintf(buf, sizeof buf, "%d%d%d%d %s", before, during, still, after, chars);
    (*env)->ReleaseStringUTFChars(env, s, chars);
    return (*env)->NewStringUTF(env, buf);
}
F(void, rethrow)(JNIEnv *env, jclass c, jthrowable t) { (*env)->Throw(env, t); }
F(jint, throwNew)(JNIEnv *env, jclass c, jclass k, jstring message) {
    const char *m = message ? (*env)->GetStringUTFChars(env, message, NULL) : NULL;
    return (*env)->ThrowNew(env, k, m);
}

/* Strings. */
F(jstring, strings)(JNIEnv *env, jclass c, jstring s) {
    char buf[400];
    jboolean copy = 7;
    jsize len = (*env)->GetStringLength(env, s), utf = (*env)->GetStringUTFLength(env, s);
    const jchar *u = (*env)->GetStringChars(env, s, NULL);
    unsigned sum = 0;
    for (int i = 0; i < len; i++) sum = sum * 31 + u[i];
    (*env)->ReleaseStringChars(env, s, u);
    const char *b = (*env)->GetStringUTFChars(env, s, &copy);
    int n = snprintf(buf, sizeof buf, "%d %d %lld %zu %u %d:", len, utf, (long long)(*env)->GetStringUTFLengthAsLong(env, s), strlen(b), sum, copy);
    for (const char *p = b; *p; p++) n += snprintf(buf + n, sizeof buf - n, "%02x", (unsigned char)*p);
    (*env)->ReleaseStringUTFChars(env, s, b);
    return (*env)->NewStringUTF(env, buf);
}
F(jstring, copyString)(JNIEnv *env, jclass c, jstring s, jboolean utf) {
    jstring r;
    if (utf) {
        const char *b = (*env)->GetStringUTFChars(env, s, NULL);
        r = (*env)->NewStringUTF(env, b);
        (*env)->ReleaseStringUTFChars(env, s, b);
    } else {
        const jchar *u = (*env)->GetStringCritical(env, s, NULL);
        jchar copy[100];
        jsize len = (*env)->GetStringLength(env, s);
        memcpy(copy, u, len * sizeof(jchar));
        (*env)->ReleaseStringCritical(env, s, u);
        r = (*env)->NewString(env, copy, len);
    }
    return r;
}
F(jstring, stringRegion)(JNIEnv *env, jclass c, jstring s, jint start, jint len, jboolean utf) {
    jchar u[100];
    char b[300];
    if (utf) { b[0] = 0; (*env)->GetStringUTFRegion(env, s, start, len, b); }
    else (*env)->GetStringRegion(env, s, start, len, u);
    if ((*env)->ExceptionCheck(env)) return NULL;
    return utf ? (*env)->NewStringUTF(env, b) : (*env)->NewString(env, u, len);
}

/* Arrays: a new one of each type, twice the old values, and back to the old one in a mode. */
#define ARRAY(T, t) \
F(t##Array, T##s)(JNIEnv *env, jclass c, t##Array a, jint mode) { \
    jsize len = (*env)->GetArrayLength(env, a); \
    t##Array r = (*env)->New##T##Array(env, len); \
    t region[100]; \
    (*env)->Get##T##ArrayRegion(env, a, 0, len, region); \
    for (int i = 0; i < len; i++) region[i] += region[i]; \
    (*env)->Set##T##ArrayRegion(env, r, 0, len, region); \
    t *p = (*env)->Get##T##ArrayElements(env, a, NULL); \
    for (int i = 0; i < len; i++) p[i] = p[i] + 1; \
    (*env)->Release##T##ArrayElements(env, a, p, mode); \
    if (mode == JNI_COMMIT) (*env)->Release##T##ArrayElements(env, a, p, JNI_ABORT); \
    return r; \
}
ARRAY(Byte, jbyte) ARRAY(Char, jchar) ARRAY(Short, jshort) ARRAY(Int, jint) ARRAY(Long, jlong) ARRAY(Float, jfloat) ARRAY(Double, jdouble)
ARRAY(Boolean, jboolean)
F(void, critical)(JNIEnv *env, jclass c, jintArray a) {
    jint *p = (*env)->GetPrimitiveArrayCritical(env, a, NULL);
    p[0] = 77;
    (*env)->ReleasePrimitiveArrayCritical(env, a, p, 0);
}
F(void, arrayRegion)(JNIEnv *env, jclass c, jintArray a, jint start, jint len) { jint b[100] = {0}; (*env)->GetIntArrayRegion(env, a, start, len, b); }
F(void, newArray)(JNIEnv *env, jclass c, jint len) { (*env)->NewIntArray(env, len); }
F(jobjectArray, objectArray)(JNIEnv *env, jclass c, jint len, jclass k, jobject o) { return (*env)->NewObjectArray(env, len, k, o); }
F(jobject, elementAt)(JNIEnv *env, jclass c, jobjectArray a, jint i) { return (*env)->GetObjectArrayElement(env, a, i); }
F(void, setElementAt)(JNIEnv *env, jclass c, jobjectArray a, jint i, jobject o) { (*env)->SetObjectArrayElement(env, a, i, o); }

/* References. */
F(jstring, references)(JNIEnv *env, jclass c, jobject o) {
    char buf[100];
    jobject local = (*env)->NewLocalRef(env, o), g = (*env)->NewGlobalRef(env, o);
    jweak w = (*env)->NewWeakGlobalRef(env, o);
    int n = snprintf(buf, sizeof buf, "%d %d %d %d", (*env)->GetObjectRefType(env, local), (*env)->GetObjectRefType(env, g),
        (*env)->GetObjectRefType(env, w), (*env)->IsSameObject(env, g, w) && (*env)->IsSameObject(env, g, local));
    (*env)->DeleteGlobalRef(env, g);
    (*env)->DeleteWeakGlobalRef(env, w);
    n += snprintf(buf + n, sizeof buf - n, " %d", (*env)->PushLocalFrame(env, 16));
    jobject inner = NULL;
    for (int i = 0; i < 100; i++) inner = (*env)->NewLocalRef(env, o);
    jobject r = (*env)->PopLocalFrame(env, inner);
    snprintf(buf + n, sizeof buf - n, " %d %d %d %d", (*env)->IsSameObject(env, r, o), (*env)->IsSameObject(env, NULL, NULL),
        (*env)->EnsureLocalCapacity(env, 100), (*env)->PushLocalFrame(env, -1));
    return (*env)->NewStringUTF(env, buf);
}
F(void, keep)(JNIEnv *env, jclass c, jobject strong, jobject weakly) {
    global = (*env)->NewGlobalRef(env, strong);
    weak = (*env)->NewWeakGlobalRef(env, weakly);
}
F(jobject, kept)(JNIEnv *env, jclass c, jboolean strong) { return (*env)->NewLocalRef(env, strong ? global : weak); }
F(void, forget)(JNIEnv *env, jclass c) { (*env)->DeleteGlobalRef(env, global); (*env)->DeleteWeakGlobalRef(env, weak); }

/* Local references stay good while Java code moves the objects. */
F(jint, moving)(JNIEnv *env, jclass c, jobjectArray objects, jobject churn) {
    jobject locals[100];
    int good = 0, n = (*env)->GetArrayLength(env, objects);
    for (int i = 0; i < n; i++) locals[i] = (*env)->GetObjectArrayElement(env, objects, i);
    (*env)->CallVoidMethod(env, churn, (*env)->GetMethodID(env, (*env)->GetObjectClass(env, churn), "run", "()V"));
    for (int i = 0; i < n; i++) {
        jobject now = (*env)->GetObjectArrayElement(env, objects, i);
        good += (*env)->IsSameObject(env, now, locals[i]);
        (*env)->DeleteLocalRef(env, now);
    }
    return good;
}

/* Monitors. */
F(jint, enter)(JNIEnv *env, jclass c, jobject o) { return (*env)->MonitorEnter(env, o); }
F(jint, leave)(JNIEnv *env, jclass c, jobject o) { return (*env)->MonitorExit(env, o); }

/* Reflection: there and back. */
F(jobject, method)(JNIEnv *env, jclass c, jclass k, jobject m, jboolean isStatic) {
    return (*env)->ToReflectedMethod(env, k, (*env)->FromReflectedMethod(env, m), isStatic);
}
F(jobject, field)(JNIEnv *env, jclass c, jclass k, jobject f, jboolean isStatic) {
    return (*env)->ToReflectedField(env, k, (*env)->FromReflectedField(env, f), isStatic);
}

/* Direct buffers. */
F(jobject, buffer)(JNIEnv *env, jclass c, jint capacity) {
    char *p = malloc(capacity);
    for (int i = 0; i < capacity; i++) p[i] = (char)(i * 3);
    return (*env)->NewDirectByteBuffer(env, p, capacity);
}
F(jstring, inspect)(JNIEnv *env, jclass c, jobject b) {
    char buf[60];
    char *p = (*env)->GetDirectBufferAddress(env, b);
    snprintf(buf, sizeof buf, "%lld %d", (long long)(*env)->GetDirectBufferCapacity(env, b), p ? p[2] : -1);
    return (*env)->NewStringUTF(env, buf);
}

/* RegisterNatives. */
static jint first(JNIEnv *env, jclass c, jint i) { return i + 1000; }
F(jint, registerNatives)(JNIEnv *env, jclass c, jstring name) {
    const char *n = (*env)->GetStringUTFChars(env, name, NULL);
    JNINativeMethod m = {(char *)n, "(I)I", (void *)first};
    jint r = (*env)->RegisterNatives(env, c, &m, 1);
    (*env)->ReleaseStringUTFChars(env, name, n);
    return r;
}

static void *stranger(void *arg) {
    JNIEnv *env = (JNIEnv *)arg;
    *(jint *)arg = (*vm)->GetEnv(vm, (void **)&env, JNI_VERSION_1_8);
    return NULL;
}
F(jstring, versions)(JNIEnv *env, jclass c) {
    char buf[100];
    void *e;
    jint other = 1;
    JavaVM *v;
    pthread_t t;
    pthread_create(&t, NULL, stranger, &other);
    pthread_join(t, NULL);
    (*env)->GetJavaVM(env, &v);
    snprintf(buf, sizeof buf, "%x %d %d %d %d", (*env)->GetVersion(env), (*vm)->GetEnv(vm, &e, 0x77), (*vm)->GetEnv(vm, &e, JNI_VERSION_24), v == vm, other);
    return (*env)->NewStringUTF(env, buf);
}

/* A thread that Java didn't start. */
struct Guest { const char *name; jobject group, lock; int daemon, monitor, fail; char result[400]; };

static void *guest(void *arg) {
    struct Guest *g = arg;
    JNIEnv *env = NULL, *again = NULL;
    jint before = (*vm)->DetachCurrentThread(vm);
    JavaVMAttachArgs args = {JNI_VERSION_1_8, (char *)g->name, g->group};
    void *a = g->name || g->group ? &args : NULL;
    jint attached = g->daemon ? (*vm)->AttachCurrentThreadAsDaemon(vm, (void **)&env, a) : (*vm)->AttachCurrentThread(vm, (void **)&env, a);
    if (attached != JNI_OK) { snprintf(g->result, sizeof g->result, "attach %d", attached); return NULL; }
    jint twice = (*vm)->AttachCurrentThread(vm, (void **)&again, NULL);
    /* No Java method calls this: the system class loader finds the class. */
    jclass c = (*env)->FindClass(env, CLASS);
    jmethodID visit = c ? (*env)->GetStaticMethodID(env, c, "visit", "()Ljava/lang/String;") : NULL;
    jstring s = visit ? (*env)->CallStaticObjectMethod(env, c, visit) : NULL;
    char visited[250] = "nothing";
    if (s) (*env)->GetStringUTFRegion(env, s, 0, (*env)->GetStringLength(env, s), visited);
    if (g->monitor) (*env)->MonitorEnter(env, g->lock), (*env)->MonitorEnter(env, g->lock);
    if (g->fail) (*env)->ThrowNew(env, (*env)->FindClass(env, "java/lang/IllegalStateException"), "of a guest");
    jint detached = (*vm)->DetachCurrentThread(vm);
    snprintf(g->result, sizeof g->result, "%d %d %d %d %d %s | %d %d", before, attached, twice, env == again, c != NULL, visited, detached,
        (*vm)->GetEnv(vm, (void **)&env, JNI_VERSION_1_8));
    return NULL;
}
F(jstring, guest)(JNIEnv *env, jclass c, jstring name, jobject group, jboolean daemon, jobject lock, jboolean fail) {
    pthread_t t;
    struct Guest g = {.daemon = daemon, .monitor = lock != NULL, .fail = fail};
    if (name) g.name = (*env)->GetStringUTFChars(env, name, NULL);
    g.group = group ? (*env)->NewGlobalRef(env, group) : NULL;
    g.lock = lock ? (*env)->NewGlobalRef(env, lock) : NULL;
    pthread_create(&t, NULL, guest, &g);
    pthread_join(t, NULL);
    if (name) (*env)->ReleaseStringUTFChars(env, name, g.name);
    (*env)->DeleteGlobalRef(env, g.group);
    (*env)->DeleteGlobalRef(env, g.lock);
    return (*env)->NewStringUTF(env, g.result);
}
F(jint, detach)(JNIEnv *env, jclass c) { return (*vm)->DetachCurrentThread(vm); }
