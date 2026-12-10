#define _GNU_SOURCE
#include <dlfcn.h>
#include <errno.h>
#include <fcntl.h>
#include <poll.h>
#include <pthread.h>
#include <stdarg.h>
#include <stddef.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/ioctl.h>
#include <termios.h>
#include <time.h>
#include <unistd.h>

typedef int (*ioctl_fn_t)(int fd, unsigned long request, ...);
typedef ssize_t (*read_fn_t)(int fd, void *buf, size_t count);
typedef ssize_t (*write_fn_t)(int fd, const void *buf, size_t count);
typedef int (*close_fn_t)(int fd);

#define MAX_TRACKED_FD 1024

static ioctl_fn_t real_ioctl = NULL;
static read_fn_t real_read = NULL;
static write_fn_t real_write = NULL;
static close_fn_t real_close = NULL;

static pthread_mutex_t g_log_lock = PTHREAD_MUTEX_INITIALIZER;
static int g_log_fd = -2; /* -2 = uninitialized, -1 = disabled */
static char tty_label[MAX_TRACKED_FD][32];

static void init_syms(void) {
    if (!real_ioctl) real_ioctl = (ioctl_fn_t)dlsym(RTLD_NEXT, "ioctl");
    if (!real_read) real_read = (read_fn_t)dlsym(RTLD_NEXT, "read");
    if (!real_write) real_write = (write_fn_t)dlsym(RTLD_NEXT, "write");
    if (!real_close) real_close = (close_fn_t)dlsym(RTLD_NEXT, "close");
}

static int get_log_fd(void) {
    if (g_log_fd == -2) {
        const char *path = getenv("MAIMAI_SERIAL_LOG");
        if (path && path[0]) {
            g_log_fd = open(path, O_WRONLY | O_CREAT | O_APPEND | O_CLOEXEC, 0644);
            if (g_log_fd < 0) g_log_fd = -1;
        } else {
            g_log_fd = -1;
        }
    }
    return g_log_fd;
}

static void write_log_line(const char *msg, size_t len) {
    pthread_mutex_lock(&g_log_lock);
    int lfd = get_log_fd();
    if (lfd >= 0 && real_write) {
        size_t off = 0;
        while (off < len) {
            ssize_t w = real_write(lfd, msg + off, len - off);
            if (w <= 0) break;
            off += (size_t)w;
        }
    }
    pthread_mutex_unlock(&g_log_lock);
}

static void detect_tty(int fd) {
    if (fd < 0 || fd >= MAX_TRACKED_FD) return;
    if (tty_label[fd][0] != '\0') return;

    char proc_path[64];
    char target[256];
    snprintf(proc_path, sizeof(proc_path), "/proc/self/fd/%d", fd);
    ssize_t n = readlink(proc_path, target, sizeof(target) - 1);
    if (n <= 0) return;
    target[n] = '\0';

    if (strncmp(target, "/dev/ttyUSB", 11) == 0 ||
        strncmp(target, "/dev/ttyACM", 11) == 0 ||
        strncmp(target, "/dev/ttyS", 9) == 0) {
        const char *base = target + 5; /* skip "/dev/" */
        snprintf(tty_label[fd], sizeof(tty_label[fd]), "%.31s", base);
    }
}

static void format_ts(char *out, size_t sz) {
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    snprintf(out, sz, "%ld.%06ld", (long)ts.tv_sec, ts.tv_nsec / 1000L);
}

static void log_data_op(const char *op, int fd, size_t count, ssize_t ret, int err, const unsigned char *data) {
    char tsbuf[32];
    format_ts(tsbuf, sizeof(tsbuf));

    char line[512];
    int pos = snprintf(line, sizeof(line), "[%s] %s dev=%s fd=%d req=%zu ret=%zd errno=%d",
                       tsbuf, op, tty_label[fd], fd, count, ret, err);
    if (ret > 0 && data != NULL && pos > 0 && (size_t)pos < sizeof(line) - 10) {
        size_t show = (size_t)ret < 32 ? (size_t)ret : 32;
        pos += snprintf(line + pos, sizeof(line) - (size_t)pos, " hex=");
        for (size_t i = 0; i < show && (size_t)pos < sizeof(line) - 4; i++) {
            pos += snprintf(line + pos, sizeof(line) - (size_t)pos, "%02x", data[i]);
        }
        pos += snprintf(line + pos, sizeof(line) - (size_t)pos, " asc=\"");
        for (size_t i = 0; i < show && (size_t)pos < sizeof(line) - 4; i++) {
            unsigned char c = data[i];
            line[pos++] = (c >= 0x20 && c < 0x7f) ? (char)c : '.';
        }
        line[pos++] = '"';
    }
    if ((size_t)pos < sizeof(line) - 1) line[pos++] = '\n';
    write_log_line(line, (size_t)pos);
}

/* usbserial_generic lacks tiocmget/tiocmset; swallow ENOTTY so Wine/Mono SerialPort.Open succeeds. */
int ioctl(int fd, unsigned long request, ...) {
    init_syms();

    va_list ap;
    va_start(ap, request);
    void *arg = va_arg(ap, void *);
    va_end(ap);

    int is_serial_req = (request == TCGETS || request == TCSETS ||
                         request == TCSETSW || request == TCSETSF ||
                         request == 0x802c542aUL || request == 0x402c542bUL ||
                         request == 0x402c542cUL || request == 0x402c542dUL ||
                         request == TIOCMGET || request == TIOCMSET ||
                         request == TIOCMBIS || request == TIOCMBIC);
    if (is_serial_req) {
        int saved = errno;
        detect_tty(fd);
        errno = saved;
    }

    int ret = real_ioctl(fd, request, arg);
    int err = errno;
    if (ret == -1 && err == ENOTTY &&
        (request == TIOCMGET || request == TIOCMSET ||
         request == TIOCMBIS || request == TIOCMBIC)) {
        if (request == TIOCMGET && arg != NULL) {
            *(int *)arg = 0;
        }
        ret = 0;
        err = 0;
    }

    if (is_serial_req && fd >= 0 && fd < MAX_TRACKED_FD && tty_label[fd][0] != '\0') {
        char tsbuf[32];
        format_ts(tsbuf, sizeof(tsbuf));
        char line[192];
        int len = snprintf(line, sizeof(line), "[%s] IOCTL dev=%s fd=%d req=0x%lx ret=%d errno=%d\n",
                           tsbuf, tty_label[fd], fd, request, ret, err);
        if (len > 0) write_log_line(line, (size_t)len);
    }

    errno = err;
    return ret;
}

ssize_t read(int fd, void *buf, size_t count) {
    init_syms();
    ssize_t ret = real_read(fd, buf, count);
    int err = errno;
    if (fd >= 0 && fd < MAX_TRACKED_FD && tty_label[fd][0] != '\0') {
        if (ret == 0 && count > 0) {
            struct pollfd pfd = { .fd = fd, .events = POLLIN, .revents = 0 };
            poll(&pfd, 1, 0);
            if (!(pfd.revents & (POLLHUP | POLLERR | POLLNVAL))) {
                ret = -1;
                err = EAGAIN;
            }
        }
        static unsigned long eagain_logged = 0;
        if (ret == -1 && err == EAGAIN) {
            if (eagain_logged < 30) {
                eagain_logged++;
                log_data_op("READ", fd, count, ret, err, NULL);
            }
        } else {
            log_data_op("READ", fd, count, ret, err, (const unsigned char *)buf);
        }
    }
    errno = err;
    return ret;
}

ssize_t write(int fd, const void *buf, size_t count) {
    init_syms();
    ssize_t ret = real_write(fd, buf, count);
    int err = errno;
    if (fd >= 0 && fd < MAX_TRACKED_FD && tty_label[fd][0] != '\0') {
        log_data_op("WRITE", fd, count, ret, err, (const unsigned char *)buf);
    }
    errno = err;
    return ret;
}

int close(int fd) {
    init_syms();
    if (fd >= 0 && fd < MAX_TRACKED_FD && tty_label[fd][0] != '\0') {
        char tsbuf[32];
        format_ts(tsbuf, sizeof(tsbuf));
        char line[160];
        int len = snprintf(line, sizeof(line), "[%s] CLOSE dev=%s fd=%d\n",
                           tsbuf, tty_label[fd], fd);
        if (len > 0) write_log_line(line, (size_t)len);
        tty_label[fd][0] = '\0';
    }
    return real_close(fd);
}
