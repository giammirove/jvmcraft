#!/usr/bin/env python3
"""library.py OUT_DIR: the class library for the page, from runtime/: in parts, which are compressed, as a page can't read a
part of a compressed file, and GitHub Pages compresses none of them. web/native/start.cpp explains OUT_DIR/files."""
import gzip, hashlib, sys
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
# Those of LWJGL and JNA.
NATIVES = ["liblwjgl.so", "liblwjgl_opengl.so", "liblwjgl_stb.so", "libSDL3.so", "libopenal.so", "libfreetype.so", "libshaderc.so",
           "libspirv-cross.so", "libGLX.so.0", "libjnidispatch.so"]
LINES, PACKS = [], []


def pack(files, part):
    """[(path in the page, contents)], in the order in which they are likely to be read together."""
    data = b"".join(contents for _, contents in files)
    LINES.append(f"P LIBRARY/{len(PACKS)} {len(data)} {part}")
    offset = 0
    for path, contents in files:
        LINES.append(f"F {offset} {len(contents)} {path}")
        offset += len(contents)
    PACKS.append([data[i:i + part] for i in range(0, len(data), part)])


def main(out):
    classes, home = ROOT / "runtime/java_modules-25", ROOT / "runtime/openjdk-25"
    for module in sorted(classes.iterdir()):
        files = sorted(f for f in module.rglob("*") if f.is_file()) if module.is_dir() else [module]
        pack([(f"/classes/{f.relative_to(classes)}", f.read_bytes()) for f in files], 1 << 20)
    # The classes are above, but resources come from here, and only few of them.
    pack([("/jdk/lib/modules", (home / "lib/modules").read_bytes())], 1 << 18)
    libraries = sorted((home / "lib").glob("*.so"))
    large = {"modules", "src.zip", "ct.sym"}
    rest = [f for f in sorted(home.rglob("*")) if f.is_file() and f.relative_to(home).parts[0] in ("conf", "lib", "release")
            and f.suffix not in (".so", ".zip", ".jsa", ".diz", ".sym") and f.name not in large and f.stat().st_size < 1 << 21]
    pack([(f"/jdk/{f.relative_to(home)}", f.read_bytes()) for f in rest], 1 << 20)
    # Their functions are part of the program. It only reads what they depend on, to know that they are the JDK's.
    contents = lambda file: b"" if file.name in ("libjvm.so", "libsyslookup.so") else file.read_bytes()
    pack([(f"/jdk/lib/{f.name}", contents(f)) for f in libraries], 1 << 18)
    pack([(f"/natives/{name}", b"") for name in NATIVES], 1)
    pack([("/proc/mounts", b"page / memory rw 0 0\n")], 1 << 20)
    LINES.append("D /tmp")

    # By its contents, so that a browser can keep it for good.
    name = "library-" + hashlib.sha256("\n".join(LINES).encode() + b"".join(hashlib.sha256(p).digest() for ps in PACKS for p in ps)).hexdigest()[:12]
    def write(at):
        number, i, part = at
        file = out / name / str(number) / str(i)
        file.parent.mkdir(parents=True, exist_ok=True)
        file.write_bytes(gzip.compress(part, 9, mtime=0))
    if not (out / name).exists():
        with ThreadPoolExecutor() as pool: list(pool.map(write, ((n, i, p) for n, parts in enumerate(PACKS) for i, p in enumerate(parts))))
    (out / "files").write_text("\n".join(LINES).replace("P LIBRARY/", f"P {name}/"))


if __name__ == "__main__": main(Path(sys.argv[1]))
