#!/usr/bin/env python3
"""Random methods for C1 and C2, compared with HotSpot.

usage: c1_fuzz.py BIN DIR [CLASSES] [SEED]

Writes CLASSES random classes to DIR (new or its own), runs each with HotSpot's
interpreter and with BIN compiling everything (-Xcomp), and prints those that differ.
VM_OPTIONS has more options for BIN. With -XX:Tier3BackEdgeThreshold=N only loops are
compiled, once they have branched back N times. -XX:+ScavengeCompiledALot moves objects at
every loop iteration and allocation. With -XX:-TieredCompilation C2 compiles what it can; then
FUZZ_NUMBERS=1 leaves out what it can't yet: references, calls and exceptions.
"""
import os, random, subprocess, sys
from concurrent.futures import ThreadPoolExecutor

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
BIN, DIR = os.path.abspath(sys.argv[1]), os.path.abspath(sys.argv[2])
COUNT = int(sys.argv[3]) if len(sys.argv) > 3 else 40
SEED = int(sys.argv[4]) if len(sys.argv) > 4 else 1
METHODS = 40
NUMBERS = os.environ.get("FUZZ_NUMBERS") == "1"
TYPES = ["int", "long", "float", "double"]
CONSTS = {
    "int": ["0", "1", "-1", "2", "7", "-13", "255", "65536", "1000003", "Integer.MAX_VALUE", "Integer.MIN_VALUE"],
    "long": ["0L", "1L", "-1L", "3L", "4096L", "0x123456789abL", "Long.MAX_VALUE", "Long.MIN_VALUE"],
    "float": ["0f", "-0f", "1f", "0.5f", "-3.25f", "1e20f", "Float.NaN"],
    "double": ["0.0", "-0.0", "1.0", "0.1", "-7.75", "1e200", "Double.NaN"],
}
DIVISORS = {"int": ["1", "-1", "2", "3", "-5", "16", "1024", "1000", "Integer.MIN_VALUE"],
            "long": ["1L", "-1L", "2L", "10L", "-7L", "256L", "0x100000000L", "Long.MIN_VALUE"]}
# References: what a variable of the type can be given by a caller.
REFS = {"N": ["n1()", "n2()", "n3()", "null"], "int[]": ["ints()", "new int[0]", "null"], "long[]": ["longs()"], "byte[]": ["bytes()"],
        "char[]": ["chars()"], "short[]": ["shorts()"], "boolean[]": ["flags()"], "float[]": ["floats()"], "double[]": ["doubles()"],
        "Object[]": ["objects()", "new N[] {n2(), null, n1(), null, null, null, null, null}", "new String[8]"], "Object": ["n2()", "ints()", '"text"', "null"]}
FIELDS = {"int": ["i", "vi", "b", "c", "s", "z"], "long": ["j", "vj"], "float": ["f"], "double": ["d"],
          "N": ["n"], "int[]": ["a"], "Object": ["o", "vo"], "Object[]": ["os"]}
NARROW = {"b": "byte", "c": "char", "s": "short", "byte[]": "byte", "char[]": "char", "short[]": "short"}
ELEMENTS = {"int": ["int[]", "byte[]", "char[]", "short[]", "boolean[]"], "long": ["long[]"], "float": ["float[]"], "double": ["double[]"],
            "Object": ["Object[]"]}
CLASSES = ["N", "M", "I", "Object[]", "int[]", "String", "N[]", "Comparable"]
# Fields as in N, but static; state for the methods and a digest of all of it.
SUPPORT = """
  interface I { int pick(int x, Object o); default long wide(long x, double y) { return x - (long) y; } }
  static class N { int i = 3; long j = -4; float f = 1.5f; double d = -2.25; byte b = -7; char c = 'q'; short s = -300; boolean z = true;
    volatile int vi = 8; volatile long vj = 1L << 40; N n; Object o; volatile Object vo; int[] a; Object[] os;
    int turn(int x) { return i = x ^ i; }
    long wide(long x, double y) { return x + (long) y + j; }
    synchronized float held(float x, N other) { if (other == this) throw new IllegalStateException("same"); f = x; return other.f + x; }
    double many(int a, long b, float c, double d, int e, long f, int g, int h, N k, double l, int m) { return a + b * c - d * e + f - g * (h - k.i) + l * m; }
  }
  static class M extends N implements I { int more = 5;
    int turn(int x) { return super.turn(x) + more; }
    public long wide(long x, double y) { return I.super.wide(x, y) * 3; }
    public int pick(int x, Object o) { return o instanceof N ? ((N) o).turn(x) : x / more; }
  }
  static final class P extends N implements I {
    public long wide(long x, double y) { return x ^ (long) y; }
    public synchronized int pick(int x, Object o) { if (o == null) throw new NullPointerException("pick"); return x + (int) wide(x, x); }
  }
  static int i, vi; static long j; static volatile long vj; static float f; static double d; static byte b; static char c; static short s; static boolean z;
  static N n; static Object o; static volatile Object vo; static int[] a; static Object[] os;
  static N n1, n2; static java.util.ArrayList<Object> given = new java.util.ArrayList<>();
  static <T> T give(T x) { given.add(x); return x; }
  static N n3() { return give(new P()); }
  static N n1() { return give(n1); }
  static N n2() { return give(n2); }
  static int[] ints() { return give(new int[] {5, -1, 0, 77, Integer.MIN_VALUE, 1, 2, 3}); }
  static long[] longs() { return give(new long[] {5, -1, 0, 1L << 33, Long.MIN_VALUE, 1, 2, 3}); }
  static byte[] bytes() { return give(new byte[] {5, -1, 0, 127, -128, 1, 2, 3}); }
  static char[] chars() { return give(new char[] {5, 65535, 0, 'x', 1, 1, 2, 3}); }
  static short[] shorts() { return give(new short[] {5, -1, 0, 32767, -32768, 1, 2, 3}); }
  static boolean[] flags() { return give(new boolean[] {true, false, false, true, true, true, false, true}); }
  static float[] floats() { return give(new float[] {5, -1, 0, 1e30f, Float.NaN, 1, 2, 0.1f}); }
  static double[] doubles() { return give(new double[] {5, -1, 0, 1e300, Double.NaN, 1, 2, 0.1}); }
  static Object[] objects() { return give(new Object[] {n1, n2, "x", null, new int[] {1}, new N[2], n1, null}); }
  static Object[] loaded = {new IllegalStateException(), new ArithmeticException(), new NullPointerException(), new ArrayIndexOutOfBoundsException(), new ClassCastException(), new P()};
  static void reset() {
    given.clear();
    n1 = new N(); n2 = new M(); n1.n = n2; n2.n = n1; n1.o = "o"; n1.vo = n2; n2.o = new int[] {4}; n1.a = new int[] {9, 8, 7, 6, 5, 4, 3, 2}; n1.os = new Object[8]; n2.os = new N[8];
    n2.a = new int[8]; i = 1; vi = 2; j = 3; vj = 4; f = 5; d = 6; b = 7; c = 8; s = 9; z = false; n = n1; o = n2; vo = "vo"; a = new int[] {1, 2, 3, 4, 5, 6, 7, 8}; os = new Object[] {n1, n2, null, "s", n1, n2, null, "t"};
  }
  static java.util.IdentityHashMap<Object, Integer> seen = new java.util.IdentityHashMap<>();
  static StringBuilder text = new StringBuilder();
  /** Everything that can be reached, and what is the same object. */
  static void add(Object x) {
    if (x == null) { text.append("null "); return; }
    Integer known = seen.get(x);
    if (known != null) { text.append('#').append(known).append(' '); return; }
    seen.put(x, seen.size());
    if (x instanceof N) {
      N n = (N) x;
      text.append(Thread.holdsLock(x) ? "locked " : "").append(x instanceof M ? "M" : "N").append(n.i + " " + n.j + " " + n.f + " " + n.d + " " + n.b + " " + (int) n.c + " " + n.s + " " + n.z + " " + n.vi + " " + n.vj + " ");
      add(n.n); add(n.o); add(n.vo); add(n.a); add(n.os);
    } else if (x instanceof Object[]) { text.append(x.getClass().getName()); for (Object e : (Object[]) x) add(e); }
    else if (x.getClass().isArray()) { text.append(x.getClass().getName()); for (int k = 0; k < java.lang.reflect.Array.getLength(x); k++) text.append(java.lang.reflect.Array.get(x, k) instanceof Character ? (int) (Character) java.lang.reflect.Array.get(x, k) : java.lang.reflect.Array.get(x, k)).append(' '); }
    else text.append(x).append(' ');
  }
  static String digest() {
    seen.clear(); text.setLength(0);
    text.append(i + " " + vi + " " + j + " " + vj + " " + f + " " + d + " " + b + " " + (int) c + " " + s + " " + z + " ");
    add(n); add(o); add(vo); add(a); add(os);
    for (Object x : given) add(x);
    return Integer.toHexString(text.toString().hashCode());
  }
  static String thrown(Throwable t) { StringBuilder s = new StringBuilder(t.getClass().getName());
    for (StackTraceElement e : t.getStackTrace()) if (!e.getMethodName().startsWith("part")) s.append(' ').append(e.getMethodName()).append(':').append(e.getLineNumber());
    return s.toString(); }
"""


EXCEPTIONS = ["NullPointerException", "ArithmeticException", "ArrayIndexOutOfBoundsException", "ClassCastException", "IllegalStateException",
              "IndexOutOfBoundsException", "RuntimeException", "RuntimeException", "Throwable"]
# Of the classes above: result, arguments, receiver.
CALLS = [("int", "turn", ["int"], "N"), ("long", "wide", ["long", "double"], "N"), ("float", "held", ["float", "N"], "N"),
         ("double", "many", ["int", "long", "float", "double", "int", "long", "int", "int", "N", "double", "int"], "N"),
         ("int", "pick", ["int", "Object"], "I"), ("long", "wide", ["long", "double"], "I")]
# The first methods call no others, so that everything ends soon.
LEAVES = 12
# Small ones for C1 to put in their callers. They call those before them.
SMALL = 16


class Method:
    def __init__(self, r, name, leaves, small, is_small=False):
        self.leaves, self.small, self.name = leaves, small, name
        self.r, self.vars, self.counters, self.lines, self.depth, self.loops = r, {}, 0, [], 0, 0
        self.uses_memory = r.random() < 0.7 and not NUMBERS
        types = TYPES + list(REFS) if self.uses_memory else TYPES
        params = [r.choice(types) for _ in range(r.randint(1, 3 if is_small else 11))]
        self.params = params
        self.result = r.choice(TYPES)
        for i, t in enumerate(params): self.vars[f"p{i}"] = t
        for i in range(0 if is_small else r.choice([2, 5, 12, 24])):
            t = r.choice(types)
            self.line(f"{t} v{i} = {self.expr(t, 2)};")
            self.vars[f"v{i}"] = t
        if is_small:
            if r.random() < 0.4: self.statement()
            self.line(f"return {self.expr(self.result, 1)};")
            return self.finish(params, r.random() < 0.05 and not NUMBERS)
        for _ in range(r.randint(2, 7)): self.statement()
        mix = " + ".join(f"({self.result}) {v}" for v, t in self.vars.items() if t in TYPES) or "1"
        self.line(f"return ({self.result}) ({mix});")
        self.finish(params, r.random() < 0.15 and not NUMBERS)

    def finish(self, params, is_synchronized):
        args = ", ".join(f"{t} p{i}" for i, t in enumerate(params))
        self.text = f"  static {'synchronized ' if is_synchronized else ''}{self.result} {self.name}({args}) {{\n" + "\n".join(self.lines) + "\n  }\n"

    def line(self, s): self.lines.append("    " + "  " * self.depth + s)

    def expr(self, t, d):
        r = self.r
        names = [v for v, vt in self.vars.items() if vt == t]
        if d == 0 or r.random() < 0.2:
            if t in REFS: return self.reference(t, names, 0)
            return r.choice(names) if names and r.random() < 0.8 else f"({r.choice(CONSTS[t])})"
        if t in REFS: return self.reference(t, names, d)
        if self.uses_memory and r.random() < 0.3: return self.load(t, d)
        if (self.leaves or self.small) and not NUMBERS and r.random() < 0.2:
            call = self.call(t, d)
            if call: return call
        k = r.random()
        if k < 0.15:
            other = r.choice([o for o in TYPES if o != t])
            return f"(({t}) {self.expr(other, d - 1)})"
        if k < 0.22: return f"(-{self.expr(t, d - 1)})"
        if k < 0.30: return f"({self.cond(d - 1)} ? {self.expr(t, d - 1)} : {self.expr(t, d - 1)})"
        if t in DIVISORS:
            if k < 0.42: return f"({self.expr(t, d - 1)} {r.choice('/%')} {r.choice(DIVISORS[t])})"
            if k < 0.46: return f"({self.expr(t, d - 1)} {r.choice('/%')} ({self.expr(t, d - 1)} | 1))"
            if k < 0.47: return f"({self.expr(t, d - 1)} {r.choice('/%')} {self.expr(t, d - 1)})"
            if k < 0.56: return f"({self.expr(t, d - 1)} {r.choice(['<<', '>>', '>>>'])} {self.expr('int', d - 1)})"
            if k < 0.60 and t == "int": return f"(({r.choice(['byte', 'char', 'short'])}) {self.expr(t, d - 1)})"
            op = r.choice(["+", "-", "*", "&", "|", "^"])
        else:
            op = r.choice(["+", "-", "*", "/", "+", "-", "*", "%"])
        return f"({self.expr(t, d - 1)} {op} {self.expr(t, d - 1)})"

    def call(self, t, d):
        """A call with a result of type t."""
        r = self.r
        if not self.leaves or r.random() < 0.7:
            leaves = [m for m in (self.leaves if self.leaves and r.random() < 0.3 else self.small) if m.result == t]
            if not leaves: return None
            m = r.choice(leaves)
            return f"{m.name}({', '.join(self.expr(p, d - 1 if r.random() < 0.3 else 0) for p in m.params)})"
        known = [c for c in CALLS if c[0] == t]
        _, name, params, on = r.choice(known)
        receiver = self.expr("N", 0)
        if on == "I": receiver = f"((I) (Object) {receiver})"
        return f"{receiver}.{name}({', '.join(self.expr(p, d - 1 if r.random() < 0.3 else 0) for p in params)})"

    def protected(self):
        """try with catch and finally, or synchronized."""
        r = self.r
        if r.random() < 0.25:
            self.line(f"synchronized ({self.expr('N', 0)}) {{"); self.block()
            return self.line("}")
        self.line("try {"); self.block()
        catches = sorted(set(r.sample(EXCEPTIONS, r.randint(0, 3))), key=EXCEPTIONS.index)
        for c in catches:
            self.counters += 1; n = self.counters
            self.line(f"}} catch ({c} e{n}) {{"); self.block()
            if r.random() < 0.15: self.line(f"  if {self.cond(0)} throw e{n};")
        if not catches or r.random() < 0.35:
            self.line("} finally {")
            # Leaving it early is legal, but javac then drops the exception.
            loops, self.loops = self.loops, 0
            self.depth += 1; self.assign(); self.depth -= 1
            self.loops = loops
        self.line("}")

    def reference(self, t, names, d):
        r = self.r
        if names and r.random() < 0.6: return r.choice(names)
        if d > 0 and r.random() < 0.2: return f"({self.cond(0)} ? {self.reference(t, names, d - 1)} : {self.reference(t, names, d - 1)})"
        if d > 0 and t.endswith("[]") and r.random() < 0.5: return f"(new {t[:-2]}[{self.expr('int', d - 1)} {'& 15' if r.random() < 0.97 else '>> 12'}])"
        k = r.random()
        if t in FIELDS and d > 0 and k < 0.4: return f"{self.expr('N', 0)}.{r.choice(FIELDS[t])}"
        if d > 0 and k < 0.5: return f"(({t}) {self.object_for(t)})"
        if t == "Object" and k < 0.8: return self.expr(r.choice([x for x in REFS if x != "Object"]), d - 1 if d else 0)
        if t in FIELDS: return r.choice(FIELDS[t])
        return f"(new {t[:-2]}[8])"

    def object_for(self, t):
        # Mostly one that the cast succeeds with.
        same = [v for v, vt in self.vars.items() if vt == t]
        return f"(Object) {self.r.choice(same) if same and self.r.random() < 0.9 else self.expr('Object', 0)}"

    def index(self, d, mask=7):
        return f"{self.expr('int', d)} & {mask}" if self.r.random() < 0.98 else self.expr("int", d)

    def place(self, t, d):
        """A field or an array element of type t, and what to cast values for it to."""
        r = self.r
        if t in ELEMENTS and r.random() < 0.5:
            array = r.choice(ELEMENTS[t])
            return f"{self.expr(array, 0)}[{self.index(d)}]", "boolean" if array == "boolean[]" else NARROW.get(array)
        field = r.choice(FIELDS[t])
        return (field if r.random() < 0.3 else f"{self.expr('N', 0)}.{field}"), "boolean" if field == "z" else NARROW.get(field)

    def load(self, t, d):
        r, k = self.r, self.r.random()
        if t == "int" and k < 0.15: return f"{self.expr(r.choice([x for x in REFS if x.endswith(']')]), 0)}.length"
        if t == "int" and k < 0.3: return f"((Object) {self.expr(r.choice(['Object', 'N']), 0)} instanceof {r.choice(CLASSES)} ? 1 : 0)"
        place, kind = self.place(t, d - 1)
        return f"({place} ? 1 : 0)" if kind == "boolean" else f"(({t}) {place})"

    def store(self):
        t = self.r.choice(list(FIELDS))
        place, kind = self.place(t, 1)
        value = self.cond(1) if kind == "boolean" else self.expr(t, 2)
        self.line(f"{place} = {f'({kind}) ' if kind and kind != 'boolean' else ''}{value};")

    def cond(self, d):
        if self.uses_memory and self.r.random() < 0.2:
            t = self.r.choice(["N", "Object"])
            return f"((Object) {self.expr(t, 0)} {self.r.choice(['==', '!='])} {self.r.choice(['null', self.expr(t, 0)])})"
        t = self.r.choice(TYPES)
        c = f"{self.expr(t, d)} {self.r.choice(['<', '<=', '>', '>=', '==', '!='])} {self.expr(t, d)}"
        k = self.r.random()
        if d > 0 and k < 0.15: return f"({c} && {self.cond(d - 1)})"
        if d > 0 and k < 0.3: return f"(!({c} || {self.cond(d - 1)}))"
        return f"({c})"

    def assign(self):
        if self.uses_memory and self.r.random() < 0.4: return self.store()
        v, t = self.r.choice(list(self.vars.items()))
        self.line(f"{v} = {self.expr(t, 2)};")

    def block(self):
        self.depth += 1
        for _ in range(self.r.randint(1, 4)): self.statement()
        self.depth -= 1

    def walk(self):
        """A loop over an array, with indices that are valid, or nearly, or that overflow."""
        r = self.r
        self.counters += 1; c = self.counters
        a, b, i, h, x = (f"{n}{c}" for n in ["wa", "wb", "wi", "wh", "wx"])
        near = lambda: r.choice(["0", "0", "0", "1", "-1", f"{a}.length - 1", f"{a}.length", self.expr("int", 0), "Integer.MAX_VALUE - 1", "Integer.MIN_VALUE"])
        limit = lambda: r.choice([f"{a}.length", f"{a}.length", f"{a}.length - 1", f"{a}.length + 1", f"{b}.length", "8", h, "0"])
        def index():
            k = r.choice([0, 0, 0, 1, 2, -1, 3, 5, 0x7fffffff])
            return r.choice([f"{i} + {k}" if k else i] * 5 + [f"{i} - {h}", f"{i} % {a}.length", f"({i} & 7)", h, str(r.randrange(9)), f"({x} & 7)", x])
        def access():
            k, array = r.random(), r.choice([a, a, a, b])
            if k < 0.45: return f"{x} = {x} * 31 + {array}[{index()}];"
            if k < 0.7: return f"{array}[{index()}] = {r.choice([x, i, h])};"
            if k < 0.85: return f"{h} {r.choice(['=', '+=', '-='])} {r.choice(['1', i, f'{a}.length', f'{b}[{index()}]'])};"
            return f"{x} += {self.expr('N', 0)}.{r.choice(['i', 'vi', 'b', 'c', 's'])};"
        self.line(f"int[] {a} = {self.expr('int[]', 0)}, {b} = {self.expr('int[]', 0)}; int {h} = {near()}, {x} = 0;")
        self.line("try {")
        down = r.random() < 0.3
        test = f"{i} {r.choice(['>=', '>', '!=']) if down else r.choice(['<', '<', '<', '<=', '!='])} {limit()}"
        # Only a few rounds: the index can go on for ever.
        self.line(f"for (int {i} = {near()}, n{c} = 0; {test} && n{c} < 12; {i} {'-=' if down else '+='} {r.choice([1, 1, 1, 2, 3])}, n{c}++) {{")
        for _ in range(r.randint(1, 5)):
            k = r.random()
            guard = f"if ({index()} {r.choice(['<', '<=', '>=', '>'])} {limit()}) " if k < 0.35 else ""
            self.line("  " + guard + (f"{{ {access()} {access()} }}" if r.random() < 0.3 else access()))
        self.line("}")
        self.line(f"}} catch ({r.choice(['ArrayIndexOutOfBoundsException', 'NullPointerException', 'RuntimeException'])} e{c}) {{ {x} += 7; }}")
        self.line(f"i += {x};")

    def statement(self):
        r, k = self.r, self.r.random()
        if self.uses_memory and self.depth < 3 and r.random() < 0.15: return self.walk()
        if self.depth >= 4 or k < 0.38: return self.assign()
        if k < 0.52 and NUMBERS: return self.assign()
        if k < 0.42: return self.line(f"if {self.cond(1)} throw new {r.choice(['IllegalStateException', 'ArithmeticException'])}();")
        if k < 0.52: return self.protected()
        if k < 0.65:
            self.line(f"if {self.cond(1)} {{"); self.block()
            if r.random() < 0.5: self.line("} else {"); self.block()
            return self.line("}")
        if k < 0.72 and self.loops: return self.line(f"if {self.cond(1)} {r.choice(['break', 'continue'])};")
        if k < 0.80 and len(self.vars) >= 2:
            a = r.choice(list(self.vars)); same = [v for v in self.vars if self.vars[v] == self.vars[a]]
            b = r.choice(same); t = self.vars[a]
            self.counters += 1; n = self.counters
            return self.line(f"{{ {t} t{n} = {a}; {a} = {b}; {b} = t{n}; }}")
        if k < 0.88:
            self.line(f"switch ({self.expr('int', 1)} & 7) {{")
            for c in sorted(r.sample(range(8), r.randint(1, 6))):
                self.line(f"case {c}:")
                self.depth += 1; self.assign(); self.depth -= 1
                # A break here leaves the switch, not the loop.
                if r.random() < 0.6: self.line("  break;")
            if r.random() < 0.5: self.line("default:"); self.depth += 1; self.assign(); self.depth -= 1
            return self.line("}")
        if self.loops >= 2: return self.assign()
        self.counters += 1; i = f"i{self.counters}"
        self.loops += 1
        if r.random() < 0.7:
            self.line(f"for (int {i} = 0; {i} < {r.randint(1, 9)}; {i}++) {{"); self.block(); self.line("}")
        else:
            self.line(f"int {i} = {r.randint(1, 9)};")
            self.line("do {"); self.block(); self.line(f"}} while (--{i} > 0);")
        self.loops -= 1


def generate(n):
    r = random.Random(SEED * 100003 + n)
    name = f"Fuzz{n}"
    methods, small = [], []
    for i in range(SMALL): small.append(Method(r, f"small{i}", [], small[:], True))
    for i in range(METHODS): methods.append(Method(r, f"m{i}", methods[:LEAVES] if i >= LEAVES else [], small))
    bits = {"int": "%s", "long": "%s", "float": "Float.floatToIntBits(%s)", "double": "Double.doubleToLongBits(%s)"}
    calls = []
    for i, m in enumerate(methods):
        for _ in range(6):
            args = ", ".join(r.choice(CONSTS[t]) if t in CONSTS else r.choice(REFS[t][:1] * 6 + REFS[t]) for t in m.params)
            calls.append(f'    reset(); try {{ System.out.print("m{i} " + {bits[m.result] % f"m{i}({args})"}); }} catch (Throwable t) {{ System.out.print("m{i} " + thrown(t)); }} System.out.println(" " + digest());')
    with open(f"{DIR}/{name}.java", "w") as f:
        # In parts, as a method has at most 64 KB.
        parts = [calls[k:k + 60] for k in range(0, len(calls), 60)]
        f.write(f"public class {name} {{\n" + SUPPORT + "".join(m.text for m in small + methods)
                + "".join(f"  static void part{k}() {{\n" + "\n".join(p) + "\n  }\n" for k, p in enumerate(parts))
                + "  public static void main(String[] args) {\n    reset(); digest();\n"
                + "".join(f"    part{k}();\n" for k in range(len(parts))) + "  }\n}\n")
    return name


def run(name):
    more = os.environ.get("VM_OPTIONS", "").split()
    mode = "-Xbatch" if any("BackEdgeThreshold" in o for o in more) else "-Xcomp"
    want = subprocess.run([f"{ROOT}/runtime/openjdk-25/bin/java", "-Xint", "-XX:-UsePerfData", "-cp", DIR, name], capture_output=True, text=True, timeout=60).stdout.splitlines()
    try:
        p = subprocess.run([BIN, mode, f"-XX:CompileOnly={name}.*", "-XX:+PrintCompilation", *more, "-cp", DIR, name], capture_output=True, text=True, timeout=60)
    except subprocess.TimeoutExpired:
        return name, "timeout", 0, []
    got = p.stdout.splitlines()
    compiled = [l for l in p.stderr.splitlines() if f"{name}::m" in l and "::main" not in l and ("-XX:-TieredCompilation" not in more or l.split()[0] == "4")]
    skipped = [l.strip() for l in compiled if "SKIPPED" in l]
    bad = sorted({w.split()[0] for w, g in zip(want, got) if w != g})
    if len(want) != METHODS * 6: bad.append(f"HotSpot printed {len(want)} lines")
    if len(got) != len(want): bad.append(f"{len(got)} of {len(want)} lines, exit {p.returncode}")
    return name, " ".join(bad), len(compiled) - len(skipped), skipped


os.makedirs(DIR, exist_ok=True)
names = [generate(n) for n in range(COUNT)]
subprocess.run([f"{ROOT}/runtime/openjdk-25/bin/javac", "-nowarn", "-Xlint:none", "-Xmaxerrs", "5", "-d", DIR] + [f"{DIR}/{n}.java" for n in names], check=True)
failed = total = 0
with ThreadPoolExecutor(8) as pool:
    for name, bad, compiled, skipped in pool.map(run, names):
        total += compiled
        failed += bool(bad)
        if bad: print(f"{name}: {bad}")
        for s in skipped[:3]: print(f"  {s}")
print(f"{total} of {COUNT * METHODS} methods compiled, {failed} of {COUNT} classes differ")
sys.exit(failed > 0)
