//! Bytecode, classes and calls. The methods are in tests/classes/CLASS.java.

mod common;

java_tests! { returns_1:
    TestArrayVirtual {
        testArrayFirst testObjectFirst testCloneThenGetClass
    }
    TestSlotBridgeMethods {
        testMissingBridge testFinalMethodBridge testGenericFinalBridge testGenericArgBridge
        testLostOverloadedMethod testOverloadedViaInterface testComparableBridge
        testIterableBridge testReturnTypeBridge
    }
    TestSlotFieldAccess {
        testReflectionFieldAccess testRecordComponentAccess testVarHandleArrayAccess
        testVarHandleFieldAccess testListOfWithRecords testFieldInheritance
        testMethodHandleFieldAccess testRecordCodecPattern
    }
    TestSlotJit {
        testSumLong testMulAccum testBitwise testShifts testLongArithmetic testCountdown
        testDivRem testNegate testIinc testArraySum testArrayFill testByteArray testArrayCopy
    }
    TestSlotJit2 {
        testObjectArrayScan testBackwardScan testObjectArrayCopyNonNull testLinearProbe
        testNestedCount testMaskedStore testLongArraySum testMultiExit testCharArrayHash
        testMinMax testRehash testFieldAccessLoop testLoopWithMethodCall
        testDoubleNestedObjectArray
    }
    TestICStress {
        testPolymorphicVirtual testInterfaceDispatch testLambdaChain testDeepVirtualChain
        testStreamPipeline testRepeatedStreams testMegamorphicInterface testFunctionComposition
        testPredicateChain testPolymorphicHashMap
    }
    TestICStress2 {
        testMillionPolymorphic testMillionInterfaceWithAlloc testRepeatedLambdaCreation
        testHashMapStringStress testCollectionIteratorStress testComparatorChain testDeepToString
    }
    TestClinitFailure {
        testClassNotFoundIsJavaException testErrorRethrownAsIs testRuntimeWrappedInEIIE
        // HotSpot Step 5: after a failed <clinit>, the class is in initialization_error state
        testSecondAccessThrowsNCDFE
    }
    TestInstanceofFast {
        subtypeTrue nonSubtypeFalse interfaceCheck nullAlwaysFalse arrayReceiver arrayCheckcast
        alternatingReceiver
    }
    TestIntegerCache {
        inRangeIdentity boundaryIdentity outOfRangeDistinct autoboxRoundTrip stableAcrossCalls
    }
    TestSlotInvokeInterface {
        testBasicInterface testInheritedInterface testDeepInheritance testMultipleInterfaces
        testDefaultMethod testInterfaceExtendsInterface testInterfaceCallInConstructor
        testCharSequenceLength testIterableInterface testComparableInterface
        testInterfaceOnArrayElement testLambdaInterface
    }
    TestSlotInvokeInterface2 {
        testLambdaFactoryInterface testStaticInitInterface testStreamInterface
        testGenericInterface testFunctionChainInterface testSpliteratorInterface
        testMapEntryInterface testNestedLambdaInterface testTriFunctionFactory
        testStreamBuilderForEach testCovariantReturn testAbstractDoesntDeclare
    }
    TestInvokeReturnStack {
        testDoubleCall
        // Drives IC into steady state with 1000 iterations
        testHotIcLoop
        // Same inherited int return but consumed by iadd, not iaload
        testInheritedIntInBinaryOp
        // Cat-2 return shape (Long.longValue)
        testInheritedLongReturn
        // Reference return shape (Object.toString)
        testInheritedRefReturn
    }
    TestPolymorphicDispatch {
        // invokevirtual on Shape across Square/Circle/Triangle (different vtable shapes)
        testInterleavedSiblingDispatch
        // invokevirtual on enum WITH per-constant bodies (E$1, E$2, E$3 are 3 klasses)
        testPerConstantEnumBodies
        // invokeinterface across Inc/Dec/Const implementations
        testInterleavedInterfaceDispatch
        // getfield through a parent-typed call against Base/Mid/Leaf instances
        testInterleavedFieldGet testInterleavedFieldPut
        // Cat-2 long return through Number on Long/Integer/Double wrappers
        testInterleavedCat2Return testVtableSlotMismatch
        // Inherited Object.equals across 3 different enum types
        testInheritedMethodAcrossEnums
    }
    TestSlotRecords {
        testRecordHashCode1 testRecordHashCode2 testRecordHashCodeDiffers testRecordEquals
        testRecordEqualsSelf testEmptyRecordEquals testEmptyRecordHashCode
    }
    TestResidentRecursion {
        // Infinite invokestatic recursion must surface a catchable StackOverflowError
        testStaticRecursionThrowsSOE
        // Infinite invokevirtual recursion must surface a catchable StackOverflowError
        testVirtualRecursionThrowsSOE testRecoversAfterSOE
    }
    TestGeneral {
        _instanceof
    }
    TestSlotInterface {
        testAnonymousClassReturn testCachedField testInterfaceDispatch
    }
    TestStaticNativeStack {
        testReceiverUnderStaticNative testTwoStaticNativesInSequence testStaticNativeAsArg
    }
    TestSwitchOnEnum {
        testDirectSwitch testStaticInitChain testEnumInstanceFields
        // Reference-typed instance field on an enum constant
        testEnumReferenceFields
        // End-to-end: switch on a reference-typed tag returned by an enum instance method
        testSwitchOnReferenceField
        // Tight-loop version
        testSwitchHotLoop
        // Lambda-dispatch version
        testSwitchViaLambda
        // Deep-recursion version
        testSwitchDeepStack
    }
    TestWorldgenHash {
        // Memoized recursive hashCode over a 2^40-shaped shared DAG
        testMemoizedDagHashCode
        // Plain record hashCode over a modest shared DAG (bounded call count)
        testRecordHashCodeBounded
        // Structural (HashMap, not identity) dedup of Ap2-shaped records with DOUBLE (cat-2) fields
        testStructuralDedupBounded
        // Isolation probes
        probeDoubleRecordEquals probeDoubleRecordHashEq probeDoubleRecordMapGet
        probeMixedRecordMapGet probeNestedRecordMapGet probeNestedSharedChildMapGet
    }
}

java_tests! { same_as_hotspot:
    ObjectMethodsTest {
        testEqualsC testEqualsEmpty testHashCodeC testHashCodeEmpty testToStringC testToStringEmpty exceptions
    }
    TestArrayLimits {
        arrays environment
    }
    TestFastFields {
        // HotSpot's digest of the values
        run
    }
    TestFieldLayout {
        // HotSpot's digest of the offsets and values
        run
    }
    TestPackedArrays {
        // Every element type through bytecodes, arraycopy, clone, reflection, Unsafe, VarHandles and buffers
        test
    }
    TestNestHost {
        lambdaOfMember hostOfMember privateOfMember annotationsOfConstructor annotationsOfComponents
    }
    TestReflectArrayGet {
        // java.lang.reflect.Array getters on every array type
        test
    }
    TestReferenceArrays {
        // HotSpot's digest of the output
        test
    }
    TestSlot {
        longRoundtrip createAndRead putGetLong putGetDouble callAndUseReturn multipleObjects
        longArray
    }
    TestSlotDeep {
        testWrapFactory testInheritedFieldStore testPassReturnToConstructor testDeepReturnChain
        testLongChain testLongObjectInterleaved testDupBeforeInit testLongFieldRoundtrip
        testObjectArrayRoundtrip testVirtualReturnSelf
    }
    TestSlotInvoke {
        testInvokeVirtualReturn testReturnPassedToConstructor testNewWrapInvoke
        testLongVirtualReturn testMultipleVirtualCalls testIndirectReturn
    }
    TestStackTraces {
        // HotSpot's digest of the output
        test
    }
    TestStackWalker {
        // java.lang.StackWalker (tests/classes/TestStackWalker.java)
        run
    }
    TestStaticFields {
        // HotSpot's digest of the output
        test
    }
    TestSyncMoved {
        run
    }
    TestWideStack {
        // HotSpot's digest of the values
        run
    }
}

/// Where the stack ends in the interpreter, and where compiled frames become interpreted ones there.
#[test]
fn stack_limits() {
    for options in [&["-Xint"][..], &["-XX:+DeoptimizeALot", "-XX:DeoptimizeALotInterval=7"]] { common::succeeds(options, "TestStackLimits", &[]); }
}

#[test]
fn classes_named_like_primitive_types() { common::prints_the_same("TestOneLetterClasses", &[]) }

#[test]
fn casts_and_array_setters() { common::prints_the_same("TestCastsAndArraySetters", &[]) }

#[test]
fn classes_through_their_loaders() { common::prints_the_same("TestLoaderResolution", &[]) }

#[test]
fn missing_classes() { common::prints_the_same("TestMissingClasses", &[]) }
