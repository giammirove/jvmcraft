//! Native methods, with the library of tests/native_jni_test. The methods are in tests/classes/CLASS.java.

mod common;

java_tests! { same_as_hotspot:
    TestJniDispatch {
        testDoubleLong testStringLength testFindClass testThrowFromNative probeNativeReturnLong
        probePureJavaFieldRoundTrip probeJniReadLiteralPeer testChainedPointerRoundTrip
        testObjectArrayMarshaling testDereferenceableRoundTrip testFullChainedJnaShape
        testRegisterNativesBinding
    }
}

/// Without the library the methods would return -100 on both.
#[test]
fn library_is_built() {
    let library = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/native_jni_test/target/release").join(std::env::consts::DLL_PREFIX.to_owned() + "jvmcraft_jni_test" + std::env::consts::DLL_SUFFIX);
    assert!(library.exists(), "run scripts/setup-tests.sh");
}

/// The functions of JNI, called by tests/native/jni_functions.c.
#[test]
fn jni_functions() {
    let library = std::fs::canonicalize("tests/native/libjni_functions.so").expect("run scripts/setup-tests.sh");
    common::prints_the_same("TestJniFunctions", &[library.to_str().unwrap()]);
}
