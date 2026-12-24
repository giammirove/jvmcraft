//! Lambda expressions. The methods are in tests/classes/CLASS.java.

mod common;

java_tests! { returns_1:
    TestSlotLambda {
        testSimpleLambda testLambdaCapture testMethodRefStatic testMethodRefInstance
        testStringConcat testLambdaInLoop testPredicateLambda testBiFunctionLambda
        testConsumerLambda testMultipleLambdaSites
    }
    TestSlotLambdaMetafactory {
        testAltMetafactoryBridge testRunnableMetafactory testSupplierMetafactory
        testCapturedArgMetafactory testBridgeMetafactory testBoxingMetafactory
    }
    TestSlotLambdaTranslation {
        testLambdas testBridges testBridgesImplicitSpecialization
        testBridgesExplicitSpecialization testMethodRefs testConstructorRef testPrivateMethodRef
        testArgCastingAdaptation testExtendsSAM testBoxToObject testPrimitiveWidening
        testUnboxing testBoxing testProtectedMethodRef
    }
}
