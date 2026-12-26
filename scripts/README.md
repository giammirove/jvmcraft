# scripts/

You rarely need to start these yourself: the targets of the [Makefile](../Makefile) do, such as `make test`
(`make help` lists them). The scripts for benchmarks are in `benchmarks/`.

| Script | What it does |
|---|---|
| `install.sh` | installs the last release, for `curl … \| bash`; the website has it too |
| `pack.sh` | the archive of a release, with the class library |
| `setup-jdk.sh` | downloads JDK 25 and extracts its classes |
| `setup-web.sh` | Emscripten and what else the build for a browser needs, about 2 GB (`make web`) |
| `setup-tests.sh` | makes everything the tests need, but for Minecraft |
| `setup-jdk-tests.sh` | the tests of OpenJDK, and Mauve |
| `setup-jni-tests.sh` | the native libraries of the JNI tests |
| `setup-minecraft-tests.sh` | the Minecraft classes that some tests use |
| `test_shards.sh` | all tests, in several processes (`make test`) |
| `compiler_tests.sh` | the compilers' unit tests (`make check`) |
| `outcheck.sh` | the same output as HotSpot (`make check`) |
| `c1_fuzz.py` | random programs, compared with HotSpot |
| `mc_prof.sh` | a Minecraft server on a copy of the world, with a bot that joins and digs |
| `mcbot.py`, `mc_rcon.py` | the bot, and the server's console; for `mc_prof.sh` |
| `jcstress/`, `mauve/`, `tck/` | our drivers for those test suites |
| `mauve/mauve.py` | all of Mauve, compared with HotSpot (`make mauve`); `differences.txt` has what differs |
