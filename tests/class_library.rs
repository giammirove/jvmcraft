//! Strings, collections, streams, numbers, files and processes. The methods are in tests/classes/CLASS.java.

mod common;

java_tests! { returns_1:
    TestBigIntegerIntrinsic {
        // implMultiplyToLen: (10^29) * (~10^29) = exact 60-digit known result
        testLargeMultiply
        // implSquareToLen: pow(2) takes the squaring branch and must match multiply(a, a) bit-exact
        testLargeSquare testModPow
        // shiftLeftImplWorker: shiftLeft(17) ≡ multiply(2^17)
        testShiftLeft
    }
    TestSlotBroadCoverage {
        // Array MH operations
        testArrayConstructorInt testArrayConstructorString testArrayLengthInt
        testArrayLengthObject testArrayLengthViaConstructor testArrayElementGetterInt
        testArrayElementSetterInt testArrayElementGetterString testArrayElementSetterString
        // Collections
        testHashMapPutGet testHashMapContainsKey testHashMapRemove testHashMapIteration
        testTreeMapOrder testTreeMapSubMap testArrayListAddGet testArrayListRemove
        testArrayListSort testLinkedListAddFirst testListOf testMapOf
        // Streams
        testStreamFilter testStreamMap testStreamReduce testStreamCount testStreamToArray
        testStreamMapToInt testStreamJoining
        // Reflection
        testMethodInvokeStatic testMethodInvokeVirtual testMethodInvokeOnList
        testConstructorNewInstance testConstructorNewInstanceArrayList testGetDeclaredFields
        testFieldGetSet
        // Proxy
        testProxyBasic testProxyMultipleMethods
        // Optional
        testOptionalPresent testOptionalEmpty testOptionalMap
        // Comparator
        testComparatorSort testComparatorReversed
    }
    TestSlotBroadCoverage2 {
        // String
        testStringBuilderAppend testStringBuilderInsert testStringBuilderReverse
        testStringBuilderDelete testStringBuilderReplace
        // String: format
        testStringFormatInt testStringFormatString testStringFormatFloat testStringFormatHex
        // String: split, replace
        testStringSplit testStringSplitLimit testStringReplaceAll testStringReplaceFirst
        // Regex
        testPatternMatchesSimple testMatcherFind testMatcherGroup testPatternSplit
        // Functional
        testFunctionAndThen testFunctionCompose testFunctionIdentity testPredicateAnd
        testPredicateOr testPredicateNegate testConsumerAndThen testUnaryOperator
        testBinaryOperator
        // Exceptions: multi-catch, try-with-resources, suppressed
        testMultiCatch testTryWithResources testTryWithResourcesException testSuppressedException
        testCustomException testFinallyAlwaysRuns testStackTrace
        // Atomic
        testAtomicIntegerBasic testAtomicIntegerCAS testAtomicIntegerIncrementAndGet
        testAtomicIntegerAddAndGet testAtomicIntegerGetAndSet testAtomicReferenceBasic
        testAtomicReferenceCAS testAtomicReferenceCASNull
        // Concurrent
        testConcurrentHashMapPutGet testConcurrentHashMapComputeIfAbsent
        testConcurrentHashMapPutIfAbsent
        // Concurrent: synchronizedList
        testSynchronizedList
    }
    TestHashDebug {
        testHash10 testHash20 testHash50 testHash100
    }
    TestHashNarrow {
        test60 test70 test80 test90
    }
    TestHashResize {
        testPutSize testContainsKey testGetCorrect
    }
    TestHashTrace {
        test13 test25 test48 test49
    }
    TestHashExact {
        test53 test54
    }
    TestHashTreeify {
        testNoTreeify testWithResize
    }
    TestHashInteger {
        testIntKeys100 testStringKeys100PreSized
    }
    TestStringHash {
        testHashCodes testEquals
    }
    TestStringFind {
        testFindCollision testFindWrongEquals
    }
    TestStringK0K54 {
        testLengths testCoder testDirectEquals testConcatEquals
    }
    TestStringLoop {
        testLoopStringsUnique testLoopHashCodes
    }
    TestStringIdentity {
        testValueIdentity
    }
    TestStringRefs {
        testIdentityHashes
    }
    TestStringSB {
        testWithStringBuilder
    }
    TestConcatTrace {
        testSingle54 testSequential testAfter54
    }
    TestConcatArray {
        testStoreInArray testStoreInLocal
    }
    TestHashBisect {
        test50 test52 test55 test57 test58 test59 test60
    }
    TestConcatN {
        test10 test20 test30 test40 test50 test53 test54 test55
    }
    TestSlotCharData {
        testToCharArraySpecial
    }
    TestSlotReflect {
        testMethodInvokeLongReturn
    }
    TestSlotDirectBuffer {
        testDirectBufferAddress testDirectBufferWriteRead testDirectBufferLong
        testByteArrayStream
    }
    TestZip {
        // java.util.zip.Deflater/Inflater natives (flate2-backed zlib)
        testRoundtrip testRawRoundtrip
    }
    TestSubtype {
        test
    }
    TestSlotRecordCodec {
        testRecordEquals testRecordHashCode testRecordToString testRecordAccessorMH
        testRecordList testNestedRecord
    }
    TestSlotRecordCodecStress {
        testFunctionComposition testMHAccessorDispatch testFactoryMH testInsertArguments
        testDeepConstruction testUnaryOperatorChain testStreamRecordLambda testLongDoubleArgsInMH
    }
}

java_tests! { same_as_hotspot:
    TestDeclaredClasses { testUnusedInnerClasses }
    TestNullPointerMessages { testFieldsAndCalls testArrays testLaterStackTrace }
    TestDefinedClasses { testInjectedInvoker testModuleOfProxy testDefinedTwice testHiddenClass }
    TestReflectiveCalls {
        testResults testArguments testSelection testExceptions testSignaturePolymorphic
        testSharedAnnotations testAccess
    }
    TestStringSpecific {
        testSpecificIndices testOnlyTwoStrings
    }
    TestStringRef {
        testValueArraySharing testFindFirstCorrupt testCheckImmediately
    }
    TestLongCorruption {
        testLongConcat testLongStaticMH testLongBoundMH testLongFieldMH testLongVirtualMH
        testLongMixedArgs testLongFilterReturn testLongArrayStore testLongHashMap
        testLongException
    }
    TestStringBuilderStress {
        testToString testResizeAndToString testCopyOfRange testFieldAccess testInterleaved
    }
    TestSlotPrintConcat {
        test1_printInt test2_printLong test3_printIntLong test6_splitConcatPrint
    }
    TestSlotCtor {
        testLongBoxUnbox testCtorWithLong
    }
    TestInteger {
        // Integer.toString(int) intrinsic correctness
        testIntegerToString
    }
    TestProcesses {
        exitCodes handles errors environment redirects
    }
}
