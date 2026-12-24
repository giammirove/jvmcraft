# Contributing

Bug reports are welcome: best with a small Java program, and what `java` prints for it.

The one rule for code: **do what HotSpot does.** Find the place in the
[sources of JDK 25](https://github.com/openjdk/jdk25u) and implement the same, without stubs,
workarounds or special cases. The compilers may go further, as long as programs behave the same.

```bash
make lint     # no warnings
make test     # all tests; TEST=NAME for some
make check    # slower checks, also the same output as HotSpot
```

A change comes with a test that prints something, which is compared with HotSpot. Changes for speed
come with numbers from `make bench`. [CLAUDE.md](CLAUDE.md) says where things are and how to find a bug.

Contributions are under the [GPL, version 2](LICENSE), as the rest.
