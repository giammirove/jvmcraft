// The parts of libffi that LWJGL needs to describe its callbacks, which java.lang.foreign makes. The structures
// and numbers are those of x86-64.
#include "web.h"
#include <stddef.h>

typedef struct { Address size; unsigned short alignment, type; Address elements; } Type;
typedef struct { int abi; unsigned count; Address arguments, result; unsigned bytes, flags; } CallInterface;
enum { UNIX64 = 2, WIN64 = 3, GNUW64 = 4, NONE = -1, OK = 0, BAD_ABI = 2 };

JNI(short, system_libffi_LibFFI_FFI_1TYPE_1DOUBLE)(ENV) { return 3; }
JNI(int, system_libffi_LibFFI_FFI_1WIN64)(ENV) { return WIN64; }
JNI(int, system_libffi_LibFFI_FFI_1GNUW64)(ENV) { return GNUW64; }
JNI(int, system_libffi_LibFFI_FFI_1UNIX64)(ENV) { return UNIX64; }
JNI(int, system_libffi_LibFFI_FFI_1EFI64)(ENV) { return WIN64; }
JNI(int, system_libffi_LibFFI_FFI_1SYSV)(ENV) { return NONE; }
JNI(int, system_libffi_LibFFI_FFI_1STDCALL)(ENV) { return NONE; }
JNI(int, system_libffi_LibFFI_FFI_1THISCALL)(ENV) { return NONE; }
JNI(int, system_libffi_LibFFI_FFI_1FASTCALL)(ENV) { return NONE; }
JNI(int, system_libffi_LibFFI_FFI_1MS_1CDECL)(ENV) { return NONE; }
JNI(int, system_libffi_LibFFI_FFI_1PASCAL)(ENV) { return NONE; }
JNI(int, system_libffi_LibFFI_FFI_1REGISTER)(ENV) { return NONE; }
JNI(int, system_libffi_LibFFI_FFI_1VFP)(ENV) { return NONE; }
JNI(int, system_libffi_LibFFI_FFI_1FIRST_1ABI)(ENV) { return UNIX64 - 1; }
JNI(int, system_libffi_LibFFI_FFI_1LAST_1ABI)(ENV) { return GNUW64 + 1; }
JNI(int, system_libffi_LibFFI_FFI_1DEFAULT_1ABI)(ENV) { return UNIX64; }

#define TYPE(name, id, size, alignment) \
    JNI(Address, system_libffi_LibFFI_nffi_1type_1##name)(ENV) { static const Type type = { size, alignment, id }; return ADDRESS(&type); }
TYPE(void, 0, 1, 1)
TYPE(uint8, 5, 1, 1)
TYPE(sint8, 6, 1, 1)
TYPE(uint16, 7, 2, 2)
TYPE(sint16, 8, 2, 2)
TYPE(uint32, 9, 4, 4)
TYPE(sint32, 10, 4, 4)
TYPE(uint64, 11, 8, 8)
TYPE(sint64, 12, 8, 8)
TYPE(uchar, 5, 1, 1)
TYPE(schar, 6, 1, 1)
TYPE(ushort, 7, 2, 2)
TYPE(sshort, 8, 2, 2)
TYPE(uint, 9, 4, 4)
TYPE(sint, 10, 4, 4)
TYPE(ulong, 11, 8, 8)
TYPE(slong, 12, 8, 8)
TYPE(float, 2, 4, 4)
TYPE(double, 3, 8, 8)
TYPE(longdouble, 4, 16, 16)
TYPE(pointer, 14, 8, 8)

JNI(int, system_libffi_FFICIF_offsets)(ENV, Address offsets) {
    const int members[] = { offsetof(CallInterface, abi), offsetof(CallInterface, count), offsetof(CallInterface, arguments),
        offsetof(CallInterface, result), offsetof(CallInterface, bytes), offsetof(CallInterface, flags), _Alignof(CallInterface) };
    memcpy(AT(int, offsets), members, sizeof members);
    return sizeof(CallInterface);
}
JNI(int, system_libffi_LibFFI_nffi_1prep_1cif)(ENV, Address at, int abi, int count, Address result, Address arguments) {
    if (abi != UNIX64) return BAD_ABI;
    *AT(CallInterface, at) = (CallInterface) { abi, count, arguments, result };
    return OK;
}
