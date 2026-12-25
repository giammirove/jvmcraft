// The start of the program in the page, and its files. There is a list of those of the class library (web/library.py), and one
// of those of the game (web/page.js):
//     P URL SIZE PART      a pack: URL/0, URL/1 and so on, each of PART bytes; the files below are in it
//     F OFFSET SIZE PATH   a file
//     D PATH               a directory
// A part is fetched when one of its files is read first. What is written stays in memory, but for /saved, which is
// storage of the browser.
#include "web.h"
#include <emscripten.h>
#include <mutex>
#include <string_view>
#include <unistd.h>
#include <unordered_map>
#include "memory_backend.h"
#include "wasmfs.h"

using namespace wasmfs;

// Of emscripten/wasmfs.h, which can't be here as well.
extern "C" backend_t wasmfs_create_opfs_backend(void);

/// Fetches it while the thread waits. The memory is from malloc; NULL if it failed.
extern "C" void* web_fetch(const char* url, size_t* size);

namespace {

struct Pack {
    std::string url;
    std::mutex mutex;
    size_t part;
    std::unordered_map<size_t, const uint8_t*> parts;

    /// false: it can't be fetched.
    bool read(uint8_t* to, size_t offset, size_t length) {
        std::lock_guard<std::mutex> lock(mutex);
        while (length) {
            size_t number = offset / part, count = std::min(length, part - offset % part), fetched;
            auto& data = parts[number];
            if (!data) data = (const uint8_t*)web_fetch((url + "/" + std::to_string(number)).c_str(), &fetched);
            if (!data) return false;
            memcpy(to, data + offset % part, count);
            to += count, offset += count, length -= count;
        }
        return true;
    }
};

class PackFile : public DataFile {
    Pack* pack;
    size_t offset, size;

    int open(oflags_t flags) override { return flags == O_RDONLY ? 0 : -EACCES; }
    int close() override { return 0; }
    ssize_t read(uint8_t* to, size_t length, off_t at) override {
        if (at >= (off_t)size) return 0;
        length = std::min(length, size - (size_t)at);
        return pack->read(to, offset + at, length) ? length : -EIO;
    }
    ssize_t write(const uint8_t*, size_t, off_t) override { return -EACCES; }
    int setSize(off_t) override { return -EACCES; }
    int flush() override { return 0; }
    off_t getSize() override { return size; }

public:
    PackFile(backend_t backend, Pack* pack, size_t offset, size_t size) : DataFile(0444, backend), pack(pack), offset(offset), size(size) {}
};

struct Tree : MemoryDirectory {
    Tree(backend_t backend) : MemoryDirectory(0755, backend) {}
    void add(const std::string& name, std::shared_ptr<File> child) {
        insertChild(name, child);
        child->locked().setParent(cast<Directory>());
    }
};

class Files : public Backend {
public:
    std::shared_ptr<DataFile> createFile(mode_t mode) override { return std::make_shared<MemoryDataFile>(mode, this); }
    std::shared_ptr<Directory> createDirectory(mode_t mode) override { return std::make_shared<Tree>(this); }
    std::shared_ptr<Symlink> createSymlink(std::string target) override { return std::make_shared<MemorySymlink>(target, this); }
};

std::string_view word(std::string_view& line) {
    size_t end = std::min(line.find(' '), line.size());
    auto first = line.substr(0, end);
    line.remove_prefix(std::min(end + 1, line.size()));
    return first;
}

/// Adds the files of the list. Each path is absolute.
void add_files(std::string_view list) {
    auto root = std::static_pointer_cast<Tree>(wasmFS.getRootDirectory());
    auto backend = root->getBackend();
    std::unordered_map<std::string, std::shared_ptr<Tree>> directories { { "", root } };
    auto directory = [&](auto& self, const std::string& path) -> std::shared_ptr<Tree> {
        if (auto found = directories.find(path); found != directories.end()) return found->second;
        size_t slash = path.rfind('/');
        auto parent = self(self, path.substr(0, slash));
        auto name = path.substr(slash + 1);
        auto made = std::static_pointer_cast<Tree>(parent->locked().getChild(name));
        if (!made) parent->add(name, made = std::make_shared<Tree>(backend));
        return directories[path] = made;
    };
    Pack* pack = nullptr;
    while (!list.empty()) {
        size_t end = std::min(list.find('\n'), list.size());
        auto line = list.substr(0, end);
        list.remove_prefix(std::min(end + 1, list.size()));
        auto kind = word(line);
        if (kind == "P") { pack = new Pack; pack->url = word(line), word(line), pack->part = std::stoul(std::string(line)); }
        else if (kind == "D") directory(directory, std::string(line));
        else if (kind == "F") {
            size_t offset = std::stoul(std::string(word(line))), size = std::stoul(std::string(word(line)));
            size_t slash = line.rfind('/');
            directory(directory, std::string(line.substr(0, slash)))->add(std::string(line.substr(slash + 1)), std::make_shared<PackFile>(backend, pack, offset, size));
        }
    }
}

} // namespace

/// Emscripten calls it for the directory `/`.
extern "C" backend_t wasmfs_create_root_dir(void) { return wasmFS.addBackend(std::make_unique<Files>()); }

// Rust's `main` has another name than that of C compilers for WebAssembly, which Emscripten calls.
extern "C" int rust_main(int argc, char** argv) __asm__("main");
extern "C" int start(int argc, char** argv) __asm__("__main_argc_argv");
extern "C" int start(int argc, char** argv) {
    for (auto url : { "files", "game/files" }) {
        size_t size;
        if (auto list = (const char*)web_fetch(url, &size)) add_files({ list, size });
    }
    // Not mounted: getcwd doesn't know the names of mounts.
    std::static_pointer_cast<Tree>(wasmFS.getRootDirectory())->add("saved", wasmfs_create_opfs_backend()->createDirectory(0777));
    setenv("JHOME", "/jdk", 1);
    setenv("JMODS", "/classes", 1);
    // The first argument is the directory to start in.
    if (argc > 1 && chdir(argv[1])) fprintf(stderr, "no directory %s\n", argv[1]);
    argv[argc > 1] = argv[0];
    return rust_main(argc - (argc > 1), argv + (argc > 1));
}
