/*
 * SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
 * SPDX-License-Identifier: AGPL-3.0-only
 */
/*
 * power-telemetryd — single reader for I-CAN/M-CAN vehicle telemetry.
 *
 * Reads the passive I-CAN frames, polls micom cached M-CAN copies only when
 * needed, reads navigation GPS from the session bus, and publishes a fixed
 * versioned record over a Unix SOCK_SEQPACKET socket plus a loopback HTTP
 * snapshot/status API.  It writes no logs and no persistent files.
 */

#define _GNU_SOURCE
#include <arpa/inet.h>
#include <ctype.h>
#include <errno.h>
#include <fcntl.h>
#include <linux/can.h>
#include <linux/can/raw.h>
#include <math.h>
#include <net/if.h>
#include <poll.h>
#include <signal.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/ioctl.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/types.h>
#include <sys/un.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>

#include "power_telemetry_feed.h"

#define POWER_TELEMETRY_VERSION_STR "2026-12-16.1"
#define DEFAULT_IFACE "can0"
#define DEFAULT_AUX_IFACE "can1"
#define HTTP_PORT 8098

#define ID_SPEED 0x1AB
#define ID_OUTSIDE 0x226
#define ID_SOC 0x2FC
#define ID_CHARGE 0x326
#define ID_BATT_COND 0x25D
#define ID_PRECOND 0x2AD
#define ID_POWER 0x038
#define ID_UTIL 0x2AE
#define ID_GEAR 0x036
#define ID_CHARGEDOOR 0x3AA
#define ID_CHARGE_POWER 0x30E
#define ID_CLUSTER 0x4E8

#define CACHE_POLL_INTERVAL_MS 300
#define CACHE_CHILD_TIMEOUT_MS 2000
#define SPEED_STALE_MS 5000
#define GPS_STALE_MS 8000
#define SOC_STALE_MS 15000
#define TEMP_STALE_MS 15000
#define OUTSIDE_STALE_MS 15000
#define POWER_STALE_MS 10000
#define GEAR_STALE_MS 5000
#define READY_STALE_MS 5000
#define UTILITY_STALE_MS 5000
#define DOOR_STALE_MS 5000
#define PRECOND_STALE_MS 5000
#define BATT_COND_STALE_MS 5000
#define CLUSTER_STALE_MS 3000
#define MAX_CLIENTS 16

static volatile sig_atomic_t g_stop = 0;
static const char *g_iface = DEFAULT_IFACE;
static const char *g_aux_iface = DEFAULT_AUX_IFACE;
static const char *g_socket_path = POWER_TELEMETRY_SOCKET;
static const char *g_micom_bin = "";
static const char *g_session_bus_file = "/tmp/session_appmgr";
static const char *g_dbus_monitor = "/usr/bin/dbus-monitor";
static int g_sample_ms = 1000;
static bool g_no_gps = false;
static int g_can_fd = -1;
static int g_aux_fd = -1;
static int g_srv = -1;
static int g_feed_fd = -1;
static int g_clients[MAX_CLIENTS];
static int g_client_n;
static int64_t g_started_ms;
static uint64_t g_can_frames, g_aux_frames;
static uint64_t g_cache_polls, g_cache_failures, g_cache_timeouts;
static uint64_t g_gps_updates, g_dropped_samples;
static uint64_t g_seq;
static power_telemetry_record_t g_last_record;
static bool g_have_last_record;
static int g_cache_pid = -1;
static int64_t g_cache_next_ms, g_cache_started_ms;
static unsigned g_cache_idx;

/* Vehicle state and per-source timestamps (CLOCK_MONOTONIC ms). */
static bool g_speed_valid;
static double g_speed_kmh;
static int64_t g_speed_ms;

static bool g_gps_valid, g_alt_valid, g_heading_valid;
static double g_lat, g_lon, g_elevation_m, g_heading_deg;
static int64_t g_gps_ms;

static bool g_soc_valid;
static double g_soc_pct;
static int64_t g_soc_ms;
static uint8_t g_raw_2fc[8];
static bool g_has_raw_2fc;
static int g_temp_b2, g_temp_b4;
static bool g_temp_b2_valid, g_temp_b4_valid;
static int64_t g_temp_ms;
static char g_temp_source[POWER_TELEMETRY_TEMP_SOURCE_LEN] = "none";

static bool g_outside_valid;
static double g_outside_c;
static int64_t g_outside_ms;

static bool g_charge_kw_valid;
static double g_charge_kw;
static int64_t g_charge_kw_ms;

static int g_precond_raw;
static bool g_precond_known;
static int64_t g_precond_ms;
static int g_batt_cond;
static bool g_batt_cond_known;
static int64_t g_batt_cond_ms;
static bool g_ready;
static int64_t g_ready_ms;
static bool g_utility;
static int64_t g_utility_ms;
static int g_gear = -1;
static bool g_gear_valid;
static uint8_t g_raw_gear[8];
static bool g_has_raw_gear;
static int64_t g_gear_ms;
static uint8_t g_raw_cluster[8];
static bool g_has_raw_cluster;
static int64_t g_cluster_ms;
static bool g_cable, g_charging;
static int64_t g_cable_ms;
static int g_door_state, g_door_warn, g_door_opt;
static bool g_door_known;
static int64_t g_door_ms;
static bool g_factory_nav;
static int64_t g_factory_nav_ms;

/* GPS dbus-monitor state. */
static int g_mon_fd = -1;
static pid_t g_mon_pid = -1;
static int64_t g_mon_retry_ms;
static char g_mon_line[1024];
static size_t g_mon_line_len;
static bool g_gps_in_signal;
static int g_gps_arg_idx;
static double g_tmp_heading, g_tmp_lat, g_tmp_lon, g_tmp_alt;
static bool g_tmp_has_heading, g_tmp_has_lat, g_tmp_has_lon, g_tmp_has_alt;

static int64_t mono_ms(void)
{
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return (int64_t)ts.tv_sec * 1000 + ts.tv_nsec / 1000000;
}

static int64_t wall_ms(void)
{
    struct timespec ts;
    clock_gettime(CLOCK_REALTIME, &ts);
    return (int64_t)ts.tv_sec * 1000 + ts.tv_nsec / 1000000;
}

static void on_signal(int sig)
{
    (void)sig;
    g_stop = 1;
}

static bool mkdir_p(const char *path)
{
    char buf[512];
    if (!path || !path[0] || strlen(path) >= sizeof(buf)) return false;
    snprintf(buf, sizeof(buf), "%s", path);
    for (char *p = buf + 1; *p; p++) {
        if (*p != '/') continue;
        *p = '\0';
        if (mkdir(buf, 0755) < 0 && errno != EEXIST) return false;
        *p = '/';
    }
    if (mkdir(buf, 0755) < 0 && errno != EEXIST) return false;
    return true;
}

/* ---------------- CAN input ---------------- */

static int can_open(const char *iface, bool aux)
{
    int fd = socket(PF_CAN, SOCK_RAW, CAN_RAW);
    if (fd < 0) return -1;
    fcntl(fd, F_SETFD, FD_CLOEXEC);

    struct ifreq ifr;
    memset(&ifr, 0, sizeof(ifr));
    snprintf(ifr.ifr_name, sizeof(ifr.ifr_name), "%s", iface);
    if (ioctl(fd, SIOCGIFINDEX, &ifr) < 0) {
        close(fd);
        return -1;
    }
    struct sockaddr_can addr;
    memset(&addr, 0, sizeof(addr));
    addr.can_family = AF_CAN;
    addr.can_ifindex = ifr.ifr_ifindex;
    if (bind(fd, (struct sockaddr *)&addr, sizeof(addr)) < 0) {
        close(fd);
        return -1;
    }

    struct can_filter filter[12];
    int nf = 0;
    if (aux) {
        filter[nf++] = (struct can_filter){ID_CHARGE_POWER, CAN_SFF_MASK};
    } else {
        filter[nf++] = (struct can_filter){ID_SPEED, CAN_SFF_MASK};
        filter[nf++] = (struct can_filter){ID_OUTSIDE, CAN_SFF_MASK};
        filter[nf++] = (struct can_filter){ID_SOC, CAN_SFF_MASK};
        filter[nf++] = (struct can_filter){ID_CHARGE, CAN_SFF_MASK};
        filter[nf++] = (struct can_filter){ID_BATT_COND, CAN_SFF_MASK};
        filter[nf++] = (struct can_filter){ID_PRECOND, CAN_SFF_MASK};
        filter[nf++] = (struct can_filter){ID_POWER, CAN_SFF_MASK};
        filter[nf++] = (struct can_filter){ID_UTIL, CAN_SFF_MASK};
        filter[nf++] = (struct can_filter){ID_GEAR, CAN_SFF_MASK};
        filter[nf++] = (struct can_filter){ID_CHARGEDOOR, CAN_SFF_MASK};
        filter[nf++] = (struct can_filter){ID_CHARGE_POWER, CAN_SFF_MASK};
        filter[nf++] = (struct can_filter){ID_CLUSTER, CAN_SFF_MASK};
    }
    if (setsockopt(fd, SOL_CAN_RAW, CAN_RAW_FILTER, filter,
                   (socklen_t)(nf * sizeof(filter[0]))) < 0) {
        close(fd);
        return -1;
    }
    int fl = fcntl(fd, F_GETFL, 0);
    if (fl >= 0) fcntl(fd, F_SETFL, fl | O_NONBLOCK);
    return fd;
}

/* Minimum DLC per ID: the highest data[] index each decoder reads,
 * plus one.  Frames shorter than this must not be parsed — the bytes
 * beyond can_dlc are not driven by the sender and may hold stale data. */
static uint8_t min_dlc_for_id(uint16_t id)
{
    switch (id) {
    case ID_SPEED:        return 8; /* data[6], data[7] */
    case ID_OUTSIDE:      return 4; /* data[3] */
    case ID_SOC:          return 8; /* raw copy of all 8 + data[7] */
    case ID_CHARGE:       return 5; /* data[3], data[4] */
    case ID_BATT_COND:    return 6; /* data[5] */
    case ID_PRECOND:      return 2; /* data[1] */
    case ID_POWER:        return 1; /* data[0] */
    case ID_UTIL:         return 5; /* data[4] */
    case ID_GEAR:         return 8; /* raw copy of all 8 + data[4] */
    case ID_CHARGEDOOR:   return 5; /* data[4] */
    case ID_CHARGE_POWER: return 7; /* data[6] */
    case ID_CLUSTER:      return 8; /* raw copy of all 8 */
    default:              return 0;
    }
}

static void handle_frame(const struct can_frame *f, int64_t now)
{
    uint16_t id = f->can_id & CAN_SFF_MASK;
    if (f->can_dlc < min_dlc_for_id(id)) return;
    switch (id) {
    case ID_SPEED: {
        /* CANService SendClusterSpeedToNavi: raw = d6 + ((d7&3)<<8) + 1;
         * speed = raw * 0.5 km/h.  The observed unit flag is 0 (km/h). */
        unsigned raw = (unsigned)f->data[6] +
                       (((unsigned)f->data[7] & 3u) << 8) + 1u;
        double kmh = (double)raw * 0.5;
        unsigned unit = ((unsigned)f->data[3] >> 6) & 3u;
        if (unit == 1u) kmh *= 1.609344; /* defensive mph fallback */
        if (isfinite(kmh) && kmh >= 0.0 && kmh <= 300.0) {
            g_speed_kmh = kmh;
            g_speed_valid = true;
            g_speed_ms = now;
        }
        break;
    }
    case ID_OUTSIDE: {
        /* CLU_OutTempCSta, direct signed °C; 0xFF is the no-data sentinel. */
        if (f->data[3] != 0xFF) {
            int raw = (int)(int8_t)f->data[3];
            if (raw >= -40 && raw <= 80) {
                g_outside_c = (double)raw;
                g_outside_valid = true;
                g_outside_ms = now;
            }
        }
        break;
    }
    case ID_SOC: {
        memcpy(g_raw_2fc, f->data, 8);
        g_has_raw_2fc = true;
        g_temp_b2 = (int)(int8_t)f->data[2];
        g_temp_b4 = (int)(int8_t)f->data[4];
        g_temp_b2_valid = g_temp_b2 >= -40 && g_temp_b2 <= 60;
        g_temp_b4_valid = g_temp_b4 >= -40 && g_temp_b4 <= 60;
        g_temp_ms = now;
        if (g_temp_b2_valid)
            snprintf(g_temp_source, sizeof(g_temp_source), "0x2FC b2");
        else if (g_temp_b4_valid)
            snprintf(g_temp_source, sizeof(g_temp_source), "0x2FC b4");
        else
            snprintf(g_temp_source, sizeof(g_temp_source), "0x2FC out");
        int soc_raw = f->data[7];
        g_soc_valid = soc_raw <= 200;
        if (g_soc_valid) g_soc_pct = soc_raw / 2.0;
        g_soc_ms = now;
        break;
    }
    case ID_PRECOND:
        g_precond_raw = f->data[1] & 0x1F;
        g_precond_known = true;
        g_precond_ms = now;
        break;
    case ID_POWER:
        g_ready = ((f->data[0] & 0x0F) == 0x04);
        g_ready_ms = now;
        break;
    case ID_UTIL:
        g_utility = (f->data[4] == 0x06);
        g_utility_ms = now;
        break;
    case ID_CHARGE_POWER:
        if (f->data[6] <= 250) {
            g_charge_kw = (double)f->data[6];
            g_charge_kw_valid = true;
            g_charge_kw_ms = now;
        }
        break;
    case ID_BATT_COND:
        g_batt_cond = (f->data[5] >> 6) & 0x03;
        g_batt_cond_known = true;
        g_batt_cond_ms = now;
        break;
    case ID_GEAR:
        memcpy(g_raw_gear, f->data, 8);
        g_has_raw_gear = true;
        g_gear = f->data[4] & 0x0F;
        g_gear_valid = true;
        g_gear_ms = now;
        break;
    case ID_CHARGE:
        g_charging = ((f->data[4] & 0x03) != 0);
        g_cable = (((f->data[3] >> 2) & 0x03) != 0) || g_charging;
        g_cable_ms = now;
        break;
    case ID_CHARGEDOOR:
        g_door_state = (f->data[4] >> 1) & 0x03;
        g_door_warn = (f->data[4] >> 4) & 0x03;
        g_door_opt = (f->data[4] >> 6) & 0x03;
        g_door_known = true;
        g_door_ms = now;
        break;
    case ID_CLUSTER:
        memcpy(g_raw_cluster, f->data, 8);
        g_has_raw_cluster = true;
        g_cluster_ms = now;
        if (memcmp(f->data, (uint8_t[8]){0}, 8) != 0) {
            g_factory_nav = true;
            g_factory_nav_ms = now;
        }
        break;
    default:
        break;
    }
}

/* ---------------- cached M-CAN polling ---------------- */

static void request_cached_frame(uint16_t can_id)
{
    if (!g_micom_bin[0] || access(g_micom_bin, X_OK) != 0) return;
    char arg[96];
    int n = snprintf(arg, sizeof(arg),
                     "array:byte:0x%02x,0x%02x,0x08,0,0,0,0,0,0,0,0",
                     (can_id >> 8) & 0xFF, can_id & 0xFF);
    if (n < 0 || (size_t)n >= sizeof(arg)) return;
    pid_t pid = fork();
    if (pid < 0) {
        g_cache_failures++;
        return;
    }
    if (pid == 0) {
        int fd = open("/dev/null", O_WRONLY);
        if (fd >= 0) {
            dup2(fd, STDOUT_FILENO);
            dup2(fd, STDERR_FILENO);
            if (fd > STDERR_FILENO) close(fd);
        }
        execl(g_micom_bin, "CANService",
              "--system", "--type=method_call", "--print-reply",
              "--reply-timeout=300", "--dest=com.lge.car.micom", "/Can",
              "com.lge.car.micom.can.AskCANMMCANMicomReq", arg, (char *)NULL);
        _exit(127);
    }
    g_cache_pid = (int)pid;
    g_cache_started_ms = mono_ms();
    g_cache_polls++;
}

static void reap_children(void)
{
    int status;
    pid_t p;
    while ((p = waitpid(-1, &status, WNOHANG)) > 0) {
        if ((int)p == g_cache_pid) {
            g_cache_pid = -1;
            if (!WIFEXITED(status) || WEXITSTATUS(status) != 0)
                g_cache_failures++;
        } else if (p == g_mon_pid) {
            g_mon_pid = -1;
        }
    }
}

static void tick_cache(int64_t now)
{
    static const uint16_t ids[] = {
        ID_PRECOND, ID_BATT_COND, ID_SOC, ID_CHARGE, ID_GEAR, ID_CHARGE_POWER
    };
    if (now < g_cache_next_ms) return;
    g_cache_next_ms = now + CACHE_POLL_INTERVAL_MS;
    if (g_cache_pid > 0) {
        if (now - g_cache_started_ms > CACHE_CHILD_TIMEOUT_MS) {
            kill(g_cache_pid, SIGTERM);
            waitpid(g_cache_pid, NULL, WNOHANG);
            g_cache_pid = -1;
            g_cache_timeouts++;
            g_cache_failures++;
        }
        return;
    }
    request_cached_frame(ids[g_cache_idx++ % (sizeof(ids) / sizeof(ids[0]))]);
}

/* ---------------- GPS (session-bus compass) ---------------- */

static bool parse_dms(const char *line, double *out)
{
    const char *q = strchr(line, '"');
    if (!q) q = line;
    else q++;
    char tmp[160];
    size_t j = 0;
    for (const char *p = q; *p && *p != '"' && j + 1 < sizeof(tmp); p++)
        tmp[j++] = *p;
    tmp[j] = '\0';
    double sign = 1.0;
    const char *p = tmp;
    while (*p == ' ' || *p == '\t') p++;
    if (*p == 'S' || *p == 'W' || *p == '-') { sign = -1.0; p++; }
    else if (*p == 'N' || *p == 'E' || *p == '+') p++;
    while (*p == ' ' || *p == '\t') p++;
    if (*p == ':') {
        p++;
        while (*p == ' ' || *p == '\t') p++;
    }
    /* Require the degree token to start as a number. Do not skip arbitrary
     * letters: "nan"/"inf" must be rejected, not skipped past to later digits. */
    if (!(isdigit((unsigned char)*p) || *p == '.')) return false;
    char *end = NULL;
    double deg = strtod(p, &end);
    if (end == p || !isfinite(deg)) return false;
    p = end;
    double min = 0.0, sec = 0.0;
    for (int part = 0; part < 2; part++) {
        while (*p && (*p == ' ' || *p == '\t' || *p == '\'' || *p == '"' ||
                       *p == '\\' || *p == ':' || *p == ',' || *p == '/' ||
                       (unsigned char)*p >= 0x80)) p++;
        if (!*p) break;
        if (!(isdigit((unsigned char)*p) || *p == '.')) return false;
        double v = strtod(p, &end);
        if (end == p || !isfinite(v)) return false;
        if (part == 0) min = v; else sec = v;
        p = end;
    }
    if (deg < 0 || min < 0 || min >= 60 || sec < 0 || sec >= 60) return false;
    double result = sign * (deg + min / 60.0 + sec / 3600.0);
    if (!isfinite(result)) return false;
    *out = result;
    return true;
}

static bool parse_altitude(const char *line, double *out)
{
    const char *q = strchr(line, '"');
    if (!q) q = line; else q++;
    char *end = NULL;
    double v = strtod(q, &end);
    if (end == q || !isfinite(v)) return false;
    *out = v;
    return true;
}

static void gps_commit(int64_t now)
{
    if (g_tmp_has_lat && g_tmp_has_lon) {
        g_lat = g_tmp_lat;
        g_lon = g_tmp_lon;
        g_gps_valid = true;
        g_alt_valid = g_tmp_has_alt;
        if (g_tmp_has_alt) g_elevation_m = g_tmp_alt;
        g_heading_valid = g_tmp_has_heading;
        if (g_tmp_has_heading) g_heading_deg = g_tmp_heading;
        g_gps_ms = now;
        g_gps_updates++;
    }
}

static void monitor_line(const char *line, int64_t now)
{
    if (strstr(line, "member=SetRotate")) {
        g_gps_in_signal = true;
        g_gps_arg_idx = 0;
        g_tmp_has_heading = g_tmp_has_lat = g_tmp_has_lon = g_tmp_has_alt = false;
        return;
    }
    if (!g_gps_in_signal) return;
    if (strstr(line, "int32")) {
        int v = 0;
        if (sscanf(line, " int32 %d", &v) == 1) {
            g_tmp_heading = (double)v;
            g_tmp_has_heading = true;
            g_gps_arg_idx++;
        }
    } else if (strstr(line, "string")) {
        if (strstr(line, "\"N:") || strstr(line, "\"S:")) {
            double v;
            if (!g_tmp_has_lat && parse_dms(line, &v) &&
                isfinite(v) && v >= -90.0 && v <= 90.0) {
                g_tmp_lat = v;
                g_tmp_has_lat = true;
            }
        } else if (strstr(line, "\"E:") || strstr(line, "\"W:")) {
            double v;
            if (!g_tmp_has_lon && parse_dms(line, &v) &&
                isfinite(v) && v >= -180.0 && v <= 180.0) {
                g_tmp_lon = v;
                g_tmp_has_lon = true;
            }
        } else if (strstr(line, " m") && parse_altitude(line, &g_tmp_alt)) {
            g_tmp_has_alt = true;
        }
        g_gps_arg_idx++;
        if (g_gps_arg_idx >= 4) {
            gps_commit(now);
            g_gps_in_signal = false;
        }
    }
}

static void monitor_cleanup(void)
{
    if (g_mon_fd >= 0) { close(g_mon_fd); g_mon_fd = -1; }
    if (g_mon_pid > 0) {
        kill(g_mon_pid, SIGTERM);
        waitpid(g_mon_pid, NULL, WNOHANG);
        g_mon_pid = -1;
    }
}

static void monitor_start(void)
{
    if (g_no_gps || !g_session_bus_file[0]) return;
    FILE *f = fopen(g_session_bus_file, "r");
    if (!f) return;
    char addr[256] = "";
    if (!fgets(addr, sizeof(addr), f)) { fclose(f); return; }
    fclose(f);
    char *p = addr;
    while (*p == ' ' || *p == '\t') p++;
    size_t len = strlen(p);
    while (len > 0 && (p[len - 1] == '\n' || p[len - 1] == '\r' ||
                       p[len - 1] == ' ' || p[len - 1] == '\t'))
        p[--len] = '\0';
    if (!len) return;
    char *guid = strstr(p, ",guid=");
    if (guid) *guid = '\0';

    int fds[2];
    if (pipe2(fds, O_CLOEXEC) < 0) return;
    pid_t pid = fork();
    if (pid < 0) { close(fds[0]); close(fds[1]); return; }
    if (pid == 0) {
        close(fds[0]);
        dup2(fds[1], STDOUT_FILENO);
        dup2(fds[1], STDERR_FILENO);
        close(fds[1]);
        int nul = open("/dev/null", O_RDONLY);
        if (nul >= 0) { dup2(nul, STDIN_FILENO); close(nul); }
        execl(g_dbus_monitor, "dbus-monitor", "--address", p,
              "type='signal',interface='com.lge.hkmc.avn.appnavi.compass.rotate',"
              "member='SetRotate'",
              (char *)NULL);
        _exit(127);
    }
    close(fds[1]);
    int fl = fcntl(fds[0], F_GETFL, 0);
    if (fl >= 0) fcntl(fds[0], F_SETFL, fl | O_NONBLOCK);
    g_mon_fd = fds[0];
    g_mon_pid = pid;
    g_mon_line_len = 0;
    g_gps_in_signal = false;
}

static void monitor_tick(int64_t now)
{
    if (g_no_gps || !g_session_bus_file[0]) return;
    if (g_mon_fd < 0) {
        if (now >= g_mon_retry_ms) {
            g_mon_retry_ms = now + 5000;
            monitor_start();
        }
        return;
    }
    char buf[1024];
    for (;;) {
        ssize_t n = read(g_mon_fd, buf, sizeof(buf));
        if (n > 0) {
            for (ssize_t i = 0; i < n; i++) {
                char c = buf[i];
                if (c == '\n' || c == '\r') {
                    if (g_mon_line_len) {
                        g_mon_line[g_mon_line_len] = '\0';
                        monitor_line(g_mon_line, now);
                        g_mon_line_len = 0;
                    }
                } else if (g_mon_line_len + 1 < sizeof(g_mon_line)) {
                    g_mon_line[g_mon_line_len++] = c;
                }
            }
            continue;
        }
        if (n < 0 && (errno == EAGAIN || errno == EWOULDBLOCK)) return;
        close(g_mon_fd);
        g_mon_fd = -1;
        return;
    }
}

/* ---------------- feed record / Unix socket ---------------- */

static void build_record(power_telemetry_record_t *r, int64_t now)
{
    memset(r, 0, sizeof(*r));
    r->magic = POWER_TELEMETRY_MAGIC;
    r->version = POWER_TELEMETRY_VERSION;
    r->size = (uint16_t)sizeof(*r);
    r->seq = (uint32_t)g_seq;
    r->utc_ms = wall_ms();
    r->mono_ms = now;

#define FRESH(ts, maxage) ((ts) > 0 && now - (ts) <= (maxage) && now >= (ts))
    if (FRESH(g_speed_ms, SPEED_STALE_MS) && g_speed_valid) {
        r->valid_mask |= PT_VALID_SPEED;
        r->speed_kmh = g_speed_kmh;
        r->src_speed_ms = g_speed_ms;
    }
    if (FRESH(g_gps_ms, GPS_STALE_MS) && g_gps_valid &&
        isfinite(g_lat) && isfinite(g_lon) &&
        g_lat >= -90.0 && g_lat <= 90.0 &&
        g_lon >= -180.0 && g_lon <= 180.0) {
        r->valid_mask |= PT_VALID_GPS;
        r->lat = g_lat;
        r->lon = g_lon;
        if (g_alt_valid) {
            r->valid_mask |= PT_VALID_ELEVATION;
            r->elevation_m = g_elevation_m;
        }
        if (g_heading_valid) {
            r->valid_mask |= PT_VALID_HEADING;
            r->heading_deg = g_heading_deg;
        }
        r->src_gps_ms = g_gps_ms;
    }
    if (FRESH(g_soc_ms, SOC_STALE_MS) && g_soc_valid) {
        r->valid_mask |= PT_VALID_SOC;
        r->soc_pct = g_soc_pct;
        r->src_soc_ms = g_soc_ms;
    }
    if (FRESH(g_temp_ms, TEMP_STALE_MS) && g_has_raw_2fc) {
        memcpy(r->raw_2fc, g_raw_2fc, 8);
        r->has_raw_2fc = 1;
        snprintf(r->temp_source, sizeof(r->temp_source), "%s", g_temp_source);
        r->src_temp_ms = g_temp_ms;
        if (g_temp_b2_valid) {
            r->valid_mask |= PT_VALID_TEMP_MIN;
            r->batt_min_c = (double)g_temp_b2;
            r->batt_temp_b2_c = (double)g_temp_b2;
        }
        if (g_temp_b4_valid) r->batt_temp_b4_c = (double)g_temp_b4;
        /* Max cell temperature is not on the head unit bus; leave
         * PT_VALID_TEMP_MAX clear. */
    }
    if (FRESH(g_outside_ms, OUTSIDE_STALE_MS) && g_outside_valid) {
        r->valid_mask |= PT_VALID_OUTSIDE;
        r->outside_temp_c = g_outside_c;
        r->src_outside_ms = g_outside_ms;
    }
    if (FRESH(g_charge_kw_ms, POWER_STALE_MS) && g_charge_kw_valid) {
        r->valid_mask |= PT_VALID_CHARGE_KW;
        r->charge_kw = g_charge_kw;
        r->src_charge_kw_ms = g_charge_kw_ms;
    }
    if (FRESH(g_gear_ms, GEAR_STALE_MS) && g_gear_valid) {
        r->valid_mask |= PT_VALID_GEAR;
        r->gear = g_gear;
        r->parked = (g_gear == 0);
        r->src_gear_ms = g_gear_ms;
        if (g_has_raw_gear) {
            memcpy(r->raw_gear, g_raw_gear, 8);
            r->has_raw_gear = 1;
        }
    }
    if (FRESH(g_precond_ms, PRECOND_STALE_MS) && g_precond_known) {
        r->valid_mask |= PT_VALID_PRECOND;
        r->precond_raw = g_precond_raw;
        r->src_precond_ms = g_precond_ms;
    }
    if (FRESH(g_batt_cond_ms, BATT_COND_STALE_MS) && g_batt_cond_known) {
        r->valid_mask |= PT_VALID_BATT_COND;
        r->batt_cond = g_batt_cond;
        r->src_batt_cond_ms = g_batt_cond_ms;
    }
    if (FRESH(g_door_ms, DOOR_STALE_MS) && g_door_known) {
        r->valid_mask |= PT_VALID_DOOR;
        r->door_state = g_door_state;
        r->door_warn = g_door_warn;
        r->door_opt = g_door_opt;
        r->src_door_ms = g_door_ms;
    }
    if (FRESH(g_cable_ms, DOOR_STALE_MS)) {
        r->valid_mask |= PT_VALID_CABLE | PT_VALID_CHARGING;
        r->cable = g_cable ? 1 : 0;
        r->charging = g_charging ? 1 : 0;
        r->src_charge_ms = g_cable_ms;
    }
    if (FRESH(g_ready_ms, READY_STALE_MS)) {
        r->valid_mask |= PT_VALID_READY;
        r->ready = g_ready ? 1 : 0;
        r->src_ready_ms = g_ready_ms;
    }
    if (FRESH(g_utility_ms, UTILITY_STALE_MS)) {
        r->valid_mask |= PT_VALID_UTILITY;
        r->utility = g_utility ? 1 : 0;
        r->src_utility_ms = g_utility_ms;
    }
    if (FRESH(g_cluster_ms, CLUSTER_STALE_MS) && g_has_raw_cluster) {
        memcpy(r->raw_cluster, g_raw_cluster, 8);
        r->has_raw_cluster = 1;
    }
    if (FRESH(g_factory_nav_ms, CLUSTER_STALE_MS) && g_factory_nav) {
        r->valid_mask |= PT_VALID_FACTORY_NAV;
        r->factory_nav = 1;
        r->src_cluster_ms = g_factory_nav_ms;
    }
#undef FRESH
}

static void drop_client(int idx)
{
    if (idx < 0 || idx >= g_client_n) return;
    close(g_clients[idx]);
    g_clients[idx] = g_clients[g_client_n - 1];
    g_client_n--;
}

static void accept_clients(void)
{
    for (;;) {
        int c = accept4(g_feed_fd, NULL, NULL, SOCK_NONBLOCK | SOCK_CLOEXEC);
        if (c < 0) {
            if (errno == EINTR) continue;
            return;
        }
        if (g_client_n >= MAX_CLIENTS) {
            close(c);
            continue;
        }
        if (g_have_last_record) {
            ssize_t n = send(c, &g_last_record, sizeof(g_last_record), MSG_NOSIGNAL);
            if (n != (ssize_t)sizeof(g_last_record)) {
                close(c);
                continue;
            }
        }
        g_clients[g_client_n++] = c;
    }
}

static void broadcast_record(const power_telemetry_record_t *r)
{
    for (int i = 0; i < g_client_n; ) {
        ssize_t n = send(g_clients[i], r, sizeof(*r), MSG_NOSIGNAL);
        if (n == (ssize_t)sizeof(*r)) {
            i++;
        } else if (n < 0 && (errno == EAGAIN || errno == EWOULDBLOCK || errno == EINTR)) {
            g_dropped_samples++;
            i++;
        } else {
            drop_client(i);
        }
    }
}

static int feed_open(void)
{
    char dir[512];
    snprintf(dir, sizeof(dir), "%s", g_socket_path);
    char *slash = strrchr(dir, '/');
    if (slash) {
        *slash = '\0';
        if (dir[0] && !mkdir_p(dir)) return -1;
    }
    unlink(g_socket_path);
    int fd = socket(AF_UNIX, SOCK_SEQPACKET | SOCK_NONBLOCK | SOCK_CLOEXEC, 0);
    if (fd < 0) return -1;
    struct sockaddr_un sun;
    memset(&sun, 0, sizeof(sun));
    sun.sun_family = AF_UNIX;
    if (strlen(g_socket_path) >= sizeof(sun.sun_path)) {
        close(fd);
        return -1;
    }
    snprintf(sun.sun_path, sizeof(sun.sun_path), "%s", g_socket_path);
    if (bind(fd, (struct sockaddr *)&sun, sizeof(sun)) < 0) {
        close(fd);
        return -1;
    }
    chmod(g_socket_path, 0660);
    if (listen(fd, 8) < 0) {
        close(fd);
        unlink(g_socket_path);
        return -1;
    }
    return fd;
}

/* ---------------- HTTP ---------------- */

static void build_snapshot_json(char *buf, size_t sz, int64_t now)
{
    power_telemetry_record_t r;
    build_record(&r, now);
    /* Defense in depth: scrub any non-finite double before it reaches
     * JSON text, regardless of which upstream guard let it through. */
    double *fields[] = { &r.speed_kmh, &r.lat, &r.lon, &r.elevation_m,
        &r.heading_deg, &r.soc_pct, &r.batt_min_c, &r.batt_max_c,
        &r.batt_temp_b2_c, &r.batt_temp_b4_c, &r.outside_temp_c,
        &r.charge_kw, &r.hv_voltage_v, &r.hv_current_a, &r.hv_power_kw };
    for (size_t i = 0; i < sizeof(fields) / sizeof(fields[0]); i++)
        if (!isfinite(*fields[i])) *fields[i] = 0.0;
    size_t off = 0;
#define APP(...) do { \
    if (off < sz) { \
        int n = snprintf(buf + off, sz - off, __VA_ARGS__); \
        if (n > 0) off += (size_t)n; \
        if (off > sz) off = sz; \
    } \
} while (0)
    APP("{");
    APP("\"seq\":%u,\"utc_ms\":%lld,\"sample_age_ms\":%lld,"
        "\"valid\":%u,\"speed_kmh\":%.2f,"
        "\"lat\":%.6f,\"lon\":%.6f,\"elevation_m\":%.2f,"
        "\"heading_deg\":%.2f,"
        "\"soc_pct\":%.1f,\"batt_min_c\":%.1f,\"batt_max_c\":%.1f,"
        "\"batt_b2_c\":%.1f,\"batt_b4_c\":%.1f,"
        "\"outside_temp_c\":%.1f,\"charge_kw\":%.1f,"
        "\"hv_voltage_v\":%.1f,\"hv_current_a\":%.1f,"
        "\"hv_power_kw\":%.1f,"
        "\"gear\":%d,\"precond_raw\":%d,\"batt_cond\":%d,"
        "\"ready\":%s,\"utility\":%s,\"cable\":%s,\"charging\":%s,"
        "\"parked\":%s,\"factory_nav\":%s,"
        "\"door_state\":%d,\"door_warn\":%d,\"door_opt\":%d,"
        "\"ages_ms\":{\"speed\":%lld,\"gps\":%lld,\"soc\":%lld,"
        "\"temp\":%lld,\"outside\":%lld,\"charge_kw\":%lld,"
        "\"gear\":%lld,\"precond\":%lld,\"batt_cond\":%lld,"
        "\"door\":%lld,\"ready\":%lld,\"utility\":%lld}}",
        r.seq, (long long)r.utc_ms,
        (long long)(now - (r.mono_ms ? r.mono_ms : now)),
        r.valid_mask, r.speed_kmh, r.lat, r.lon, r.elevation_m,
        r.heading_deg, r.soc_pct, r.batt_min_c, r.batt_max_c,
        r.batt_temp_b2_c, r.batt_temp_b4_c, r.outside_temp_c,
        r.charge_kw, r.hv_voltage_v, r.hv_current_a, r.hv_power_kw,
        r.gear, r.precond_raw, r.batt_cond,
        (r.valid_mask & PT_VALID_READY) ? "true" : "false",
        (r.valid_mask & PT_VALID_UTILITY) ? "true" : "false",
        (r.valid_mask & PT_VALID_CABLE) ? "true" : "false",
        (r.valid_mask & PT_VALID_CHARGING) ? "true" : "false",
        (r.valid_mask & PT_VALID_GEAR && r.parked) ? "true" : "false",
        (r.valid_mask & PT_VALID_FACTORY_NAV) ? "true" : "false",
        r.door_state, r.door_warn, r.door_opt,
        (long long)(r.src_speed_ms ? now - r.src_speed_ms : -1),
        (long long)(r.src_gps_ms ? now - r.src_gps_ms : -1),
        (long long)(r.src_soc_ms ? now - r.src_soc_ms : -1),
        (long long)(r.src_temp_ms ? now - r.src_temp_ms : -1),
        (long long)(r.src_outside_ms ? now - r.src_outside_ms : -1),
        (long long)(r.src_charge_kw_ms ? now - r.src_charge_kw_ms : -1),
        (long long)(r.src_gear_ms ? now - r.src_gear_ms : -1),
        (long long)(r.src_precond_ms ? now - r.src_precond_ms : -1),
        (long long)(r.src_batt_cond_ms ? now - r.src_batt_cond_ms : -1),
        (long long)(r.src_door_ms ? now - r.src_door_ms : -1),
        (long long)(r.src_ready_ms ? now - r.src_ready_ms : -1),
        (long long)(r.src_utility_ms ? now - r.src_utility_ms : -1));
#undef APP
}

static void http_reply(int fd, int code, const char *body)
{
    const char *reason = code == 200 ? "OK" : code == 400 ? "Bad Request" :
                         code == 404 ? "Not Found" : "Error";
    char hdr[256];
    int n = snprintf(hdr, sizeof(hdr),
                     "HTTP/1.1 %d %s\r\nContent-Type: application/json\r\n"
                     "Content-Length: %zu\r\nConnection: close\r\n\r\n",
                     code, reason, strlen(body));
    if (n > 0) {
        (void)!write(fd, hdr, (size_t)n);
        (void)!write(fd, body, strlen(body));
    }
}

static void http_handle(int fd, int64_t now)
{
    char req[2048];
    ssize_t n = read(fd, req, sizeof(req) - 1);
    if (n <= 0) { close(fd); return; }
    req[n] = '\0';
    char method[8] = {0}, path[128] = {0};
    if (sscanf(req, "%7s %127s", method, path) != 2) {
        http_reply(fd, 400, "{\"ok\":false,\"error\":\"bad request\"}\n");
        close(fd);
        return;
    }
    char *q = strchr(path, '?');
    if (q) *q = '\0';
    static char body[8192];
    static char snap[6144];
    int code = 200;
    if (!strcmp(method, "GET") && !strcmp(path, "/health")) {
        snprintf(body, sizeof(body), "{\"ok\":true}\n");
    } else if (!strcmp(method, "GET") &&
               (!strcmp(path, "/snapshot") || !strcmp(path, "/status"))) {
        build_snapshot_json(snap, sizeof(snap), now);
        if (!strcmp(path, "/snapshot")) {
            snprintf(body, sizeof(body), "%s\n", snap);
        } else {
            int64_t up = now - g_started_ms;
            snprintf(body, sizeof(body),
                     "{\"ok\":true,\"version\":\"%s\",\"uptime_ms\":%lld,"
                     "\"sample_ms\":%d,\"seq\":%llu,\"subscribers\":%d,"
                     "\"dropped_samples\":%llu,\"can0_frames\":%llu,"
                     "\"aux_frames\":%llu,\"cache_polls\":%llu,"
                     "\"cache_failures\":%llu,\"cache_timeouts\":%llu,"
                     "\"gps_updates\":%llu,\"can0_open\":%s,\"aux_open\":%s,"
                     "\"micom_helper\":%s,\"snapshot\":%s}\n",
                     POWER_TELEMETRY_VERSION_STR, (long long)up,
                     g_sample_ms, (unsigned long long)g_seq, g_client_n,
                     (unsigned long long)g_dropped_samples,
                     (unsigned long long)g_can_frames,
                     (unsigned long long)g_aux_frames,
                     (unsigned long long)g_cache_polls,
                     (unsigned long long)g_cache_failures,
                     (unsigned long long)g_cache_timeouts,
                     (unsigned long long)g_gps_updates,
                     g_can_fd >= 0 ? "true" : "false",
                     g_aux_fd >= 0 ? "true" : "false",
                     (g_micom_bin[0] && access(g_micom_bin, X_OK) == 0) ? "true" : "false",
                     snap);
        }
    } else {
        code = 404;
        snprintf(body, sizeof(body), "{\"ok\":false,\"error\":\"not found\"}\n");
    }
    http_reply(fd, code, body);
    close(fd);
}

static int http_open(int port)
{
    int srv = socket(AF_INET, SOCK_STREAM, 0);
    if (srv < 0) return -1;
    fcntl(srv, F_SETFD, FD_CLOEXEC);
    int one = 1;
    setsockopt(srv, SOL_SOCKET, SO_REUSEADDR, &one, sizeof(one));
    struct sockaddr_in sa;
    memset(&sa, 0, sizeof(sa));
    sa.sin_family = AF_INET;
    sa.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
    sa.sin_port = htons((uint16_t)port);
    if (bind(srv, (struct sockaddr *)&sa, sizeof(sa)) < 0) {
        close(srv);
        return -1;
    }
    if (listen(srv, 8) < 0) {
        close(srv);
        return -1;
    }
    int fl = fcntl(srv, F_GETFL, 0);
    if (fl >= 0) fcntl(srv, F_SETFL, fl | O_NONBLOCK);
    return srv;
}

static void usage(const char *argv0)
{
    printf("usage: %s [--iface can0] [--aux-iface can1] [--port 8098]\n"
           "       [--socket PATH] [--micom-bin PATH] [--session-bus-file PATH]\n"
           "       [--dbus-monitor PATH] [--sample-ms N] [--no-gps]\n"
           "       [--version] [--help]\n", argv0);
}

int main(int argc, char **argv)
{
    int port = HTTP_PORT;
    for (int i = 1; i < argc; i++) {
        if (!strcmp(argv[i], "--iface") && i + 1 < argc) g_iface = argv[++i];
        else if (!strcmp(argv[i], "--aux-iface") && i + 1 < argc) g_aux_iface = argv[++i];
        else if (!strcmp(argv[i], "--port") && i + 1 < argc) port = atoi(argv[++i]);
        else if (!strcmp(argv[i], "--socket") && i + 1 < argc) g_socket_path = argv[++i];
        else if (!strcmp(argv[i], "--micom-bin") && i + 1 < argc) g_micom_bin = argv[++i];
        else if (!strcmp(argv[i], "--session-bus-file") && i + 1 < argc) g_session_bus_file = argv[++i];
        else if (!strcmp(argv[i], "--dbus-monitor") && i + 1 < argc) g_dbus_monitor = argv[++i];
        else if (!strcmp(argv[i], "--sample-ms") && i + 1 < argc) {
            g_sample_ms = atoi(argv[++i]);
            if (g_sample_ms < 20) g_sample_ms = 20;
        }
        else if (!strcmp(argv[i], "--no-gps")) g_no_gps = true;
        else if (!strcmp(argv[i], "--version") || !strcmp(argv[i], "-v")) {
            printf("power-telemetryd %s\n", POWER_TELEMETRY_VERSION_STR);
            return 0;
        }
        else if (!strcmp(argv[i], "--help") || !strcmp(argv[i], "-h")) {
            usage(argv[0]);
            return 0;
        }
    }

    signal(SIGINT, on_signal);
    signal(SIGTERM, on_signal);
    signal(SIGPIPE, SIG_IGN);
    int64_t now0 = mono_ms();
    g_started_ms = now0;

    g_can_fd = can_open(g_iface, false);
    if (g_can_fd < 0) return 1;
    if (g_aux_iface[0] && strcmp(g_aux_iface, g_iface) != 0)
        g_aux_fd = can_open(g_aux_iface, true);

    g_srv = http_open(port);
    if (g_srv < 0) {
        close(g_can_fd);
        if (g_aux_fd >= 0) close(g_aux_fd);
        return 1;
    }
    g_feed_fd = feed_open();
    if (g_feed_fd < 0) {
        close(g_srv);
        close(g_can_fd);
        if (g_aux_fd >= 0) close(g_aux_fd);
        return 1;
    }

    int64_t next_sample = now0;
    while (!g_stop) {
        struct pollfd pfd[4];
        int nf = 0;
        int idx_can = nf;
        pfd[nf++] = (struct pollfd){.fd = g_can_fd, .events = POLLIN};
        int idx_aux = -1;
        if (g_aux_fd >= 0) {
            idx_aux = nf;
            pfd[nf++] = (struct pollfd){.fd = g_aux_fd, .events = POLLIN};
        }
        int idx_srv = nf;
        pfd[nf++] = (struct pollfd){.fd = g_srv, .events = POLLIN};
        int idx_feed = nf;
        pfd[nf++] = (struct pollfd){.fd = g_feed_fd, .events = POLLIN};

        int pr = poll(pfd, (nfds_t)nf, 50);
        int64_t now = mono_ms();

        if (pr > 0) {
            if (pfd[idx_can].revents & POLLIN) {
                struct can_frame f;
                while (read(g_can_fd, &f, sizeof(f)) == (ssize_t)sizeof(f)) {
                    g_can_frames++;
                    handle_frame(&f, now);
                }
            }
            if (idx_aux >= 0 && (pfd[idx_aux].revents & POLLIN)) {
                struct can_frame f;
                while (read(g_aux_fd, &f, sizeof(f)) == (ssize_t)sizeof(f)) {
                    g_aux_frames++;
                    handle_frame(&f, now);
                }
            }
            if (pfd[idx_srv].revents & POLLIN) {
                int c = accept4(g_srv, NULL, NULL, SOCK_CLOEXEC);
                if (c >= 0) {
                    struct timeval tv = {.tv_sec = 1, .tv_usec = 0};
                    setsockopt(c, SOL_SOCKET, SO_RCVTIMEO, &tv, sizeof(tv));
                    http_handle(c, now);
                }
            }
            if (pfd[idx_feed].revents & POLLIN) accept_clients();
        }

        reap_children();
        monitor_tick(now);
        tick_cache(now);

        if (now >= next_sample) {
            power_telemetry_record_t rec;
            g_seq++;
            build_record(&rec, now);
            g_last_record = rec;
            g_have_last_record = true;
            broadcast_record(&rec);
            next_sample = now + g_sample_ms;
        }
    }

    for (int i = 0; i < g_client_n; i++) close(g_clients[i]);
    g_client_n = 0;
    monitor_cleanup();
    if (g_cache_pid > 0) {
        kill(g_cache_pid, SIGTERM);
        waitpid(g_cache_pid, NULL, WNOHANG);
        g_cache_pid = -1;
    }
    close(g_feed_fd);
    unlink(g_socket_path);
    close(g_srv);
    close(g_can_fd);
    if (g_aux_fd >= 0) close(g_aux_fd);
    return 0;
}
