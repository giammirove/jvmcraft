//! logTag.hpp: the tags, and the combinations of them that HotSpot's messages have.

/// LOG_TAG_LIST, without those of debug builds
pub(super) static TAGS: [&str; 179] = [
    "add", "age", "alloc", "annotation", "aot", "arguments", "array", "attach", "barrier", "blocks", "bot",
    "breakpoint", "bytecode", "cause", "cds", "census", "class", "classhisto", "cleanup", "codecache",
    "compaction", "compilation", "condy", "constantpool", "constraints", "container",
    "continuations", "coops", "cpu", "cset", "data", "datacreation", "dcmd", "decoder", "defaultmethods",
    "deoptimization", "dependencies", "director", "dump", "dynamic", "ergo", "event",
    "exceptions", "exit", "fastlock", "finalizer", "fingerprint", "free", "freelist", "gc",
    "handshake", "hashtables", "heap", "heapdump", "humongous", "ihop", "iklass",
    "indy", "init", "inlinecache", "inlining", "install", "interpreter", "itables", "jfr", "jit", "jmethod",
    "jni", "jvmci", "jvmti", "lambda", "library", "link", "liveness", "load", "loader", "logging", "malloc",
    "map", "mark", "marking", "membername", "memops", "metadata", "metaspace", "methodcomparator",
    "methodhandles", "methodtrace", "mirror", "mmu", "module", "monitorinflation", "monitormismatch",
    "monitortable", "native", "nestmates", "nmethod", "nmt", "normalize", "numa", "objecttagging", "obsolete",
    "oldobject", "oom", "oopmap", "oops", "oopstorage", "os", "owner", "page", "pagesize", "parser", "patch",
    "path", "perf", "periodic", "phases", "plab", "placeholders", "preempt", "preorder", "preview",
    "promotion", "ptrqueue", "purge", "record", "redefine", "ref", "refine", "region", "reloc", "remset",
    "resolve", "safepoint", "sampling", "scavenge", "sealed", "setting", "smr", "stackbarrier", "stackmap",
    "stacktrace", "stackwalk", "start", "startup", "startuptime", "state", "stats", "streaming",
    "stringdedup", "stringtable", "stubs", "subclass", "survivor", "suspend", "sweep", "symboltable",
    "system", "table", "task", "thread", "throttle", "timer", "tlab", "tracking", "training", "trimnative",
    "unload", "unmap", "unshareable", "update", "valuebasedclasses", "verification", "verify",
    "vmmutex", "vmoperation", "vmthread", "vtables", "vtablestubs",
];

pub(super) static TAG_SETS: [&str; 252] = [
    "aot", "aot+class", "aot+codecache", "aot+codecache+exit", "aot+codecache+init", "aot+codecache+reloc",
    "aot+codecache+stringtable", "aot+codecache+stubs", "aot+hashtables", "aot+heap", "aot+heap+mirror",
    "aot+init", "aot+jvmti", "aot+lambda", "aot+link", "aot+load", "aot+map", "aot+map+oops", "aot+mirror",
    "aot+module", "aot+ref", "aot+reloc", "aot+resolve", "aot+training", "aot+unshareable",
    "aot+verification", "aot+vtables", "arguments", "attach", "cds", "cds+class", "cds+dynamic", "cds+reloc",
    "class", "class+init", "class+load", "class+load+array", "class+load+cause", "class+load+cause+native",
    "class+load+placeholders", "class+loader+constraints", "class+loader+data", "class+nestmates",
    "class+path", "class+preorder", "class+preview", "class+resolve", "class+sealed", "class+unload",
    "codecache", "compilation", "compilation+alloc", "compilation+codecache", "continuations",
    "continuations+preempt", "defaultmethods", "deoptimization", "dependencies", "ergo", "exceptions",
    "finalizer", "gc", "gc+age", "gc+alloc", "gc+alloc+region", "gc+alloc+stats", "gc+barrier", "gc+bot",
    "gc+breakpoint", "gc+classhisto", "gc+classhisto+start", "gc+compaction", "gc+cpu", "gc+director",
    "gc+ergo", "gc+ergo+cset", "gc+ergo+heap", "gc+ergo+ihop", "gc+ergo+refine", "gc+exit", "gc+freelist",
    "gc+heap", "gc+heap+coops", "gc+heap+exit", "gc+heap+numa", "gc+heap+region", "gc+heap+verify",
    "gc+humongous", "gc+ihop", "gc+init", "gc+jni", "gc+liveness", "gc+load", "gc+marking", "gc+metaspace",
    "gc+metaspace+freelist", "gc+metaspace+freelist+oom", "gc+mmu", "gc+nmethod", "gc+nmethod+barrier",
    "gc+nmethod+oops", "gc+os", "gc+page", "gc+periodic", "gc+phases", "gc+phases+ref", "gc+phases+start",
    "gc+phases+task", "gc+plab", "gc+promotion", "gc+ref", "gc+ref+start", "gc+refine", "gc+refine+stats",
    "gc+region", "gc+reloc", "gc+remset", "gc+remset+exit", "gc+remset+tracking", "gc+start", "gc+stats",
    "gc+task", "gc+task+start", "gc+tlab", "gc+verify", "gc+verify+start", "handshake", "handshake+task",
    "heapdump", "init", "inlinecache", "interpreter+oopmap", "interpreter+safepoint", "itables", "jfr",
    "jfr+dcmd", "jfr+event", "jfr+metadata", "jfr+methodtrace", "jfr+oldobject+sampling", "jfr+periodic",
    "jfr+setting", "jfr+start", "jfr+startup", "jfr+system", "jfr+system+bytecode", "jfr+system+event",
    "jfr+system+metadata", "jfr+system+parser", "jfr+system+periodic", "jfr+system+sampling",
    "jfr+system+setting", "jfr+system+streaming", "jfr+system+throttle", "jit+compilation", "jit+inlining",
    "jit+thread", "jmethod", "jni", "jni+resolve", "jvmti", "jvmti+objecttagging", "jvmti+table", "library",
    "logging", "logging+thread", "membername+table", "membername+table+perf", "metaspace", "metaspace+map",
    "methodhandles", "methodhandles+condy", "methodhandles+indy", "methodtrace", "module", "module+load",
    "module+patch", "module+unload", "monitorinflation", "monitorinflation+owner", "monitormismatch",
    "monitortable", "monitortable+perf", "nmethod+barrier", "nmethod+install", "nmt", "oopstorage+blocks",
    "oopstorage+blocks+stats", "oopstorage+ref", "os", "os+container", "os+cpu", "os+map", "os+thread",
    "os+thread+timer", "pagesize", "perf+class+link", "perf+datacreation", "perf+memops", "redefine+class",
    "redefine+class+annotation", "redefine+class+breakpoint", "redefine+class+constantpool",
    "redefine+class+dump", "redefine+class+iklass+add", "redefine+class+iklass+purge",
    "redefine+class+interpreter+oopmap", "redefine+class+load", "redefine+class+load+exceptions",
    "redefine+class+methodcomparator", "redefine+class+nestmates", "redefine+class+nmethod",
    "redefine+class+normalize", "redefine+class+obsolete", "redefine+class+obsolete+mark",
    "redefine+class+obsolete+metadata", "redefine+class+oopmap", "redefine+class+record",
    "redefine+class+stackmap", "redefine+class+subclass", "redefine+class+timer", "redefine+class+update",
    "redefine+class+update+constantpool", "redefine+class+update+itables", "redefine+class+update+vtables",
    "safepoint", "safepoint+stats", "stackbarrier", "stacktrace", "stackwalk", "startuptime", "stringdedup",
    "stringdedup+init", "stringdedup+phases", "stringdedup+phases+start", "stringtable", "stringtable+perf",
    "stubs", "symboltable", "symboltable+perf", "thread+smr", "thread+suspend", "thread+table", "training",
    "trimnative", "valuebasedclasses", "verification", "vmmutex", "vmoperation", "vmthread", "vtables",
    "vtablestubs",
];

/// LogTagSetMapping: what a message is tagged with. The order of its tags is that of the output.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct TagSet(pub(super) usize);

impl TagSet {
    /// For constants: one that isn't in the list doesn't compile.
    pub(super) const fn new(name: &str) -> TagSet {
        let mut i = 0;
        while i < TAG_SETS.len() {
            if is_same(TAG_SETS[i].as_bytes(), name.as_bytes()) { return TagSet(i); }
            i += 1;
        }
        panic!("no such tag set")
    }

    pub(super) fn all() -> impl Iterator<Item = TagSet> { (0..TAG_SETS.len()).map(TagSet) }
    pub(super) fn tags(self) -> impl Iterator<Item = &'static str> { TAG_SETS[self.0].split('+') }
}

const fn is_same(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() { return false; }
    let mut i = 0;
    while i < a.len() {
        if a[i] != b[i] { return false; }
        i += 1;
    }
    true
}
