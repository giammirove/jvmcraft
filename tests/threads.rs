//! Threads, locks and java.util.concurrent. The methods are in tests/classes/CLASS.java.

mod common;

java_tests! { returns_1:
    ParkProbe {
        test
    }
    TestCompletableFuture {
        testCrossThreadComplete testCrossThreadGet testConditionSignalCrossThread testWaitNotify
        testSelfDrainedExecutorCompletion testExecutorHoppingChunkStatus
        testRunTaskCounterLeakOnException testReentrantRunTaskCounterLeak test
        testGetAfterComplete testThenRun testThenApply testThenAccept testHandleWithResult
        testCompleteExceptionally testThenCompose testAllOf testCallbackAfterComplete testChain
    }
    TestThreading {
        testStartJoin testIsAlive testSynchronizedMutex testWaitNotifyBasic testNotifyAll
        testAtomicIncrement testSleepDuration testProducerConsumer testCountDownLatch
        testReentrantSync testJoinTimeout testNotifyOne testCurrentThread testVolatileVisibility
    }
    TestThreadStress {
        testBusySpinJoin testMultiWorkerJoin testProducerConsumerBusy testAsyncCompute
        testRapidStartJoin testDaemonThread testLockContention testJoinTimeoutExpires
    }
    TestThreadStress2 {
        testReentrantLockBasic testParkUnpark testParkUnparkCycles testConcurrentHashMap
        testBlockingQueue testThreadHandoff testTryLock testSharedArrayWrite testJoinChain
        testFairLock testRealVolatile testInterruptSleep
    }
}

java_tests! { same_as_hotspot:
    TestConcurrentAlloc {
        testConcurrentStringBuild testConcurrentArrayAlloc testConcurrentHashMap
        testConcurrentLambda
    }
    TestConcurrentStress2 {
        testAtomicIncrement testAtomicReferenceCAS testConcurrentArrayWrite testConcurrentQueue
        testSynchronizedCounter testConcurrentLambdaCreation testCopyOnWriteList
    }
}
