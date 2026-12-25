// JNINativeInterface, whose functions have their numbers in the specification.
typedef void* (*GetPrimitiveArrayCritical)(void* env, Address array, void* is_copy);
typedef void (*ReleasePrimitiveArrayCritical)(void* env, Address array, void* at, int mode);

#define PIN(array) void* array##_at = array ? (*AT(GetPrimitiveArrayCritical*, env))[222](AT(void, env), array, NULL) : NULL;
#define UNPIN(array) if (array) (*AT(ReleasePrimitiveArrayCritical*, env))[223](AT(void, env), array, array##_at, 0);
