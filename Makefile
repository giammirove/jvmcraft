# `make help` lists the targets. What is missing (JDK, test classes, benchmarks, the Minecraft
# server) is downloaded and built when a target first needs it.

export JHOME ?= $(CURDIR)/runtime/openjdk-25
export JMODS ?= $(CURDIR)/runtime/java_modules-25

JAVAC = $(JHOME)/bin/javac -nowarn
JOBS  = 6
export VM_OPTIONS

.DEFAULT_GOAL := build
.PHONY: help build jdk run minecraft web bench test mauve check lint fmt coverage show-coverage pre-push

help: ## this list
	@sed -n 's/^\([a-z-]*\):.*## /\1\t/p' $(MAKEFILE_LIST) | expand -t 16

build: ## the program, target/release/jvmcraft
	cargo build --release

jdk: | $(JMODS) ## OpenJDK 25, the class library, in runtime/; the other targets get it by themselves

run: build | $(JMODS) ## a Java program, with ARGS="..." as for java
	target/release/jvmcraft $(ARGS)

minecraft: ## the Minecraft server, in local/minecraft/server; ARGS="-Xmx4g" for more memory
	./run_minecraft.sh $(ARGS)

web: | $(JMODS) runtime/web/done ## the page that runs Minecraft in a browser, in target/web, at http://localhost:8000
	web/build.sh target/web
	python3 -m http.server -b 127.0.0.1 -d target/web 8000

runtime/web/done:
	scripts/setup-web.sh

bench: build | $(JMODS) ## the benchmarks, against HotSpot, with a report in benchmarks/report: ARGS=--help
	benchmarks/bench.py $(ARGS)

$(JMODS):
	scripts/setup-jdk.sh 25

# ── Tests ────────────────────────────────────────────────────────────────────

PROGRAMS     = tests/classes/programs
MINECRAFT    = local/minecraft/server_classes
# These run from there: scripts/setup-minecraft-tests.sh compiles them.
IN_MINECRAFT = $(patsubst %,tests/classes/%.java,TestJnaLoadFails TestOptionParser2 TestMcArrayVoxelShape)
TEST_CLASSES = $(patsubst %.java,%.class,$(filter-out $(IN_MINECRAFT),$(wildcard tests/classes/*.java $(PROGRAMS)/*.java $(PROGRAMS)/print/*.java)))
# The last that each of the setup scripts makes.
TEST_SUITES  = tests/classes/gnu/testlet/MauveRunner.class $(MINECRAFT)/TestMcArrayVoxelShape.class

test: $(TEST_CLASSES) | $(TEST_SUITES) ## all tests in JOBS=6 processes each, or those that TEST=NAME matches; VM_OPTIONS=-Xint etc.
ifdef TEST
	cargo test --release $(TEST)
else
	cargo fetch --quiet
	scripts/test_shards.sh make $(JOBS)
endif

check: build | $(TEST_SUITES) ## the slower checks: compilers' unit tests, output of the benchmarks, build without compilers
	cargo check --no-default-features
	TARGET=target/compiler_tests scripts/compiler_tests.sh
	scripts/outcheck.sh

pre-push: ## the checks that GitHub runs at a push: lint, test, check and coverage; stops at the first that fails
	$(MAKE) lint
	$(MAKE) test
	$(MAKE) check
	$(MAKE) coverage

mauve: build | $(TEST_SUITES) ## all of Mauve for java.*, compared with HotSpot; ARGS=--help
	scripts/mauve/mauve.py $(ARGS)

tests/classes/gnu/testlet/MauveRunner.class: | $(JMODS)
	scripts/setup-tests.sh

$(MINECRAFT)/TestMcArrayVoxelShape.class: $(IN_MINECRAFT) | $(JMODS)
	scripts/setup-minecraft-tests.sh

# For Java 23, unless they use what --release hides.
%.class: %.java | $(TEST_SUITES)
	$(JAVAC) --release 23 -d $(DIR) -cp $(DIR):$(MINECRAFT) $< 2>/dev/null || $(JAVAC) -d $(DIR) -cp $(DIR):$(MINECRAFT) $<

$(TEST_CLASSES): DIR = $(@D)
$(PROGRAMS)/print/%.class: DIR = $(PROGRAMS)

# ── Code ─────────────────────────────────────────────────────────────────────

lint: ## clippy, for the tests too
	cargo clippy --all-targets -- -D warnings

fmt: ## format the Rust sources
	cargo fmt

coverage: $(TEST_CLASSES) | $(TEST_SUITES) ## which lines the tests run, in target/coverage/html (cargo install grcov)
	rustup component add llvm-tools
	rm -rf target/coverage/profiles target/coverage/html
	CARGO_TARGET_DIR=target/coverage RUSTFLAGS="-Cinstrument-coverage" CARGO_PROFILE_DEV_OPT_LEVEL=1 \
	  LLVM_PROFILE_FILE="$(CURDIR)/target/coverage/profiles/%8m.profraw" cargo test --no-fail-fast $(TEST)
	grcov target/coverage/profiles -s . --binary-path target/coverage/debug --ignore build.rs --ignore "target/*" --ignore "tests/*" --ignore "src/vm_tests/*" \
	  -t html --ignore-not-existing -o target/coverage/html

show-coverage:
	firefox target/coverage/html/index.html
