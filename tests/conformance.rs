//! Test suites of others, which check themselves (scripts/setup-jdk-tests.sh).

mod common;

use common::{same_as_hotspot, succeeds};

/// Mauve: what MauveRunner runs of java.lang.
#[test]
fn mauve() { same_as_hotspot("gnu.testlet.MauveRunner", "runCurated") }

/// The JDK's tests of records and method handles.
#[test]
fn record_reflection() { succeeds(&[], "recordReflectionTest", &[]) }

#[test]
fn counted_loop_iteration_counts() { succeeds(&[], "test.java.lang.invoke.CountedLoopIterationCountsTest", &[]) }

/// A test for each class.
macro_rules! programs {
    ($suite:ident, $run:expr; $($(#[$attribute:meta])* $class:ident)*) => {
        #[allow(non_snake_case)]
        mod $suite {
            use super::*;
            $(#[test] $(#[$attribute])* fn $class() { ($run)(stringify!($class)) })*
        }
    };
}

// The JSR-166 TCK: java.util.concurrent.
programs! { tck, |class| succeeds(&[], "TckRunner", &[class]);
    // Atomics
    AtomicBooleanTest AtomicBoolean9Test AtomicIntegerTest AtomicInteger9Test
    AtomicIntegerArrayTest AtomicIntegerArray9Test AtomicIntegerFieldUpdaterTest AtomicLongTest
    AtomicLong9Test AtomicLongArrayTest AtomicLongArray9Test AtomicLongFieldUpdaterTest
    AtomicMarkableReferenceTest AtomicReferenceTest AtomicReference9Test AtomicReferenceArrayTest
    AtomicReferenceArray9Test AtomicReferenceFieldUpdaterTest AtomicStampedReferenceTest
    Atomic8Test
    // Locks & synchronizers
    CountDownLatchTest CyclicBarrierTest SemaphoreTest ExchangerTest PhaserTest LockSupportTest
    ReentrantLockTest ReentrantReadWriteLockTest StampedLockTest AbstractQueuedSynchronizerTest
    AbstractQueuedLongSynchronizerTest ThreadTest ThreadLocalTest TimeUnitTest TimeUnit8Test
    // Concurrent collections
    ConcurrentHashMapTest ConcurrentHashMap8Test ConcurrentLinkedDequeTest
    ConcurrentLinkedQueueTest ConcurrentSkipListMapTest ConcurrentSkipListSetTest
    ConcurrentSkipListSubMapTest ConcurrentSkipListSubSetTest CopyOnWriteArrayListTest
    CopyOnWriteArraySetTest ArrayBlockingQueueTest DelayQueueTest LinkedBlockingDequeTest
    LinkedBlockingDeque8Test LinkedBlockingQueueTest LinkedBlockingQueue8Test
    LinkedTransferQueueTest PriorityBlockingQueueTest PriorityQueueTest SynchronousQueueTest
    SynchronousQueue20Test AbstractQueueTest
    // Executors & futures
    FutureTaskTest CompletableFutureTest ExecutorsTest ExecutorCompletionServiceTest
    ExecutorCompletionService9Test AbstractExecutorServiceTest ThreadPoolExecutorTest
    ThreadPoolExecutorSubclassTest ScheduledExecutorTest ScheduledExecutorSubclassTest
    SubmissionPublisherTest
    // ForkJoin
    ForkJoinPoolTest ForkJoinPool9Test ForkJoinPool19Test ForkJoinPool20Test ForkJoinTaskTest
    CountedCompleterTest CountedCompleter8Test ForkJoinPool8Test ForkJoinTask8Test
    RecursiveActionTest RecursiveTaskTest
    // Adders, random, plain collections
    DoubleAccumulatorTest DoubleAdderTest LongAccumulatorTest LongAdderTest ThreadLocalRandomTest
    ThreadLocalRandom8Test SplittableRandomTest ArrayDequeTest ArrayDeque8Test ArrayListTest
    EntryTest HashMapTest HashtableTest LinkedHashMapTest LinkedListTest TreeMapTest TreeSetTest
    TreeSubMapTest TreeSubSetTest VectorTest
}

// The JDK's own tests of java.util.concurrent.
programs! { juc, |class| succeeds(&[], class, &[]);
    Arrive Basic Bug6571733 ConcurrentModification COWSubList Customized DistinctEntrySetElements
    EqualsRace ExplicitSet FickleRegister FlakyMutex Iterate IteratorWeakConsistency
    Lazy LostInterrupt NegativeTimeout
    #[ignore = "slow"] OOMEInAQS
    PermitOverflow PollUnexpired PrivilegedCallables RacingCows
    RacingReleases Serial ShutdownNowExecuteRace Starvation
    SwallowedInterruptedException Throw Throws TieredArriveLoops TimedAcquire Uniprocessor
    UnreferencedExecutor DecorateTask Invoke ModifyCorePoolSize ReadersUnlockAfterWriteUnlock
    ScheduledTickleService ThrowingTasks ToArray
    #[ignore = "slow"] BasicCancelTest
    #[ignore = "slow"] DoubleAdderDemo
    GCRetention
    #[ignore = "slow"] LongAdderDemo
    MapCheck
    #[ignore = "slow"] Stress
}

// Those that jtreg runs with options or arguments (their @modules and @run lines).

programs! { juc_open, |class| succeeds(&["--add-opens=java.base/java.util.concurrent=ALL-UNNAMED",
                                         "--add-opens=java.base/java.util.concurrent.locks=ALL-UNNAMED"], class, &[]);
    Fairness LastElement PhaseOverflow PollMemoryLeak RemoveLeak
}

#[test]
fn juc_remove_poll_race() { succeeds(&[], "RemovePollRace", &["1234"]) }

#[test]
#[ignore = "slow"]
fn juc_n_queens() { succeeds(&[], "NQueensCS", &["11"]) }

#[test]
fn juc_throwing_runnable() {
    succeeds(&["-Djava.util.concurrent.ForkJoinPool.common.exceptionHandler=ThrowingRunnable"], "ThrowingRunnable", &[]);
}

#[test]
fn juc_thread_less_common() {
    for property in ["parallelism=0", "threadFactory=ThreadLessCommon$NullForkJoinWorkerThreadFactory"] {
        succeeds(&[&format!("-Djava.util.concurrent.ForkJoinPool.common.{property}")], "ThreadLessCommon", &[]);
    }
}
