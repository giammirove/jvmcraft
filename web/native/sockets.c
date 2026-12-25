// A page can't open sockets. To programs it is like a computer without a network.
#include <errno.h>
#include <poll.h>
#include <sys/socket.h>
#include <unistd.h>
#include <emscripten.h>
#include <emscripten/threading.h>

int socket(int domain, int type, int protocol) { errno = EAFNOSUPPORT; return -1; }

/// Data only goes from the second to the first. The class library just needs a socket whose other end is closed.
int socketpair(int domain, int type, int protocol, int sockets[2]) { return pipe(sockets); }

extern int __syscall_poll(intptr_t files, int count, int timeout);

/// Emscripten's doesn't wait, and nothing tells when a file changes.
int poll(struct pollfd* files, nfds_t count, int timeout) {
    enum { STEP = 10 };
    double end = emscripten_get_now() + timeout;
    for (;;) {
        int result = __syscall_poll((intptr_t)files, count, 0);
        if (result < 0) { errno = -result; return -1; }
        double left = timeout < 0 ? STEP : end - emscripten_get_now();
        if (result || left <= 0) return result;
        emscripten_thread_sleep(left < STEP ? left : STEP);
    }
}
