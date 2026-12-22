// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// TS5: independent Reboot service on 127.0.0.1:8092.
// It owns the clean systemctl reboot and the micom watchdog fallback only.
// It has no settings-app dependency and writes no other app's state.
#define _GNU_SOURCE
#include <arpa/inet.h>
#include <ctype.h>
#include <errno.h>
#include <dirent.h>
#include <fcntl.h>
#include <netinet/in.h>
#include <signal.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <strings.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/types.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>

#define DEFAULT_RW_DIR "/rw_data/reboot"
#define DEFAULT_PORT 8092
#define DEFAULT_REBOOT_COMMAND "/bin/systemctl"
#define DEFAULT_WDT_MS 20000
#define REQUEST_TIMEOUT_MS 2000
#define DEFAULT_WDT_COMMAND \
    "/usr/bin/dbus-send --system --print-reply --reply-timeout=8000 " \
    "--dest=com.lge.car.micom /Ihu " \
    "com.lge.car.micom.ihu.SetETCCPUWDTReset array:byte:0x00"

static char g_rw[512] = DEFAULT_RW_DIR;
static char g_reboot_cmd[512] = DEFAULT_REBOOT_COMMAND;
static char g_wdt_cmd[1024] = DEFAULT_WDT_COMMAND;
static int g_wdt_ms = DEFAULT_WDT_MS;
static int g_state; /* 0 idle, 1 rebooting, 2 error */
static char g_message[256] = "idle";
static char g_error[256];
static pid_t g_child = -1;
static long long g_started_ms, g_wdt_at_ms;
static int g_wdt_sent, g_wdt_ok = -1;

static long long mono_ms(void)
{
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return (long long)ts.tv_sec * 1000 + ts.tv_nsec / 1000000;
}

static void json_escape(const char *in, char *out, size_t n)
{
    size_t j = 0;
    for (size_t i = 0; in && in[i] && j + 2 < n; i++) {
        if (in[i] == '"' || in[i] == '\\') out[j++] = '\\';
        out[j++] = in[i];
    }
    out[j] = 0;
}

static int process_running(const char *name)
{
    DIR *dir = opendir("/proc");
    struct dirent *ent;
    if (!dir) return 0;
    while ((ent = readdir(dir)) != NULL) {
        char path[300], comm[128];
        if (ent->d_name[0] < '0' || ent->d_name[0] > '9') continue;
        snprintf(path, sizeof(path), "/proc/%.20s/comm", ent->d_name);
        FILE *f = fopen(path, "r");
        if (!f) continue;
        int hit = 0;
        if (fgets(comm, sizeof(comm), f)) {
            // comm is the executable basename truncated to 15 bytes. Match it
            // exactly: a prefix match would let a stray "AppUpgrade-helper"
            // or "AppUpgrade (copy)" withhold the hard reset. Both OEM names
            // fit inside the 15-byte limit.
            comm[strcspn(comm, "\r\n")] = 0;
            hit = strcmp(comm, name) == 0;
        }
        fclose(f);
        if (hit) { closedir(dir); return 1; }
    }
    closedir(dir);
    return 0;
}

static int update_running(void)
{
    return process_running("AppUpgrade") || process_running("AppScomoDM");
}

static void send_all(int fd, const char *s)
{
    size_t left = strlen(s);
    while (left) {
        ssize_t n = send(fd, s, left, MSG_NOSIGNAL);
        if (n <= 0) return;
        s += n;
        left -= (size_t)n;
    }
}

static void respond(int fd, int code, const char *body)
{
    char head[256];
    const char *reason = code == 200 ? "OK" : code == 202 ? "Accepted" :
                         code == 403 ? "Forbidden" : code == 409 ? "Conflict" : "Bad Request";
    snprintf(head, sizeof(head),
             "HTTP/1.1 %d %s\r\nContent-Type: application/json\r\n"
             "Content-Length: %zu\r\nConnection: close\r\n\r\n",
             code, reason, strlen(body));
    send_all(fd, head);
    send_all(fd, body);
}

static int run_wdt_command(void)
{
    char outpath[640];
    int fd;
    pid_t pid;
    int status = 0;

    // Parity with the legacy diagnostics: the micom command's stdout/stderr
    // land in /rw_data/reboot/wdt_call.out, truncated per call.
    snprintf(outpath, sizeof(outpath), "%s/wdt_call.out", g_rw);
    fd = open(outpath, O_WRONLY | O_CREAT | O_TRUNC | O_CLOEXEC, 0600);
    if (fd >= 0 && fchmod(fd, 0600) != 0) {
        // `mode` on open() only applies to a created file; an existing
        // wdt_call.out keeps its old bits. The diagnostics must not stay
        // group/world-readable, so refuse that redirect instead of writing
        // through it. The watchdog itself still runs.
        fprintf(stderr, "warning: cannot restrict %s to 0600: %s\n",
                outpath, strerror(errno));
        close(fd);
        fd = -1;
    }
    pid = fork();
    if (pid < 0) {
        if (fd >= 0) close(fd);
        return 0;
    }
    if (pid == 0) {
        if (fd >= 0) {
            dup2(fd, STDOUT_FILENO);
            dup2(fd, STDERR_FILENO);
            close(fd);
        }
        execl("/bin/sh", "sh", "-c", g_wdt_cmd, (char *)NULL);
        _exit(127);
    }
    if (fd >= 0) close(fd);
    while (waitpid(pid, &status, 0) < 0) {
        if (errno != EINTR)
            return 0;
    }
    return WIFEXITED(status) && WEXITSTATUS(status) == 0;
}

static void wdt_now(void)
{
    if (g_state != 1 || g_wdt_sent) return;
    g_wdt_sent = 1;

    // Reap the clean-reboot client before deciding. The queued clean reboot
    // cannot be undone, but a lingering client must not become a zombie.
    if (g_child > 0) {
        kill(g_child, SIGKILL);
        waitpid(g_child, NULL, 0);
        g_child = -1;
    }

    // Re-check the update interlock at the last moment: an update that started
    // during the reboot window must not be interrupted by a hard reset.
    if (update_running()) {
        g_state = 2;
        g_wdt_ok = -1;
        snprintf(g_message, sizeof(g_message), "firmware update in progress");
        snprintf(g_error, sizeof(g_error),
                 "hard reset withheld while an update is running");
        return;
    }

    sync();
    g_wdt_ok = run_wdt_command();
    g_state = 2;
    snprintf(g_message, sizeof(g_message), "micom watchdog reset %s",
             g_wdt_ok ? "sent" : "failed");
}

static void start_reboot(void)
{
    g_state = 1;
    g_wdt_sent = 0;
    g_wdt_ok = -1;
    g_error[0] = 0;
    g_started_ms = mono_ms();
    g_wdt_at_ms = g_started_ms + g_wdt_ms;
    snprintf(g_message, sizeof(g_message), "rebooting");
    g_child = fork();
    if (g_child == 0) {
        execl(g_reboot_cmd, g_reboot_cmd, "reboot", "--no-block", (char *)NULL);
        _exit(127);
    }
    if (g_child < 0) {
        snprintf(g_error, sizeof(g_error), "cannot start reboot: %s", strerror(errno));
        // Keep state rebooting and let the deadline drive the hard-reset
        // fallback; the clean path failed.
        g_wdt_at_ms = mono_ms();
    }
}

static void status_json(char *out, size_t n)
{
    char msg[256], err[256], tmp[768];
    json_escape(g_message, msg, sizeof(msg));
    json_escape(g_error, err, sizeof(err));
    snprintf(tmp, sizeof(tmp),
             "{\"ok\":true,\"state\":\"%s\",\"message\":\"%s\",\"error\":\"%s\","
             "\"wdt_ms\":%d,\"wdt_sent\":%d,\"wdt_ok\":%d}\n",
             g_state == 1 ? "rebooting" : g_state == 2 ? "error" : "idle",
             msg, err, g_wdt_ms, g_wdt_sent, g_wdt_ok);
    size_t len = strlen(tmp);
    if (len >= n) len = n - 1;
    memcpy(out, tmp, len);
    out[len] = 0;
}

static void tick(void)
{
    if (g_state == 1 && g_child > 0) {
        int st = 0;
        if (waitpid(g_child, &st, WNOHANG) == g_child) {
            g_child = -1;
            // A clean command that returns before the unit reboots is still
            // followed by the deadline fallback. A failed command records the
            // reason but must not cancel the watchdog.
            if (WIFEXITED(st) && WEXITSTATUS(st) != 0 && !g_error[0])
                snprintf(g_error, sizeof(g_error),
                         "reboot command exited %d", WEXITSTATUS(st));
            else if (WIFSIGNALED(st) && !g_error[0])
                snprintf(g_error, sizeof(g_error),
                         "reboot command killed by signal %d", WTERMSIG(st));
        }
    }
    if (g_state == 1 && mono_ms() >= g_wdt_at_ms)
        wdt_now();
}

// Read one header value exactly; false when absent. Values are trimmed but
// otherwise compared byte-for-byte by the caller.
static int header_value(const char *headers, const char *name, char *out, size_t n)
{
    const char *p = headers;
    size_t name_len = strlen(name);
    while (p && *p) {
        const char *eol = strstr(p, "\r\n");
        size_t len = eol ? (size_t)(eol - p) : strlen(p);
        const char *colon = memchr(p, ':', len);
        if (colon && (size_t)(colon - p) == name_len &&
            !strncasecmp(p, name, name_len)) {
            const char *v = colon + 1;
            const char *end = p + len;
            while (v < end && (*v == ' ' || *v == '\t')) v++;
            while (end > v && (end[-1] == ' ' || end[-1] == '\t')) end--;
            size_t vlen = (size_t)(end - v);
            if (vlen >= n) vlen = n - 1;
            memcpy(out, v, vlen);
            out[vlen] = 0;
            return 1;
        }
        p = eol ? eol + 2 : NULL;
    }
    return 0;
}

static int header_present(const char *headers, const char *name)
{
    char value[8];
    return header_value(headers, name, value, sizeof(value));
}

static void handle(int fd)
{
    char buf[8192], body[1024], value[64];
    struct timeval tv = {REQUEST_TIMEOUT_MS / 1000, (REQUEST_TIMEOUT_MS % 1000) * 1000};
    setsockopt(fd, SOL_SOCKET, SO_RCVTIMEO, &tv, sizeof(tv));
    ssize_t n = recv(fd, buf, sizeof(buf) - 1, 0);
    if (n <= 0) { close(fd); return; }
    buf[n] = 0;

    char *sp1 = strchr(buf, ' ');
    if (!sp1) { respond(fd, 400, "{\"ok\":false}\n"); close(fd); return; }
    *sp1 = 0;
    const char *method = buf;
    char *sp2 = strchr(sp1 + 1, ' ');
    if (!sp2) { respond(fd, 400, "{\"ok\":false}\n"); close(fd); return; }
    *sp2 = 0;
    const char *path = sp1 + 1;
    char *headers = strstr(sp2 + 1, "\r\n");
    if (headers) headers += 2;

    if (!strcmp(path, "/health")) {
        respond(fd, 200, "{\"ok\":true,\"service\":\"reboot\"}\n");
    } else if (!strcmp(path, "/status")) {
        status_json(body, sizeof(body));
        respond(fd, 200, body);
    } else if (!strcmp(path, "/reboot") && !strcmp(method, "POST")) {
        int has_app = headers && header_value(headers, "X-Reboot-App", value, sizeof(value));
        if (!has_app || strcmp(value, "1") != 0 || header_present(headers, "Origin")) {
            respond(fd, 403, "{\"ok\":false,\"reason\":\"forbidden\"}\n");
        } else if (g_state == 1) {
            respond(fd, 409, "{\"ok\":false,\"reason\":\"already_rebooting\"}\n");
        } else if (update_running()) {
            respond(fd, 409, "{\"ok\":false,\"reason\":\"update_in_progress\"}\n");
        } else {
            respond(fd, 202, "{\"ok\":true,\"state\":\"rebooting\"}\n");
            start_reboot();
        }
    } else {
        respond(fd, 404, "{\"ok\":false,\"error\":\"not found\"}\n");
    }
    close(fd);
}

static int serve(int port)
{
    int fd = socket(AF_INET, SOCK_STREAM, 0), one = 1;
    struct sockaddr_in a;
    if (fd < 0) return 1;
    setsockopt(fd, SOL_SOCKET, SO_REUSEADDR, &one, sizeof(one));
    memset(&a, 0, sizeof(a));
    a.sin_family = AF_INET;
    a.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
    a.sin_port = htons((uint16_t)port);
    if (bind(fd, (struct sockaddr *)&a, sizeof(a)) < 0) { perror("bind"); return 1; }
    listen(fd, 8);
    fprintf(stderr, "reboot daemon on 127.0.0.1:%d\n", port);
    for (;;) {
        fd_set set;
        struct timeval tv = {0, 200000};
        FD_ZERO(&set); FD_SET(fd, &set);
        if (select(fd + 1, &set, NULL, NULL, &tv) > 0) {
            int c = accept(fd, NULL, NULL);
            if (c >= 0) handle(c);
        }
        tick();
    }
}

static int parse_int(const char *s, int lo, int hi, int *out)
{
    char *end = NULL;
    long v = strtol(s, &end, 10);
    if (!s[0] || !end || *end || v < lo || v > hi) return 0;
    *out = (int)v;
    return 1;
}

int main(int argc, char **argv)
{
    int port = DEFAULT_PORT, once = 0;
    for (int i = 1; i < argc; i++) {
        if (!strcmp(argv[i], "--rw-dir") && i + 1 < argc) snprintf(g_rw, sizeof(g_rw), "%s", argv[++i]);
        else if (!strcmp(argv[i], "--port") && i + 1 < argc) {
            if (!parse_int(argv[++i], 1, 65535, &port)) {
                fprintf(stderr, "invalid --port\n"); return 2;
            }
        } else if (!strcmp(argv[i], "--reboot-command") && i + 1 < argc) snprintf(g_reboot_cmd, sizeof(g_reboot_cmd), "%s", argv[++i]);
        else if (!strcmp(argv[i], "--reboot-wdt-ms") && i + 1 < argc) {
            if (!parse_int(argv[++i], 100, 600000, &g_wdt_ms)) {
                fprintf(stderr, "invalid --reboot-wdt-ms\n"); return 2;
            }
        } else if (!strcmp(argv[i], "--wdt-command") && i + 1 < argc) snprintf(g_wdt_cmd, sizeof(g_wdt_cmd), "%s", argv[++i]);
        else if (!strcmp(argv[i], "--status")) once = 1;
        else {
            fprintf(stderr, "usage: %s [--rw-dir DIR] [--port N] "
                            "[--reboot-command CMD] [--reboot-wdt-ms N] "
                            "[--wdt-command CMD] [--status]\n", argv[0]);
            return 2;
        }
    }
    mkdir(g_rw, 0755);
    if (once) { char b[1024]; status_json(b, sizeof(b)); fputs(b, stdout); return 0; }
    signal(SIGPIPE, SIG_IGN);
    return serve(port);
}
