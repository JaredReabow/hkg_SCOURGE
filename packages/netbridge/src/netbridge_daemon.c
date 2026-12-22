// SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
// SPDX-License-Identifier: AGPL-3.0-only
// Pi Netbridge manager daemon for the head unit.
//
// It reconciles the car-side Pi default route and DNS over the Orange Pi USB
// link, keeps the cellular default as a metric-400 fallback, and exposes a
// loopback-only status/control API (default 127.0.0.1:8097).
#define _GNU_SOURCE
#include <arpa/inet.h>
#include <ctype.h>
#include <errno.h>
#include <fcntl.h>
#include <limits.h>
#include <netinet/in.h>
#include <signal.h>
#include <stdarg.h>
#include <stdbool.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <strings.h>
#include <sys/select.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/types.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>

#define DEFAULT_RW_DIR "/rw_data/netbridge"
#define DEFAULT_PORT 8097
#define DEFAULT_INTERVAL_MS 2000
#define DEFAULT_IP_COMMAND "/sbin/ip"
#define DEFAULT_PING_COMMAND "/bin/ping"
#define DEFAULT_RESOLV "/etc/resolv.conf"
#define DEFAULT_RESOLV_BACKUP "/run/netbridge.resolv.orig"
#define DEFAULT_SYS_CLASS_NET "/sys/class/net"
#define DEFAULT_MOUNTS "/proc/mounts"
#define PI_IP "10.55.0.1"
#define PI_NET "10.55.0.0/24"
#define PI_IFACE "usb0"
#define FALLBACK_METRIC 400
#define REQUEST_TIMEOUT_MS 2000
#define BUILD_ID "0.1.4"

static char g_rw[512] = DEFAULT_RW_DIR;
static char g_ip_cmd[512] = DEFAULT_IP_COMMAND;
static char g_ping_cmd[512] = DEFAULT_PING_COMMAND;
static char g_resolv[512] = DEFAULT_RESOLV;
static char g_resolv_backup[512] = DEFAULT_RESOLV_BACKUP;
static char g_sys_class_net[512] = DEFAULT_SYS_CLASS_NET;
static char g_mounts[512] = DEFAULT_MOUNTS;
static int g_interval_ms = DEFAULT_INTERVAL_MS;
static volatile sig_atomic_t g_stop;
static int g_enabled = 1;
static int g_pi_reachable;
static char g_last_error[256];
static char g_status_json[8192];

struct default_route {
    char gw[64];
    char dev[64];
    int metric;
};

struct route_state {
    struct default_route defaults[32];
    int count;
    int has_usb_onlink;
};

static long long mono_ms(void)
{
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return (long long)ts.tv_sec * 1000 + ts.tv_nsec / 1000000;
}

static long long epoch_ms(void)
{
    struct timespec ts;
    clock_gettime(CLOCK_REALTIME, &ts);
    return (long long)ts.tv_sec * 1000 + ts.tv_nsec / 1000000;
}

static void json_escape(const char *in, char *out, size_t n)
{
    size_t j = 0;
    for (size_t i = 0; in && in[i] && j + 8 < n; i++) {
        unsigned char c = (unsigned char)in[i];
        if (c == '"' || c == '\\') {
            out[j++] = '\\';
            out[j++] = (char)c;
        } else if (c == '\n') {
            out[j++] = '\\'; out[j++] = 'n';
        } else if (c == '\r') {
            out[j++] = '\\'; out[j++] = 'r';
        } else if (c == '\t') {
            out[j++] = '\\'; out[j++] = 't';
        } else if (c < 0x20) {
            j += (size_t)snprintf(out + j, n - j, "\\u%04x", c);
        } else {
            out[j++] = (char)c;
        }
    }
    out[j] = 0;
}

static int mkdir_p(const char *path)
{
    char tmp[PATH_MAX];
    size_t len = strlen(path);
    if (len == 0 || len >= sizeof(tmp)) return -1;
    memcpy(tmp, path, len + 1);
    while (len > 1 && tmp[len - 1] == '/') tmp[--len] = 0;
    for (char *p = tmp + 1; *p; p++) {
        if (*p == '/') {
            *p = 0;
            if (mkdir(tmp, 0755) != 0 && errno != EEXIST) return -1;
            *p = '/';
        }
    }
    if (mkdir(tmp, 0755) != 0 && errno != EEXIST) return -1;
    return 0;
}

static int read_text_file(const char *path, char *out, size_t n)
{
    FILE *f = fopen(path, "r");
    if (!f) return -1;
    size_t got = fread(out, 1, n - 1, f);
    int ok = ferror(f) ? -1 : 0;
    fclose(f);
    out[got] = 0;
    return ok;
}

static int write_text_atomic(const char *path, const char *data, mode_t mode)
{
    char tmp[PATH_MAX];
    if ((size_t)snprintf(tmp, sizeof(tmp), "%s.tmp.%ld", path, (long)getpid()) >= sizeof(tmp))
        return -1;
    int fd = open(tmp, O_WRONLY | O_CREAT | O_TRUNC | O_CLOEXEC, mode);
    if (fd < 0) return -1;
    size_t len = strlen(data);
    size_t off = 0;
    while (off < len) {
        ssize_t wr = write(fd, data + off, len - off);
        if (wr < 0) {
            if (errno == EINTR) continue;
            close(fd);
            unlink(tmp);
            return -1;
        }
        off += (size_t)wr;
    }
    fsync(fd);
    close(fd);
    chmod(tmp, mode);
    if (rename(tmp, path) != 0) {
        unlink(tmp);
        return -1;
    }
    return 0;
}

/* Run argv without a shell; capture stdout (if out != NULL) and exit status. */
static int run_capture(char *const argv[], char *out, size_t out_n, int *status_out)
{
    int pipefd[2];
    if (pipe(pipefd) != 0) return -1;
    pid_t pid = fork();
    if (pid < 0) {
        close(pipefd[0]); close(pipefd[1]);
        return -1;
    }
    if (pid == 0) {
        int devnull = open("/dev/null", O_RDWR);
        if (devnull >= 0) {
            dup2(devnull, STDIN_FILENO);
            dup2(devnull, STDERR_FILENO);
            if (devnull > 2) close(devnull);
        }
        dup2(pipefd[1], STDOUT_FILENO);
        close(pipefd[0]); close(pipefd[1]);
        execv(argv[0], argv);
        _exit(127);
    }
    close(pipefd[1]);
    size_t used = 0;
    char discard[256];
    for (;;) {
        char *dst = (out && used + 1 < out_n) ? out + used : discard;
        size_t room = (out && used + 1 < out_n) ? out_n - used - 1 : sizeof(discard);
        ssize_t rd = read(pipefd[0], dst, room);
        if (rd < 0) {
            if (errno == EINTR) continue;
            break;
        }
        if (rd == 0) break;
        if (out && used + 1 < out_n) used += (size_t)rd;
    }
    close(pipefd[0]);
    if (out && out_n > 0) out[used] = 0;
    int st = 0;
    while (waitpid(pid, &st, 0) < 0) {
        if (errno != EINTR) return -1;
    }
    if (status_out) *status_out = st;
    return (WIFEXITED(st) && WEXITSTATUS(st) == 0) ? 0 : -1;
}

static int run_cmd(char *const argv[], int quiet)
{
    char out[1024];
    int st = 0;
    int rc = run_capture(argv, quiet ? NULL : out, quiet ? 0 : sizeof(out), &st);
    (void)st;
    (void)out;
    return rc;
}

/* Explicit wrappers keep argv construction auditable. */
static int ip_show_routes(char *out, size_t out_n)
{
    char *argv[] = {g_ip_cmd, "route", NULL};
    return run_capture(argv, out, out_n, NULL);
}

static int ip_add_cell_fallback(const char *gw, const char *dev)
{
    char *argv[] = {g_ip_cmd, "route", "add", "default", "via", (char *)gw,
                    "dev", (char *)dev, "metric", "400", NULL};
    return run_cmd(argv, 1);
}

static int ip_replace_pi_default(void)
{
    char *argv[] = {g_ip_cmd, "route", "replace", "default", "via", PI_IP,
                    "dev", PI_IFACE, "metric", "0", NULL};
    return run_cmd(argv, 1);
}

static int ip_del_pi_default(void)
{
    char *argv[] = {g_ip_cmd, "route", "del", "default", "via", PI_IP,
                    "dev", PI_IFACE, NULL};
    return run_cmd(argv, 1);
}

static int ip_del_cell_fallback(const char *gw, const char *dev)
{
    char *argv[] = {g_ip_cmd, "route", "del", "default", "via", (char *)gw,
                    "dev", (char *)dev, "metric", "400", NULL};
    return run_cmd(argv, 1);
}

static int ip_replace_cell_default(const char *gw, const char *dev)
{
    char *argv[] = {g_ip_cmd, "route", "replace", "default", "via", (char *)gw,
                    "dev", (char *)dev, NULL};
    return run_cmd(argv, 1);
}

static int parse_routes(struct route_state *rs)
{
    char buf[16384];
    memset(rs, 0, sizeof(*rs));
    if (ip_show_routes(buf, sizeof(buf)) != 0) return -1;
    char *save = NULL;
    for (char *line = strtok_r(buf, "\n", &save); line;
         line = strtok_r(NULL, "\n", &save)) {
        if (strncmp(line, "default ", 8) == 0) {
            char copy[512];
            snprintf(copy, sizeof(copy), "%s", line);
            struct default_route r;
            memset(&r, 0, sizeof(r));
            char *ts = NULL;
            char *tok = strtok_r(copy, " \t\r", &ts);
            if (!tok || strcmp(tok, "default") != 0) continue;
            while ((tok = strtok_r(NULL, " \t\r", &ts)) != NULL) {
                if (!strcmp(tok, "via")) {
                    char *v = strtok_r(NULL, " \t\r", &ts);
                    if (v) snprintf(r.gw, sizeof(r.gw), "%s", v);
                } else if (!strcmp(tok, "dev")) {
                    char *v = strtok_r(NULL, " \t\r", &ts);
                    if (v) snprintf(r.dev, sizeof(r.dev), "%s", v);
                } else if (!strcmp(tok, "metric")) {
                    char *v = strtok_r(NULL, " \t\r", &ts);
                    if (v) r.metric = atoi(v);
                }
            }
            if (r.gw[0] && r.dev[0] && rs->count < 32)
                rs->defaults[rs->count++] = r;
        } else if (strstr(line, PI_NET) && strstr(line, "dev usb0")) {
            rs->has_usb_onlink = 1;
        }
    }
    return 0;
}

static int route_has(const struct route_state *rs, const char *gw,
                     const char *dev, int metric)
{
    for (int i = 0; i < rs->count; i++) {
        const struct default_route *r = &rs->defaults[i];
        if ((!gw || !strcmp(r->gw, gw)) && (!dev || !strcmp(r->dev, dev)) &&
            r->metric == metric)
            return 1;
    }
    return 0;
}

static int find_cell_route(const struct route_state *rs, struct default_route *out)
{
    int found = 0;
    struct default_route best;
    memset(&best, 0, sizeof(best));
    for (int i = 0; i < rs->count; i++) {
        const struct default_route *r = &rs->defaults[i];
        if (!strcmp(r->dev, PI_IFACE)) continue;
        if (!r->gw[0]) continue;
        if (!found || r->metric < best.metric) {
            best = *r;
            found = 1;
        }
    }
    if (found && out) *out = best;
    return found;
}

static int has_pi_default(const struct route_state *rs, int *metric)
{
    int found = 0;
    int best = 0;
    for (int i = 0; i < rs->count; i++) {
        const struct default_route *r = &rs->defaults[i];
        if (!strcmp(r->gw, PI_IP) && !strcmp(r->dev, PI_IFACE)) {
            if (!found || r->metric < best) best = r->metric;
            found = 1;
        }
    }
    if (metric) *metric = best;
    return found;
}

static int has_other_metric0(const struct route_state *rs)
{
    for (int i = 0; i < rs->count; i++) {
        const struct default_route *r = &rs->defaults[i];
        if (r->metric == 0 && strcmp(r->dev, PI_IFACE) != 0) return 1;
    }
    return 0;
}

static int pi_link_ok(void)
{
    struct route_state rs;
    if (parse_routes(&rs) != 0 || !rs.has_usb_onlink) return 0;
    char *argv[] = {g_ping_cmd, "-c", "1", "-W", "1", PI_IP, NULL};
    char out[256];
    if (run_capture(argv, out, sizeof(out), NULL) != 0) return 0;
    return 1;
}

static int apply_routes(void)
{
    struct route_state rs;
    if (parse_routes(&rs) != 0) {
        snprintf(g_last_error, sizeof(g_last_error), "cannot read route table");
        return -1;
    }
    struct default_route cell;
    if (find_cell_route(&rs, &cell)) {
        /* A previous cellular context's metric-400 fallback may still exist.
         * Delete stale fallbacks before adding/wrapping the current context. */
        for (int i = 0; i < rs.count; i++) {
            const struct default_route *r = &rs.defaults[i];
            if (r->metric != FALLBACK_METRIC || !strcmp(r->dev, PI_IFACE))
                continue;
            if (!strcmp(r->gw, cell.gw) && !strcmp(r->dev, cell.dev))
                continue;
            ip_del_cell_fallback(r->gw, r->dev);
        }
        if (parse_routes(&rs) != 0) return -1;
        if (find_cell_route(&rs, &cell) && cell.metric != FALLBACK_METRIC &&
            !route_has(&rs, cell.gw, cell.dev, FALLBACK_METRIC)) {
            if (ip_add_cell_fallback(cell.gw, cell.dev) != 0) {
                snprintf(g_last_error, sizeof(g_last_error),
                         "cannot add cellular fallback via %s dev %s", cell.gw, cell.dev);
                return -1;
            }
            if (parse_routes(&rs) != 0) return -1;
        }
    }
    int pi_metric = -1;
    int have_pi = has_pi_default(&rs, &pi_metric);
    if (!(have_pi && pi_metric == 0 && !has_other_metric0(&rs))) {
        if (ip_replace_pi_default() != 0) {
            snprintf(g_last_error, sizeof(g_last_error),
                     "cannot set Pi default via %s on %s", PI_IP, PI_IFACE);
            return -1;
        }
    }
    return 0;
}

static int restore_routes(void)
{
    struct route_state rs;
    if (parse_routes(&rs) != 0) return -1;
    for (int guard = 0; guard < 8; guard++) {
        int metric = 0;
        if (!has_pi_default(&rs, &metric)) break;
        ip_del_pi_default();
        if (parse_routes(&rs) != 0) return -1;
    }
    struct default_route cell;
    if (!find_cell_route(&rs, &cell)) return 0;
    if (route_has(&rs, cell.gw, cell.dev, FALLBACK_METRIC)) {
        ip_del_cell_fallback(cell.gw, cell.dev);
        if (parse_routes(&rs) != 0) return -1;
    }
    /* If no metric-0 default remains, restore the cellular route as metric 0. */
    int need = 1;
    for (int i = 0; i < rs.count; i++) {
        if (rs.defaults[i].metric == 0) { need = 0; break; }
    }
    if (need && ip_replace_cell_default(cell.gw, cell.dev) != 0) {
        snprintf(g_last_error, sizeof(g_last_error),
                 "cannot restore cellular default via %s dev %s", cell.gw, cell.dev);
        return -1;
    }
    return 0;
}

static int resolv_is_managed(const char *text)
{
    return strstr(text, "# Managed by netbridge") != NULL;
}

/* Resolve g_resolv to its writable target. realpath() alone fails for a
 * dangling symlink: on the head unit /etc/resolv.conf -> /tmp/resolv.conf
 * and the tmpfs target may not exist yet at boot. Following the link
 * manually keeps the write off the read-only /etc directory. Returns -1 for
 * a symlink loop, an over-long chain or an unreadable link so callers never
 * overwrite a symlink (or the wrong file) through a truncated path. */
static int resolv_target(char *out, size_t n)
{
    char cur[PATH_MAX];
    if (snprintf(cur, sizeof(cur), "%s", g_resolv) >= (int)sizeof(cur))
        return -1;
    for (int depth = 0; depth <= 8; depth++) {
        struct stat lst;
        if (lstat(cur, &lst) != 0) {
            if (errno == ENOENT) {
                if (snprintf(out, n, "%s", cur) >= (int)n) return -1;
                return 0;
            }
            return -1;
        }
        if (!S_ISLNK(lst.st_mode)) {
            char resolved[PATH_MAX];
            if (realpath(cur, resolved) != NULL) {
                if (snprintf(out, n, "%s", resolved) >= (int)n) return -1;
                return 0;
            }
            if (snprintf(out, n, "%s", cur) >= (int)n) return -1;
            return 0;
        }
        if (depth == 8) return -1;
        char link[PATH_MAX];
        ssize_t len = readlink(cur, link, sizeof(link) - 1);
        if (len <= 0) return -1;
        link[len] = 0;
        char next[PATH_MAX];
        if (link[0] == '/') {
            if (snprintf(next, sizeof(next), "%s", link) >= (int)sizeof(next))
                return -1;
        } else {
            char dir[PATH_MAX];
            if (snprintf(dir, sizeof(dir), "%s", cur) >= (int)sizeof(dir))
                return -1;
            char *slash = strrchr(dir, '/');
            if (slash) *slash = 0;
            else snprintf(dir, sizeof(dir), ".");
            int used = snprintf(next, sizeof(next), "%s/%s", dir, link);
            if (used < 0 || (size_t)used >= sizeof(next)) return -1;
        }
        if (snprintf(cur, sizeof(cur), "%s", next) >= (int)sizeof(cur))
            return -1;
    }
    return -1;
}

/* The exact resolv.conf text netbridge writes.  restore_resolv() uses it to
 * recognise a live target that is still byte-identical to what we wrote. */
static const char resolv_wanted[] =
    "# Managed by netbridge (Pi first, public DNS fallbacks)\n"
    "nameserver 10.55.0.1\n"
    "nameserver 1.1.1.1\n"
    "nameserver 8.8.8.8\n";

static int read_resolv_if_present(const char *path, char *out, size_t n,
                                  int *had)
{
    struct stat st;
    if (stat(path, &st) != 0) {
        if (errno == ENOENT) {
            *had = 0;
            return 0;
        }
        return -1;
    }
    if (read_text_file(path, out, n) != 0) return -1;
    *had = 1;
    return 0;
}

static void write_resolv(void)
{
    char target[PATH_MAX];
    if (resolv_target(target, sizeof(target)) != 0) {
        snprintf(g_last_error, sizeof(g_last_error), "cannot resolve resolv.conf");
        return;
    }
    char backup[PATH_MAX];
    snprintf(backup, sizeof(backup), "%s", g_resolv_backup);
    char cur[4096];
    int had_cur = 0;
    if (read_resolv_if_present(target, cur, sizeof(cur), &had_cur) != 0) {
        snprintf(g_last_error, sizeof(g_last_error),
                 "cannot read resolv.conf");
        return;
    }
    int managed = had_cur && resolv_is_managed(cur);

    struct stat st;
    if (stat(backup, &st) == 0) {
        char prev[4096];
        if (read_text_file(backup, prev, sizeof(prev)) == 0 &&
            resolv_is_managed(prev))
            unlink(backup);
    }
    if (!managed && stat(backup, &st) != 0 && had_cur) {
        /* Preserve the pre-managed file once per boot; /run is tmpfs. */
        (void)write_text_atomic(backup, cur, 0644);
    }
    if (had_cur && !strcmp(cur, resolv_wanted))
        return;
    if (write_text_atomic(target, resolv_wanted, 0644) != 0) {
        snprintf(g_last_error, sizeof(g_last_error), "cannot write resolv.conf");
    }
}

static int restore_resolv(void)
{
    char backup[PATH_MAX];
    snprintf(backup, sizeof(backup), "%s", g_resolv_backup);
    char target[PATH_MAX];
    if (resolv_target(target, sizeof(target)) != 0) {
        snprintf(g_last_error, sizeof(g_last_error), "cannot resolve resolv.conf");
        return -1;
    }
    char cur[4096];
    int had_cur = 0;
    if (read_resolv_if_present(target, cur, sizeof(cur), &had_cur) != 0) {
        snprintf(g_last_error, sizeof(g_last_error),
                 "cannot read resolv.conf");
        return -1;
    }
    int managed = had_cur && resolv_is_managed(cur);
    /* The live target still counts as ours when it carries our marker or is
     * byte-identical to the text write_resolv() installs. */
    int ours = managed || (had_cur && strcmp(cur, resolv_wanted) == 0);
    struct stat st;
    if (stat(backup, &st) == 0) {
        char orig[4096];
        if (read_text_file(backup, orig, sizeof(orig)) != 0) {
            snprintf(g_last_error, sizeof(g_last_error),
                     "cannot read resolv.conf backup");
            return -1;
        }
        if (!resolv_is_managed(orig)) {
            /* Restore the pre-managed file only while the live target is
             * still ours or gone.  A newer unmanaged live file wins: keep
             * it and the backup, and report the conflict. */
            if (had_cur && !ours) {
                snprintf(g_last_error, sizeof(g_last_error),
                         "resolv.conf conflict: live file not managed by netbridge; backup kept");
                return -1;
            }
            if (write_text_atomic(target, orig, 0644) != 0) {
                snprintf(g_last_error, sizeof(g_last_error),
                         "cannot restore resolv.conf");
                return -1;
            }
            unlink(backup);
            return 0;
        }
        /* A backup made by an older netbridge build may itself contain our
         * managed text. Never restore it over a live non-managed file:
         * discard the stale backup and only remove our own DNS file. */
        unlink(backup);
    }
    /* No pre-managed file existed before netbridge took over (for example
     * a dangling /tmp/resolv.conf at boot). Remove only our own file so a
     * disable/stop does not leave Pi DNS behind. */
    if (managed && unlink(target) != 0 && errno != ENOENT) {
        snprintf(g_last_error, sizeof(g_last_error),
                 "cannot remove managed resolv.conf");
        return -1;
    }
    return 0;
}

static int read_nameservers(const char *path, char names[][64], int max, int *count)
{
    char buf[4096];
    *count = 0;
    if (read_text_file(path, buf, sizeof(buf)) != 0) return -1;
    char *save = NULL;
    for (char *line = strtok_r(buf, "\n", &save); line;
         line = strtok_r(NULL, "\n", &save)) {
        char *p = line;
        while (*p == ' ' || *p == '\t') p++;
        if (strncmp(p, "nameserver", 10) != 0) continue;
        p += 10;
        while (*p == ' ' || *p == '\t') p++;
        if (!*p) continue;
        char *end = p;
        while (*end && !isspace((unsigned char)*end)) end++;
        *end = 0;
        if (*count < max) {
            snprintf(names[*count], 64, "%s", p);
            (*count)++;
        }
    }
    return 0;
}

static int dns_managed(const char names[][64], int count)
{
    static const char *want[] = {"10.55.0.1", "1.1.1.1", "8.8.8.8"};
    if (count != 3) return 0;
    for (int i = 0; i < 3; i++) {
        if (strcmp(names[i], want[i]) != 0) return 0;
    }
    return 1;
}

static int config_path(char *out, size_t n)
{
    return snprintf(out, n, "%s/config.conf", g_rw) < (int)n ? 0 : -1;
}

static int read_enabled(void)
{
    char path[PATH_MAX], buf[1024];
    if (config_path(path, sizeof(path)) != 0) return 1;
    if (read_text_file(path, buf, sizeof(buf)) != 0) return 1;
    char *save = NULL;
    int enabled = 1;
    for (char *line = strtok_r(buf, "\n", &save); line;
         line = strtok_r(NULL, "\n", &save)) {
        while (*line == ' ' || *line == '\t') line++;
        if (strncmp(line, "enabled=", 8) == 0) {
            enabled = atoi(line + 8) ? 1 : 0;
            break;
        }
    }
    return enabled;
}

static int write_enabled(int enabled)
{
    char path[PATH_MAX];
    if (config_path(path, sizeof(path)) != 0) return -1;
    char data[64];
    snprintf(data, sizeof(data), "enabled=%d\n", enabled ? 1 : 0);
    return write_text_atomic(path, data, 0644);
}

static int usb_present(void)
{
    char path[PATH_MAX];
    snprintf(path, sizeof(path), "%s/%s", g_sys_class_net, PI_IFACE);
    struct stat st;
    return stat(path, &st) == 0 && S_ISDIR(st.st_mode);
}

static void usb_operstate(char *out, size_t n)
{
    char path[PATH_MAX], buf[128];
    snprintf(path, sizeof(path), "%s/%s/operstate", g_sys_class_net, PI_IFACE);
    snprintf(out, n, "unknown");
    if (read_text_file(path, buf, sizeof(buf)) == 0) {
        char *nl = strchr(buf, '\n');
        if (nl) *nl = 0;
        if (buf[0]) {
            size_t len = strlen(buf);
            if (len >= n) len = n - 1;
            memcpy(out, buf, len);
            out[len] = 0;
        }
    }
    if (!strcasecmp(out, "unknown") || !strcasecmp(out, "dormant")) {
        snprintf(path, sizeof(path), "%s/%s/carrier", g_sys_class_net, PI_IFACE);
        if (read_text_file(path, buf, sizeof(buf)) == 0) {
            if (atoi(buf) == 1) {
                snprintf(out, n, "up");
            } else {
                snprintf(out, n, "down");
            }
        }
    }
}

static void find_usb_storage(int *mounted, char *source, size_t source_n,
                             char *mountpoint, size_t mountpoint_n,
                             char *fstype, size_t fstype_n)
{
    *mounted = 0;
    source[0] = 0; mountpoint[0] = 0; fstype[0] = 0;
    FILE *f = fopen(g_mounts, "r");
    if (!f) return;
    char line[1024];
    while (fgets(line, sizeof(line), f)) {
        char src[256], mnt[256], fs[64];
        if (sscanf(line, "%255s %255s %63s", src, mnt, fs) != 3) continue;
        if (strncmp(src, "/dev/sd", 7) != 0) continue;
        if (strncmp(mnt, "/media/usb", 10) != 0 &&
            strncmp(mnt, "/run/media", 10) != 0)
            continue;
        *mounted = 1;
        snprintf(source, source_n, "%s", src);
        snprintf(mountpoint, mountpoint_n, "%s", mnt);
        snprintf(fstype, fstype_n, "%s", fs);
        break;
    }
    fclose(f);
}

static void refresh_status(void)
{
    struct route_state rs;
    parse_routes(&rs);
    int pi_metric = 0;
    int pi_route = has_pi_default(&rs, &pi_metric);
    int fallback = 0;
    for (int i = 0; i < rs.count; i++) {
        if (strcmp(rs.defaults[i].dev, PI_IFACE) != 0 &&
            rs.defaults[i].metric == FALLBACK_METRIC) {
            fallback = 1;
        }
    }
    char names[8][64];
    int n_names = 0;
    if (read_nameservers(g_resolv, names, 8, &n_names) != 0) n_names = 0;
    int managed = dns_managed(names, n_names);
    int present = usb_present();
    char operstate[64];
    usb_operstate(operstate, sizeof(operstate));
    int storage_mounted = 0;
    char source[256], mountpoint[256], fstype[64];
    find_usb_storage(&storage_mounted, source, sizeof(source),
                     mountpoint, sizeof(mountpoint), fstype, sizeof(fstype));

    const char *mode;
    const char *message;
    if (!g_enabled) {
        mode = "disabled";
        message = "Pi Netbridge disabled; cellular routing kept";
    } else if (g_pi_reachable && pi_route) {
        mode = "pi";
        message = "Using Pi USB gateway";
    } else if (g_pi_reachable) {
        mode = "waiting";
        message = "Pi link up; applying route";
    } else if (present) {
        mode = "cellular";
        message = "Pi not reachable; cellular fallback active";
    } else {
        mode = "cellular";
        message = "USB link absent; cellular fallback active";
    }
    if (g_last_error[0]) message = g_last_error;

    char dns_array[1024] = "[";
    for (int i = 0; i < n_names; i++) {
        char item[160];
        char esc[128];
        json_escape(names[i], esc, sizeof(esc));
        snprintf(item, sizeof(item), "%s\"%s\"", i ? "," : "", esc);
        strncat(dns_array, item, sizeof(dns_array) - strlen(dns_array) - 1);
    }
    strncat(dns_array, "]", sizeof(dns_array) - strlen(dns_array) - 1);

    char source_esc[512], mount_esc[512], fs_esc[160], msg_esc[512];
    json_escape(source, source_esc, sizeof(source_esc));
    json_escape(mountpoint, mount_esc, sizeof(mount_esc));
    json_escape(fstype, fs_esc, sizeof(fs_esc));
    json_escape(message, msg_esc, sizeof(msg_esc));

    snprintf(g_status_json, sizeof(g_status_json),
             "{\"ok\":true,\"app\":\"netbridge\",\"backend\":\"pi_netbridge\","
             "\"build\":\"%s\",\"updated_ms\":%lld,\"enabled\":%s,"
             "\"usb_present\":%s,\"usb_operstate\":\"%s\","
             "\"pi_reachable\":%s,\"pi_route\":%s,\"cellular_fallback\":%s,"
             "\"pi_default_metric\":%d,\"dns_servers\":%s,\"dns_managed\":%s,"
             "\"usb_storage_mounted\":%s,\"usb_storage_source\":\"%s\","
             "\"usb_storage_mount\":\"%s\",\"usb_storage_fstype\":\"%s\","
             "\"service_mode\":\"%s\",\"message\":\"%s\"}\n",
             BUILD_ID, epoch_ms(), g_enabled ? "true" : "false",
             present ? "true" : "false", operstate,
             g_pi_reachable ? "true" : "false", pi_route ? "true" : "false",
             fallback ? "true" : "false", pi_metric, dns_array,
             managed ? "true" : "false",
             storage_mounted ? "true" : "false", source_esc, mount_esc, fs_esc,
             mode, msg_esc);
}

static void reconcile(void)
{
    g_enabled = read_enabled();
    g_pi_reachable = pi_link_ok();
    if (g_enabled && g_pi_reachable) {
        g_last_error[0] = 0;
        if (apply_routes() == 0) write_resolv();
    } else {
        int restore_err = restore_routes();
        int resolv_err = restore_resolv();
        if (restore_err != 0) {
            snprintf(g_last_error, sizeof(g_last_error),
                     "could not restore cellular routes");
        } else if (resolv_err != 0) {
            /* restore_resolv() recorded the specific failure. */
        } else {
            g_last_error[0] = 0;
        }
    }
    refresh_status();
    char path[PATH_MAX];
    snprintf(path, sizeof(path), "%s/status.json", g_rw);
    (void)write_text_atomic(path, g_status_json, 0644);
}

static void write_ports(int port)
{
    char path[PATH_MAX], data[128];
    snprintf(path, sizeof(path), "%s/ports.json", g_rw);
    snprintf(data, sizeof(data), "{\"http\":%d}\n", port);
    (void)write_text_atomic(path, data, 0644);
}

static void respond(int fd, int code, const char *body)
{
    const char *reason = code == 200 ? "OK" : code == 400 ? "Bad Request" :
                         code == 403 ? "Forbidden" : code == 404 ? "Not Found" :
                         code == 409 ? "Conflict" : "Internal Server Error";
    char head[256];
    snprintf(head, sizeof(head),
             "HTTP/1.1 %d %s\r\nContent-Type: application/json\r\n"
             "Cache-Control: no-store\r\nContent-Length: %zu\r\n"
             "Connection: close\r\n\r\n", code, reason, strlen(body));
    size_t left = strlen(head);
    const char *p = head;
    while (left) {
        ssize_t n = send(fd, p, left, MSG_NOSIGNAL);
        if (n <= 0) return;
        p += n; left -= (size_t)n;
    }
    left = strlen(body); p = body;
    while (left) {
        ssize_t n = send(fd, p, left, MSG_NOSIGNAL);
        if (n <= 0) return;
        p += n; left -= (size_t)n;
    }
}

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

static void handle(int fd)
{
    char buf[8192];
    struct timeval tv = {REQUEST_TIMEOUT_MS / 1000,
                         (REQUEST_TIMEOUT_MS % 1000) * 1000};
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
    const char *target = sp1 + 1;
    char *headers = strstr(sp2 + 1, "\r\n");
    if (headers) headers += 2;
    char *query = strchr((char *)target, '?');
    char path[256];
    const char *q = NULL;
    if (query) {
        *query = 0;
        q = query + 1;
    }
    snprintf(path, sizeof(path), "%s", target);

    if (!strcmp(path, "/health")) {
        respond(fd, 200, "{\"ok\":true,\"service\":\"netbridge\"}\n");
    } else if (!strcmp(path, "/status") && !strcmp(method, "GET")) {
        respond(fd, 200, g_status_json[0] ? g_status_json : "{\"ok\":false}\n");
    } else if (!strcmp(path, "/config") && !strcmp(method, "POST")) {
        char app[16], origin[8];
        int has_app = headers && header_value(headers, "X-Netbridge-App", app, sizeof(app));
        if (!has_app || strcmp(app, "1") != 0 ||
            (headers && header_value(headers, "Origin", origin, sizeof(origin)))) {
            respond(fd, 403, "{\"ok\":false,\"reason\":\"forbidden\"}\n");
        } else {
            int value = -1;
            if (q && !strncmp(q, "enabled=", 8)) {
                const char *v = q + 8;
                if (!strcmp(v, "1")) value = 1;
                else if (!strcmp(v, "0")) value = 0;
            }
            if (value < 0) {
                respond(fd, 400, "{\"ok\":false,\"reason\":\"invalid_enabled\"}\n");
            } else if (write_enabled(value) != 0) {
                respond(fd, 500, "{\"ok\":false,\"reason\":\"config_write_failed\"}\n");
            } else {
                reconcile();
                respond(fd, 200, g_status_json);
            }
        }
    } else if (!strcmp(path, "/config") && !strcmp(method, "GET")) {
        respond(fd, 404, "{\"ok\":false,\"error\":\"not found\"}\n");
    } else {
        respond(fd, 404, "{\"ok\":false,\"error\":\"not found\"}\n");
    }
    close(fd);
}

static void on_signal(int sig)
{
    (void)sig;
    g_stop = 1;
}

static int parse_int(const char *s, int lo, int hi, int *out)
{
    char *end = NULL;
    long v = strtol(s, &end, 10);
    if (!s[0] || !end || *end || v < lo || v > hi) return 0;
    *out = (int)v;
    return 1;
}

static void usage(const char *argv0)
{
    fprintf(stderr,
            "usage: %s [--rw-dir DIR] [--port N] [--ip-command CMD] "
            "[--ping-command CMD] [--resolv-file FILE] "
            "[--resolv-backup FILE] [--sys-class-net DIR] "
            "[--mounts-file FILE] [--interval-ms N] [--status]\n", argv0);
}

int main(int argc, char **argv)
{
    int port = DEFAULT_PORT, once = 0;
    for (int i = 1; i < argc; i++) {
        if (!strcmp(argv[i], "--rw-dir") && i + 1 < argc)
            snprintf(g_rw, sizeof(g_rw), "%s", argv[++i]);
        else if (!strcmp(argv[i], "--port") && i + 1 < argc) {
            if (!parse_int(argv[++i], 1, 65535, &port)) {
                fprintf(stderr, "invalid --port\n"); return 2;
            }
        } else if (!strcmp(argv[i], "--ip-command") && i + 1 < argc)
            snprintf(g_ip_cmd, sizeof(g_ip_cmd), "%s", argv[++i]);
        else if (!strcmp(argv[i], "--ping-command") && i + 1 < argc)
            snprintf(g_ping_cmd, sizeof(g_ping_cmd), "%s", argv[++i]);
        else if (!strcmp(argv[i], "--resolv-file") && i + 1 < argc)
            snprintf(g_resolv, sizeof(g_resolv), "%s", argv[++i]);
        else if (!strcmp(argv[i], "--resolv-backup") && i + 1 < argc)
            snprintf(g_resolv_backup, sizeof(g_resolv_backup), "%s", argv[++i]);
        else if (!strcmp(argv[i], "--sys-class-net") && i + 1 < argc)
            snprintf(g_sys_class_net, sizeof(g_sys_class_net), "%s", argv[++i]);
        else if (!strcmp(argv[i], "--mounts-file") && i + 1 < argc)
            snprintf(g_mounts, sizeof(g_mounts), "%s", argv[++i]);
        else if (!strcmp(argv[i], "--interval-ms") && i + 1 < argc) {
            if (!parse_int(argv[++i], 100, 600000, &g_interval_ms)) {
                fprintf(stderr, "invalid --interval-ms\n"); return 2;
            }
        } else if (!strcmp(argv[i], "--status")) once = 1;
        else {
            usage(argv[0]);
            return 2;
        }
    }
    if (mkdir_p(g_rw) != 0) {
        perror("mkdir -p rw-dir");
        return 1;
    }
    if (once) {
        g_enabled = read_enabled();
        g_pi_reachable = pi_link_ok();
        refresh_status();
        fputs(g_status_json, stdout);
        return 0;
    }

    signal(SIGPIPE, SIG_IGN);
    struct sigaction sa;
    memset(&sa, 0, sizeof(sa));
    sa.sa_handler = on_signal;
    sigaction(SIGINT, &sa, NULL);
    sigaction(SIGTERM, &sa, NULL);

    int fd = socket(AF_INET, SOCK_STREAM, 0);
    if (fd < 0) { perror("socket"); return 1; }
    int one = 1;
    setsockopt(fd, SOL_SOCKET, SO_REUSEADDR, &one, sizeof(one));
    struct sockaddr_in addr;
    memset(&addr, 0, sizeof(addr));
    addr.sin_family = AF_INET;
    addr.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
    addr.sin_port = htons((uint16_t)port);
    if (bind(fd, (struct sockaddr *)&addr, sizeof(addr)) != 0) {
        perror("bind");
        close(fd);
        return 1;
    }
    if (listen(fd, 8) != 0) {
        perror("listen");
        close(fd);
        return 1;
    }
    write_ports(port);
    fprintf(stderr, "netbridge daemon on 127.0.0.1:%d (build %s)\n", port, BUILD_ID);

    long long next = 0;
    while (!g_stop) {
        long long now = mono_ms();
        if (now >= next) {
            reconcile();
            next = mono_ms() + g_interval_ms;
        }
        now = mono_ms();
        long long wait_ms = next - now;
        if (wait_ms < 0) wait_ms = 0;
        if (wait_ms > 200) wait_ms = 200;
        fd_set set;
        struct timeval tv;
        tv.tv_sec = wait_ms / 1000;
        tv.tv_usec = (wait_ms % 1000) * 1000;
        FD_ZERO(&set);
        FD_SET(fd, &set);
        int rc = select(fd + 1, &set, NULL, NULL, &tv);
        if (rc < 0) {
            if (errno == EINTR) continue;
            break;
        }
        if (rc > 0) {
            int c = accept(fd, NULL, NULL);
            if (c >= 0) handle(c);
        }
    }
    close(fd);
    /* Stopping the service restores the cellular path and pre-managed DNS. */
    restore_routes();
    restore_resolv();
    return 0;
}
