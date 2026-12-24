//! Method handles and what is built on them. The methods are in tests/classes/CLASS.java.

mod common;

java_tests! { returns_1:
    TestSlotCatchException {
        // MethodHandles.catchException (from CatchExceptionTest.java)
        testCatchNoThrow testCatchThrows testCatchWrongType testCatchMultiArg
    }
    TestSlotExactInvoker {
        // exactInvoker / invoker / dynamicInvoker (from MethodHandlesInvokersTest.java)
        testExactInvoker testExactInvokerSwitch testInvoker testDynamicInvoker
        testVolatileCallSite
    }
    TestSlotTryFinally {
        // MethodHandles.tryFinally (from TryFinallyTest.java)
        testTryFinallyNormal testTryFinallyException testTryFinallyVoid
    }
    TestSlotLoopCombinator {
        // Loop combinators (from LoopCombinatorTest.java)
        testWhileLoop testDoWhileLoop testCountedLoopParam testWhileLoopWithParam
    }
    TestSlotDropArguments {
        // MethodHandles.dropArguments (from DropArgumentsTest.java)
        testDropArguments testDropArgumentsToMatch testDropMultiple
    }
    TestSlotFilterArguments {
        // MethodHandles.filterArguments (from FilterArgumentsTest.java)
        testFilterSingleArg testFilterTwoArgs testFilterAtPosition1 testFilterStrings
    }
    TestSlotFoldArguments {
        // MethodHandles.foldArguments (from FoldTest.java)
        testFoldBasic testFoldAtPosition1 testFoldVoidCombiner
    }
    TestSlotPermuteArguments {
        // MethodHandles.permuteArguments (from PermuteArgsTest.java)
        testPermuteSwap testPermuteDuplicate testPermuteInts testPermuteDrop
    }
    TestSlotSpreadCollect {
        // asSpreader / asCollector (from SpreadCollectTest.java)
        testAsSpreader testAsSpreaderPartial testAsCollector testAsCollectorPrimitive
    }
    TestSlotInvokeWithArguments {
        // MethodHandle.invokeWithArguments (from InvokeWithArgumentsTest.java)
        testInvokeWithArgs testInvokeWithArgsStrings testInvokeWithArgsLong
        testInvokeWithArgsTooFew testInvokeWithArgsOnTransformed
    }
    TestSlotGuardWithTest {
        // MethodHandles.guardWithTest
        testGuardBasic testGuardWithNull testGuardConstant
    }
    TestSlotInsertArguments {
        // MethodHandles.insertArguments (from MethodHandlesInsertArgumentsTest.java)
        testInsertFirst testInsertMiddle testInsertMultiple testInsertMixed
    }
    TestSlotCollectArguments {
        // MethodHandles.collectArguments (from MethodHandlesCollectArgsTest.java)
        testCollectBasic testCollectAtPos1 testCollectMixedTypes
    }
    TestSlotAsType {
        // MethodHandle.asType / explicitCastArguments
        testWideningInt testBoxing testUnboxing testRefWidening testReturnBoxing
        testExplicitCastNarrowing
    }
    TestSlotLookup {
        // Lookup: findStatic, findVirtual, findConstructor, findGetter/Setter, bindTo
        testFindStatic testFindVirtual testFindConstructor testFindGetterSetter
        testFindStaticGetterSetter testBindTo
    }
    TestSlotVarHandle2 {
        // VarHandle: getAndSet, getAndAdd, compareAndExchange, volatile, long CAS
        testGetAndSet testGetAndAdd testCompareAndExchange testVolatileAccess testLongCAS
    }
    TestSlotLambda2 {
        // Lambda / streams / functional interfaces
        testStreamMap testStreamFilter testStreamReduce testComparatorLambda testMultiCapture
        testInstanceMethodRef testFunctionComposition
    }
    TestSlotStringConcat {
        // StringConcatFactory (makeConcatWithConstants)
        testConcatStrings testConcatStringInt testConcatMultiType testConcatLongDouble
        testConcatNull testConcatLoop
    }
    TestSlotStringConcatLong {
        testConcatLongObject testConcatTwoLongObjects testConcatRecordToString
    }
    TestSlotRecordToString {
        testRecordShort testRecordLongField testRecordTwoLongFields
    }
    TestSlotReflection {
        // Reflection: Method.invoke, Field.get/set, Constructor.newInstance
        testMethodInvokeStatic testMethodInvokeVirtual testMethodInvokeVoid testFieldGetSet
        testStaticFieldGetSet testConstructorNewInstance testClassForName
    }
    TestSlotMHCombinators {
        // FoldArguments (from OpenJDK FoldTest.java)
        testFold0a testFold1a
        // FilterArguments (from OpenJDK FilterArgumentsTest.java)
        testFilterArgs testFilterArgsPos1
        // DropArguments (from OpenJDK DropArgumentsTest.java)
        testDropArgs testDropArgsToMatch
        // PermuteArguments (from OpenJDK PermuteArgsReturnVoidTest.java)
        testPermuteArgs testPermuteDuplicate
        // TryFinally (from OpenJDK TryFinallyTest.java)
        testTryFinally testTryFinallyWithException
        // ConstantAndIdentity (from OpenJDK ConstantIdentityMHTest.java)
        testConstant testIdentity testIdentityString testZero testEmpty
        // CountedLoop (from OpenJDK CountedLoopIterationCountsTest.java)
        testCountedLoop testCountedLoopZeroIter
        // Loop factorial (from OpenJDK LoopCombinatorTest.java)
        testLoopFactorial
        // GuardWithTest
        testGuardWithTest
        // CatchException
        testCatchException
        // InsertArguments
        testInsertArguments testInsertArgumentsPos0
        // CollectArguments
        testCollectArguments
        // asSpreader / asCollector (from OpenJDK SpreadCollectTest.java)
        testAsSpreader testAsCollector
        // filterReturnValue
        testFilterReturnValue
        // Chained combinators
        testFoldThenFilter
        // invokeWithArguments
        testInvokeWithArguments
        // exactInvoker
        testExactInvoker
        // spreadInvoker
        testSpreadInvoker
        // bindTo
        testBindTo
        // asType widening
        testAsTypeWidening
    }
    TestSlotMHCombinators2x {
        // FoldArguments mixed types (OpenJDK FoldTest testFold0b/testFold1b)
        testFoldMixedPos0 testFoldMixedPos1
        // TryFinally void (OpenJDK TryFinallyTest testTryFinallyVoid)
        testTryFinallyVoid
        // TryFinally sublist (OpenJDK TryFinallyTest testTryFinallySublist)
        testTryFinallySublist
        // Loop with null init (OpenJDK LoopCombinatorTest testLoopNullInit)
        testLoopNullInit
        // CountedLoop boundary (OpenJDK CountedLoopIterationCountsTest)
        testCountedLoopBoundary testCountedLoopMinValue
        // PermuteArgs + fold + identity (OpenJDK PermuteArgsReturnVoidTest)
        testPermuteFoldIdentity testPermuteDropIdentity
        // asSpreader at position 0 (OpenJDK SpreadCollectTest example)
        testAsSpreaderPos0
        // asCollector at middle position
        testAsCollectorMiddle
        // filterReturnValue Object->String
        testFilterReturnValueObjToStr
        // guardWithTest with null
        testGuardWithTestNull
        // catchException specific type
        testCatchExceptionSpecific
        // insertArguments with long
        testInsertArgumentsLong
        // collectArguments with void combiner
        testCollectArgumentsVoid
        // Deep combinator chain
        testDeepChain
        // WhileLoop
        testWhileLoop
        // DoWhileLoop
        testDoWhileLoop
        // IteratedLoop
        testIteratedLoop
    }
    TestSlotMHOpenJDK2 {
        // From FoldTest.java: foldArguments at position 1
        testFoldAtPosition1 testFoldMixedTypes
        // From ConstantIdentityMHTest.java: zero() and empty()
        testZeroAndEmpty
        // From DropArgumentsTest.java: dropArgumentsToMatch
        testDropArgumentsToMatch
        // From TryFinallyTest.java: tryFinally with sublist args
        testTryFinallySublist
        // From LoopCombinatorTest.java: raw MethodHandles.loop factorial
        testLoopFactorial
        // From JavaDocExamplesTest.java: asVarargsCollector
        testAsVarargsCollector
        // From JavaDocExamplesTest.java: asFixedArity
        testAsFixedArity
        // From JDK 17+ MethodHandles.tableSwitch
        testTableSwitch
        // From FilterArgumentsTest.java: multi-type filter with order tracking
        testFilterArgumentsMultiType
        // From JavaDocExamplesTest.java: testMethodHandlesSummary
        testMethodHandlesSummary
        // From JavaDocExamplesTest.java: testAsTypeCornerCases
        testAsTypeCornerCases
    }
    TestSlotMHSetter {
        // MH direct setters (findSetter/findGetter)
        testDirectMHSet testMHSetTwice testMultipleSetters testGetterThenSetter testAsTypeSetter
    }
    TestSlotMHChain {
        // MH chain (FieldAccessor-style asType adapted setters)
        testAdaptedSetterTwice testMultipleAdaptedSetters testFactoryThenAdaptedSetter
    }
    TestHolderDispatch {
        // Holder dispatch arity (int/long field setters via Unsafe)
        testIntFieldSetter testLongFieldSetter testIntFieldSetterAdapted testMixedFieldSetters
    }
    TestClassData {
        // classData (LambdaForm hidden class embedded constants)
        testClassDataRoundtrip testTwoAdaptedMHs testFieldSetterClassData
    }
    TestSlotMHLinkTo {
        // linkTo* dispatch (virtual, interface, static, BoundMH)
        testVirtualDispatch testInterfaceDispatch testStaticDispatch testBoundReceiver
        testBoundMultipleArgs testReturnAdaptation
    }
    TestLinkToCat2 {
        // linkToStatic via DMH$Holder.invokeStatic with cat-2 (long/double) args.
        // Guards the push_link_to_args -> exec_native_link_to path where the holder
        // arg representation (2 slots per cat-2) differs from the linkTo
        // representation (1 slot per cat-2). A stride bug here corrupts the args.
        testStaticLong testStaticDouble testStaticMixed testOneLong
    }
}

java_tests! { returns_1:
    TestSlotFieldSet {
        // Field.set via MH-based FieldAccessor (MethodHandleObjectFieldAccessorImpl)
        testSingleFieldSet testDoubleFieldSet testMultiFieldSet testMultiFieldSetTwice
        testMethodInvokeThenFieldSet testMethodInvokeThenMultiFieldSet
    }
    TestSlotFieldSetDeep {
        // Deep Field.set
        testFieldSetReuseAccessor testFactoryThenTripleFieldSet testInterleavedInvokeAndSet
    }
    TestSlotFieldAccessor {
        // FieldAccessor hierarchy
        testInheritedFieldSet testWalkHierarchyFields testFactoryThenHierarchyWalk
        testGetSetInterleaved
    }
    TestReproLog4j2 {
        // PluginBuilder reproduction
        test
    }
    TestFailing {
        // Cross-class Field.set (same accessor, no corruption)
        testCrossClassFieldSet testInsertArguments testCollectArguments testCountedLoop
        testAsFixedArity
    }
    TestSlotFieldShadow {
        // Field shadowing: subclass declares field with same name but different type (JLS §8.3)
        testBasicFieldShadow testCharSequenceFieldShadow testThreeLevelShadow testMatcherPattern
    }
    TestSlotVarHandle {
        testCasNullToValue testCasValueToNull testCasFails testCasLong testLazyInit testTwoFields
    }
    TestSlotJavaDocExamples {
        testFindVirtualInvokeExact testFindVirtualInterface testPermuteArguments
        testDropArguments testFilterArguments testFoldArguments testAsSpreader testAsCollector
        testIdentityAndConstant
    }
    TestSlotMHOpenJDK {
        testFoldArguments testDropArguments testInvokeWithArguments testPermuteArguments
        testFilterArguments testGuardWithTest
    }
    TestSlotVarHandleByteArray {
        testGetSetInt testGetSetLong testGetSetShort testArrayVarHandle testArrayCAS
        testObjectArrayVarHandle
    }
}

java_tests! { same_as_hotspot:
    TestLinkToStress {
        testConcatStatic testStaticMH testVirtualMH testFieldMH testStaticFieldMH
        testMixedPrimitives testInterfaceMH testBoundMH
    }
    TestLinkToDispatch {
        testInsertArgs testFilterReturn testFilterArgs testPermute testGuardWithTest
        testWideArity testMixedLongInt testVirtualDispatch testConcatVariety testAsTypeConvert
    }
    FoldTest in "test.java.lang.invoke" {
        testFold0a testFold1a testFold0b testFold1b testFoldArgumentsExample
    }
    LoopCombinatorTest in "test.java.lang.invoke" {
        testLoopFac testWhileLoopNoIteration testCountedLoop testDoWhileVoidInit
    }
    FilterArgumentsTest in "test.java.lang.invoke" {
        testFilterA_B_C testFilterA_B testFilterB_C testFilterB testFilterC
    }
}
