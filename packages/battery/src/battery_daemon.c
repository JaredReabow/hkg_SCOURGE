/*
 * SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
 * SPDX-License-Identifier: AGPL-3.0-only
 */
/*
 * battery_daemon — battery preconditioning control for Ioniq 5 Gen5W (260128)
 *
 * The head unit's can0 is I-CAN.  The daemon reads the I-CAN frames it can
 * actually see and sends M-CAN commands through the micom D-Bus service.
 *
 * I-CAN (can0):
 *   0x2FC  RX  SoC byte7/2, battery min temp in byte 2 (signed)
 *   0x326  RX  charge connector, (byte3 >> 2) & 3 != 0 or (byte4 & 3) != 0
 *   0x25D  RX  BMS_04: EV_BatteryConditioning in (data[5] >> 6) & 3
 *   0x036  RX  VCU gear (raw frame kept; byte offset differs between factory
 *              binaries — AppHomeScreen reads data[3]&3, TmsRemoteApp data[4]&0xF)
 *
 * M-CAN (via com.lge.car.micom /Can SetCANMicomRecv), sequence fully mimics
 * the WiCAN "i-precondition" firmware (L1Z3/wicant-i-precondition):
 *   0x0C7  TX  BMU control start/stop burst (3+3 frames, 40 ms apart)
 *   0x4ED  TX  nav-precondition status override while requested (5 Hz)
 *   0x4E8  TX  optional cluster distance/flag countdown display
 *   0x4CC  TX  cluster icon request, data[0] = 0x02
 *   0x4A2  TX  charge door open (factory TmsRemoteApp frames: all-FF, then DF)
 *   0x4A2  TX  charge door close (factory TmsRemoteApp frames: all-FF, then EF)
 *
 * M-CAN status frames (0x036 gear, 0x038 READY, 0x152 temperature, 0x2AD
 * precondition state, 0x25D battery conditioning, 0x2AE utility, 0x326
 * charge connector, 0x3AA charge door) are not reliably broadcast on can0.
 * The daemon polls cached copies with AskCANMMCANMicomReq so its state ages
 * are bounded; the QML still reads READY/gear from AppPHEVModel /
 * AppNModeModel.  It decodes the frames when they appear.
 *
 * Logging: daemon.log/status.json live in /rw_data/battery.  The live console
 * reads GET /logs, and --dump-logs / POST /logs/dump writes a timestamped
 * battery_logs_<UTC>/ bundle to the USB stick (manual + error-triggered, with
 * a persisted 10-minute error-dump limit).
 *
 * This is research tooling for a rooted head unit.  It does not flash
 * firmware and does not touch the updater or bootloader.
 */

#define _GNU_SOURCE
#include <arpa/inet.h>
#include <ctype.h>
#include <dirent.h>
#include <errno.h>
#include <fcntl.h>
#include <linux/can.h>
#include <linux/can/raw.h>
#include <math.h>
#include <net/if.h>
#include <poll.h>
#include <signal.h>
#include <stdarg.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/ioctl.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/types.h>
#include <sys/wait.h>
#include <sys/xattr.h>
#include <time.h>
#include <unistd.h>

#include "battery_stats.h"

#define BATTERY_DAEMON_VERSION "2026-12-14.2"

#define IFACE_DEFAULT "can0"
#define HTTP_PORT 8088
#define STATUS_PATH "/rw_data/battery/status.json"

#define ID_BMU 0x0C7
#define ID_NAV 0x4ED            /* nav preconditioning status override */
#define ID_CLUSTER 0x4E8        /* cluster distance/flag display */
#define ID_CLUSTER_ICON 0x4CC   /* cluster icon request, data[0] = 0x02 */
#define ID_BATT_COND 0x25D
#define ID_SOC 0x2FC
#define ID_PRECOND 0x2AD
#define ID_POWER 0x038
#define ID_UTIL 0x2AE
#define ID_GEAR 0x036
#define ID_CHARGE 0x326
#define ID_CHARGEDOOR 0x3AA
#define ID_CHARGE_POWER 0x30E

/* WiCAN cluster display encoding for 0x4E8:
 *   data[0] = (distance_tenths & 0xF) << 4 | (unit & 0xF)
 *   data[4] = distance_int & 0xFF
 *   data[5] = (distance_int >> 8) & 0xFF
 *   data[6] = flag & 0xF
 * units: 0 m, 1 km, 2 mi, 3 ft, 4 yd; flags: 0 destination, 1..4 blue, F none */
#define DIST_UNIT_M 0x0
#define DIST_UNIT_KM 0x1
#define DIST_UNIT_MI 0x2
#define DIST_UNIT_FT 0x3
#define DIST_UNIT_YD 0x4
#define FLAG_DESTINATION 0x0
#define FLAG_BLUE_1 0x1
#define FLAG_BLUE_4 0x4
#define FLAG_NONE 0xF

#define DOOR_ID_OPEN 0x4A2
#define DOOR_STATE_UNKNOWN 0
#define DOOR_STATE_OPEN 1
#define DOOR_STATE_CLOSED 2
#define DOOR_SIGNAL_STALE_MS 2000
#define DOOR_CMD_TIMEOUT_MS 2000
#define DOOR_CMD_ATTEMPTS 2
#define DOOR_CMD_COOLDOWN_MS 500
#define DOOR_DBUS_TIMEOUT_MS 1500

#define SOC_CUTOFF_PCT 20
#define TEMP_CUTOFF_C 21
#define START_PHASE1 3
#define START_PHASE2 3
#define STOP_PHASE1 3
#define STOP_PHASE2 3
#define MODE_ENABLE_PHASE1 3
#define MODE_ENABLE_PHASE2 3
#define BURST_TICKS (START_PHASE1 + START_PHASE2)
#define MODE_ENABLE_TICKS (MODE_ENABLE_PHASE1 + MODE_ENABLE_PHASE2)
#define BURST_INTERVAL_MS 40          /* WiCAN: one frame per 40 ms tick */
#define MODE_CONFIRM_TIMEOUT_MS 2000  /* WiCAN conditioning-mode fallback */
#define MODE_SETTLE_MS 3000           /* WiCAN post-enable settle */
#define NAV_INTERVAL_MS 200           /* WiCAN 0x4ED injection period */
#define CACHE_POLL_INTERVAL_MS 300    /* micom cached-frame refresh period */
#define CACHE_CHILD_TIMEOUT_MS 2000   /* kill a hung cached-frame child */
#define START_RETRY_MS 70000          /* wait the full countdown before retrying */
#define STARTED_TIMEOUT_MS 70000      /* WiCAN started timeout (Ioniq 5) */
#define STOP_RETRY_MS 10000
#define MAX_RETRIES 4
#define DISPLAY_INTERVAL_MS 100       /* cluster display injection period */
#define VEHICLE_IDLE_DEBOUNCE_MS 2000
#define TEMP_STALE_MS 15000
#define SOC_STALE_MS 15000

typedef enum {
    ST_IDLE = 0,
    ST_ENABLING,
    ST_STARTING,
    ST_PREPARING,
    ST_ACTIVE,
    ST_STOPPING,
    ST_TIMEOUT
} state_t;

typedef enum {
    BURST_NONE = 0,
    BURST_MODE_ENABLE,
    BURST_START,
    BURST_STOP
} burst_t;

static volatile sig_atomic_t g_stop = 0;
static int g_can_fd = -1;
static const char *g_iface = IFACE_DEFAULT;

static state_t g_state = ST_IDLE;
static burst_t g_burst = BURST_NONE;
static int g_burst_tick = 0;
static int64_t g_burst_next_ms = 0;
static int64_t g_attempt_ms = 0;
static int g_retries = 0;
static int64_t g_last_rx_precond_ms = 0;
static int64_t g_last_idle_ms = 0;
static int64_t g_timeout_idle_ms = 0;
static bool g_timeout_origin = false;

static int g_precond_raw = 0;
static bool g_precond_known = false;
static int g_batt_cond = 0;          /* EV_BatteryConditioning, 0x25D */
static bool g_batt_cond_known = false;
static int64_t g_batt_cond_ms = 0;
static uint8_t g_gear_frame[8];
static bool g_gear_frame_valid = false;
static int g_batt_min_c = 0;
static bool g_batt_valid = false;
static int64_t g_batt_ms = 0;
static const char *g_temp_source = "none";
/* 0x2FC carries the min cell temperature in byte 2 on Gen3High and in
 * byte 4 on Gen2.  The daemon defaults to byte 2 (factory Gen3High) and can
 * be switched with --temp-byte 4.  A transient 0 in the selected byte is
 * held at the last non-zero value for --temp-hold-ms. */
static int g_temp_b2 = 0;
static int g_temp_b4 = 0;
static int g_temp_byte = 2;
static int g_temp_hold = 0;
static bool g_temp_hold_valid = false;
static int64_t g_temp_hold_ms = 0;
static int64_t g_temp_hold_opt_ms = 60000;
static uint8_t g_soc_frame[8];
static bool g_soc_frame_valid = false;
static int g_soc_raw = 0;
static bool g_soc_valid = false;
static int64_t g_soc_ms = 0;
static bool g_ready = false;
static bool g_utility = false;
static bool g_factory_nav = false;
static int64_t g_factory_nav_ms = 0;

/* Manual "Show preheat countdown" toggle: idle-only standalone test. */
static bool g_dash_override = false;
static int64_t g_display_next_ms = 0;

/* WiCAN MITM-equivalent: 0x4ED is the head unit's nav-preconditioning
 * status.  While a preheat request is active we inject the override frame
 * with data[5..7] = 10 A0 00, because the head unit's own frame says "no
 * nav preconditioning" and the BMS refuses the 0x0C7 start otherwise. */
static bool g_nav_override = false;
static int64_t g_nav_next_ms = 0;

/* Conditioning-mode enable/settle.  The car reports 0x25D = 1 when the
 * latched mode is off; a start command sent in that state is refused. */
static int64_t g_mode_wait_ms = 0;
static int64_t g_mode_confirmed_ms = 0;

/* One cached-frame request at a time: the micom replays the requested
 * frame onto the virtual CAN interface, and the normal RX path consumes it. */
static pid_t g_cache_pid = -1;
static int64_t g_cache_next_ms = 0;
static int64_t g_cache_started_ms = 0;
static unsigned g_cache_idx = 0;

/* Children we deliberately killed (a timed-out cache probe or the session
 * monitor) must never be counted as a failed micom send when reaped. */
#define IGNORE_PID_SLOTS 8
static pid_t g_ignore_pids[IGNORE_PID_SLOTS];
static int g_ignore_pid_n;

static void ignore_child_pid(pid_t pid)
{
    if (pid <= 0) return;
    if (g_ignore_pid_n >= IGNORE_PID_SLOTS) {
        memmove(&g_ignore_pids[0], &g_ignore_pids[1],
                sizeof(g_ignore_pids[0]) * (IGNORE_PID_SLOTS - 1));
        g_ignore_pid_n = IGNORE_PID_SLOTS - 1;
    }
    g_ignore_pids[g_ignore_pid_n++] = pid;
}

static bool take_ignored_pid(pid_t pid)
{
    for (int i = 0; i < g_ignore_pid_n; i++) {
        if (g_ignore_pids[i] != pid) continue;
        memmove(&g_ignore_pids[i], &g_ignore_pids[i + 1],
                sizeof(g_ignore_pids[0]) * (g_ignore_pid_n - i - 1));
        g_ignore_pid_n--;
        return true;
    }
    return false;
}

/* Cleanup stop: start retries exhausted -> one stop burst, no stop retries
 * (the WiCAN "retries exhausted in once mode" path). */
static bool g_stop_cleanup = false;

/* Cluster display state (WiCAN mimicry). */
static uint8_t g_display_last[8];   /* our last 0x4E8 payload */

/* Test seams for the retry/timeout pacing (bench tests only). */
static int64_t g_started_timeout_ms = STARTED_TIMEOUT_MS;
static int64_t g_start_retry_ms = START_RETRY_MS;
static int64_t g_stop_retry_ms = STOP_RETRY_MS;

/* micom send health: every dbus-send child is reaped; non-zero exits are
 * logged and counted so the UI can tell a failed send from a sent frame. */
static volatile int g_send_oks = 0;
static volatile int g_send_fails = 0;
static char g_last_send_cmd[20] = "";
static volatile int g_last_send_status = -1;

/* Charge door state (0x036 park, 0x326 cable, 0x3AA door). */
static int g_gear = -1;
static bool g_park = false;
static bool g_park_known = false;
static int64_t g_gear_ms = 0;
static bool g_cable = false;
static bool g_cable_known = false;
static bool g_charging = false;
static int64_t g_cable_ms = 0;
static bool g_charge_kw_valid = false;
static double g_charge_kw = 0.0;
static int64_t g_charge_kw_ms = 0;
static bool g_env_ambient_valid = false;
static double g_env_ambient_c = 0.0;
static bool g_env_heat_valid = false;
static double g_env_heat_w = 0.0;
static int64_t g_env_ms = 0;
static int g_stats_fd = -1;
static const char *g_stats_iface = "can1";
static const char *g_stats_dir = "/rw_data/battery/stats";
static const char *g_curve_dir = "/log_data/scourge/battery";
static int g_door_state = DOOR_STATE_UNKNOWN;
static bool g_door_known = false;
static int g_door_warn = 0;
static int g_door_opt = 0;
static int64_t g_door_ms = 0;
static bool g_door_assumed = false;
static int64_t g_door_assumed_ms = 0;
static bool g_door_busy = false;
static int g_door_target = DOOR_STATE_UNKNOWN;
static int g_door_attempts = 0;
static int64_t g_door_deadline_ms = 0;
static int64_t g_door_last_ms = 0;
static char g_door_msg[64] = "unknown";
/* The micom only accepts CAN-send calls from a small set of process names
 * (see docs/MICOM_WHITELIST.md).  The installer ships this helper as
 * "CANService"; it stays alive briefly so the micom's /proc/<pid>/exe check
 * can resolve it. */
static const char *g_micom_send =
    "/app/share/scourge/packages/battery/bin/micom-send";
static const char *g_micom_bin =
    "/app/share/scourge/packages/battery/bin/CANService";
static char g_micom_name[64] = "CANService";
/* The charge-door feedback tracks the exit status of its OWN micom helper
 * child.  A single shared status would be clobbered by the burst and dash
 * sends (the dash forks a child every 500 ms), masking a failed door
 * command as a success. */
static pid_t g_door_send_pid = -1;
static volatile int g_door_dbus_status = -1;
/* Every child forked for a charge-door sequence, so a failed arm or command
 * frame is attributed to the right CAN ID instead of whichever send happened
 * last. */
#define DOOR_PID_SLOTS 8
static pid_t g_door_pids[DOOR_PID_SLOTS];
static uint16_t g_door_pid_cmd[DOOR_PID_SLOTS];
static int g_door_pid_n = 0;
static char g_last_tx[64] = "";
static bool g_sniff = false;
static int g_sniff_seconds = 10;

/* ---------------- session-bus Home/Star monitor ----------------
 *
 * The steering-wheel Home/Star key never reaches QML as a key event.  The
 * app manager delivers it over the session bus (address written by
 * Dbuslaunch.sh to /tmp/session_appmgr):
 *
 *   - Home request: method call NotifyRequestHomeScreen on
 *     com.lge.hkmc.avn.appfunc.appInterface, destination AppHomeScreen.
 *   - Star/custom key: signal custom_key_value(int) on
 *     com.lge.avn.appmanager.info.
 *
 * The daemon tails dbus-monitor for those two members and bumps home_seq so
 * the QML overlay can close itself.  If the bus or the monitor is missing it
 * retries every 5 s and reports home_monitor=false. */

static const char *g_session_bus_file = "/tmp/session_appmgr";
static const char *g_dbus_monitor = "/usr/bin/dbus-monitor";
static pid_t g_mon_pid = -1;
static int g_mon_fd = -1;
static int64_t g_mon_retry_ms = 0;
static int g_home_seq = 0;
static char g_home_source[12] = "none";
static int g_last_app_key = -1;
static bool g_home_monitor = false;
static char g_mon_line[512];
static size_t g_mon_line_len = 0;
static char g_mon_member[48] = "";

static char g_message[160] = "idle";
static const char *g_status_path = STATUS_PATH;

/* SMACK diagnostics.  The installer stamps SMACK64EXEC on the daemon and its
 * helpers with its own label (normally the floor label "_"), and writes the
 * expected value next to the status file.  The daemon reports both so the QML
 * and the USB diagnostic can prove the privileged side really runs in the
 * installer context. */
static char g_smack[64] = "unknown";
static char g_smack_expected[64] = "";
static bool g_smack_ok = true;
static char g_smack_send[64] = "unknown";
static char g_smack_monitor[64] = "unknown";

/* Log dumps to the USB stick (manual + error-triggered; see the dump module
 * below).  The state is exposed in /status and the QML console/footer. */
static char g_dump_state[16] = "idle";
static char g_dump_message[192] = "";
static char g_dump_dir[512] = "";
static pid_t g_dump_pid = -1;
static int64_t g_last_error_dump_ms = 0;

static char g_stats_export_state[16] = "idle";
static char g_stats_export_message[192] = "";
static char g_stats_export_dir[512] = "";
static char g_stats_export_usb[512] = "";
static char g_stats_export_result[600] = "";
static pid_t g_stats_export_pid = -1;

static void request_error_dump(const char *reason);
static void request_dump(const char *reason, bool manual);
static bool dump_logs_to_usb(const char *usb_override, const char *reason);
static void dump_child_reaped(int status);
static void stats_export_child_reaped(int status);
static bool write_atomic_file(const char *path, const char *data, size_t len,
                              bool sync);

static int64_t now_ms(void)
{
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return (int64_t)ts.tv_sec * 1000 + ts.tv_nsec / 1000000;
}

static void trim_label(char *s)
{
    char *p = s;
    while (*p == ' ' || *p == '\t' || *p == '\r' || *p == '\n') p++;
    if (p != s) memmove(s, p, strlen(p) + 1);
    size_t n = strlen(s);
    while (n > 0 && (s[n-1] == ' ' || s[n-1] == '\t' ||
                     s[n-1] == '\r' || s[n-1] == '\n'))
        s[--n] = '\0';
}

static void read_label(const char *path, char *out, size_t sz, const char *fallback)
{
    out[0] = '\0';
    int fd = open(path, O_RDONLY);
    if (fd >= 0) {
        ssize_t n = read(fd, out, sz - 1);
        close(fd);
        if (n > 0) {
            out[n] = '\0';
            trim_label(out);
        }
    }
    if (out[0] == '\0')
        snprintf(out, sz, "%s", fallback ? fallback : "unknown");
}

static void helper_label(const char *path, char *out, size_t sz)
{
    char val[128];
    ssize_t n = getxattr(path, "security.SMACK64EXEC", val, sizeof(val) - 1);
    if (n > 0) {
        val[n] = '\0';
        trim_label(val);
        if (val[0]) {
            size_t len = strlen(val);
            if (len >= sz) len = sz - 1;
            memcpy(out, val, len);
            out[len] = '\0';
            return;
        }
    }
    /* No exec label: the helper inherits the daemon's label. */
    snprintf(out, sz, "inherited");
}

static void init_smack_diag(void)
{
    read_label("/proc/self/attr/current", g_smack, sizeof(g_smack), "unknown");

    char path[256];
    path[0] = '\0';
    const char *slash = strrchr(g_status_path, '/');
    if (slash)
        snprintf(path, sizeof(path), "%.*s/smack_expected",
                 (int)(slash - g_status_path), g_status_path);
    if (path[0])
        read_label(path, g_smack_expected, sizeof(g_smack_expected), "");
    g_smack_ok = (g_smack_expected[0] == '\0' ||
                  strcmp(g_smack, g_smack_expected) == 0);

    helper_label(g_micom_bin, g_smack_send, sizeof(g_smack_send));
    helper_label(g_dbus_monitor, g_smack_monitor, sizeof(g_smack_monitor));
    const char *mslash = strrchr(g_micom_bin, '/');
    snprintf(g_micom_name, sizeof(g_micom_name), "%s",
             mslash ? mslash + 1 : g_micom_bin);

    fprintf(stderr,
            "battery_daemon: smack=%s expected=%s ok=%s "
            "helper_send=%s helper_monitor=%s\n",
            g_smack,
            g_smack_expected[0] ? g_smack_expected : "(none)",
            g_smack_ok ? "true" : "false",
            g_smack_send, g_smack_monitor);
    fflush(stderr);
}

static void on_signal(int sig)
{
    (void)sig;
    g_stop = 1;
}

static void set_message(const char *m)
{
    snprintf(g_message, sizeof(g_message), "%s", m);
}

/* ---------------- CAN ---------------- */

static int can_open(const char *iface, bool filtered)
{
    int fd = socket(PF_CAN, SOCK_RAW, CAN_RAW);
    if (fd < 0) {
        perror("socket(PF_CAN)");
        return -1;
    }
    fcntl(fd, F_SETFD, FD_CLOEXEC);
    fcntl(fd, F_SETFD, FD_CLOEXEC);

    struct ifreq ifr;
    memset(&ifr, 0, sizeof(ifr));
    snprintf(ifr.ifr_name, sizeof(ifr.ifr_name), "%s", iface);
    if (ioctl(fd, SIOCGIFINDEX, &ifr) < 0) {
        perror("ioctl(SIOCGIFINDEX)");
        close(fd);
        return -1;
    }

    struct sockaddr_can addr;
    memset(&addr, 0, sizeof(addr));
    addr.can_family = AF_CAN;
    addr.can_ifindex = ifr.ifr_ifindex;
    if (bind(fd, (struct sockaddr *)&addr, sizeof(addr)) < 0) {
        perror("bind(AF_CAN)");
        close(fd);
        return -1;
    }

    struct can_filter filter[10];
    filter[0].can_id = ID_BATT_COND; filter[0].can_mask = CAN_SFF_MASK;
    filter[1].can_id = ID_SOC;       filter[1].can_mask = CAN_SFF_MASK;
    filter[2].can_id = ID_PRECOND;   filter[2].can_mask = CAN_SFF_MASK;
    filter[3].can_id = ID_POWER;     filter[3].can_mask = CAN_SFF_MASK;
    filter[4].can_id = ID_UTIL;      filter[4].can_mask = CAN_SFF_MASK;
    filter[5].can_id = ID_CLUSTER;   filter[5].can_mask = CAN_SFF_MASK;
    filter[6].can_id = ID_GEAR;      filter[6].can_mask = CAN_SFF_MASK;
    filter[7].can_id = ID_CHARGE;    filter[7].can_mask = CAN_SFF_MASK;
    filter[8].can_id = ID_CHARGEDOOR;filter[8].can_mask = CAN_SFF_MASK;
    filter[9].can_id = ID_CHARGE_POWER; filter[9].can_mask = CAN_SFF_MASK;
    if (filtered &&
        setsockopt(fd, SOL_CAN_RAW, CAN_RAW_FILTER, filter, sizeof(filter)) < 0) {
        perror("setsockopt(CAN_RAW_FILTER)");
        close(fd);
        return -1;
    }

    /* Non-blocking so the poll loop can drain frames and still serve HTTP. */
    int flags = fcntl(fd, F_GETFL, 0);
    if (flags >= 0) fcntl(fd, F_SETFL, flags | O_NONBLOCK);

    return fd;
}

/* Send an 8-byte M-CAN frame through the factory micom service.  The micom
 * array is [CAN ID hi, CAN ID lo, DLC, data0..data7].  Returns the child pid
 * (>= 0) so callers that need the exit status can track it. */
static int send_micom_frame(uint16_t can_id, const uint8_t data[8])
{
    char arg[200];
    int n = snprintf(arg, sizeof(arg),
                     "array:byte:0x%02x,0x%02x,0x08,0x%02x,0x%02x,0x%02x,"
                     "0x%02x,0x%02x,0x%02x,0x%02x,0x%02x",
                     (can_id >> 8) & 0xFF, can_id & 0xFF,
                     data[0], data[1], data[2], data[3],
                     data[4], data[5], data[6], data[7]);
    if (n < 0 || (size_t)n >= sizeof(arg)) return -1;

    snprintf(g_last_tx, sizeof(g_last_tx),
             "%03X %02X %02X %02X %02X %02X %02X %02X %02X",
             can_id, data[0], data[1], data[2], data[3],
             data[4], data[5], data[6], data[7]);
    snprintf(g_last_send_cmd, sizeof(g_last_send_cmd), "%03X",
             can_id);
    if (can_id != ID_CLUSTER && can_id != ID_CLUSTER_ICON &&
        can_id != ID_NAV) {
        fprintf(stderr, "battery_daemon: tx %s\n", g_last_tx);
        fflush(stderr);
    }

    pid_t pid = fork();
    if (pid < 0) return -1;
    if (pid == 0) {
        execl(g_micom_send, "CANService", arg, (char *)NULL);
        _exit(127);
    }
    return (int)pid;
}

static void send_bmu(uint8_t b3, uint8_t b4)
{
    uint8_t d[8] = {0, 0, 0, b3, b4, 0, 0, 0};
    if (send_micom_frame(ID_BMU, d) < 0) {
        set_message("micom send failed");
        request_error_dump("micom_send_failed");
    }
}

/* WiCAN cluster countdown display: one 0x4E8 (distance/flag) plus one
 * 0x4CC (icon request, data[0] = 0x02). */
static void send_cluster_display(uint16_t distance_int, uint8_t tenths,
                                 uint8_t unit, uint8_t flag)
{
    uint8_t d[8] = {0, 0, 0, 0, 0, 0, 0, 0};
    d[0] = (uint8_t)(((tenths & 0x0F) << 4) | (unit & 0x0F));
    d[4] = (uint8_t)(distance_int & 0xFF);
    d[5] = (uint8_t)((distance_int >> 8) & 0xFF);
    d[6] = (uint8_t)(flag & 0x0F);
    memcpy(g_display_last, d, 8);
    send_micom_frame(ID_CLUSTER, d);

    uint8_t c[8] = {0x02, 0, 0, 0, 0, 0, 0, 0};
    send_micom_frame(ID_CLUSTER_ICON, c);
}

/* The WiCAN firmware rewrites the head unit's 0x4ED nav frame to
 * 00 00 00 00 00 10 A0 00 while preconditioning is requested.  The head
 * unit's own frame says "no nav preconditioning"; without this override the
 * BMS ignores the 0x0C7 start burst even when the car is READY and cold. */
static void send_nav_override(void)
{
    uint8_t d[8] = {0, 0, 0, 0, 0, 0x10, 0xA0, 0x00};
    send_micom_frame(ID_NAV, d);
}

/* Ask the micom to replay its cached copy of an M-CAN frame.  The reply is
 * pushed onto can0, so the normal RX path updates the state.  This is what
 * makes 0x2AD/0x25D/0x326/0x036 visible on a car where they are not
 * broadcast periodically on the virtual interface. */
static void request_cached_frame(uint16_t can_id)
{
    if (!g_micom_bin[0] || access(g_micom_bin, X_OK) != 0)
        return;

    char arg[96];
    int n = snprintf(arg, sizeof(arg),
                     "array:byte:0x%02x,0x%02x,0x08,0,0,0,0,0,0,0,0",
                     (can_id >> 8) & 0xFF, can_id & 0xFF);
    if (n < 0 || (size_t)n >= sizeof(arg))
        return;

    pid_t pid = fork();
    if (pid < 0)
        return;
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
    g_cache_pid = pid;
}

/* ---------------- charge door ---------------- */

static bool door_state_fresh(void)
{
    int64_t now = now_ms();
    if (g_door_known && now - g_door_ms <= DOOR_SIGNAL_STALE_MS) return true;
    if (g_door_assumed && now - g_door_assumed_ms <= 300000) return true;
    return false;
}

static const char *door_source(void)
{
    int64_t now = now_ms();
    if (g_door_known && now - g_door_ms <= DOOR_SIGNAL_STALE_MS) return "can";
    if (g_door_assumed && now - g_door_assumed_ms <= 300000) return "command";
    return "unknown";
}

static const char *door_state_name(void)
{
    if (!door_state_fresh()) return "unknown";
    if (g_door_state == DOOR_STATE_OPEN) return "open";
    if (g_door_state == DOOR_STATE_CLOSED) return "closed";
    return "unknown";
}

static const char *door_block_reason(void)
{
    int64_t now = now_ms();
    /* The gear/Park signal (0x036) is not reliable on this car yet, so it
     * does not gate the charge door.  The cable state (0x326) is invisible
     * on some cars, so an UNKNOWN cable is advisory only and does not block
     * the door.  A cable that is actually observed connected still vetoes. */
    bool cable_fresh = g_cable_known && now - g_cable_ms <= DOOR_SIGNAL_STALE_MS;
    if (cable_fresh && g_cable)
        return "cable_plugged";
    return "";
}

/* Remember every charge-door send child so its exit status can be matched
 * to the exact CAN ID, even when an arm/fallback frame follows it. */
static void remember_door_pid(pid_t pid, uint16_t can_id)
{
    if (pid < 0) return;
    if (g_door_pid_n >= DOOR_PID_SLOTS) {
        memmove(&g_door_pids[0], &g_door_pids[1],
                sizeof(g_door_pids[0]) * (DOOR_PID_SLOTS - 1));
        memmove(&g_door_pid_cmd[0], &g_door_pid_cmd[1],
                sizeof(g_door_pid_cmd[0]) * (DOOR_PID_SLOTS - 1));
        g_door_pid_n = DOOR_PID_SLOTS - 1;
    }
    g_door_pids[g_door_pid_n] = pid;
    g_door_pid_cmd[g_door_pid_n] = can_id;
    g_door_pid_n++;
}

static bool take_door_pid(pid_t pid, uint16_t *can_id)
{
    for (int i = 0; i < g_door_pid_n; i++) {
        if (g_door_pids[i] != pid) continue;
        if (can_id) *can_id = g_door_pid_cmd[i];
        memmove(&g_door_pids[i], &g_door_pids[i + 1],
                sizeof(g_door_pids[0]) * (g_door_pid_n - i - 1));
        memmove(&g_door_pid_cmd[i], &g_door_pid_cmd[i + 1],
                sizeof(g_door_pid_cmd[0]) * (g_door_pid_n - i - 1));
        g_door_pid_n--;
        return true;
    }
    return false;
}

/* The factory TmsRemoteApp sends both door directions through the micom
 * D-Bus service with the same 0x4A2 arm frame followed by a command frame
 * (decompiled from the 260128 TmsRemoteApp, EVRemoteChargeDoorOpen/Close):
 *   arm:   04 A2 08 FF FF FF FF FF FF FF FF
 *   open:  04 A2 08 FF FF FF DF FF FF FF FF
 *   close: 04 A2 08 FF FF FF EF FF FF FF FF
 * 0x4C5 is NOT a door command; that ID belongs to the target-SoC setting
 * path.  Returns the pid of the command frame. */
static int send_chargedoor_frame(int target)
{
    uint8_t ff[8] = {0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF};
    int pid = send_micom_frame(DOOR_ID_OPEN, ff);
    remember_door_pid(pid, DOOR_ID_OPEN);
    /* Give the micom a moment to process the arm frame before the command;
     * the two dbus-send children previously raced. */
    usleep(120000);
    uint8_t cmd[8] = {0xFF, 0xFF, 0xFF,
                      target == DOOR_STATE_CLOSED ? 0xEF : 0xDF,
                      0xFF, 0xFF, 0xFF, 0xFF};
    int pid2 = send_micom_frame(DOOR_ID_OPEN, cmd);
    remember_door_pid(pid2, DOOR_ID_OPEN);
    return pid2;
}

static void reap_children(void)
{
    int status;
    pid_t p;
    while ((p = waitpid(-1, &status, WNOHANG)) > 0) {
        int st = WIFEXITED(status) ? WEXITSTATUS(status) : -1;
        if (take_ignored_pid(p)) {
            /* A cache probe or monitor killed on purpose. */
            continue;
        }
        if (p == g_dump_pid) {
            g_dump_pid = -1;
            dump_child_reaped(st);
            continue;
        }
        if (p == g_stats_export_pid) {
            g_stats_export_pid = -1;
            stats_export_child_reaped(st);
            continue;
        }
        if (p == g_mon_pid) {
            /* The session-bus monitor died: forget the pid so shutdown never
             * kills a recycled one, and never treat its exit as a command
             * result. */
            g_mon_pid = -1;
            continue;
        }
        if (p == g_cache_pid) {
            /* Cached-state probes are read-only and must not affect the
             * micom send-health counters. */
            g_cache_pid = -1;
            continue;
        }
        uint16_t door_cmd = 0;
        if (take_door_pid(p, &door_cmd)) {
            if (p == g_door_send_pid) {
                g_door_dbus_status = st;
                g_door_send_pid = -1;
            }
            g_last_send_status = st;
            if (st == 0) {
                g_send_oks++;
                fprintf(stderr, "battery_daemon: door tx %03X ok\n",
                        door_cmd);
            } else {
                g_send_fails++;
                fprintf(stderr,
                        "battery_daemon: door tx %03X failed: exit %d\n",
                        door_cmd, st);
            }
            fflush(stderr);
            continue;
        }
        if (p == g_door_send_pid) {
            g_door_dbus_status = st;
            g_door_send_pid = -1;
            if (st == 0) g_send_oks++;
            else g_send_fails++;
            g_last_send_status = st;
            continue;
        }
        /* Other children (burst/cluster-display sends): fire-and-forget,
         * but count failures so the UI can tell a failed dbus-send from a
         * frame that actually went out. */
        g_last_send_status = st;
        if (st == 0) {
            g_send_oks++;
        } else {
            g_send_fails++;
            fprintf(stderr, "battery_daemon: send failed (%s): exit %d\n",
                    g_last_send_cmd, st);
            fflush(stderr);
            request_error_dump("micom_send_failed");
        }
    }
}

static void monitor_cleanup(void)
{
    if (g_mon_fd >= 0) { close(g_mon_fd); g_mon_fd = -1; }
    if (g_mon_pid > 0) {
        ignore_child_pid(g_mon_pid);
        kill(g_mon_pid, SIGTERM);
        g_mon_pid = -1;
    }
    g_home_monitor = false;
}

static void monitor_start(void)
{
    FILE *f = fopen(g_session_bus_file, "r");
    if (!f) return;
    char addr[256] = "";
    if (!fgets(addr, sizeof(addr), f)) { fclose(f); return; }
    fclose(f);

    char *p = addr;
    while (*p == ' ' || *p == '\t') p++;
    size_t len = strlen(p);
    while (len > 0 && (p[len-1] == '\n' || p[len-1] == '\r' ||
                       p[len-1] == ' ' || p[len-1] == '\t'))
        p[--len] = '\0';
    if (len == 0) return;

    /* A stale guid in the address file would make libdbus refuse the
     * connection after a bus restart; the path alone identifies the bus. */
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
              "type='signal',interface='com.lge.avn.appmanager.info',"
              "member='custom_key_value'",
              "type='method_call',interface='com.lge.hkmc.avn.appfunc.appInterface',"
              "member='NotifyRequestHomeScreen'",
              (char *)NULL);
        _exit(127);
    }
    close(fds[1]);
    int fl = fcntl(fds[0], F_GETFL, 0);
    if (fl >= 0) fcntl(fds[0], F_SETFL, fl | O_NONBLOCK);
    g_mon_fd = fds[0];
    g_mon_pid = pid;
    g_home_monitor = true;
    g_mon_line_len = 0;
    g_mon_member[0] = '\0';
    fprintf(stderr, "battery_daemon: session-bus monitor on %s\n", p);
    fflush(stderr);
}

/* dbus-monitor prints one header line per message ("... member=X") followed
 * by argument lines ("   int32 7").  Remember the member of the header and
 * pick up the argument on the next line. */
static void monitor_line(const char *line)
{
    if (strstr(line, "member=custom_key_value")) {
        snprintf(g_mon_member, sizeof(g_mon_member), "custom_key_value");
        return;
    }
    if (strstr(line, "member=NotifyRequestHomeScreen")) {
        g_home_seq++;
        snprintf(g_home_source, sizeof(g_home_source), "home");
        g_mon_member[0] = '\0';
        return;
    }
    if (g_mon_member[0]) {
        int v;
        if (sscanf(line, " int32 %d", &v) == 1) {
            g_last_app_key = v;
            g_home_seq++;
            snprintf(g_home_source, sizeof(g_home_source), "star");
        }
        g_mon_member[0] = '\0';
    }
}

static void monitor_tick(void)
{
    if (g_mon_fd < 0) {
        int64_t now = now_ms();
        if (g_session_bus_file[0] && now >= g_mon_retry_ms) {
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
                    if (g_mon_line_len > 0) {
                        g_mon_line[g_mon_line_len] = '\0';
                        monitor_line(g_mon_line);
                        g_mon_line_len = 0;
                    }
                } else if (g_mon_line_len + 1 < sizeof(g_mon_line)) {
                    g_mon_line[g_mon_line_len++] = c;
                }
            }
            continue;
        }
        if (n < 0 && (errno == EAGAIN || errno == EWOULDBLOCK)) return;
        /* EOF or real error: the monitor died (bus shutdown); retry later. */
        close(g_mon_fd);
        g_mon_fd = -1;
        g_home_monitor = false;
        return;
    }
}

static int request_chargedoor(int target)
{
    int64_t now = now_ms();
    const char *why = door_block_reason();
    const char *st = door_state_name();
    bool cable_fresh = g_cable_known && now - g_cable_ms <= DOOR_SIGNAL_STALE_MS;
    fprintf(stderr,
            "battery_daemon: door request target=%s state=%s busy=%d "
            "cable=%s block='%s'\n",
            target == DOOR_STATE_CLOSED ? "close" : "open",
            st, g_door_busy,
            cable_fresh ? (g_cable ? "yes" : "no") : "unknown",
            why);
    fflush(stderr);

    if (why[0]) {
        snprintf(g_door_msg, sizeof(g_door_msg), "%s", why);
        return -1;
    }
    if (g_door_busy) {
        snprintf(g_door_msg, sizeof(g_door_msg), "busy");
        return -1;
    }

    if (target == DOOR_STATE_OPEN && !strcmp(st, "open")) {
        snprintf(g_door_msg, sizeof(g_door_msg), "open");
        return 0;
    }
    if (target == DOOR_STATE_CLOSED && !strcmp(st, "closed")) {
        snprintf(g_door_msg, sizeof(g_door_msg), "closed");
        return 0;
    }
    if (g_door_last_ms && now - g_door_last_ms < DOOR_CMD_COOLDOWN_MS) {
        snprintf(g_door_msg, sizeof(g_door_msg), "cooldown");
        return -1;
    }

    g_door_target = target;
    g_door_attempts = 1;
    g_door_busy = true;
    g_door_send_pid = -1;
    g_door_dbus_status = -1;
    g_door_deadline_ms = now + DOOR_CMD_TIMEOUT_MS;
    g_door_last_ms = now;
    snprintf(g_door_msg, sizeof(g_door_msg), "%s",
             target == DOOR_STATE_CLOSED ? "closing" : "opening");
    g_door_send_pid = send_chargedoor_frame(target);
    if (g_door_send_pid < 0) {
        g_door_busy = false;
        g_door_attempts = 0;
        g_door_send_pid = -1;
        snprintf(g_door_msg, sizeof(g_door_msg), "send_failed");
        fprintf(stderr, "battery_daemon: door %s send failed (fork)\n",
                target == DOOR_STATE_CLOSED ? "close" : "open");
        fflush(stderr);
        return -1;
    }
    fprintf(stderr, "battery_daemon: door %s frames sent pid=%d\n",
            target == DOOR_STATE_CLOSED ? "close" : "open",
            (int)g_door_send_pid);
    fflush(stderr);
    return 0;
}

static void door_finish(const char *msg, bool ok)
{
    g_door_busy = false;
    snprintf(g_door_msg, sizeof(g_door_msg), "%s", msg);
    fprintf(stderr,
            "battery_daemon: door result=%s ok=%d dbus_status=%d attempts=%d\n",
            msg, ok ? 1 : 0, g_door_dbus_status, g_door_attempts);
    fflush(stderr);
    if (!ok)
        request_error_dump("charge_door_failed");
    if (ok) {
        g_door_state = g_door_target;
        g_door_assumed = true;
        g_door_assumed_ms = now_ms();
    }
}

static void tick_chargedoor(int64_t now)
{
    if (!g_door_busy) return;

    /* Re-check the daemon's veto before every retry, not just the initial
     * request: the cable can be plugged in while a sequence is in flight. */
    const char *why = door_block_reason();
    if (why[0]) {
        g_door_busy = false;
        g_door_attempts = 0;
        snprintf(g_door_msg, sizeof(g_door_msg), "%s", why);
        fprintf(stderr, "battery_daemon: door cancelled: %s\n", why);
        fflush(stderr);
        return;
    }

    bool can_fresh = g_door_known && now - g_door_ms <= DOOR_SIGNAL_STALE_MS;
    if (can_fresh) {
        if (g_door_state == g_door_target) {
            g_door_assumed = false;
            door_finish(g_door_target == DOOR_STATE_OPEN ? "open" : "closed", true);
            return;
        }
    } else if (g_door_dbus_status == 0 && now - g_door_last_ms >= 1200) {
        /* No door-state frame on this bus.  A successful micom send is the
         * best feedback available; remember the commanded state. */
        door_finish(g_door_target == DOOR_STATE_OPEN ? "open" : "closed", true);
        return;
    } else if (g_door_dbus_status > 0 && now - g_door_last_ms >= 600) {
        if (g_door_attempts < DOOR_CMD_ATTEMPTS) {
            g_door_attempts++;
            g_door_dbus_status = -1;
            g_door_send_pid = -1;
            g_door_last_ms = now;
            g_door_send_pid = send_chargedoor_frame(g_door_target);
            if (g_door_send_pid < 0) door_finish("send_failed", false);
            return;
        }
        door_finish("send_failed", false);
        return;
    }

    if (now < g_door_deadline_ms) return;

    if (g_door_attempts < DOOR_CMD_ATTEMPTS) {
        g_door_attempts++;
        g_door_dbus_status = -1;
        g_door_send_pid = -1;
        g_door_last_ms = now;
        g_door_deadline_ms = now + DOOR_CMD_TIMEOUT_MS;
        g_door_send_pid = send_chargedoor_frame(g_door_target);
        if (g_door_send_pid < 0) door_finish("send_failed", false);
        return;
    }

    door_finish("no_response", false);
}

/* ---------------- state helpers ---------------- */

static bool precond_active(void)
{
    return g_state == ST_PREPARING || g_state == ST_ACTIVE;
}

static const char *blocked_reason(void)
{
    /* The BMS / factory setting is the authority for READY, SoC and utility.
     * The one local rule we keep is the WiCAN temperature cutoff: do not
     * start preheating when the minimum battery temperature is at or above
     * 21 C. */
    if (g_state == ST_STOPPING) return "stopping";
    if (g_batt_valid && now_ms() - g_batt_ms <= TEMP_STALE_MS &&
        g_batt_min_c >= TEMP_CUTOFF_C)
        return "temp_high";
    return "";
}

static void enter_idle(const char *msg)
{
    g_state = ST_IDLE;
    g_burst = BURST_NONE;
    g_retries = 0;
    g_nav_override = false;
    g_mode_wait_ms = 0;
    g_mode_confirmed_ms = 0;
    set_message(msg);
}

static void start_mode_enable(void)
{
    g_burst = BURST_MODE_ENABLE;
    g_burst_tick = 0;
    g_burst_next_ms = now_ms();
    g_attempt_ms = now_ms();
    g_mode_wait_ms = 0;
    g_mode_confirmed_ms = 0;
    g_state = ST_ENABLING;
}

static void start_burst(void)
{
    g_burst = BURST_START;
    g_burst_tick = 0;
    g_burst_next_ms = now_ms();
    g_attempt_ms = now_ms();
    g_mode_wait_ms = 0;
    g_mode_confirmed_ms = 0;
    g_state = ST_STARTING;
}

static void stop_burst(void)
{
    g_burst = BURST_STOP;
    g_burst_tick = 0;
    g_burst_next_ms = now_ms();
    g_attempt_ms = now_ms();
    g_state = ST_STOPPING;
}

static int request_start(void)
{
    if (precond_active() || g_state == ST_STARTING ||
        g_state == ST_ENABLING) {
        return 0;
    }
    if (g_state == ST_STOPPING) {
        set_message("stopping");
        return -1;
    }
    const char *why = blocked_reason();
    if (why[0]) {
        set_message(why);
        return -1;
    }
    g_retries = 0;
    g_timeout_origin = false;
    g_nav_override = true;
    g_nav_next_ms = 0;
    if (g_batt_cond_known && g_batt_cond == 1) {
        /* The latched conditioning mode is off.  The BMS refuses a start
         * burst in that state, so enable the mode first and let
         * tick_state() wait for 0x25D and the settle period. */
        start_mode_enable();
        set_message("enabling conditioning");
    } else {
        start_burst();
        set_message("starting");
    }
    fprintf(stderr, "battery_daemon: start request\n");
    fflush(stderr);
    return 0;
}

static int request_stop(void)
{
    if (g_state == ST_STOPPING) {
        return 0;
    }
    /* Always send the stop burst.  The local 0x2AD state is M-CAN and may be
     * invisible on this bus; the BMS ignores a stop if it is already idle. */
    g_retries = 0;
    g_stop_cleanup = false;
    g_timeout_origin = false;
    g_nav_override = false;
    g_mode_wait_ms = 0;
    g_mode_confirmed_ms = 0;
    stop_burst();
    set_message("stopping");
    fprintf(stderr, "battery_daemon: stop request\n");
    fflush(stderr);
    return 0;
}

static void tick_burst(int64_t now)
{
    if (g_burst == BURST_NONE || now < g_burst_next_ms) return;

    if (g_burst == BURST_MODE_ENABLE) {
        if (g_burst_tick < MODE_ENABLE_PHASE1) send_bmu(0xF0, 0x07);
        else send_bmu(0xE0, 0x07);
    } else if (g_burst == BURST_START) {
        if (g_burst_tick < START_PHASE1) send_bmu(0x40, 0x03);
        else send_bmu(0xE0, 0x07);
    } else {
        if (g_burst_tick < STOP_PHASE1) send_bmu(0x00, 0x00);
        else send_bmu(0xE0, 0x07);
    }

    g_burst_tick++;
    g_burst_next_ms = now + BURST_INTERVAL_MS;
    int ticks = (g_burst == BURST_MODE_ENABLE) ? MODE_ENABLE_TICKS
                                               : BURST_TICKS;
    if (g_burst_tick >= ticks) {
        g_burst = BURST_NONE;
        g_attempt_ms = now;
        if (g_state == ST_ENABLING) {
            g_mode_wait_ms = now;
            set_message("enabling conditioning");
        } else if (g_state == ST_STARTING) {
            /* wait for 0x2AD */
        } else if (g_state == ST_STOPPING) {
            if (g_precond_raw == 0x01) enter_idle("idle");
        }
    }
}

static void tick_state(int64_t now)
{
    /* Follow the BMS if it reports a newer state than we tracked. This also
     * recovers from a local timeout when the car eventually starts heating. */
    if (g_state != ST_IDLE && g_state != ST_STOPPING &&
        g_state != ST_ENABLING) {
        if ((g_precond_raw == 0x15 || g_precond_raw == 0x10) &&
            g_state != ST_ACTIVE) {
            g_state = ST_ACTIVE;
            set_message("active");
        } else if (g_precond_raw == 0x05 &&
                   (g_state == ST_STARTING || g_state == ST_TIMEOUT)) {
            g_state = ST_PREPARING;
            set_message("preparing");
        }
    }

    /* An unconfirmed request followed by an observed idle/off report is a
     * failed start, not an active heater.  Debounce it like ST_ACTIVE: one
     * transient 0x00/0x01 frame must not erase the Stop affordance. */
    if (g_state == ST_TIMEOUT && g_precond_known &&
        (g_precond_raw == 0x00 || g_precond_raw == 0x01)) {
        if (g_timeout_idle_ms == 0) g_timeout_idle_ms = now;
        if (now - g_timeout_idle_ms > VEHICLE_IDLE_DEBOUNCE_MS) {
            /* A late BMS start after this idle must still be followed. */
            g_timeout_origin = true;
            enter_idle("idle");
        }
    } else {
        g_timeout_idle_ms = 0;
    }

    /* A timeout-origin idle keeps watching the BMS: the heater can engage
     * after the unconfirmed window.  Normal idle does not. */
    if (g_state == ST_IDLE && g_timeout_origin) {
        if (g_precond_raw == 0x15 || g_precond_raw == 0x10) {
            g_timeout_origin = false;
            g_state = ST_ACTIVE;
            set_message("active");
        } else if (g_precond_raw == 0x05) {
            g_timeout_origin = false;
            g_state = ST_PREPARING;
            set_message("preparing");
        }
    }

    if (g_state == ST_ENABLING) {
        if (g_burst == BURST_NONE) {
            if (g_batt_cond_known && g_batt_cond == 2) {
                if (g_mode_confirmed_ms == 0)
                    g_mode_confirmed_ms = now;
                if (now - g_mode_confirmed_ms >= MODE_SETTLE_MS) {
                    start_burst();
                    set_message("starting");
                }
            } else if (now - g_mode_wait_ms >= MODE_CONFIRM_TIMEOUT_MS) {
                /* The car did not report the mode (or ignored the enable).
                 * Fall back to the start burst exactly like WiCAN. */
                start_burst();
                set_message("starting");
            }
        }
    } else if (g_state == ST_STARTING) {
        if (!g_precond_known) {
            /* WiCAN: without status frames there is nothing to confirm.
             * Do NOT assume the heater started: report an unconfirmed
             * request so the UI never claims heating without evidence. */
            if (g_burst == BURST_NONE &&
                now - g_attempt_ms > g_started_timeout_ms) {
                g_state = ST_TIMEOUT;
                set_message("requested_unconfirmed");
            }
        } else if (g_precond_raw == 0x05) {
            g_state = ST_PREPARING;
            set_message("preparing");
        } else if (g_precond_raw == 0x10) {
            g_state = ST_ACTIVE;
            set_message("active");
        } else if (g_precond_raw == 0x15) {
            g_state = ST_ACTIVE;
            set_message("active");
        } else if (g_burst == BURST_NONE &&
                   now - g_attempt_ms > g_start_retry_ms) {
            if (g_retries < MAX_RETRIES) {
                g_retries++;
                start_burst();
                set_message("retrying");
            } else {
                /* WiCAN: retries exhausted in once mode -> send one stop
                 * request without retrying it, then go idle. */
                g_retries = MAX_RETRIES;
                g_stop_cleanup = true;
                stop_burst();
                set_message("stopping");
            }
        }
    } else if (g_state == ST_PREPARING) {
        if (g_precond_raw == 0x15 || g_precond_raw == 0x10) {
            g_state = ST_ACTIVE;
            set_message("active");
        } else if (now - g_attempt_ms > g_started_timeout_ms) {
            if (g_retries < MAX_RETRIES) {
                g_retries++;
                start_burst();
                set_message("retrying");
            } else {
                g_retries = MAX_RETRIES;
                g_stop_cleanup = true;
                stop_burst();
                set_message("stopping");
            }
        }
    } else if (g_state == ST_ACTIVE) {
        if (g_precond_known &&
            (g_precond_raw == 0x00 || g_precond_raw == 0x01)) {
            if (g_last_idle_ms == 0) g_last_idle_ms = now;
            if (now - g_last_idle_ms > VEHICLE_IDLE_DEBOUNCE_MS) {
                enter_idle("stopped_by_vehicle");
            }
        } else {
            g_last_idle_ms = 0;
        }
    } else if (g_state == ST_STOPPING) {
        /* 0x01 is the documented idle status; 0x00 is this car's "off".
         * Either way the stop has taken effect.  Without any BMS state on
         * this bus the completed burst itself is the confirmation.  A
         * cleanup stop (start retries exhausted) never retries. */
        if (g_burst == BURST_NONE &&
            (g_stop_cleanup || !g_precond_known ||
             g_precond_raw == 0x00 || g_precond_raw == 0x01)) {
            bool cleanup = g_stop_cleanup;
            g_stop_cleanup = false;
            enter_idle((g_precond_known && !cleanup) ? "idle" : "stopped");
            if (cleanup)
                request_error_dump("preheat_start_failed");
        } else if (g_burst == BURST_NONE && now - g_attempt_ms > g_stop_retry_ms) {
            if (g_retries < MAX_RETRIES) {
                g_retries++;
                stop_burst();
                set_message("stopping");
            } else {
                enter_idle("stop_failed");
                request_error_dump("preheat_stop_failed");
            }
        }
    }

    /* The cluster display follows the state machine; nothing else to do. */
}

static void tick_display(int64_t now)
{
    if (now < g_display_next_ms) return;
    g_display_next_ms = now + DISPLAY_INTERVAL_MS;

    /* If the head unit streams its own 0x4E8 (route display), back off. */
    if (g_factory_nav && now - g_factory_nav_ms < 3000) return;

    if (g_dash_override &&
        (g_state == ST_STARTING || g_state == ST_PREPARING)) {
        /* Start-phase countdown: seconds remaining of the started timeout,
         * retry count in the tenths digit (WiCAN starting_display_fwd). */
        int64_t elapsed = now - g_attempt_ms;
        uint32_t remain = elapsed >= g_started_timeout_ms
                          ? 0
                          : (uint32_t)((g_started_timeout_ms - elapsed) / 1000);
        uint8_t unit, flag;
        if (g_precond_known) {
            unit = (g_retries == 0) ? DIST_UNIT_YD : DIST_UNIT_KM;
            flag = (g_precond_raw == 0x05) ? FLAG_DESTINATION : FLAG_BLUE_1;
        } else {
            unit = DIST_UNIT_M;
            flag = FLAG_BLUE_4;
        }
        send_cluster_display((uint16_t)remain, (uint8_t)(g_retries % 10),
                             unit, flag);
    } else if (g_dash_override && g_state == ST_STOPPING && g_precond_known &&
               g_retries < MAX_RETRIES) {
        /* Stop-phase retry countdown (WiCAN stopping_display_fwd). */
        int64_t elapsed = now - g_attempt_ms;
        uint32_t remain = elapsed >= g_stop_retry_ms
                          ? 0
                          : (uint32_t)((g_stop_retry_ms - elapsed) / 1000);
        send_cluster_display((uint16_t)remain, (uint8_t)(g_retries % 10),
                             (g_retries == 0) ? DIST_UNIT_FT : DIST_UNIT_MI,
                             FLAG_NONE);
    } else if (g_dash_override && g_state == ST_IDLE) {
        /* Manual standalone countdown test, idle only.  It must not paint
         * over the head unit's destination display while heating is active. */
        uint8_t unit = g_precond_known ? DIST_UNIT_YD : DIST_UNIT_M;
        uint8_t flag = g_precond_known ? FLAG_BLUE_1 : FLAG_BLUE_4;
        send_cluster_display((uint16_t)(g_started_timeout_ms / 1000), 0,
                             unit, flag);
    }
}

static void tick_nav_override(int64_t now)
{
    if (!g_nav_override || now < g_nav_next_ms) return;
    g_nav_next_ms = now + NAV_INTERVAL_MS;
    send_nav_override();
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
            ignore_child_pid(g_cache_pid);
            kill(g_cache_pid, SIGTERM);
            g_cache_pid = -1;
        }
        return;
    }
    request_cached_frame(ids[g_cache_idx++ % (sizeof(ids) / sizeof(ids[0]))]);
    g_cache_started_ms = now;
}

/* ---------------- RX ---------------- */

static void handle_frame(const struct can_frame *f)
{
    int64_t now = now_ms();
    switch (f->can_id & CAN_SFF_MASK) {
    case ID_SOC: {
        int soc_raw = f->data[7];
        g_soc_raw = soc_raw;
        g_soc_valid = soc_raw <= 200;    /* 0..100 % in half-percent units */
        g_soc_ms = now;
        memcpy(g_soc_frame, f->data, 8);
        g_soc_frame_valid = true;
        /* The factory CANService decodes the min cell temperature from
         * 0x2FC byte 2 (Gen3High) or byte 4 (Gen2).  Battery defaults to
         * byte 2 and can be switched with --temp-byte 4.  A single frame
         * reporting 0 is held at the last non-zero value for a while; the
         * car's battery temperature cannot change instantly. */
        g_temp_b2 = f->data[2];
        g_temp_b4 = f->data[4];
        int raw = (int)(int8_t)((g_temp_byte == 4) ? g_temp_b4 : g_temp_b2);
        if (raw < -40 || raw > 60) {
            g_batt_valid = false;
            g_temp_source = (g_temp_byte == 4) ? "0x2FC b4(out)" : "0x2FC b2(out)";
            break;
        }
        int chosen = raw;
        const char *source = (g_temp_byte == 4) ? "0x2FC b4" : "0x2FC b2";
        if (raw == 0 && g_temp_hold_valid &&
            now - g_temp_hold_ms <= g_temp_hold_opt_ms) {
            chosen = g_temp_hold;
            source = (g_temp_byte == 4) ? "0x2FC b4(held)" : "0x2FC b2(held)";
        }
        if (raw != 0) {
            g_temp_hold = raw;
            g_temp_hold_valid = true;
            g_temp_hold_ms = now;
        }
        g_batt_min_c = chosen;
        g_batt_valid = true;
        g_batt_ms = now;
        g_temp_source = source;
        break;
    }
    case ID_PRECOND: {
        int raw = f->data[1] & 0x1F;
        if (!g_precond_known || raw != g_precond_raw) {
            fprintf(stderr, "battery_daemon: bms 0x%02X\n", raw);
            fflush(stderr);
        }
        g_precond_raw = raw;
        g_precond_known = true;
        g_last_rx_precond_ms = now;
        break;
    }
    case ID_POWER:
        g_ready = ((f->data[0] & 0x0F) == 0x04);
        break;
    case ID_UTIL:
        /* Heuristic: byte 4 is 0x01 normally and 0x06 in utility mode. */
        g_utility = (f->data[4] == 0x06);
        break;
    case ID_CHARGE_POWER:
        /* 0x30E byte 6 is the reported DC charge power in kW on this
         * platform (WiCAN profile decode).  The stats socket reads it from
         * can1; the cached-frame fallback can also replay it on can0.
         * 0xFF is an unavailable marker, not 255 kW. */
        if (f->data[6] <= 250) {
            g_charge_kw = (double)f->data[6];
            g_charge_kw_valid = true;
            g_charge_kw_ms = now;
        }
        break;
    case ID_BATT_COND: {
        /* BMS_04 (0x25D): EV_BatteryConditioning = (data[5] >> 6) & 3,
         * per the factory TmsRemoteApp decode.  This is the real
         * "battery heater active" source (distinct from 0x2AD). */
        int bc = (f->data[5] >> 6) & 0x03;
        if (!g_batt_cond_known || bc != g_batt_cond) {
            fprintf(stderr, "battery_daemon: batt_cond %d\n", bc);
            fflush(stderr);
        }
        g_batt_cond = bc;
        g_batt_cond_known = true;
        g_batt_cond_ms = now;
        break;
    }
    case ID_GEAR:
        /* VCU_GearPosSta.  The two factory binaries disagree on the byte:
         * AppHomeScreen uses data[3]&3, TmsRemoteApp data[4]&0xF.  Keep the
         * raw frame and both decodes so one car run settles it. */
        memcpy(g_gear_frame, f->data, 8);
        g_gear_frame_valid = true;
        g_gear = f->data[4] & 0x0F;
        g_park = (g_gear == 0);
        g_park_known = true;
        g_gear_ms = now;
        break;
    case ID_CHARGE:
        /* CHRG_StndChrgSta: (byte3 >> 2) & 3 is non-zero with a cable
         * connected; CHRG_ChrgSta: byte4 & 3 is non-zero while charging. */
        g_charging = ((f->data[4] & 0x03) != 0);
        g_cable = (((f->data[3] >> 2) & 0x03) != 0) || g_charging;
        g_cable_known = true;
        g_cable_ms = now;
        break;
    case ID_CHARGEDOOR:
        /* CDM_HS_OpnClsState: (byte4 >> 1) & 3, 1 = open, 2 = closed. */
        g_door_state = (f->data[4] >> 1) & 0x03;
        g_door_warn = (f->data[4] >> 4) & 0x03;
        g_door_opt = (f->data[4] >> 6) & 0x03;
        g_door_known = true;
        g_door_ms = now;
        g_door_assumed = false;
        break;
    case ID_CLUSTER: {
        /* A factory 0x4E8 that differs from our last display payload means
         * the head unit is streaming its own cluster data; back off. */
        if (memcmp(f->data, g_display_last, 8) != 0) {
            g_factory_nav = true;
            g_factory_nav_ms = now;
        }
        break;
    }
    default:
        break;
    }
}

/* ---------------- HTTP ---------------- */

static void json_escape(char *dst, size_t dstsz, const char *src)
{
    size_t j = 0;
    for (size_t i = 0; src[i] && j + 2 < dstsz; i++) {
        char c = src[i];
        if (c == '"' || c == '\\') {
            dst[j++] = '\\';
            dst[j++] = c;
        } else if ((unsigned char)c < 0x20) {
            dst[j++] = ' ';
        } else {
            dst[j++] = c;
        }
    }
    dst[j] = '\0';
}

static const char *state_name(void)
{
    switch (g_state) {
    case ST_ENABLING: return "starting";
    case ST_STARTING: return "starting";
    case ST_PREPARING: return "preparing";
    case ST_ACTIVE: return "active";
    case ST_STOPPING: return "stopping";
    case ST_TIMEOUT: return "timeout";
    default: return "idle";
    }
}

static bool charging_effective_at(int64_t now)
{
    bool cable_fresh = g_cable_known &&
                       now - g_cable_ms <= DOOR_SIGNAL_STALE_MS;
    bool charging_fresh = cable_fresh && g_charging;
    bool charge_fresh = g_charge_kw_valid && g_charge_kw_ms > 0 &&
                        now - g_charge_kw_ms <= 10000;
    bool power_charging = charge_fresh && g_charge_kw >= 5.0 &&
                          (!cable_fresh || charging_fresh);
    return charging_fresh || power_charging;
}

static size_t build_status(char *buf, size_t sz)
{
    char msg[200];
    char dmsg[96];
    json_escape(msg, sizeof(msg), g_message);
    json_escape(dmsg, sizeof(dmsg), g_door_msg);
    int eta = 0;
    if (g_state == ST_PREPARING || g_state == ST_ACTIVE) {
        int64_t elapsed = now_ms() - g_attempt_ms;
        if (elapsed < STARTED_TIMEOUT_MS) eta = (int)((STARTED_TIMEOUT_MS - elapsed) / 1000);
    }
    int blocked = blocked_reason()[0] ? 1 : 0;
    bool precond_confirmed = g_precond_known &&
                             (g_precond_raw == 0x05 || g_precond_raw == 0x10 ||
                              g_precond_raw == 0x15);
    const char *door_reason = door_block_reason();
    bool park_fresh = g_park_known && now_ms() - g_gear_ms <= DOOR_SIGNAL_STALE_MS;
    bool cable_fresh = g_cable_known && now_ms() - g_cable_ms <= DOOR_SIGNAL_STALE_MS;
    bool charging_effective = charging_effective_at(now_ms());
    bool batt_fresh = g_batt_valid && now_ms() - g_batt_ms <= TEMP_STALE_MS;
    bool soc_fresh = g_soc_valid && now_ms() - g_soc_ms <= TEMP_STALE_MS;
    bool door_fresh = door_state_fresh();
    int door_state = door_fresh ? g_door_state : DOOR_STATE_UNKNOWN;
    char raw[32] = "";
    char gear_raw[32] = "";
    char sm[64], se[64], ss[64], smon[64];
    char ds[16], dm[192], dd[512];
    char sxs[16], sxm[192], sxd[512];
    char mn[64], mp[512];
    char sj[1024];
    json_escape(sm, sizeof(sm), g_smack);
    json_escape(se, sizeof(se), g_smack_expected);
    json_escape(ss, sizeof(ss), g_smack_send);
    json_escape(smon, sizeof(smon), g_smack_monitor);
    json_escape(ds, sizeof(ds), g_dump_state);
    json_escape(dm, sizeof(dm), g_dump_message);
    json_escape(dd, sizeof(dd), g_dump_dir);
    json_escape(sxs, sizeof(sxs), g_stats_export_state);
    json_escape(sxm, sizeof(sxm), g_stats_export_message);
    json_escape(sxd, sizeof(sxd), g_stats_export_dir);
    json_escape(mn, sizeof(mn), g_micom_name);
    json_escape(mp, sizeof(mp), g_micom_send);
    if (g_soc_frame_valid) {
        snprintf(raw, sizeof(raw), "%02X %02X %02X %02X %02X %02X %02X %02X",
                 g_soc_frame[0], g_soc_frame[1], g_soc_frame[2], g_soc_frame[3],
                 g_soc_frame[4], g_soc_frame[5], g_soc_frame[6], g_soc_frame[7]);
    }
    if (g_gear_frame_valid) {
        snprintf(gear_raw, sizeof(gear_raw), "%02X %02X %02X %02X %02X %02X %02X %02X",
                 g_gear_frame[0], g_gear_frame[1], g_gear_frame[2], g_gear_frame[3],
                 g_gear_frame[4], g_gear_frame[5], g_gear_frame[6], g_gear_frame[7]);
    }
    stats_status_json(sj, sizeof(sj));
    return (size_t)snprintf(
        buf, sz,
        "{\"ok\":true,\"state\":\"%s\",\"precond_raw\":%d,"
        "\"precond_confirmed\":%s,"
        "\"batt_min_c\":%d,\"batt_valid\":%s,"
        "\"batt_raw\":\"%s\","
        "\"temp_source\":\"%s\","
        "\"batt_b2\":%d,\"batt_b4\":%d,\"batt_age_ms\":%lld,"
        "\"precond_age_ms\":%lld,\"batt_cond_age_ms\":%lld,"
        "\"cable_age_ms\":%lld,\"gear_age_ms\":%lld,"
        "\"temp_byte\":%d,"
        "\"soc_pct\":%.1f,\"soc_valid\":%s,"
        "\"ready\":%s,\"utility\":%s,\"blocked\":%s,\"blocked_reason\":\"%s\","
        "\"dash\":%s,\"factory_nav\":%s,"
        "\"ver\":\"%s\",\"send_ok\":%d,\"send_fail\":%d,"
        "\"last_send\":\"%s:%d\","
        "\"retries\":%d,\"eta_s\":%d,\"message\":\"%s\","
        "\"park\":%s,\"park_known\":%s,\"gear\":%d,"
        "\"cable\":%s,\"cable_known\":%s,\"charging\":%s,"
        "\"door_state\":%d,\"door_state_name\":\"%s\",\"door_known\":%s,"
        "\"door_source\":\"%s\","
        "\"door_warn\":%d,\"door_opt\":%d,\"door_busy\":%s,"
        "\"door_allowed\":%s,\"door_block_reason\":\"%s\","
        "\"door_message\":\"%s\",\"last_tx\":\"%s\","
        "\"batt_cond\":%d,\"batt_cond_known\":%s,"
        "\"gear_raw\":\"%s\",\"gear_b3\":%d,\"gear_b4\":%d,"
        "\"smack\":\"%s\",\"smack_expected\":\"%s\",\"smack_ok\":%s,"
        "\"smack_send\":\"%s\",\"smack_monitor\":\"%s\","
        "\"micom_name\":\"%s\",\"micom_path\":\"%s\","
        "\"dump_state\":\"%s\",\"dump_message\":\"%s\",\"dump_dir\":\"%s\","
        "\"stats_export_state\":\"%s\",\"stats_export_message\":\"%s\","
        "\"stats_export_dir\":\"%s\","
        "\"home_seq\":%d,\"home_source\":\"%s\",\"last_app_key\":%d,"
        "\"home_monitor\":%s,\"stats\":%s}\n",
        state_name(), g_precond_raw,
        precond_confirmed ? "true" : "false",
        g_batt_min_c, batt_fresh ? "true" : "false",
        raw,
        g_temp_source,
        g_temp_b2, g_temp_b4,
        (long long)(g_batt_valid ? now_ms() - g_batt_ms : -1),
        (long long)(g_precond_known ? now_ms() - g_last_rx_precond_ms : -1),
        (long long)(g_batt_cond_known ? now_ms() - g_batt_cond_ms : -1),
        (long long)(g_cable_known ? now_ms() - g_cable_ms : -1),
        (long long)(g_park_known ? now_ms() - g_gear_ms : -1),
        g_temp_byte,
        g_soc_raw / 2.0, soc_fresh ? "true" : "false",
        g_ready ? "true" : "false", g_utility ? "true" : "false",
        blocked ? "true" : "false", blocked_reason(),
        g_dash_override ? "true" : "false",
        g_factory_nav ? "true" : "false",
        BATTERY_DAEMON_VERSION, g_send_oks, g_send_fails,
        g_last_send_cmd, g_last_send_status,
        g_retries, eta, msg,
        (park_fresh && g_park) ? "true" : "false",
        park_fresh ? "true" : "false",
        park_fresh ? g_gear : -1,
        (cable_fresh && g_cable) ? "true" : "false",
        cable_fresh ? "true" : "false",
        charging_effective ? "true" : "false",
        door_state, door_state_name(), door_fresh ? "true" : "false",
        door_source(),
        door_fresh ? g_door_warn : 0, door_fresh ? g_door_opt : 0,
        g_door_busy ? "true" : "false",
        door_reason[0] ? "false" : "true", door_reason, dmsg,
        g_last_tx,
        g_batt_cond, g_batt_cond_known ? "true" : "false",
        gear_raw,
        g_gear_frame_valid ? (int)(g_gear_frame[3] & 0x03) : -1,
        g_gear_frame_valid ? (int)(g_gear_frame[4] & 0x0F) : -1,
        sm, se, g_smack_ok ? "true" : "false", ss, smon,
        mn, mp,
        ds, dm, dd,
        sxs, sxm, sxd,
        g_home_seq, g_home_source, g_last_app_key,
        g_home_monitor ? "true" : "false", sj);
}

static void write_status_file(void)
{
    char buf[8192];
    build_status(buf, sizeof(buf));
    (void)write_atomic_file(g_status_path, buf, strlen(buf), false);
}

/* Stable part of /status used to decide when the on-disk mirror needs an
 * immediate update.  Volatile age fields intentionally do not trigger it. */
static void status_signature(char *out, size_t sz)
{
    int64_t now = now_ms();
    bool park_fresh = g_park_known &&
                      now - g_gear_ms <= DOOR_SIGNAL_STALE_MS;
    bool cable_fresh = g_cable_known &&
                       now - g_cable_ms <= DOOR_SIGNAL_STALE_MS;
    bool batt_fresh = g_batt_valid && now - g_batt_ms <= TEMP_STALE_MS;
    bool soc_fresh = g_soc_valid && now - g_soc_ms <= TEMP_STALE_MS;
    bool door_fresh = door_state_fresh();
    bool charging_effective = charging_effective_at(now);
    char sj[1024];
    stats_status_json(sj, sizeof(sj));
    size_t off = 0;
#define SIG_APPEND(...) do { \
    if (off < sz) { \
        int _n = snprintf(out + off, sz - off, __VA_ARGS__); \
        if (_n > 0) off = ((size_t)_n >= sz - off) ? sz : off + (size_t)_n; \
    } \
} while (0)
    SIG_APPEND("%d|%s|%d|%d|%d|%d|%d|%d|%d|%d|%d|%d|%d|%d|%d|%d|%d|%d|",
               (int)g_state, g_message, g_precond_raw,
               g_precond_known ? 1 : 0, batt_fresh ? 1 : 0, g_batt_min_c,
               soc_fresh ? 1 : 0, g_soc_raw, g_ready ? 1 : 0,
               g_utility ? 1 : 0, g_factory_nav ? 1 : 0,
               g_dash_override ? 1 : 0, park_fresh ? 1 : 0,
               (park_fresh && g_park) ? 1 : 0, park_fresh ? g_gear : -1,
               (cable_fresh && g_cable) ? 1 : 0, cable_fresh ? 1 : 0,
               charging_effective ? 1 : 0);
    SIG_APPEND("%d|%d|%d|%d|%d|%d|%d|%d|%d|%d|%d|%d|",
               door_fresh ? g_door_state : DOOR_STATE_UNKNOWN,
               door_fresh ? 1 : 0, door_fresh ? g_door_warn : 0,
               door_fresh ? g_door_opt : 0, g_door_busy ? 1 : 0,
               g_batt_cond, g_batt_cond_known ? 1 : 0, g_home_seq,
               g_last_app_key, g_dump_pid > 0 ? 1 : 0,
               g_stats_export_pid > 0 ? 1 : 0, g_smack_ok ? 1 : 0);
    SIG_APPEND("|%s|%s|%s|%s|%s|%s|%s|%s|%s",
               g_dump_state, g_stats_export_state, g_door_msg,
               door_block_reason(), blocked_reason(), door_source(),
               g_dump_message, g_stats_export_message, sj);
#undef SIG_APPEND
    out[off < sz ? off : sz - 1] = '\0';
}

/* ---------------- log dump to USB ---------------- */

#define ERROR_DUMP_THROTTLE_MS (10LL * 60 * 1000)
#define LOG_DUMP_KEEP 5
#define LOG_TAIL_BYTES (256L * 1024)

static void status_dir(char *out, size_t n)
{
    const char *slash = strrchr(g_status_path, '/');
    if (!slash) {
        snprintf(out, n, "/rw_data/battery");
        return;
    }
    size_t len = (size_t)(slash - g_status_path);
    if (len >= n) len = n - 1;
    memcpy(out, g_status_path, len);
    out[len] = '\0';
}

#define LOG_MAX_BYTES (1024 * 1024)

/* The systemd unit appends stderr to daemon.log, so the daemon caps its own
 * log.  The truncation must be in place: the unit holds the O_APPEND
 * descriptor and a rename would leave it writing to the unlinked inode.
 * /rw_data is a 1.2 GB partition shared with the navigation data. */
static void log_cap(void)
{
    char sd[512];
    char path[768];
    struct stat st;

    status_dir(sd, sizeof(sd));
    snprintf(path, sizeof(path), "%s/daemon.log", sd);
    if (lstat(path, &st) != 0 || !S_ISREG(st.st_mode) ||
        st.st_size <= LOG_MAX_BYTES)
        return;
    int fd = open(path, O_WRONLY | O_TRUNC | O_CLOEXEC);
    if (fd >= 0) close(fd);
}

static bool write_atomic_file(const char *path, const char *data, size_t len,
                              bool sync)
{
    char tmp[800];
    snprintf(tmp, sizeof(tmp), "%s.tmp", path);
    int fd = open(tmp, O_WRONLY | O_CREAT | O_TRUNC, 0644);
    if (fd < 0) return false;
    size_t off = 0;
    while (off < len) {
        ssize_t n = write(fd, data + off, len - off);
        if (n <= 0) {
            close(fd);
            unlink(tmp);
            return false;
        }
        off += (size_t)n;
    }
    if (sync) (void)fsync(fd);
    close(fd);
    return rename(tmp, path) == 0;
}

static int read_small_file(const char *path, char *out, size_t sz)
{
    if (!out || sz == 0) return -1;
    out[0] = '\0';
    int fd = open(path, O_RDONLY);
    if (fd < 0) return -1;
    ssize_t n = read(fd, out, sz - 1);
    close(fd);
    if (n < 0) return -1;
    out[n] = '\0';
    return (int)n;
}

static int read_tail_file(const char *path, char *out, size_t sz)
{
    if (!out || sz == 0) return -1;
    out[0] = '\0';
    int fd = open(path, O_RDONLY);
    if (fd < 0) return -1;
    off_t end = lseek(fd, 0, SEEK_END);
    if (end < 0) { close(fd); return -1; }
    off_t start = end > (off_t)(sz - 1) ? end - (off_t)(sz - 1) : 0;
    if (lseek(fd, start, SEEK_SET) < 0) { close(fd); return -1; }
    size_t used = 0;
    ssize_t n;
    while ((n = read(fd, out + used, sz - 1 - used)) > 0)
        used += (size_t)n;
    out[used] = '\0';
    close(fd);
    return (int)used;
}

static bool is_media_mount(const char *mp)
{
    return !strncmp(mp, "/media/usb", 10) ||
           !strncmp(mp, "/media/", 7) ||
           !strncmp(mp, "/run/media", 10);
}

static bool is_removable_dev(const char *dev)
{
    return !strncmp(dev, "/dev/sd", 7) ||
           !strncmp(dev, "/dev/mmcblk", 11) ||
           !strncmp(dev, "/dev/sr", 7);
}

/* Find the mounted USB stick via /proc/mounts.  No fstype whitelist: the
 * car's exFAT is Tuxera texfat and FUSE mounts show up as fuseblk.  Prefer
 * removable block devices; BATTERY_USB_ROOT and BATTERY_MOUNTS_FILE are the
 * test hooks. */
static bool find_usb_dir(char *out, size_t n)
{
    if (out && n) out[0] = '\0';
    const char *env = getenv("BATTERY_USB_ROOT");
    if (env && *env) {
        snprintf(out, n, "%s", env);
        return true;
    }

    const char *mounts_env = getenv("BATTERY_MOUNTS_FILE");
    const char *mounts = (mounts_env && *mounts_env) ? mounts_env : "/proc/mounts";
    bool test_mounts = mounts_env && *mounts_env;
    char buf[16384];
    if (read_small_file(mounts, buf, sizeof(buf)) <= 0) return false;

    for (int pass = 0; pass < 2; pass++) {
        char copy[16384];
        snprintf(copy, sizeof(copy), "%s", buf);
        char *save = NULL;
        for (char *line = strtok_r(copy, "\n", &save); line;
             line = strtok_r(NULL, "\n", &save)) {
            char dev[256], mp[512];
            if (sscanf(line, "%255s %511s", dev, mp) != 2) continue;
            if (!test_mounts && !is_media_mount(mp)) continue;
            if (pass == 0 && !is_removable_dev(dev)) continue;
            struct stat st;
            if (stat(mp, &st) != 0 || !S_ISDIR(st.st_mode)) continue;
            snprintf(out, n, "%s", mp);
            return true;
        }
    }
    return false;
}

/* Single-quote a value for /bin/sh. */
static void shq(char *dst, size_t n, const char *src)
{
    size_t j = 0;
    if (!n) return;
    if (j + 1 < n) dst[j++] = '\'';
    for (const char *p = src ? src : ""; *p && j + 5 < n; p++) {
        if (*p == '\'') {
            memcpy(dst + j, "'\\''", 4);
            j += 4;
        } else {
            dst[j++] = *p;
        }
    }
    if (j + 1 < n) dst[j++] = '\'';
    dst[j] = '\0';
}

/* Run a command with a hard deadline, capturing its output. */
static int run_capture(char *out, size_t outsz, const char *cmd, int timeout_ms)
{
    if (out && outsz) out[0] = '\0';
    int fds[2];
    if (pipe2(fds, O_CLOEXEC) != 0) return -1;
    pid_t pid = fork();
    if (pid == 0) {
        setpgid(0, 0);
        signal(SIGTERM, SIG_DFL);
        signal(SIGINT, SIG_DFL);
        int nul = open("/dev/null", O_RDONLY);
        if (nul >= 0) { dup2(nul, STDIN_FILENO); close(nul); }
        dup2(fds[1], STDOUT_FILENO);
        close(fds[0]);
        close(fds[1]);
        execl("/bin/sh", "sh", "-c", cmd, (char *)NULL);
        _exit(127);
    }
    close(fds[1]);
    if (pid < 0) { close(fds[0]); return -1; }
    (void)setpgid(pid, pid);
    fcntl(fds[0], F_SETFL, O_NONBLOCK);
    size_t used = 0;
    bool eof = false, reaped = false;
    int st = 0;
    int64_t until = now_ms() + timeout_ms;
    while (!eof || !reaped) {
        char buf[1024];
        ssize_t nr;
        while ((nr = read(fds[0], buf, sizeof(buf))) > 0) {
            if (out && used + 1 < outsz) {
                size_t take = (size_t)nr;
                if (take > outsz - used - 1) take = outsz - used - 1;
                memcpy(out + used, buf, take);
                used += take;
                out[used] = '\0';
            }
        }
        if (nr == 0) eof = true;
        if (!reaped && waitpid(pid, &st, WNOHANG) == pid) reaped = true;
        if (eof && reaped) break;
        if (now_ms() >= until) {
            close(fds[0]);
            kill(-pid, SIGKILL);
            kill(pid, SIGKILL);
            if (!reaped)
                while (waitpid(pid, &st, 0) < 0 && errno == EINTR) {}
            return 124;
        }
        struct pollfd pfd = {.fd = fds[0], .events = POLLIN};
        poll(&pfd, 1, 30);
    }
    close(fds[0]);
    return WIFEXITED(st) ? WEXITSTATUS(st) : -1;
}

static void snap_cmd(FILE *f, const char *fmt, ...)
{
    char cmd[2048];
    va_list ap;
    va_start(ap, fmt);
    vsnprintf(cmd, sizeof(cmd), fmt, ap);
    va_end(ap);

    char *out = malloc(16384);
    if (!out) return;
    out[0] = '\0';
    fprintf(f, "\n$ %s\n", cmd);
    int rc = run_capture(out, 16384, cmd, 8000);
    fputs(out, f);
    if (rc == 124) fputs("\n[timeout]\n", f);
    else if (rc != 0 && out[0] == '\0') fprintf(f, "[exit %d]\n", rc);
    fputc('\n', f);
    free(out);
}

static void copy_curve_logs(const char *src_root, const char *dir)
{
    static const char *kinds[] = {"preheat", "charge"};
    for (size_t k = 0; k < sizeof(kinds) / sizeof(kinds[0]); k++) {
        char sdir[600], ddir[800];
        snprintf(sdir, sizeof(sdir), "%s/%s", src_root, kinds[k]);
        DIR *d = opendir(sdir);
        if (!d) continue;
        snprintf(ddir, sizeof(ddir), "%s/%s", dir, kinds[k]);
        if (mkdir(ddir, 0700) < 0 && errno != EEXIST) { closedir(d); continue; }
        struct dirent *de;
        while ((de = readdir(d)) != NULL) {
            size_t nl = strlen(de->d_name);
            if (nl < 4 || strcmp(de->d_name + nl - 4, ".sbc") != 0) continue;
            char src[900], dst[1100];
            snprintf(src, sizeof(src), "%s/%s", sdir, de->d_name);
            snprintf(dst, sizeof(dst), "%s/%s", ddir, de->d_name);
            FILE *in = fopen(src, "rb");
            if (!in) continue;
            FILE *out = fopen(dst, "wb");
            if (out) {
                char buf[4096];
                size_t n;
                while ((n = fread(buf, 1, sizeof(buf), in)) > 0)
                    if (fwrite(buf, 1, n, out) != n) break;
                fclose(out);
            }
            fclose(in);
        }
        closedir(d);
    }
}

static void copy_tail(const char *dir, const char *src, const char *name, long max)
{
    FILE *in = fopen(src, "rb");
    if (!in) return;
    if (fseek(in, 0, SEEK_END) != 0) { fclose(in); return; }
    long size = ftell(in);
    long start = (size > max) ? size - max : 0;
    if (start < 0) start = 0;
    if (fseek(in, start, SEEK_SET) != 0) { fclose(in); return; }
    char path[768];
    snprintf(path, sizeof(path), "%s/%s", dir, name);
    FILE *out = fopen(path, "wb");
    if (!out) { fclose(in); return; }
    char buf[4096];
    size_t n;
    while ((n = fread(buf, 1, sizeof(buf), in)) > 0)
        if (fwrite(buf, 1, n, out) != n) break;
    fclose(in);
    fclose(out);
}

static bool is_pruneable_name(const char *name)
{
    if (!name || strncmp(name, "battery_logs_", 13)) return false;
    size_t len = strlen(name);
    if (len < 27) return false;
    for (int i = 13; i < 27; i++)
        if (!isdigit((unsigned char)name[i])) return false;
    if (len > 27) {
        if (name[27] != '_' || len == 28) return false;
        for (size_t i = 28; i < len; i++)
            if (!isdigit((unsigned char)name[i])) return false;
    }
    return true;
}

static bool remove_tree_at(int parent, const char *name, int depth)
{
    struct stat st;
    if (fstatat(parent, name, &st, AT_SYMLINK_NOFOLLOW) != 0)
        return errno == ENOENT;
    if (!S_ISDIR(st.st_mode))
        return unlinkat(parent, name, 0) == 0;
    if (depth >= 16) return false;
    int fd = openat(parent, name, O_RDONLY | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC);
    if (fd < 0) return false;
    DIR *d = fdopendir(fd);
    if (!d) { close(fd); return false; }
    struct dirent *de;
    bool ok = true;
    while ((de = readdir(d))) {
        if (!strcmp(de->d_name, ".") || !strcmp(de->d_name, "..")) continue;
        if (!remove_tree_at(fd, de->d_name, depth + 1)) ok = false;
    }
    closedir(d);
    return ok && unlinkat(parent, name, AT_REMOVEDIR) == 0;
}

static int dump_filter(const struct dirent *de)
{
    return is_pruneable_name(de->d_name);
}

static void prune_old_dumps(const char *usb)
{
    int fd = open(usb, O_RDONLY | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC);
    if (fd < 0) return;
    struct dirent **names = NULL;
    int count = scandir(usb, &names, dump_filter, alphasort);
    int directories = 0;
    for (int i = 0; i < count; i++) {
        struct stat st;
        if (fstatat(fd, names[i]->d_name, &st, AT_SYMLINK_NOFOLLOW) == 0 &&
            S_ISDIR(st.st_mode))
            directories++;
    }
    for (int i = 0; i < count; i++) {
        struct stat st;
        if (directories > LOG_DUMP_KEEP &&
            fstatat(fd, names[i]->d_name, &st, AT_SYMLINK_NOFOLLOW) == 0 &&
            S_ISDIR(st.st_mode) &&
            remove_tree_at(fd, names[i]->d_name, 0))
            directories--;
        free(names[i]);
    }
    free(names);
    close(fd);
}

static void write_dump_result(const char *state, const char *dir,
                              const char *message, const char *reason)
{
    char sd[512];
    status_dir(sd, sizeof(sd));
    char path[768];
    snprintf(path, sizeof(path), "%s/dump_result", sd);
    char buf[1024];
    snprintf(buf, sizeof(buf), "state=%s\ndir=%s\nmessage=%s\nreason=%s\n",
             state ? state : "error",
             dir ? dir : "",
             message ? message : "",
             reason ? reason : "");
    (void)write_atomic_file(path, buf, strlen(buf), true);
}

static void read_dump_result(char *state, size_t ssz, char *dir, size_t dsz,
                             char *message, size_t msz)
{
    if (state && ssz) state[0] = '\0';
    if (dir && dsz) dir[0] = '\0';
    if (message && msz) message[0] = '\0';
    char sd[512];
    status_dir(sd, sizeof(sd));
    char path[768];
    snprintf(path, sizeof(path), "%s/dump_result", sd);
    char buf[1024];
    if (read_small_file(path, buf, sizeof(buf)) <= 0) return;
    char *save = NULL;
    for (char *line = strtok_r(buf, "\n", &save); line;
         line = strtok_r(NULL, "\n", &save)) {
        if (!strncmp(line, "state=", 6) && state && ssz)
            snprintf(state, ssz, "%s", line + 6);
        else if (!strncmp(line, "dir=", 4) && dir && dsz)
            snprintf(dir, dsz, "%s", line + 4);
        else if (!strncmp(line, "message=", 8) && message && msz)
            snprintf(message, msz, "%s", line + 8);
    }
}

static void dump_child_reaped(int status)
{
    char state[16] = "error";
    char dir[512] = "";
    char message[192] = "log dump failed";
    read_dump_result(state, sizeof(state), dir, sizeof(dir), message, sizeof(message));
    if (status != 0) {
        if (!strcmp(state, "ok") || state[0] == '\0')
            snprintf(state, sizeof(state), "error");
        if (message[0] == '\0')
            snprintf(message, sizeof(message), "log dump failed (exit %d)", status);
    } else if (!strcmp(state, "ok")) {
        if (message[0] == '\0')
            snprintf(message, sizeof(message), "saved");
    } else if (state[0] == '\0') {
        snprintf(state, sizeof(state), "error");
    }
    snprintf(g_dump_state, sizeof(g_dump_state), "%s", state);
    snprintf(g_dump_message, sizeof(g_dump_message), "%s", message);
    snprintf(g_dump_dir, sizeof(g_dump_dir), "%s", dir);
    fprintf(stderr, "battery_daemon: log dump %s: %s%s%s\n",
            state, message, dir[0] ? " -> " : "", dir[0] ? dir : "");
    fflush(stderr);
}

static bool dump_logs_to_usb(const char *usb_override, const char *reason)
{
    char usb[512];
    if (usb_override && *usb_override)
        snprintf(usb, sizeof(usb), "%s", usb_override);
    else if (!find_usb_dir(usb, sizeof(usb))) {
        fprintf(stderr, "battery_daemon: log dump: no USB mount found\n");
        fflush(stderr);
        write_dump_result("error", "", "no USB mount found", reason);
        return false;
    }

    char usbq[2200];
    shq(usbq, sizeof(usbq), usb);
    char mnt[2400];
    snprintf(mnt, sizeof(mnt), "mount -o remount,rw %s 2>/dev/null", usbq);
    (void)run_capture(NULL, 0, mnt, 4000);

    char stamp[32];
    time_t t = time(NULL);
    struct tm tm;
    gmtime_r(&t, &tm);
    strftime(stamp, sizeof(stamp), "%Y%m%d%H%M%S", &tm);

    char dir[768];
    bool made = false;
    for (int n = 0; n < 100; n++) {
        if (n == 0)
            snprintf(dir, sizeof(dir), "%s/battery_logs_%s", usb, stamp);
        else
            snprintf(dir, sizeof(dir), "%s/battery_logs_%s_%d", usb, stamp, n);
        if (mkdir(dir, 0700) == 0) {
            made = true;
            break;
        }
        if (errno != EEXIST) break;
    }
    if (!made) {
        fprintf(stderr, "battery_daemon: log dump: mkdir %s failed: %s\n",
                dir, strerror(errno));
        fflush(stderr);
        write_dump_result("error", "", "cannot create dump directory", reason);
        return false;
    }

    char sd[512];
    status_dir(sd, sizeof(sd));
    char src[768];

    snprintf(src, sizeof(src), "%s/daemon.log", sd);
    copy_tail(dir, src, "daemon.log", LOG_TAIL_BYTES);
    snprintf(src, sizeof(src), "%s/install.log", sd);
    copy_tail(dir, src, "install.log", LOG_TAIL_BYTES);
    snprintf(src, sizeof(src), "%s/restore.log", sd);
    copy_tail(dir, src, "restore.log", LOG_TAIL_BYTES);
    snprintf(src, sizeof(src), "%s/manifest-check.log", sd);
    copy_tail(dir, src, "manifest-check.log", LOG_TAIL_BYTES);
    snprintf(src, sizeof(src), "%s/result.txt", sd);
    copy_tail(dir, src, "result.txt", 1024 * 1024);
    copy_tail(dir, g_status_path, "status.json", 1024 * 1024);
    snprintf(src, sizeof(src), "%s/smack_expected", sd);
    copy_tail(dir, src, "smack_expected", 4096);
    copy_curve_logs(g_curve_dir, dir);

    char state[800];
    snprintf(state, sizeof(state), "%s/state.txt", dir);
    FILE *f = fopen(state, "w");
    if (!f) {
        write_dump_result("error", "", "cannot create state.txt", reason);
        return false;
    }
    fprintf(f, "battery log dump %s reason=%s version=%s mono_ms=%lld\n",
            stamp, reason ? reason : "manual", BATTERY_DAEMON_VERSION,
            (long long)now_ms());
    snap_cmd(f, "uname -a");
    snap_cmd(f, "cat /proc/mounts");
    snap_cmd(f, "date");
    snap_cmd(f, "uptime");
    snap_cmd(f, "ps w | grep -E 'battery_daemon|AppHomeScreen' | grep -v grep");
    snap_cmd(f, "systemctl status battery-daemon.service --no-pager");
    snap_cmd(f, "systemctl is-enabled battery-daemon.service");
    snap_cmd(f, "ip -details -statistics link show can0");
    snap_cmd(f, "cat /proc/net/can/stats");
    snap_cmd(f, "cat /proc/net/can/rcvlist_all");
    snap_cmd(f, "getfattr -n security.SMACK64 %s/battery_daemon %s/bin/dbus-send %s/bin/dbus-monitor %s/status.json 2>&1", sd, sd, sd, sd);
    snap_cmd(f, "getfattr -n security.SMACK64EXEC %s/battery_daemon %s/bin/dbus-send %s/bin/dbus-monitor 2>&1", sd, sd, sd);
    snap_cmd(f, "cat /sys/fs/smackfs/onlycap 2>&1");
    snap_cmd(f, "pidof battery_daemon");
    snap_cmd(f, "cat /proc/$(pidof battery_daemon | cut -d' ' -f1)/attr/current 2>&1");
    snap_cmd(f, "tr '\\0' ' ' < /proc/$(pidof battery_daemon | cut -d' ' -f1)/cmdline 2>&1");
    snap_cmd(f, "grep -E '^(Name|Pid|PPid|Uid|Gid|CapEff):' /proc/$(pidof battery_daemon | cut -d' ' -f1)/status 2>&1");
    snap_cmd(f, "md5sum /app/share/AppHomeScreen/qml_eco3.0/HomeScreen/QHMI_HomeScreenMain_Advanced.qml /app/share/AppHomeScreen/qml_eco3.0/HomeScreen/BatteryPage.qml /app/share/AppHomeScreen/qml_eco3.0/component/BatterySwitch.qml /app/share/AppHomeScreen/qml_eco3.0/component/BatteryTile.qml 2>&1");
    snap_cmd(f, "grep -nE 'BatteryPage|batteryTile|BATTERY_PAYLOAD_260128' /app/share/AppHomeScreen/qml_eco3.0/HomeScreen/QHMI_HomeScreenMain_Advanced.qml 2>&1 | head -80");
    snap_cmd(f, "journalctl -b --no-pager 2>/dev/null | grep -iE 'battery|BatteryPage' | tail -n 200");
    snap_cmd(f, "dmesg 2>&1 | tail -n 200");
    snap_cmd(f, "dbus-send --system --print-reply --reply-timeout=1500 --dest=org.freedesktop.DBus /org/freedesktop/DBus org.freedesktop.DBus.ListNames 2>&1 | grep -E 'com.lge.car.micom|org.freedesktop.DBus' | head -20");

    char self[512];
    ssize_t sl = readlink("/proc/self/exe", self, sizeof(self) - 1);
    if (sl > 0) self[sl] = '\0';
    else snprintf(self, sizeof(self), "battery_daemon");
    char selfq[1100];
    shq(selfq, sizeof(selfq), self);
    snap_cmd(f, "%s --iface can0 --sniff 3", selfq);
    fclose(f);

    prune_old_dumps(usb);
    write_dump_result("ok", dir, "saved", reason);
    fprintf(stderr, "battery_daemon: log dump written to %s\n", dir);
    fflush(stderr);
    return true;
}

static int64_t wall_ms(void)
{
    return (int64_t)time(NULL) * 1000;
}

static bool error_dump_allowed(void)
{
    char sd[512];
    status_dir(sd, sizeof(sd));
    char path[768];
    snprintf(path, sizeof(path), "%s/last_error_dump", sd);
    if (g_last_error_dump_ms == 0) {
        char buf[64];
        if (read_small_file(path, buf, sizeof(buf)) > 0)
            g_last_error_dump_ms = (int64_t)atoll(buf) * 1000;
    }
    int64_t throttle = ERROR_DUMP_THROTTLE_MS;
    const char *env = getenv("BATTERY_ERROR_DUMP_THROTTLE_MS");
    if (env && *env) throttle = (int64_t)atoll(env);
    if (throttle <= 0) return true;
    if (g_last_error_dump_ms == 0) return true;
    return wall_ms() - g_last_error_dump_ms >= throttle;
}

static void write_error_dump_stamp(void)
{
    char sd[512];
    status_dir(sd, sizeof(sd));
    char path[768];
    snprintf(path, sizeof(path), "%s/last_error_dump", sd);
    char buf[32];
    snprintf(buf, sizeof(buf), "%lld\n", (long long)time(NULL));
    (void)write_atomic_file(path, buf, strlen(buf), true);
}

static void request_dump(const char *reason, bool manual)
{
    if (g_stop) return;
    if (g_dump_pid > 0) {
        if (manual) {
            snprintf(g_dump_state, sizeof(g_dump_state), "saving");
            snprintf(g_dump_message, sizeof(g_dump_message), "already saving");
        }
        return;
    }
    if (!manual) {
        if (!error_dump_allowed()) return;
        g_last_error_dump_ms = wall_ms();
        write_error_dump_stamp();
    }

    char usb[512];
    if (!find_usb_dir(usb, sizeof(usb))) {
        if (manual) {
            snprintf(g_dump_state, sizeof(g_dump_state), "error");
            snprintf(g_dump_message, sizeof(g_dump_message), "no USB stick found");
            g_dump_dir[0] = '\0';
        } else {
            fprintf(stderr, "battery_daemon: error dump skipped (%s): no USB mount\n",
                    reason ? reason : "error");
            fflush(stderr);
        }
        return;
    }

    snprintf(g_dump_state, sizeof(g_dump_state), "saving");
    snprintf(g_dump_message, sizeof(g_dump_message), "%s",
             manual ? "saving logs" : "saving logs (error)");
    g_dump_dir[0] = '\0';

    pid_t pid = fork();
    if (pid == 0) {
        execl("/proc/self/exe", "battery_daemon", "--dump-logs",
              "--status-file", g_status_path, "--usb", usb,
              "--curve-dir", g_curve_dir,
              "--reason", reason ? reason : "manual", (char *)NULL);
        _exit(127);
    }
    if (pid < 0) {
        snprintf(g_dump_state, sizeof(g_dump_state), "error");
        snprintf(g_dump_message, sizeof(g_dump_message), "cannot start log dump");
        return;
    }
    g_dump_pid = pid;
    fprintf(stderr, "battery_daemon: log dump started (%s) pid=%d\n",
            reason ? reason : "manual", (int)pid);
    fflush(stderr);
}

static void request_error_dump(const char *reason)
{
    request_dump(reason, false);
}

static void http_reply(int fd, int code, const char *body)
{
    char hdr[256];
    int n = snprintf(hdr, sizeof(hdr),
                     "HTTP/1.1 %d %s\r\n"
                     "Content-Type: application/json\r\n"
                     "Content-Length: %zu\r\n"
                     "Connection: close\r\n"
                     "Cache-Control: no-store\r\n\r\n",
                     code,
                     code == 200 ? "OK" : (code == 409 ? "Blocked" : "Error"),
                     strlen(body));
    if (n > 0) (void)write(fd, hdr, (size_t)n);
    (void)write(fd, body, strlen(body));
}

static void url_decode(char *s)
{
    char *w = s;
    for (char *r = s; *r; r++) {
        if (*r == '%' && isxdigit((unsigned char)r[1]) &&
            isxdigit((unsigned char)r[2])) {
            char hex[3] = {r[1], r[2], 0};
            *w++ = (char)strtol(hex, NULL, 16);
            r += 2;
        } else if (*r == '+') {
            *w++ = ' ';
        } else {
            *w++ = *r;
        }
    }
    *w = 0;
}

static bool query_get(const char *query, const char *name, char *out, size_t n)
{
    if (out && n) out[0] = 0;
    if (!query) return false;
    size_t nlen = strlen(name);
    const char *p = query;
    while (p && *p) {
        const char *amp = strchr(p, '&');
        size_t len = amp ? (size_t)(amp - p) : strlen(p);
        const char *eq = memchr(p, '=', len);
        if (eq && (size_t)(eq - p) == nlen && !strncmp(p, name, nlen)) {
            size_t vlen = len - (size_t)(eq - p) - 1;
            char tmp[512];
            if (vlen >= sizeof(tmp)) vlen = sizeof(tmp) - 1;
            memcpy(tmp, eq + 1, vlen);
            tmp[vlen] = 0;
            url_decode(tmp);
            size_t outlen = strlen(tmp);
            if (outlen >= n) outlen = n - 1;
            memcpy(out, tmp, outlen);
            out[outlen] = 0;
            return true;
        }
        if (!amp) break;
        p = amp + 1;
    }
    return false;
}

/* Stats export runs in a child: a slow or failing stick must not block the
 * HTTP loop, Stop handling or status writes.  The child leaves a small result
 * file on the stick for the parent to read when it is reaped. */
static void stats_export_result_path(char *out, size_t n)
{
    snprintf(out, n, "%s", g_stats_export_result);
}

static void trim_result_line(char *s)
{
    size_t n = strlen(s);
    while (n > 0 && (s[n-1] == '\n' || s[n-1] == '\r' ||
                     s[n-1] == ' ' || s[n-1] == '\t'))
        s[--n] = '\0';
}

static void stats_export_child_reaped(int status)
{
    char path[700], state[16] = "error", message[192] = "stats export failed";
    stats_export_result_path(path, sizeof(path));
    FILE *f = fopen(path, "r");
    if (f) {
        if (fgets(state, sizeof(state), f)) trim_result_line(state);
        if (fgets(message, sizeof(message), f)) trim_result_line(message);
        fclose(f);
        unlink(path);
    }
    if (status != 0 && strcmp(state, "ok") != 0)
        snprintf(state, sizeof(state), "error");
    if (strcmp(state, "ok") != 0 && strcmp(state, "error") != 0)
        snprintf(state, sizeof(state), "error");
    snprintf(g_stats_export_state, sizeof(g_stats_export_state), "%s", state);
    snprintf(g_stats_export_message, sizeof(g_stats_export_message), "%s",
             message);
    if (!strcmp(state, "ok")) {
        char *to = strstr(message, " to ");
        if (to) snprintf(g_stats_export_dir, sizeof(g_stats_export_dir),
                         "%s", to + 4);
    } else {
        g_stats_export_dir[0] = '\0';
    }
    fprintf(stderr, "battery_daemon: stats export %s: %s%s%s\n",
            state, message, g_stats_export_dir[0] ? " -> " : "",
            g_stats_export_dir[0] ? g_stats_export_dir : "");
    fflush(stderr);
}

static void stats_export_child(const char *usb, int http_fd)
{
    close(http_fd);
    char usbq[2200], cmd[2400];
    shq(usbq, sizeof(usbq), usb);
    snprintf(cmd, sizeof(cmd), "mount -o remount,rw %s 2>/dev/null", usbq);
    (void)system(cmd);

    char message[512];
    bool ok = stats_export_to(usb, message, sizeof(message));
    char path[700], tmp[720];
    stats_export_result_path(path, sizeof(path));
    snprintf(tmp, sizeof(tmp), "%s.tmp", path);
    int fd = open(tmp, O_WRONLY | O_CREAT | O_TRUNC | O_NOFOLLOW, 0644);
    if (fd >= 0) {
        dprintf(fd, "%s\n%s\n", ok ? "ok" : "error", message);
        fsync(fd);
        close(fd);
        if (rename(tmp, path) < 0) unlink(tmp);
    }
    _exit(ok ? 0 : 1);
}

static int start_stats_export(const char *usb, int http_fd)
{
    snprintf(g_stats_export_usb, sizeof(g_stats_export_usb), "%s", usb);
    snprintf(g_stats_export_result, sizeof(g_stats_export_result),
             "%s/export_result", g_stats_dir);
    snprintf(g_stats_export_state, sizeof(g_stats_export_state), "saving");
    g_stats_export_message[0] = '\0';
    g_stats_export_dir[0] = '\0';
    pid_t pid = fork();
    if (pid == 0) stats_export_child(usb, http_fd);
    if (pid < 0) {
        snprintf(g_stats_export_state, sizeof(g_stats_export_state), "error");
        snprintf(g_stats_export_message, sizeof(g_stats_export_message),
                 "stats export fork failed");
        return -1;
    }
    g_stats_export_pid = pid;
    fprintf(stderr, "battery_daemon: stats export started pid=%d\n", (int)pid);
    fflush(stderr);
    return 0;
}

static void http_handle(int fd)
{
    char req[2048];
    ssize_t n = read(fd, req, sizeof(req) - 1);
    if (n <= 0) { close(fd); return; }
    req[n] = '\0';

    char method[8] = {0};
    char path[128] = {0};
    if (sscanf(req, "%7s %127s", method, path) != 2) {
        http_reply(fd, 400, "{\"ok\":false,\"error\":\"bad request\"}\n");
        close(fd);
        return;
    }

    char *query = NULL;
    char *q = strchr(path, '?');
    if (q) {
        *q = '\0';
        query = q + 1;
    }

    char body[16384];
    const char *reply_body = body;
    int code = 200;

    if (!strcmp(method, "GET") && !strcmp(path, "/health")) {
        snprintf(body, sizeof(body), "{\"ok\":true}\n");
    } else if (!strcmp(method, "GET") && !strcmp(path, "/status")) {
        build_status(body, sizeof(body));
    } else if (!strcmp(method, "GET") && !strcmp(path, "/model")) {
        stats_model_json(body, sizeof(body));
    } else if (!strcmp(method, "GET") && !strcmp(path, "/stats")) {
        stats_status_json(body, sizeof(body));
    } else if (!strcmp(method, "POST") && !strcmp(path, "/env")) {
        char v[64];
        bool av = query_get(query, "ambient_c", v, sizeof(v));
        double ac = av ? strtod(v, NULL) : 0.0;
        bool hv = query_get(query, "heat_w", v, sizeof(v));
        double hw = hv ? strtod(v, NULL) : 0.0;
        if (av && (!isfinite(ac) || ac < -50 || ac > 60)) av = false;
        if (hv && (!isfinite(hw) || hw < -1000 || hw > 20000)) hv = false;
        g_env_ambient_valid = av;
        g_env_ambient_c = ac;
        g_env_heat_valid = hv;
        g_env_heat_w = hw;
        g_env_ms = now_ms();
        stats_set_env(ac, av, hw, hv, g_env_ms);
        snprintf(body, sizeof(body), "{\"ok\":true}\n");
    } else if (!strcmp(method, "POST") && !strcmp(path, "/stats/export")) {
        if (g_stats_export_pid > 0) {
            snprintf(body, sizeof(body),
                     "{\"ok\":true,\"state\":\"saving\"}\n");
        } else {
            char usb[512];
            if (!find_usb_dir(usb, sizeof(usb))) {
                code = 409;
                snprintf(g_stats_export_state, sizeof(g_stats_export_state),
                         "error");
                snprintf(g_stats_export_message,
                         sizeof(g_stats_export_message), "no USB mount");
                snprintf(body, sizeof(body),
                         "{\"ok\":false,\"error\":\"no USB mount\"}\n");
            } else if (start_stats_export(usb, fd) < 0) {
                code = 500;
                snprintf(body, sizeof(body),
                         "{\"ok\":false,\"error\":\"%s\"}\n",
                         g_stats_export_message);
            } else {
                snprintf(body, sizeof(body),
                         "{\"ok\":true,\"state\":\"saving\"}\n");
            }
        }
    } else if (!strcmp(method, "GET") && !strcmp(path, "/logs")) {
        char src[64] = "";
        char sd[512];
        status_dir(sd, sizeof(sd));
        char logpath[768];
        if (query_get(query, "source", src, sizeof(src)) &&
            !strcmp(src, "install"))
            snprintf(logpath, sizeof(logpath), "%s/install.log", sd);
        else if (!strcmp(src, "restore"))
            snprintf(logpath, sizeof(logpath), "%s/restore.log", sd);
        else
            snprintf(logpath, sizeof(logpath), "%s/daemon.log", sd);
        static char logbuf[16385];
        static char logesc[32769];
        static char logbody[32800];
        if (read_tail_file(logpath, logbuf, sizeof(logbuf)) < 0)
            logbuf[0] = '\0';
        json_escape(logesc, sizeof(logesc), logbuf);
        snprintf(logbody, sizeof(logbody), "{\"ok\":true,\"log\":\"%s\"}\n", logesc);
        reply_body = logbody;
    } else if (!strcmp(method, "POST") && !strcmp(path, "/logs/dump")) {
        request_dump("manual", true);
        if (!strcmp(g_dump_state, "saving")) {
            code = 202;
            snprintf(body, sizeof(body),
                     "{\"ok\":true,\"queued\":true,\"message\":\"%s\"}\n",
                     g_dump_message);
        } else {
            code = 409;
            snprintf(body, sizeof(body),
                     "{\"ok\":false,\"error\":\"%s\"}\n",
                     g_dump_message[0] ? g_dump_message : "log dump failed");
        }
    } else if (!strcmp(method, "POST") && !strcmp(path, "/start")) {
        if (request_start() == 0) {
            snprintf(body, sizeof(body), "{\"ok\":true,\"state\":\"%s\"}\n", state_name());
        } else {
            code = 409;
            snprintf(body, sizeof(body),
                     "{\"ok\":false,\"error\":\"blocked\",\"reason\":\"%s\"}\n",
                     blocked_reason());
        }
    } else if (!strcmp(method, "POST") && !strcmp(path, "/stop")) {
        request_stop();
        snprintf(body, sizeof(body), "{\"ok\":true,\"state\":\"%s\"}\n", state_name());
    } else if (!strcmp(method, "POST") && !strcmp(path, "/dash/on")) {
        g_dash_override = true;
        g_display_next_ms = 0;
        snprintf(body, sizeof(body), "{\"ok\":true,\"dash\":true}\n");
    } else if (!strcmp(method, "POST") && !strcmp(path, "/dash/off")) {
        g_dash_override = false;
        snprintf(body, sizeof(body), "{\"ok\":true,\"dash\":false}\n");
    } else if (!strcmp(method, "POST") &&
               (!strcmp(path, "/chargedoor/open") ||
                !strcmp(path, "/chargedoor/close") ||
                !strcmp(path, "/chargedoor/toggle"))) {
        int target;
        if (!strcmp(path, "/chargedoor/open")) {
            target = DOOR_STATE_OPEN;
        } else if (!strcmp(path, "/chargedoor/close")) {
            target = DOOR_STATE_CLOSED;
        } else {
            target = (door_state_fresh() && g_door_state == DOOR_STATE_OPEN)
                     ? DOOR_STATE_CLOSED : DOOR_STATE_OPEN;
        }
        const char *why = door_block_reason();
        if (why[0]) {
            snprintf(g_door_msg, sizeof(g_door_msg), "%s", why);
            code = 409;
            snprintf(body, sizeof(body),
                     "{\"ok\":false,\"error\":\"blocked\",\"reason\":\"%s\","
                     "\"door\":\"%s\"}\n", why, door_state_name());
        } else if (request_chargedoor(target) == 0) {
            snprintf(body, sizeof(body),
                     "{\"ok\":true,\"door\":\"%s\",\"state\":\"%s\"}\n",
                     g_door_msg, door_state_name());
        } else {
            code = 409;
            snprintf(body, sizeof(body),
                     "{\"ok\":false,\"error\":\"blocked\",\"reason\":\"%s\","
                     "\"door\":\"%s\"}\n", g_door_msg, door_state_name());
        }
    } else {
        code = 404;
        snprintf(body, sizeof(body), "{\"ok\":false,\"error\":\"not found\"}\n");
    }

    http_reply(fd, code, reply_body);
    close(fd);
}

/* ---------------- main ---------------- */

typedef struct {
    uint32_t id;
    uint64_t count;
    uint8_t last[8];
} sniff_stat_t;

static void sniff_bus(int seconds)
{
    sniff_stat_t stats[64];
    int n = 0;
    int64_t until = now_ms() + (int64_t)seconds * 1000;
    while (now_ms() < until) {
        struct pollfd pfd = {.fd = g_can_fd, .events = POLLIN};
        poll(&pfd, 1, 100);
        if (!(pfd.revents & POLLIN)) continue;
        struct can_frame f;
        while (read(g_can_fd, &f, sizeof(f)) == (ssize_t)sizeof(f)) {
            uint32_t id = f.can_id & CAN_SFF_MASK;
            int i;
            for (i = 0; i < n; i++) if (stats[i].id == id) break;
            if (i == n) {
                if (n >= (int)(sizeof(stats) / sizeof(stats[0]))) continue;
                stats[n].id = id;
                stats[n].count = 0;
                n++;
            }
            stats[i].count++;
            memcpy(stats[i].last, f.data, 8);
        }
    }
    for (int i = 1; i < n; i++) {
        for (int j = i; j > 0 && stats[j].count > stats[j - 1].count; j--) {
            sniff_stat_t tmp = stats[j];
            stats[j] = stats[j - 1];
            stats[j - 1] = tmp;
        }
    }
    printf("SNIFF %s %d s, %d ids\n", g_iface, seconds, n);
    for (int i = 0; i < n; i++) {
        printf("0x%03X %llu %02X %02X %02X %02X %02X %02X %02X %02X\n",
               stats[i].id, (unsigned long long)stats[i].count,
               stats[i].last[0], stats[i].last[1], stats[i].last[2],
               stats[i].last[3], stats[i].last[4], stats[i].last[5],
               stats[i].last[6], stats[i].last[7]);
    }
    fflush(stdout);
}

static int micom_check(void)
{
    char out[8192];
    int rc = run_capture(out, sizeof(out),
        "dbus-send --system --print-reply --dest=org.freedesktop.DBus "
        "/org/freedesktop/DBus org.freedesktop.DBus.ListNames", 3000);
    printf("list_names_rc=%d\n%s\n", rc, out);
    bool owned = strstr(out, "com.lge.car.micom") != NULL;
    printf("micom_owned=%s\n", owned ? "yes" : "no");

    if (owned) {
        rc = run_capture(out, sizeof(out),
            "dbus-send --system --print-reply --dest=org.freedesktop.DBus "
            "/org/freedesktop/DBus org.freedesktop.DBus.GetConnectionUnixProcessID "
            "string:com.lge.car.micom", 3000);
        printf("pid_reply_rc=%d\n%s\n", rc, out);
        char *p = strstr(out, "uint32");
        if (p) {
            unsigned pid = (unsigned)strtoul(p + 6, NULL, 10);
            char path[64], exe[512];
            snprintf(path, sizeof(path), "/proc/%u/exe", pid);
            ssize_t n = readlink(path, exe, sizeof(exe) - 1);
            printf("micom_pid=%u\n", pid);
            if (n > 0) {
                exe[n] = '\0';
                printf("micom_exe=%s\n", exe);
            }
        }
    }

    char self[512];
    ssize_t n = readlink("/proc/self/exe", self, sizeof(self) - 1);
    if (n > 0) {
        self[n] = '\0';
        const char *slash = strrchr(self, '/');
        printf("self_exe=%s\nself_name=%s\n", self,
               slash ? slash + 1 : self);
    }
    return owned ? 0 : 1;
}

static int micom_test(void)
{
    char binq[700];
    shq(binq, sizeof(binq), g_micom_bin);
    char cmd[1400];
    snprintf(cmd, sizeof(cmd),
        "%s --system --type=method_call --print-reply --reply-timeout=500 "
        "--dest=com.lge.car.micom /Can com.lge.car.micom.can.SetCANMicomRecv "
        "array:byte:0x04,0xe8,0x08,0x00,0x00,0x00,0x00,0x01,0x00,0x01,0x00",
        binq);
    char out[8192];
    int rc = run_capture(out, sizeof(out), cmd, 3000);
    printf("micom_test helper=%s rc=%d\n%s\n", g_micom_name, rc, out);
    return rc == 0 ? 0 : 1;
}

static void usage(const char *argv0)
{
    fprintf(stderr,
            "usage: %s [--iface can0] [--port 8088] [--status-file PATH]"
            " [--micom-send PATH] [--micom-bin PATH]\n"
            "       %s [--temp-byte 2|4] [--temp-hold-ms N]"
            " [--session-bus-file PATH]\n"
            "       %s [--dbus-monitor PATH] [--no-session-monitor]"
            " [--retry-ms N] [--started-timeout-ms N]"
            " [--stats-iface IFACE] [--stats-dir DIR] [--curve-dir DIR]\n"
            "       %s [--smack] [--micom-check] [--micom-test] [--version]\n"
            "       %s --dump-logs [--usb DIR] [--reason TEXT]"
            " [--status-file PATH]\n"
            "       %s --start|--stop|--dash-on|--dash-off|"
            "--door-open|--door-close|--door-toggle|--status|--sniff [seconds]\n",
            argv0, argv0, argv0, argv0, argv0, argv0);
}

int main(int argc, char **argv)
{
    int port = HTTP_PORT;
    bool one_shot = false;
    bool smack_info = false;
    bool dump_mode = false;
    bool micom_check_flag = false;
    bool micom_test_mode = false;
    const char *dump_usb = NULL;
    const char *dump_reason = "manual";
    enum { OS_NONE, OS_START, OS_STOP, OS_DASH_ON, OS_DASH_OFF,
           OS_DOOR_OPEN, OS_DOOR_CLOSE, OS_DOOR_TOGGLE, OS_STATUS,
           OS_SNIFF } op = OS_NONE;

    for (int i = 1; i < argc; i++) {
        if (!strcmp(argv[i], "--iface") && i + 1 < argc) g_iface = argv[++i];
        else if (!strcmp(argv[i], "--port") && i + 1 < argc) port = atoi(argv[++i]);
        else if (!strcmp(argv[i], "--status-file") && i + 1 < argc) g_status_path = argv[++i];
        else if (!strcmp(argv[i], "--micom-send") && i + 1 < argc) g_micom_send = argv[++i];
        else if (!strcmp(argv[i], "--micom-bin") && i + 1 < argc) g_micom_bin = argv[++i];
        else if (!strcmp(argv[i], "--dbus-send") && i + 1 < argc) g_micom_send = argv[++i];
        else if (!strcmp(argv[i], "--temp-byte") && i + 1 < argc)
            g_temp_byte = (atoi(argv[++i]) == 4) ? 4 : 2;
        else if (!strcmp(argv[i], "--temp-hold-ms") && i + 1 < argc)
            g_temp_hold_opt_ms = atoll(argv[++i]);
        else if (!strcmp(argv[i], "--micom-check")) micom_check_flag = true;
        else if (!strcmp(argv[i], "--micom-test")) micom_test_mode = true;
        else if (!strcmp(argv[i], "--session-bus-file") && i + 1 < argc) g_session_bus_file = argv[++i];
        else if (!strcmp(argv[i], "--dbus-monitor") && i + 1 < argc) g_dbus_monitor = argv[++i];
        else if (!strcmp(argv[i], "--stats-iface") && i + 1 < argc) g_stats_iface = argv[++i];
        else if (!strcmp(argv[i], "--stats-dir") && i + 1 < argc) g_stats_dir = argv[++i];
        else if (!strcmp(argv[i], "--curve-dir") && i + 1 < argc) g_curve_dir = argv[++i];
        else if (!strcmp(argv[i], "--no-session-monitor")) g_session_bus_file = "";
        else if (!strcmp(argv[i], "--retry-ms") && i + 1 < argc) {
            g_start_retry_ms = atoll(argv[++i]);
            g_stop_retry_ms = g_start_retry_ms;
        }
        else if (!strcmp(argv[i], "--started-timeout-ms") && i + 1 < argc) g_started_timeout_ms = atoll(argv[++i]);
        else if (!strcmp(argv[i], "--smack")) smack_info = true;
        else if (!strcmp(argv[i], "--dump-logs")) dump_mode = true;
        else if (!strcmp(argv[i], "--usb") && i + 1 < argc) dump_usb = argv[++i];
        else if (!strcmp(argv[i], "--reason") && i + 1 < argc) dump_reason = argv[++i];
        else if (!strcmp(argv[i], "--version") || !strcmp(argv[i], "-v")) {
            printf("battery_daemon %s\n", BATTERY_DAEMON_VERSION);
            return 0;
        }
        else if (!strcmp(argv[i], "--start")) { op = OS_START; one_shot = true; }
        else if (!strcmp(argv[i], "--stop")) { op = OS_STOP; one_shot = true; }
        else if (!strcmp(argv[i], "--dash-on")) { op = OS_DASH_ON; one_shot = true; }
        else if (!strcmp(argv[i], "--dash-off")) { op = OS_DASH_OFF; one_shot = true; }
        else if (!strcmp(argv[i], "--door-open")) { op = OS_DOOR_OPEN; one_shot = true; }
        else if (!strcmp(argv[i], "--door-close")) { op = OS_DOOR_CLOSE; one_shot = true; }
        else if (!strcmp(argv[i], "--door-toggle")) { op = OS_DOOR_TOGGLE; one_shot = true; }
        else if (!strcmp(argv[i], "--status")) { op = OS_STATUS; one_shot = true; }
        else if (!strcmp(argv[i], "--sniff")) {
            op = OS_SNIFF; one_shot = true; g_sniff = true;
            if (i + 1 < argc && argv[i + 1][0] != '-') g_sniff_seconds = atoi(argv[++i]);
        }
        else if (!strcmp(argv[i], "--help") || !strcmp(argv[i], "-h")) { usage(argv[0]); return 0; }
    }

    init_smack_diag();
    if (smack_info) {
        printf("smack=%s\nexpected=%s\nok=%s\nsend=%s\nmonitor=%s\n",
               g_smack, g_smack_expected[0] ? g_smack_expected : "",
               g_smack_ok ? "true" : "false",
               g_smack_send, g_smack_monitor);
        return 0;
    }
    if (dump_mode) {
        bool ok = dump_logs_to_usb(dump_usb, dump_reason);
        return ok ? 0 : 1;
    }
    if (micom_check_flag)
        return micom_check();
    if (micom_test_mode)
        return micom_test();

    signal(SIGINT, on_signal);
    signal(SIGTERM, on_signal);
    signal(SIGPIPE, SIG_IGN);

    g_can_fd = can_open(g_iface, !g_sniff);
    if (g_can_fd < 0) {
        fprintf(stderr, "battery_daemon: cannot open %s\n", g_iface);
        return 1;
    }

    if (op == OS_SNIFF) {
        sniff_bus(g_sniff_seconds);
        close(g_can_fd);
        return 0;
    }

    if (one_shot) {
        bool door_op = (op == OS_DOOR_OPEN || op == OS_DOOR_CLOSE || op == OS_DOOR_TOGGLE);
        if (door_op) {
            /* On a live bus the cable frame arrives continuously.  Wait
             * briefly so the CLI sees the latest observed-cable gate. */
            int64_t wait_until = now_ms() + 2000;
            while (now_ms() < wait_until && !g_cable_known) {
                struct pollfd pfd = {.fd = g_can_fd, .events = POLLIN};
                poll(&pfd, 1, 50);
                if (pfd.revents & POLLIN) {
                    struct can_frame f;
                    if (read(g_can_fd, &f, sizeof(f)) == (ssize_t)sizeof(f)) handle_frame(&f);
                }
                reap_children();
            }
        }
        switch (op) {
        case OS_START: request_start(); break;
        case OS_STOP: request_stop(); break;
        case OS_DASH_ON: g_dash_override = true; g_display_next_ms = 0; break;
        case OS_DASH_OFF: g_dash_override = false; break;
        case OS_DOOR_OPEN: request_chargedoor(DOOR_STATE_OPEN); break;
        case OS_DOOR_CLOSE: request_chargedoor(DOOR_STATE_CLOSED); break;
        case OS_DOOR_TOGGLE:
            request_chargedoor((door_state_fresh() && g_door_state == DOOR_STATE_OPEN)
                               ? DOOR_STATE_CLOSED : DOOR_STATE_OPEN);
            break;
        default: break;
        }
        /* Give a burst or a door movement a chance to complete. */
        int64_t until = now_ms() + (door_op ? 5000 :
                                    (op == OS_START || op == OS_STOP ? 1200 : 100));
        while (now_ms() < until) {
            struct pollfd pfd = {.fd = g_can_fd, .events = POLLIN};
            poll(&pfd, 1, 50);
            if (pfd.revents & POLLIN) {
                struct can_frame f;
                if (read(g_can_fd, &f, sizeof(f)) == (ssize_t)sizeof(f)) handle_frame(&f);
            }
            reap_children();
            int64_t tick_now = now_ms();
            tick_burst(tick_now);
            tick_state(tick_now);
            tick_chargedoor(tick_now);
            tick_nav_override(tick_now);
            tick_cache(tick_now);
        }
        char buf[8192];
        build_status(buf, sizeof(buf));
        fputs(buf, stdout);
        close(g_can_fd);
        return 0;
    }

    int srv = socket(AF_INET, SOCK_STREAM, 0);
    if (srv < 0) { perror("socket"); close(g_can_fd); return 1; }
    fcntl(srv, F_SETFD, FD_CLOEXEC);
    int one = 1;
    setsockopt(srv, SOL_SOCKET, SO_REUSEADDR, &one, sizeof(one));
    struct sockaddr_in sa;
    memset(&sa, 0, sizeof(sa));
    sa.sin_family = AF_INET;
    sa.sin_addr.s_addr = htonl(INADDR_LOOPBACK);
    sa.sin_port = htons((uint16_t)port);
    if (bind(srv, (struct sockaddr *)&sa, sizeof(sa)) < 0) {
        perror("bind(http)");
        close(srv); close(g_can_fd);
        return 1;
    }
    if (listen(srv, 8) < 0) {
        perror("listen");
        close(srv); close(g_can_fd);
        return 1;
    }

    mkdir("/rw_data", 0755);
    mkdir("/rw_data/battery", 0755);
    if (g_stats_iface[0] && strcmp(g_stats_iface, g_iface) != 0) {
        g_stats_fd = can_open(g_stats_iface, true);
        if (g_stats_fd < 0)
            fprintf(stderr, "battery_daemon: stats iface %s unavailable\n",
                    g_stats_iface);
        else {
            /* On the stats interface only charge power is needed; keeping
             * the filter narrow avoids mixing another bus's 0x2FC/0x2AD
             * copies into the main state. */
            struct can_filter sf = {ID_CHARGE_POWER, CAN_SFF_MASK};
            if (setsockopt(g_stats_fd, SOL_CAN_RAW, CAN_RAW_FILTER, &sf,
                           sizeof(sf)) < 0) {
                perror("setsockopt(stats CAN_RAW_FILTER)");
                close(g_stats_fd);
                g_stats_fd = -1;
            }
        }
    }
    stats_set_curve_dir(g_curve_dir);
    stats_init(g_stats_dir);

    fprintf(stderr, "battery_daemon: v%s, %s, http 127.0.0.1:%d\n",
            BATTERY_DAEMON_VERSION, g_iface, port);
    fflush(stderr);

    int64_t last_status_write = 0;
    int64_t last_log_cap = 0;
    char last_status_sig[2048] = "";
    while (!g_stop) {
        struct pollfd pfd[4] = {
            {.fd = g_can_fd, .events = POLLIN},
            {.fd = srv, .events = POLLIN},
            {.fd = g_mon_fd, .events = POLLIN},
            {.fd = g_stats_fd, .events = POLLIN},
        };
        int nfds = 2;
        if (g_mon_fd >= 0) nfds = 3;
        if (g_stats_fd >= 0) nfds = 4;
        int pr = poll(pfd, nfds, 50);
        int64_t now = now_ms();

        if (pr > 0) {
            if (pfd[0].revents & POLLIN) {
                struct can_frame f;
                while (read(g_can_fd, &f, sizeof(f)) == (ssize_t)sizeof(f)) {
                    handle_frame(&f);
                }
            }
            if (g_stats_fd >= 0 && (pfd[3].revents & POLLIN)) {
                struct can_frame f;
                while (read(g_stats_fd, &f, sizeof(f)) == (ssize_t)sizeof(f)) {
                    handle_frame(&f);
                }
            }
            if (pfd[1].revents & POLLIN) {
                int c = accept(srv, NULL, NULL);
                if (c >= 0) {
                    fcntl(c, F_SETFD, FD_CLOEXEC);
                    struct timeval tv = {.tv_sec = 1, .tv_usec = 0};
                    setsockopt(c, SOL_SOCKET, SO_RCVTIMEO, &tv, sizeof(tv));
                    http_handle(c);
                }
            }
        }

        reap_children();
        monitor_tick();
        tick_burst(now);
        tick_state(now);
        tick_display(now);
        tick_nav_override(now);
        tick_cache(now);
        tick_chargedoor(now);

        bool env_fresh = g_env_ms > 0 && (now - g_env_ms) <= 30000;
        bool charge_fresh = g_charge_kw_valid && g_charge_kw_ms > 0 &&
                            (now - g_charge_kw_ms) <= 10000;
        bool batt_fresh = g_batt_valid && (now - g_batt_ms) <= TEMP_STALE_MS;
        bool soc_fresh = g_soc_valid && (now - g_soc_ms) <= TEMP_STALE_MS;
        bool cable_fresh = g_cable_known &&
                           (now - g_cable_ms) <= DOOR_SIGNAL_STALE_MS;
        bool charging_fresh = g_charging && cable_fresh;
        /* Power alone is the fallback only when 0x326 is invisible/stale.
         * A fresh cable frame that says "not charging" (or a stale one
         * without fresh power) must not keep a charge session alive. */
        bool power_charging = charge_fresh && g_charge_kw >= 5.0 &&
                              (!cable_fresh || charging_fresh);
        bool pre_active = g_precond_raw == 0x05 || g_precond_raw == 0x10 ||
                          g_precond_raw == 0x15;
        stats_input_t si;
        memset(&si, 0, sizeof(si));
        si.now_ms = now;
        si.batt_valid = batt_fresh;
        si.batt_min_c = g_batt_min_c;
        si.soc_valid = soc_fresh;
        si.soc_pct = g_soc_raw / 2.0;
        si.charging = charging_fresh || power_charging;
        si.charge_kw_valid = charge_fresh;
        si.charge_kw = g_charge_kw;
        si.precond_raw = g_precond_raw;
        si.ambient_valid = env_fresh && g_env_ambient_valid;
        si.ambient_c = g_env_ambient_c;
        si.heat_w_valid = env_fresh && g_env_heat_valid;
        si.heat_w = g_env_heat_w;
        si.heat_trusted = si.heat_w_valid && pre_active && batt_fresh &&
                          g_batt_min_c <= 21;
        stats_tick(&si);

        char status_sig[2048];
        status_signature(status_sig, sizeof(status_sig));
        bool status_changed = strcmp(status_sig, last_status_sig) != 0;
        /* The HTTP endpoint is the live source.  The on-disk mirror only
         * needs immediate updates on state transitions and a slow heartbeat;
         * this removes the old 1 Hz fsync+rename wear on /rw_data. */
        if (last_status_write == 0 || status_changed ||
            now - last_status_write >= 300000) {
            write_status_file();
            last_status_write = now;
            snprintf(last_status_sig, sizeof(last_status_sig), "%s", status_sig);
        }
        if (now - last_log_cap >= 1000) {
            log_cap();
            last_log_cap = now;
        }
    }

    monitor_cleanup();
    stats_shutdown();
    close(srv);
    close(g_can_fd);
    if (g_stats_fd >= 0) close(g_stats_fd);
    return 0;
}
