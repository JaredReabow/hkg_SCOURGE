/*
 * SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
 * SPDX-License-Identifier: AGPL-3.0-only
 *
 * Compact battery statistics and on-device models.
 *
 * Charge data is a sparse 1 C x 5 % SoC grid of 5 kW power histograms for
 * DC sessions only (a session whose peak is at least 30 kW).  Each finished
 * session is appended to a delta journal and folded into a compact aggregate;
 * the journal is truncated when the aggregate is rewritten.  Preheat data is
 * a 1 C bucket table up to 21 C, split by ambient band and also aggregated
 * across all ambient bands so an unknown ambient cannot disable the model.
 */
#define _GNU_SOURCE
#include "battery_stats.h"

#include <dirent.h>
#include <errno.h>
#include <fcntl.h>
#include <math.h>
#include <stdarg.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <sys/types.h>
#include <time.h>
#include <unistd.h>

#define ST_TEMP_MIN (-20)
#define ST_TEMP_BINS 61
#define ST_SOC_BINS 20
#define ST_POWER_BINS 50
#define ST_AMB_MIN (-30)
#define ST_AMB_STEP 10
#define ST_AMB_BINS 8       /* 7 known bands + unknown */
#define ST_PRE_MIN (-20)
#define ST_PRE_BINS 42      /* -20 .. 21 C inclusive */
#define ST_MAX_SESSION_CELLS 256
#define ST_CHARGE_SAMPLE_MS 10000
#define ST_CHARGE_END_MS 60000
#define ST_CHARGE_CHECKPOINT_MS (5 * 60 * 1000)
#define ST_JOURNAL_COMPACT_BYTES (512 * 1024)
#define ST_DC_MIN_KW 30.0
#define ST_MODEL_MIN_SESSIONS 2
#define ST_MODEL_MIN_SAMPLES 10
#define ST_PRE_MODEL_MIN 2

#define ST_MAGIC 0x53435431u          /* "SCT1" */
#define ST_AGG_MAGIC 0x53414747u      /* "SAGG" */
#define ST_PRE_MAGIC 0x53505245u      /* "SPRE" */
#define ST_VERSION 2

typedef struct {
    uint32_t *hist;
    uint32_t samples;
    uint16_t sessions;
} charge_cell_t;

typedef struct {
    uint16_t key;
    uint16_t samples;
    uint16_t hist[ST_POWER_BINS];
} session_cell_t;

typedef struct {
    bool active;
    uint64_t seq;
    int64_t start_ms;
    int64_t last_sample_ms;
    int64_t last_charge_ms;
    int64_t checkpoint_ms;
    uint32_t samples;
    double peak_kw;
    double last_kw;
    int last_soc_bin;
    int last_temp_bin;
    int n;
    session_cell_t cells[ST_MAX_SESSION_CELLS];
} charge_session_t;

typedef struct {
    uint32_t count;
    uint32_t count_w;
    double sum_min;
    double sum_min2;
    double sum_wh;
    double sum_w;
} preheat_bin_t;

typedef struct {
    bool active;
    int64_t start_ms;
    int64_t last_ms;
    int64_t last_tick_ms;
    int64_t inactive_ms;
    int last_temp;
    double energy_wh;
    int64_t hist_ms[8];
    int hist_temp[8];
    int hist_n;
    double rate_1c;
    double rate_2c;
    double rate_5c;
} preheat_session_t;

/* ---- compact, change-driven curve logs --------------------------------
 *
 * Raw preheat/charge curves live on the logging partition, never in the
 * stats/model state under /rw_data.  Sampling is 5 s in memory; the file
 * receives a record only when a meaningful value changes or an event occurs.
 * Time gaps are carried by the next record's varint dt, so a flat hold is
 * zero bytes.  Records are buffered and written in 2 KiB chunks, with a
 * 60 s flush when dirty; there is no fsync per sample and no file rewrite.
 * Files rotate at 10 sessions per kind and a 4 MiB total cap.
 */
#define CURVE_VERSION 1
#define CURVE_KIND_PREHEAT 1
#define CURVE_KIND_CHARGE 2
#define CURVE_SAMPLE_MS 5000
#define CURVE_FLUSH_MS 60000
#define CURVE_MAX_SESSIONS 10
#define CURVE_MAX_TOTAL_BYTES (4u * 1024u * 1024u)
#define CURVE_MAX_POINTS 1440
#define CURVE_UI_POINTS 72
#define CURVE_OUTBUF 2048
#define CURVE_MAX_FILE_BYTES (1024u * 1024u)
#define CURVE_FOOTER_RESERVE 128
#define CURVE_DEFAULT_DIR "/log_data/scourge/battery"

#define CURVE_MASK_TEMP 0x01
#define CURVE_MASK_AMBIENT 0x02
#define CURVE_MASK_HEAT 0x04
#define CURVE_MASK_PRECOND 0x08
#define CURVE_MASK_SOC 0x10
#define CURVE_MASK_CHARGE_KW 0x20
#define CURVE_MASK_FLAGS 0x40

#define CURVE_FLAG_AMBIENT_VALID 0x0001
#define CURVE_FLAG_HEAT_VALID 0x0002
#define CURVE_FLAG_HEAT_TRUSTED 0x0004
#define CURVE_FLAG_CHARGING 0x0008
#define CURVE_FLAG_CHARGE_KW_VALID 0x0010
#define CURVE_FLAG_PRECOND_ACTIVE 0x0020
#define CURVE_FLAG_BATT_VALID 0x0040
#define CURVE_FLAG_SOC_VALID 0x0080

#define CURVE_EVT_START 1
#define CURVE_EVT_HEATER_ON 2
#define CURVE_EVT_HEATER_OFF 3
#define CURVE_EVT_TARGET 4
#define CURVE_EVT_CHARGE_START 5
#define CURVE_EVT_CHARGE_STOP 6
#define CURVE_EVT_RESTART 7

#define CURVE_END_NORMAL 0
#define CURVE_END_TARGET 1
#define CURVE_END_INACTIVE 2
#define CURVE_END_SHUTDOWN 3
#define CURVE_END_INTERRUPTED 4
#define CURVE_END_CAP 5

#define CURVE_STATE_DISABLED 0
#define CURVE_STATE_OK 1
#define CURVE_STATE_ERROR 2

#define CURVE_FNV_OFFSET 2166136261u
#define CURVE_FNV_PRIME 16777619u

typedef struct {
    int64_t elapsed_ms;
    int8_t temp_c;
    int16_t ambient_dc;
    uint16_t heat_w;
    uint8_t precond_raw;
    uint16_t soc_dpct;
    uint16_t charge_kw_dc;
    uint16_t flags;
} curve_point_t;

typedef struct {
    int kind;
    int state;
    int fd;
    bool active;
    bool have_session;
    bool complete;
    bool write_capped;
    char dir[640];
    char path[1024];
    int64_t wall_start_ms;
    int64_t mono_start_ms;
    int64_t last_record_mono_ms;
    int64_t last_sample_mono_ms;
    int64_t end_wall_ms;
    int64_t end_mono_ms;
    int64_t last_flush_mono_ms;
    uint64_t records;
    uint64_t file_bytes;
    uint32_t hash;
    uint8_t out[CURVE_OUTBUF];
    size_t out_len;
    bool have_prev;
    int8_t prev_temp;
    int16_t prev_ambient_dc;
    uint16_t prev_heat_w;
    uint8_t prev_precond;
    uint16_t prev_soc_dpct;
    uint16_t prev_charge_kw_dc;
    uint16_t prev_flags;
    int8_t start_temp;
    int8_t end_temp;
    uint16_t start_soc_dpct;
    uint16_t end_soc_dpct;
    double energy_wh;
    uint16_t peak_power;      /* preheat W, charge 0.1 kW */
    uint8_t end_reason;
    bool seen_target;
    int n_points;
    curve_point_t points[CURVE_MAX_POINTS];
    bool seen_charging;
} curve_session_t;

static char g_dir[512];
static char g_curve_dir[512];
static bool g_curve_dir_explicit;
static curve_session_t g_curve_pre;
static curve_session_t g_curve_charge;
static int64_t g_curve_charge_last_on_ms;
static uint64_t g_curve_seq;
static charge_cell_t g_charge[ST_TEMP_BINS][ST_SOC_BINS];
static preheat_bin_t g_pre[ST_AMB_BINS][ST_PRE_BINS];
static preheat_bin_t g_pre_any[ST_PRE_BINS];
static charge_session_t g_cs;
static preheat_session_t g_ps;
static bool g_loaded;
static bool g_state_ok = true;
static int g_model_version;
static int64_t g_stats_sessions;
static int64_t g_stats_samples;
static uint64_t g_next_seq;
static uint64_t g_last_seq;
static int64_t g_charge_kw;
static bool g_charge_kw_valid;
static double g_ambient_c;
static bool g_ambient_valid;
static double g_heat_w;
static bool g_heat_w_valid;
static bool g_heat_trusted;
static int64_t g_env_set_ms;
static int g_last_temp;
static double g_last_soc;
static bool g_last_batt_valid;
static bool g_last_soc_valid;
static int g_last_pred_kw = -1;
static int g_last_pred_21_kw = -1;
static int g_last_pred_n;
static int g_last_pred_21_n;
static char g_last_pred_source[24] = "none";
static char g_last_pred_21_source[24] = "none";
static int g_last_eta_s = -1;
static int g_last_eta_low_s = -1;
static int g_last_eta_high_s = -1;
static char g_last_eta_source[24] = "none";

static void clear_charge_grid(void);

static int clampi(int v, int lo, int hi)
{
    return v < lo ? lo : (v > hi ? hi : v);
}

static int temp_idx(int c)
{
    if (c < ST_TEMP_MIN || c >= ST_TEMP_MIN + ST_TEMP_BINS) return -1;
    return c - ST_TEMP_MIN;
}

static int soc_idx(double pct)
{
    if (!isfinite(pct) || pct < 0.0 || pct > 100.0) return -1;
    return clampi((int)(pct / 5.0), 0, ST_SOC_BINS - 1);
}

static int power_idx(double kw)
{
    if (!isfinite(kw) || kw < 0 || kw > 250) return -1;
    return clampi((int)(kw / 5.0), 0, ST_POWER_BINS - 1);
}

static int amb_idx(double c)
{
    return clampi((int)((c - ST_AMB_MIN) / ST_AMB_STEP), 0, 6);
}

static int pre_idx(int c)
{
    return clampi(c - ST_PRE_MIN, 0, ST_PRE_BINS - 1);
}

static bool precond_active(int raw)
{
    return raw == 0x05 || raw == 0x10 || raw == 0x15;
}

static int64_t now_wall(void)
{
    return (int64_t)time(NULL) * 1000;
}

static void path_join(char *out, size_t n, const char *name)
{
    snprintf(out, n, "%s/%s", g_dir, name);
}

static bool ensure_dir(void)
{
    if (g_dir[0] == '\0') return false;
    if (mkdir(g_dir, 0755) < 0 && errno != EEXIST) {
        g_state_ok = false;
        return false;
    }
    return true;
}

/* ---- curve log helpers ------------------------------------------------ */

static void fnv_update(uint32_t *hash, const void *data, size_t n)
{
    const uint8_t *p = data;
    for (size_t i = 0; i < n; i++) {
        *hash ^= p[i];
        *hash *= CURVE_FNV_PRIME;
    }
}

static uint8_t *put_u16le(uint8_t *p, uint16_t v)
{
    p[0] = (uint8_t)(v & 0xff);
    p[1] = (uint8_t)((v >> 8) & 0xff);
    return p + 2;
}

static uint8_t *put_u32le(uint8_t *p, uint32_t v)
{
    for (int i = 0; i < 4; i++) p[i] = (uint8_t)((v >> (8 * i)) & 0xff);
    return p + 4;
}

static uint8_t *put_u64le(uint8_t *p, uint64_t v)
{
    for (int i = 0; i < 8; i++) p[i] = (uint8_t)((v >> (8 * i)) & 0xff);
    return p + 8;
}

static bool get_u16le(const uint8_t **pp, const uint8_t *end, uint16_t *out)
{
    const uint8_t *p = *pp;
    if (end - p < 2) return false;
    *out = (uint16_t)p[0] | ((uint16_t)p[1] << 8);
    *pp = p + 2;
    return true;
}

static bool get_u32le(const uint8_t **pp, const uint8_t *end, uint32_t *out)
{
    const uint8_t *p = *pp;
    if (end - p < 4) return false;
    uint32_t v = 0;
    for (int i = 0; i < 4; i++) v |= (uint32_t)p[i] << (8 * i);
    *out = v;
    *pp = p + 4;
    return true;
}

static bool get_u64le(const uint8_t **pp, const uint8_t *end, uint64_t *out)
{
    const uint8_t *p = *pp;
    if (end - p < 8) return false;
    uint64_t v = 0;
    for (int i = 0; i < 8; i++) v |= (uint64_t)p[i] << (8 * i);
    *out = v;
    *pp = p + 8;
    return true;
}

static uint8_t *put_varint(uint8_t *p, uint64_t v)
{
    while (v >= 0x80) {
        *p++ = (uint8_t)(v | 0x80);
        v >>= 7;
    }
    *p++ = (uint8_t)v;
    return p;
}

static bool get_varint(const uint8_t **pp, const uint8_t *end, uint64_t *out)
{
    uint64_t v = 0;
    unsigned shift = 0;
    const uint8_t *p = *pp;
    while (p < end && shift < 64) {
        uint8_t b = *p++;
        v |= (uint64_t)(b & 0x7f) << shift;
        if (!(b & 0x80)) {
            *pp = p;
            *out = v;
            return true;
        }
        shift += 7;
    }
    return false;
}

static bool path_join2(char *out, size_t n, const char *a, const char *b)
{
    size_t la = strlen(a), lb = strlen(b);
    if (la + 1 + lb + 1 > n) return false;
    memcpy(out, a, la);
    out[la] = '/';
    memcpy(out + la + 1, b, lb + 1);
    return true;
}

static bool curve_write_all(int fd, const uint8_t *buf, size_t n)
{
    size_t off = 0;
    while (off < n) {
        ssize_t w = write(fd, buf + off, n - off);
        if (w < 0) {
            if (errno == EINTR) continue;
            return false;
        }
        if (w == 0) return false;
        off += (size_t)w;
    }
    return true;
}

static bool mkdir_p(const char *path)
{
    char tmp[512];
    if (!path || !path[0] || strlen(path) >= sizeof(tmp)) return false;
    snprintf(tmp, sizeof(tmp), "%s", path);
    size_t len = strlen(tmp);
    while (len > 1 && tmp[len - 1] == '/') tmp[--len] = '\0';
    for (char *p = tmp + 1; *p; p++) {
        if (*p != '/') continue;
        *p = '\0';
        if (mkdir(tmp, 0755) < 0 && errno != EEXIST) return false;
        *p = '/';
    }
    if (mkdir(tmp, 0755) < 0 && errno != EEXIST) return false;
    struct stat st;
    return stat(tmp, &st) == 0 && S_ISDIR(st.st_mode);
}

static const char *curve_kind_name(int kind)
{
    return kind == CURVE_KIND_PREHEAT ? "preheat" : "charge";
}

static void curve_reset_one(curve_session_t *s, int kind)
{
    if (s->active && s->fd >= 0) close(s->fd);
    memset(s, 0, sizeof(*s));
    s->kind = kind;
    s->fd = -1;
    s->state = CURVE_STATE_DISABLED;
    s->end_reason = CURVE_END_INTERRUPTED;
}

static void curve_reset_all(void)
{
    curve_reset_one(&g_curve_pre, CURVE_KIND_PREHEAT);
    curve_reset_one(&g_curve_charge, CURVE_KIND_CHARGE);
}

static unsigned long long curve_prune_sessions(int starting_kind);

static bool curve_flush(curve_session_t *s, int64_t mono_ms, bool force)
{
    if (s->fd < 0 || s->out_len == 0) return true;
    if (!force && s->out_len < CURVE_OUTBUF - 64 &&
        mono_ms - s->last_flush_mono_ms < CURVE_FLUSH_MS)
        return true;
    if (!curve_write_all(s->fd, s->out, s->out_len)) {
        s->state = CURVE_STATE_ERROR;
        s->out_len = 0;
        return false;
    }
    s->out_len = 0;
    s->last_flush_mono_ms = mono_ms;
    unsigned long long total = curve_prune_sessions(-1);
    if (total > CURVE_MAX_TOTAL_BYTES - 64) s->write_capped = true;
    return true;
}

static bool curve_append_bytes(curve_session_t *s, const uint8_t *data,
                               size_t n, bool hash_it)
{
    if (s->fd < 0 || s->state != CURVE_STATE_OK) return false;
    if (n > sizeof(s->out)) return false;
    if (s->out_len + n > sizeof(s->out)) {
        if (!curve_flush(s, s->last_record_mono_ms, true)) return false;
    }
    memcpy(s->out + s->out_len, data, n);
    s->out_len += n;
    s->file_bytes += n;
    if (hash_it) fnv_update(&s->hash, data, n);
    return true;
}

static void curve_append_point(curve_session_t *s, const curve_point_t *p)
{
    if (s->n_points >= CURVE_MAX_POINTS) {
        memmove(&s->points[0], &s->points[1],
                sizeof(s->points[0]) * (CURVE_MAX_POINTS - 1));
        s->n_points = CURVE_MAX_POINTS - 1;
    }
    s->points[s->n_points++] = *p;
}

static uint16_t curve_flags_from_input(const stats_input_t *in)
{
    uint16_t f = 0;
    if (in->ambient_valid) f |= CURVE_FLAG_AMBIENT_VALID;
    if (in->heat_w_valid) f |= CURVE_FLAG_HEAT_VALID;
    if (in->heat_trusted) f |= CURVE_FLAG_HEAT_TRUSTED;
    if (in->charging) f |= CURVE_FLAG_CHARGING;
    if (in->charge_kw_valid) f |= CURVE_FLAG_CHARGE_KW_VALID;
    if (precond_active(in->precond_raw)) f |= CURVE_FLAG_PRECOND_ACTIVE;
    if (in->batt_valid) f |= CURVE_FLAG_BATT_VALID;
    if (in->soc_valid) f |= CURVE_FLAG_SOC_VALID;
    return f;
}

static int8_t curve_temp_i8(const stats_input_t *in)
{
    if (!in->batt_valid) return 0;
    if (in->batt_min_c < -120) return -120;
    if (in->batt_min_c > 120) return 120;
    return (int8_t)in->batt_min_c;
}

static uint16_t curve_soc_dpct(const stats_input_t *in)
{
    if (!in->soc_valid || !isfinite(in->soc_pct) ||
        in->soc_pct < 0.0 || in->soc_pct > 100.0)
        return 0;
    return (uint16_t)lround(in->soc_pct * 10.0);
}

static curve_point_t curve_make_point(curve_session_t *s,
                                      const stats_input_t *in)
{
    curve_point_t p;
    memset(&p, 0, sizeof(p));
    p.elapsed_ms = in->now_ms - s->mono_start_ms;
    if (p.elapsed_ms < 0) p.elapsed_ms = 0;
    p.temp_c = in->batt_valid ? curve_temp_i8(in)
                              : (s->have_prev ? s->prev_temp : 0);
    if (in->ambient_valid && isfinite(in->ambient_c)) {
        long v = lround(in->ambient_c * 10.0);
        if (v < -32768) v = -32768;
        if (v > 32767) v = 32767;
        p.ambient_dc = (int16_t)v;
    } else if (s->have_prev) {
        p.ambient_dc = s->prev_ambient_dc;
    }
    if (in->heat_w_valid && isfinite(in->heat_w) && in->heat_w >= 0) {
        double w = in->heat_w;
        if (w > 65535.0) w = 65535.0;
        p.heat_w = (uint16_t)lround(w);
    } else if (s->have_prev) {
        p.heat_w = s->prev_heat_w;
    }
    if (in->precond_raw < 0) p.precond_raw = 0;
    else if (in->precond_raw > 255) p.precond_raw = 255;
    else p.precond_raw = (uint8_t)in->precond_raw;
    p.soc_dpct = in->soc_valid ? curve_soc_dpct(in)
                               : (s->have_prev ? s->prev_soc_dpct : 0);
    if (in->charge_kw_valid && isfinite(in->charge_kw) && in->charge_kw >= 0) {
        double kw = in->charge_kw;
        if (kw > 250.0) kw = 250.0;
        p.charge_kw_dc = (uint16_t)lround(kw * 10.0);
    } else if (s->have_prev) {
        p.charge_kw_dc = s->prev_charge_kw_dc;
    }
    p.flags = curve_flags_from_input(in);
    return p;
}

static void curve_emit_event(curve_session_t *s, int64_t mono_ms,
                             uint8_t code, uint8_t detail)
{
    if (!s->active || s->fd < 0 || s->write_capped) return;
    if (s->file_bytes + 64 > CURVE_MAX_FILE_BYTES - CURVE_FOOTER_RESERVE) {
        s->write_capped = true;
        return;
    }
    uint8_t buf[16];
    uint8_t *p = buf;
    *p++ = 1;
    int64_t dt = mono_ms - s->last_record_mono_ms;
    if (dt < 0) dt = 0;
    p = put_varint(p, (uint64_t)dt);
    *p++ = code;
    *p++ = detail;
    if (!curve_append_bytes(s, buf, (size_t)(p - buf), true)) return;
    s->last_record_mono_ms = mono_ms;
    s->records++;
    (void)curve_flush(s, mono_ms, true);
}

/* Record only the changed fields.  Returns true when a record was emitted. */
static bool curve_emit_sample(curve_session_t *s, const stats_input_t *in)
{
    if (!s->active || s->fd < 0 || s->write_capped) return false;
    curve_point_t p = curve_make_point(s, in);
    bool first = !s->have_prev;
    uint8_t mask = 0;
    if (first || p.temp_c != s->prev_temp) mask |= CURVE_MASK_TEMP;
    if (first || ((p.flags & CURVE_FLAG_AMBIENT_VALID) &&
                  (!(s->prev_flags & CURVE_FLAG_AMBIENT_VALID) ||
                   llabs((long long)p.ambient_dc - s->prev_ambient_dc) >= 5)))
        mask |= CURVE_MASK_AMBIENT;
    if (first || ((p.flags & CURVE_FLAG_HEAT_VALID) &&
                  (!(s->prev_flags & CURVE_FLAG_HEAT_VALID) ||
                   llabs((long long)p.heat_w - s->prev_heat_w) >= 50)))
        mask |= CURVE_MASK_HEAT;
    if (first || p.precond_raw != s->prev_precond)
        mask |= CURVE_MASK_PRECOND;
    if (first || ((p.flags & CURVE_FLAG_SOC_VALID) &&
                  (!(s->prev_flags & CURVE_FLAG_SOC_VALID) ||
                   llabs((long long)p.soc_dpct - s->prev_soc_dpct) >= 5)))
        mask |= CURVE_MASK_SOC;
    if (first || ((p.flags & CURVE_FLAG_CHARGE_KW_VALID) &&
                  (!(s->prev_flags & CURVE_FLAG_CHARGE_KW_VALID) ||
                   llabs((long long)p.charge_kw_dc - s->prev_charge_kw_dc) >= 5)))
        mask |= CURVE_MASK_CHARGE_KW;
    if (first || p.flags != s->prev_flags) mask |= CURVE_MASK_FLAGS;

    if (mask == 0) {
        s->prev_flags = p.flags;
        return false;
    }
    if (s->file_bytes + 64 > CURVE_MAX_FILE_BYTES - CURVE_FOOTER_RESERVE) {
        s->write_capped = true;
        return false;
    }
    uint8_t buf[64];
    uint8_t *q = buf;
    *q++ = 0;
    int64_t dt = in->now_ms - s->last_record_mono_ms;
    if (dt < 0) dt = 0;
    q = put_varint(q, (uint64_t)dt);
    *q++ = mask;
    if (mask & CURVE_MASK_TEMP) {
        *q++ = (uint8_t)p.temp_c;
        s->prev_temp = p.temp_c;
    }
    if (mask & CURVE_MASK_AMBIENT) {
        q = put_u16le(q, (uint16_t)p.ambient_dc);
        s->prev_ambient_dc = p.ambient_dc;
    }
    if (mask & CURVE_MASK_HEAT) {
        q = put_u16le(q, p.heat_w);
        s->prev_heat_w = p.heat_w;
    }
    if (mask & CURVE_MASK_PRECOND) {
        *q++ = p.precond_raw;
        s->prev_precond = p.precond_raw;
    }
    if (mask & CURVE_MASK_SOC) {
        q = put_u16le(q, p.soc_dpct);
        s->prev_soc_dpct = p.soc_dpct;
    }
    if (mask & CURVE_MASK_CHARGE_KW) {
        q = put_u16le(q, p.charge_kw_dc);
        s->prev_charge_kw_dc = p.charge_kw_dc;
    }
    if (mask & CURVE_MASK_FLAGS) {
        q = put_u16le(q, p.flags);
        s->prev_flags = p.flags;
    }
    if (!curve_append_bytes(s, buf, (size_t)(q - buf), true)) return false;
    s->last_record_mono_ms = in->now_ms;
    s->records++;
    s->have_prev = true;
    return true;
}

static void curve_accumulate(curve_session_t *s, const stats_input_t *in,
                             int64_t dt_ms)
{
    if (dt_ms <= 0) return;
    if (s->kind == CURVE_KIND_PREHEAT) {
        if (in->heat_w_valid && in->heat_trusted && in->heat_w > 0) {
            double wh = in->heat_w * (double)dt_ms / 3600000.0;
            if (isfinite(wh) && wh > 0) {
                double total = s->energy_wh + wh;
                if (total > 4294967295.0) total = 4294967295.0;
                s->energy_wh = total;
            }
            double w = in->heat_w > 65535.0 ? 65535.0 : in->heat_w;
            uint16_t peak = (uint16_t)lround(w);
            if (peak > s->peak_power) s->peak_power = peak;
        }
    } else if (in->charging && in->charge_kw_valid && in->charge_kw > 0) {
        double wh = in->charge_kw * 1000.0 * (double)dt_ms / 3600000.0;
        if (isfinite(wh) && wh > 0) {
            double total = s->energy_wh + wh;
            if (total > 4294967295.0) total = 4294967295.0;
            s->energy_wh = total;
        }
        double kw = in->charge_kw > 250.0 ? 250.0 : in->charge_kw;
        uint16_t peak = (uint16_t)lround(kw * 10.0);
        if (peak > s->peak_power) s->peak_power = peak;
    }
    if (in->batt_valid) s->end_temp = curve_temp_i8(in);
    if (in->soc_valid) s->end_soc_dpct = curve_soc_dpct(in);
}

static uint32_t curve_energy_u32(const curve_session_t *s)
{
    double v = s->energy_wh;
    if (!isfinite(v) || v <= 0) return 0;
    if (v >= 4294967295.0) return 4294967295u;
    return (uint32_t)lround(v);
}

/* Remove old .sbc files: at most CURVE_MAX_SESSIONS per kind and the total
 * byte cap across both kinds.  The active file of either kind is never
 * selected for deletion. */
typedef struct {
    char path[1024];
    long long mtime;
    unsigned long long size;
    int kind;
} curve_file_t;

static int curve_file_cmp(const void *a, const void *b)
{
    const curve_file_t *x = a, *y = b;
    if (x->mtime != y->mtime) return x->mtime < y->mtime ? -1 : 1;
    return strcmp(x->path, y->path);
}

static bool curve_is_active_path(const char *path)
{
    if (g_curve_pre.active && !strcmp(g_curve_pre.path, path)) return true;
    if (g_curve_charge.active && !strcmp(g_curve_charge.path, path)) return true;
    return false;
}

static unsigned long long curve_prune_sessions(int starting_kind)
{
    curve_file_t files[128];
    int count = 0;
    int kind_count[3] = {0, 0, 0};
    unsigned long long total = 0;
    for (int k = CURVE_KIND_PREHEAT; k <= CURVE_KIND_CHARGE; k++) {
        char dpath[600];
        if (!path_join2(dpath, sizeof(dpath), g_curve_dir, curve_kind_name(k)))
            continue;
        DIR *d = opendir(dpath);
        if (!d) continue;
        struct dirent *de;
        while ((de = readdir(d)) != NULL) {
            size_t nl = strlen(de->d_name);
            if (nl < 4 || strcmp(de->d_name + nl - 4, ".sbc") != 0)
                continue;
            if (count >= (int)(sizeof(files) / sizeof(files[0]))) break;
            char path[1024];
            if (!path_join2(path, sizeof(path), dpath, de->d_name)) continue;
            struct stat st;
            if (stat(path, &st) != 0 || !S_ISREG(st.st_mode)) continue;
            if (strlen(path) >= sizeof(files[count].path)) continue;
            snprintf(files[count].path, sizeof(files[count].path), "%s", path);
            files[count].mtime = (long long)st.st_mtime;
            files[count].size = (unsigned long long)st.st_size;
            files[count].kind = k;
            kind_count[k]++;
            total += files[count].size;
            count++;
        }
        closedir(d);
    }
    if (count == 0) return 0;
    qsort(files, (size_t)count, sizeof(files[0]), curve_file_cmp);
    bool alive[128];
    for (int i = 0; i < count; i++) alive[i] = true;
    bool progress = true;
    while (progress) {
        progress = false;
        for (int i = 0; i < count; i++) {
            if (!alive[i]) continue;
            if (curve_is_active_path(files[i].path)) continue;
            int limit = (files[i].kind == starting_kind)
                        ? CURVE_MAX_SESSIONS - 1 : CURVE_MAX_SESSIONS;
            bool over_kind = kind_count[files[i].kind] > limit;
            bool over_total = total + 64 > CURVE_MAX_TOTAL_BYTES && count > 1;
            if (!over_kind && !over_total) continue;
            if (unlink(files[i].path) == 0) {
                kind_count[files[i].kind]--;
                if (total >= files[i].size) total -= files[i].size;
                else total = 0;
                count--;
            }
            /* Never retry the same path in this pass, whether it was removed
             * or cannot be removed (e.g. a permission error). */
            alive[i] = false;
            progress = true;
            break;
        }
    }
    return total;
}

static bool curve_dirs_ready(void)
{
    if (!g_curve_dir[0]) return false;
    if (!mkdir_p(g_curve_dir)) return false;
    char p[600], c[600];
    snprintf(p, sizeof(p), "%s/preheat", g_curve_dir);
    snprintf(c, sizeof(c), "%s/charge", g_curve_dir);
    if (!mkdir_p(p) || !mkdir_p(c)) return false;
    return true;
}

static void curve_set_state_dirs(void)
{
    if (!curve_dirs_ready()) {
        g_curve_pre.state = CURVE_STATE_ERROR;
        g_curve_charge.state = CURVE_STATE_ERROR;
        return;
    }
    snprintf(g_curve_pre.dir, sizeof(g_curve_pre.dir), "%s/preheat", g_curve_dir);
    snprintf(g_curve_charge.dir, sizeof(g_curve_charge.dir), "%s/charge",
             g_curve_dir);
    g_curve_pre.state = CURVE_STATE_OK;
    g_curve_charge.state = CURVE_STATE_OK;
}

static int64_t curve_wall_ms(void)
{
    return (int64_t)time(NULL) * 1000;
}

static bool curve_open_file(curve_session_t *s, int64_t wall_ms, int64_t mono_ms)
{
    (void)curve_prune_sessions(s->kind);
    for (int attempt = 0; attempt < 8; attempt++) {
        uint64_t seq = ++g_curve_seq;
        snprintf(s->path, sizeof(s->path), "%s/%013lld-%020llu.sbc",
                 s->dir, (long long)(wall_ms / 1000),
                 (unsigned long long)seq);
        int fd = open(s->path, O_WRONLY | O_CREAT | O_EXCL | O_CLOEXEC, 0644);
        if (fd >= 0) {
            s->fd = fd;
            s->wall_start_ms = wall_ms;
            s->mono_start_ms = mono_ms;
            s->last_record_mono_ms = mono_ms;
            s->last_sample_mono_ms = mono_ms;
            s->last_flush_mono_ms = mono_ms;
            s->records = 0;
            s->file_bytes = 32;
            s->write_capped = false;
            s->hash = CURVE_FNV_OFFSET;
            s->out_len = 0;
            s->have_prev = false;
            s->prev_temp = 0;
            s->prev_ambient_dc = 0;
            s->prev_heat_w = 0;
            s->prev_precond = 0;
            s->prev_soc_dpct = 0;
            s->prev_charge_kw_dc = 0;
            s->prev_flags = 0;
            s->start_temp = 0;
            s->end_temp = 0;
            s->start_soc_dpct = 0;
            s->end_soc_dpct = 0;
            s->energy_wh = 0;
            s->peak_power = 0;
            s->end_reason = CURVE_END_INTERRUPTED;
            s->seen_target = false;
            s->seen_charging = false;
            s->n_points = 0;
            s->complete = false;
            s->have_session = true;
            uint8_t hdr[32];
            memset(hdr, 0, sizeof(hdr));
            hdr[0] = 'S'; hdr[1] = 'B'; hdr[2] = 'C'; hdr[3] = 'L';
            hdr[4] = CURVE_VERSION;
            hdr[5] = (uint8_t)s->kind;
            put_u64le(hdr + 8, (uint64_t)wall_ms);
            put_u64le(hdr + 16, (uint64_t)mono_ms);
            put_u64le(hdr + 24, (uint64_t)seq);
            fnv_update(&s->hash, hdr, sizeof(hdr));
            if (!curve_write_all(s->fd, hdr, sizeof(hdr))) {
                close(s->fd);
                s->fd = -1;
                s->state = CURVE_STATE_ERROR;
                return false;
            }
            return true;
        }
        if (errno != EEXIST) break;
    }
    s->state = CURVE_STATE_ERROR;
    return false;
}

static bool curve_session_start(curve_session_t *s, const stats_input_t *in)
{
    if (s->active) return true;
    if (s->state != CURVE_STATE_OK) return false;
    int64_t wall = curve_wall_ms();
    if (!curve_open_file(s, wall, in->now_ms)) return false;
    s->active = true;
    s->start_temp = curve_temp_i8(in);
    s->end_temp = s->start_temp;
    s->start_soc_dpct = curve_soc_dpct(in);
    s->end_soc_dpct = s->start_soc_dpct;
    curve_emit_event(s, in->now_ms, CURVE_EVT_START, (uint8_t)s->kind);
    curve_point_t p = curve_make_point(s, in);
    if (s->kind == CURVE_KIND_CHARGE)
        s->seen_charging = (p.flags & CURVE_FLAG_CHARGING) != 0;
    if (s->kind == CURVE_KIND_PREHEAT) {
        if ((p.flags & CURVE_FLAG_HEAT_VALID) &&
            (p.flags & CURVE_FLAG_HEAT_TRUSTED) && p.heat_w > s->peak_power)
            s->peak_power = p.heat_w;
    } else if ((p.flags & CURVE_FLAG_CHARGING) &&
               (p.flags & CURVE_FLAG_CHARGE_KW_VALID) &&
               p.charge_kw_dc > s->peak_power) {
        s->peak_power = p.charge_kw_dc;
    }
    (void)curve_emit_sample(s, in);
    curve_append_point(s, &p);
    s->last_sample_mono_ms = in->now_ms;
    (void)curve_flush(s, in->now_ms, true);
    return true;
}

static void curve_session_sample(curve_session_t *s, const stats_input_t *in,
                                 bool force_now)
{
    if (!s->active) return;
    int64_t now = in->now_ms;
    int64_t dt = now - s->last_sample_mono_ms;
    if (!force_now && dt < CURVE_SAMPLE_MS) return;
    if (dt < 0) dt = 0;
    curve_accumulate(s, in, dt);
    curve_point_t p = curve_make_point(s, in);
    if (s->kind == CURVE_KIND_PREHEAT && in->batt_valid &&
        p.temp_c >= 21 && !s->seen_target) {
        s->seen_target = true;
        curve_emit_event(s, now, CURVE_EVT_TARGET, 21);
    }
    if (s->kind == CURVE_KIND_CHARGE) {
        bool charging = (p.flags & CURVE_FLAG_CHARGING) != 0;
        if (charging != s->seen_charging) {
            s->seen_charging = charging;
            curve_emit_event(s, now, charging ? CURVE_EVT_CHARGE_START
                                              : CURVE_EVT_CHARGE_STOP,
                             charging ? 1 : 0);
        }
    }
    (void)curve_emit_sample(s, in);
    curve_append_point(s, &p);
    s->last_sample_mono_ms = now;
    (void)curve_flush(s, now, false);
}

static void curve_session_end(curve_session_t *s, const stats_input_t *in,
                              uint8_t reason)
{
    if (!s->active) return;
    if (s->fd < 0) {
        s->active = false;
        return;
    }
    if (s->write_capped) reason = CURVE_END_CAP;
    int64_t now = in ? in->now_ms : s->last_sample_mono_ms;
    if (in) {
        int64_t dt = now - s->last_sample_mono_ms;
        if (dt > 0) curve_accumulate(s, in, dt);
        if (in->batt_valid) s->end_temp = curve_temp_i8(in);
        if (in->soc_valid) s->end_soc_dpct = curve_soc_dpct(in);
        (void)curve_emit_sample(s, in);
        curve_point_t p = curve_make_point(s, in);
        if (s->n_points == 0 ||
            s->points[s->n_points - 1].elapsed_ms != p.elapsed_ms)
            curve_append_point(s, &p);
        s->last_sample_mono_ms = now;
    }
    uint8_t ftmp[64];
    uint8_t *q = ftmp;
    *q++ = 2;
    int64_t dt = now - s->last_record_mono_ms;
    if (dt < 0) dt = 0;
    q = put_varint(q, (uint64_t)dt);
    int64_t wall_end = curve_wall_ms();
    q = put_u64le(q, (uint64_t)wall_end);
    q = put_u64le(q, (uint64_t)now);
    *q++ = reason;
    *q++ = 1; /* complete */
    *q++ = (uint8_t)s->start_temp;
    *q++ = (uint8_t)s->end_temp;
    q = put_u16le(q, s->start_soc_dpct);
    q = put_u16le(q, s->end_soc_dpct);
    q = put_u32le(q, curve_energy_u32(s));
    q = put_u16le(q, s->peak_power);
    q = put_u32le(q, (uint32_t)s->records);
    fnv_update(&s->hash, ftmp, (size_t)(q - ftmp));
    uint8_t chk[4];
    put_u32le(chk, s->hash);
    bool ok = curve_append_bytes(s, ftmp, (size_t)(q - ftmp), false);
    if (ok) ok = curve_append_bytes(s, chk, sizeof(chk), false);
    if (ok) ok = curve_flush(s, now, true);
    if (s->fd >= 0) {
        if (ok && fsync(s->fd) != 0) ok = false;
        close(s->fd);
    }
    s->fd = -1;
    s->active = false;
    s->complete = ok && s->state == CURVE_STATE_OK;
    if (!s->complete) s->state = CURVE_STATE_ERROR;
    s->end_reason = reason;
    s->end_mono_ms = now;
    s->end_wall_ms = wall_end;
}

/* Decode a session file into memory.  Used to keep the last curve visible
 * after a daemon restart.  A torn tail is accepted as incomplete. */
static bool curve_decode_file(curve_session_t *s, const char *path)
{
    int fd = open(path, O_RDONLY | O_CLOEXEC);
    if (fd < 0) return false;
    struct stat st;
    if (fstat(fd, &st) != 0 || !S_ISREG(st.st_mode) ||
        st.st_size < 32 ||
        st.st_size > (off_t)(CURVE_MAX_FILE_BYTES + 256)) {
        close(fd);
        return false;
    }
    size_t len = (size_t)st.st_size;
    uint8_t *buf = malloc(len);
    if (!buf) { close(fd); return false; }
    size_t got = 0;
    while (got < len) {
        ssize_t r = read(fd, buf + got, len - got);
        if (r <= 0) break;
        got += (size_t)r;
    }
    close(fd);
    if (got != len || buf[0] != 'S' || buf[1] != 'B' || buf[2] != 'C' ||
        buf[3] != 'L' || buf[4] != CURVE_VERSION || buf[5] != s->kind) {
        free(buf);
        return false;
    }
    uint64_t wall_start = 0, mono_start = 0, seq = 0;
    const uint8_t *p = buf + 8;
    const uint8_t *end = buf + len;
    if (!get_u64le(&p, end, &wall_start) ||
        !get_u64le(&p, end, &mono_start) ||
        !get_u64le(&p, end, &seq) ||
        wall_start > (uint64_t)INT64_MAX ||
        mono_start > (uint64_t)INT64_MAX) {
        free(buf);
        return false;
    }
    p = buf + 32;
    int8_t temp = 0;
    int16_t ambient_dc = 0;
    uint16_t heat_w = 0;
    uint8_t precond = 0;
    uint16_t soc_dpct = 0;
    uint16_t charge_kw_dc = 0;
    uint16_t flags = 0;
    int64_t last_mono = (int64_t)mono_start;
    bool complete = false;
    uint32_t records = 0;
    uint8_t end_reason = CURVE_END_INTERRUPTED;
    int8_t footer_start_temp = 0, footer_end_temp = 0;
    uint16_t footer_start_soc = 0, footer_end_soc = 0;
    uint32_t footer_energy = 0;
    uint16_t footer_peak = 0;
    int64_t end_mono = (int64_t)mono_start;
    int64_t end_wall = (int64_t)wall_start;
    bool have_first = false;
    bool have_last = false;
    bool footer_parsed = false;
    int8_t first_temp = 0;
    int8_t last_temp = 0;
    uint16_t first_soc = 0;
    uint16_t last_soc = 0;
    uint32_t footer_records = 0;
    while (p < end) {
        uint8_t type = *p++;
        uint64_t dt = 0;
        if (!get_varint(&p, end, &dt)) break;
        if (last_mono < 0 || dt > (uint64_t)(INT64_MAX - last_mono)) break;
        last_mono += (int64_t)dt;
        if (type == 0) {
            if (p >= end) break;
            uint8_t mask = *p++;
            bool ok = true;
            if (ok && (mask & CURVE_MASK_TEMP)) {
                if (end - p < 1) ok = false;
                else temp = (int8_t)*p++;
            }
            if (ok && (mask & CURVE_MASK_AMBIENT)) {
                uint16_t v;
                ok = get_u16le(&p, end, &v);
                if (ok) ambient_dc = (int16_t)v;
            }
            if (ok && (mask & CURVE_MASK_HEAT)) {
                uint16_t v;
                ok = get_u16le(&p, end, &v);
                if (ok) heat_w = v;
            }
            if (ok && (mask & CURVE_MASK_PRECOND)) {
                if (end - p < 1) ok = false;
                else precond = *p++;
            }
            if (ok && (mask & CURVE_MASK_SOC)) {
                uint16_t v;
                ok = get_u16le(&p, end, &v);
                if (ok) soc_dpct = v;
            }
            if (ok && (mask & CURVE_MASK_CHARGE_KW)) {
                uint16_t v;
                ok = get_u16le(&p, end, &v);
                if (ok) charge_kw_dc = v;
            }
            if (ok && (mask & CURVE_MASK_FLAGS)) {
                uint16_t v;
                ok = get_u16le(&p, end, &v);
                if (ok) flags = v;
            }
            if (!ok) break;
            curve_point_t pt;
            memset(&pt, 0, sizeof(pt));
            pt.elapsed_ms = last_mono - (int64_t)mono_start;
            pt.temp_c = temp;
            pt.ambient_dc = ambient_dc;
            pt.heat_w = heat_w;
            pt.precond_raw = precond;
            pt.soc_dpct = soc_dpct;
            pt.charge_kw_dc = charge_kw_dc;
            pt.flags = flags;
            if (pt.elapsed_ms < 0) pt.elapsed_ms = 0;
            if (!have_first) {
                have_first = true;
                first_temp = temp;
                first_soc = soc_dpct;
            }
            have_last = true;
            last_temp = temp;
            last_soc = soc_dpct;
            curve_append_point(s, &pt);
            records++;
            end_mono = last_mono;
            end_wall = (int64_t)wall_start + (last_mono - (int64_t)mono_start);
        } else if (type == 1) {
            if (end - p < 2) break;
            p += 2;
        } else if (type == 2) {
            uint64_t wall_end_u, mono_end_u;
            if (end - p < 32) break;
            const uint8_t *chk_pos = NULL;
            if (!get_u64le(&p, end, &wall_end_u) ||
                !get_u64le(&p, end, &mono_end_u)) break;
            if (end - p < 1 + 1 + 1 + 1 + 2 + 2 + 4 + 2 + 4 + 4) break;
            end_reason = *p++;
            (void)*p++; /* complete flag */
            footer_start_temp = (int8_t)*p++;
            footer_end_temp = (int8_t)*p++;
            uint16_t v16;
            if (!get_u16le(&p, end, &v16)) break;
            footer_start_soc = v16;
            if (!get_u16le(&p, end, &v16)) break;
            footer_end_soc = v16;
            uint32_t v32;
            if (!get_u32le(&p, end, &v32)) break;
            footer_energy = v32;
            if (!get_u16le(&p, end, &v16)) break;
            footer_peak = v16;
            if (!get_u32le(&p, end, &v32)) break;
            footer_records = v32;
            chk_pos = p;
            uint32_t stored;
            if (!get_u32le(&p, end, &stored)) break;
            uint32_t hash = CURVE_FNV_OFFSET;
            fnv_update(&hash, buf, (size_t)(chk_pos - buf));
            complete = (hash == stored);
            if (complete) {
                footer_parsed = true;
                end_mono = (int64_t)mono_end_u;
                end_wall = (int64_t)wall_end_u;
                records = footer_records;
            } else {
                end_reason = CURVE_END_INTERRUPTED;
            }
            break;
        } else {
            break;
        }
    }
    s->have_session = true;
    s->active = false;
    s->fd = -1;
    s->complete = complete;
    s->wall_start_ms = (int64_t)wall_start;
    s->mono_start_ms = (int64_t)mono_start;
    s->end_mono_ms = end_mono;
    s->end_wall_ms = end_wall;
    s->last_record_mono_ms = end_mono;
    s->last_sample_mono_ms = end_mono;
    s->records = records;
    s->end_reason = end_reason;
    s->start_temp = footer_parsed ? footer_start_temp
                                  : (have_first ? first_temp : 0);
    s->end_temp = footer_parsed ? footer_end_temp
                                : (have_last ? last_temp
                                             : (have_first ? first_temp : 0));
    s->start_soc_dpct = footer_parsed ? footer_start_soc
                                      : (have_first ? first_soc : 0);
    s->end_soc_dpct = footer_parsed ? footer_end_soc
                                    : (have_last ? last_soc
                                                 : (have_first ? first_soc : 0));
    s->energy_wh = footer_parsed ? (double)footer_energy : 0.0;
    s->peak_power = footer_parsed ? footer_peak : 0;
    s->seen_target = (s->kind == CURVE_KIND_PREHEAT && s->end_temp >= 21);
    if (complete && s->n_points > 0) {
        curve_point_t last = s->points[s->n_points - 1];
        last.elapsed_ms = end_mono - (int64_t)mono_start;
        if (last.elapsed_ms < 0) last.elapsed_ms = 0;
        last.temp_c = footer_end_temp;
        last.soc_dpct = footer_end_soc;
        curve_append_point(s, &last);
    }
    if (s->n_points > 0) {
        s->prev_temp = s->points[s->n_points - 1].temp_c;
        s->prev_ambient_dc = s->points[s->n_points - 1].ambient_dc;
        s->prev_heat_w = s->points[s->n_points - 1].heat_w;
        s->prev_precond = s->points[s->n_points - 1].precond_raw;
        s->prev_soc_dpct = s->points[s->n_points - 1].soc_dpct;
        s->prev_charge_kw_dc = s->points[s->n_points - 1].charge_kw_dc;
        s->prev_flags = s->points[s->n_points - 1].flags;
        s->have_prev = true;
    }
    (void)seq;
    (void)first_temp;
    (void)first_soc;
    free(buf);
    return true;
}

static void curve_load_latest(curve_session_t *s)
{
    if (s->state != CURVE_STATE_OK || !s->dir[0]) return;
    DIR *d = opendir(s->dir);
    if (!d) return;
    char names[64][128];
    int count = 0;
    struct dirent *de;
    while ((de = readdir(d)) != NULL) {
        size_t nl = strnlen(de->d_name, sizeof(names[0]));
        if (nl < 4 || nl >= sizeof(names[0]) ||
            strcmp(de->d_name + nl - 4, ".sbc") != 0) continue;
        if (count >= 64) break;
        memcpy(names[count], de->d_name, nl);
        names[count][nl] = '\0';
        count++;
    }
    closedir(d);
    for (int i = 0; i < count; i++) {
        for (int j = i + 1; j < count; j++) {
            if (strcmp(names[j], names[i]) > 0) {
                char tmp[128];
                memcpy(tmp, names[i], sizeof(tmp));
                memcpy(names[i], names[j], sizeof(names[i]));
                memcpy(names[j], tmp, sizeof(names[j]));
            }
        }
    }
    for (int i = 0; i < count; i++) {
        char path[1024];
        if (!path_join2(path, sizeof(path), s->dir, names[i])) continue;
        char saved_path[1024];
        memcpy(saved_path, path, sizeof(saved_path));
        if (curve_decode_file(s, path)) {
            memcpy(s->path, saved_path, sizeof(s->path));
            return;
        }
    }
}

static void curve_init_all(void)
{
    curve_reset_all();
    g_curve_charge_last_on_ms = 0;
    curve_set_state_dirs();
    if (g_curve_pre.state == CURVE_STATE_OK) curve_load_latest(&g_curve_pre);
    if (g_curve_charge.state == CURVE_STATE_OK)
        curve_load_latest(&g_curve_charge);
}

void stats_set_curve_dir(const char *dir)
{
    if (!dir || !dir[0]) {
        g_curve_dir[0] = '\0';
        g_curve_dir_explicit = false;
        return;
    }
    snprintf(g_curve_dir, sizeof(g_curve_dir), "%s", dir);
    g_curve_dir_explicit = true;
}

static void reset_state(void)
{
    g_loaded = false;
    clear_charge_grid();
    memset(g_pre, 0, sizeof(g_pre));
    memset(g_pre_any, 0, sizeof(g_pre_any));
    memset(&g_cs, 0, sizeof(g_cs));
    memset(&g_ps, 0, sizeof(g_ps));
    g_stats_sessions = 0;
    g_stats_samples = 0;
    g_next_seq = 0;
    g_last_seq = 0;
    g_model_version = 0;
    g_last_pred_kw = g_last_pred_21_kw = -1;
    g_last_pred_n = 0;
    g_last_pred_21_n = 0;
    snprintf(g_last_pred_source, sizeof(g_last_pred_source), "none");
    snprintf(g_last_pred_21_source, sizeof(g_last_pred_21_source), "none");
    g_last_eta_s = g_last_eta_low_s = g_last_eta_high_s = -1;
    snprintf(g_last_eta_source, sizeof(g_last_eta_source), "none");
    g_last_batt_valid = false;
    g_last_soc_valid = false;
    g_ambient_valid = false;
    g_heat_w_valid = false;
    g_heat_trusted = false;
    g_state_ok = true;
}

static charge_cell_t *cell_at(int ti, int si, bool allocate)
{
    charge_cell_t *c = &g_charge[ti][si];
    if (!c->hist && allocate) {
        c->hist = calloc(ST_POWER_BINS, sizeof(uint32_t));
        if (!c->hist) g_state_ok = false;
    }
    return c;
}

static void clear_charge_grid(void)
{
    for (int i = 0; i < ST_TEMP_BINS; i++)
        for (int j = 0; j < ST_SOC_BINS; j++) {
            free(g_charge[i][j].hist);
            g_charge[i][j].hist = NULL;
        }
    memset(g_charge, 0, sizeof(g_charge));
}

static uint32_t cell_quantile(const charge_cell_t *c, double q)
{
    uint32_t total = 0, want, run = 0;
    if (!c || !c->hist || c->samples == 0) return 0;
    for (int i = 0; i < ST_POWER_BINS; i++) total += c->hist[i];
    if (total == 0) return 0;
    want = (uint32_t)(q * (double)total);
    if (want >= total) want = total - 1;
    for (int i = 0; i < ST_POWER_BINS; i++) {
        run += c->hist[i];
        if (run > want) return (uint32_t)(i * 5 + 2);
    }
    return 245;
}

static bool cell_supported(const charge_cell_t *c)
{
    return c && c->hist && c->sessions >= ST_MODEL_MIN_SESSIONS &&
           c->samples >= ST_MODEL_MIN_SAMPLES;
}

static bool valid_session_cell(const session_cell_t *sc)
{
    if (!sc || sc->key >= ST_TEMP_BINS * ST_SOC_BINS || sc->samples == 0)
        return false;
    uint32_t sum = 0;
    for (int i = 0; i < ST_POWER_BINS; i++)
        sum += sc->hist[i];
    return sum > 0;
}

/* Return the supported cell for this temperature/SoC cell, or the nearest
 * supported cell within two temperature bins and two SoC bins.  The caller
 * must use the returned cell (not the exact cell) for the value. */
static charge_cell_t *support_cell(int ti, int si, bool *nearest)
{
    charge_cell_t *c = &g_charge[ti][si];
    if (nearest) *nearest = false;
    if (cell_supported(c)) return c;
    for (int r = 1; r <= 2; r++) {
        for (int dt = -r; dt <= r; dt++) {
            for (int ds = -r; ds <= r; ds++) {
                if (abs(dt) != r && abs(ds) != r) continue;
                int t = ti + dt, s = si + ds;
                if (t < 0 || t >= ST_TEMP_BINS || s < 0 || s >= ST_SOC_BINS)
                    continue;
                charge_cell_t *x = &g_charge[t][s];
                if (cell_supported(x)) {
                    if (nearest) *nearest = true;
                    return x;
                }
            }
        }
    }
    return NULL;
}

static int predict_kw(int temp_c, double soc, int *n, char *src, size_t srcsz)
{
    int ti = temp_idx(temp_c);
    int si = soc_idx(soc);
    if (ti < 0 || si < 0) {
        *n = 0;
        snprintf(src, srcsz, "none");
        return -1;
    }
    bool nearest = false;
    charge_cell_t *c = support_cell(ti, si, &nearest);
    if (!c) {
        *n = 0;
        snprintf(src, srcsz, "none");
        return -1;
    }
    *n = (int)c->samples;
    snprintf(src, srcsz, "%s", nearest ? "nearest" : "model");
    return (int)cell_quantile(c, 0.5);
}

/* Sum the 1 C bucket means from temp_c to 20 C.  Try the current ambient
 * band first, then the all-ambient aggregate. */
static double preheat_model_minutes(int temp_c, bool *ok, bool *any_ambient)
{
    *ok = false;
    *any_ambient = false;
    if (temp_c >= 21) {
        *ok = true;
        return 0;
    }
    if (temp_c < ST_PRE_MIN) temp_c = ST_PRE_MIN;
    int ai = g_ambient_valid ? amb_idx(g_ambient_c) : -1;
    if (ai >= 0) {
        double minutes = 0;
        bool complete = true;
        for (int t = temp_c; t < 21; t++) {
            const preheat_bin_t *b = &g_pre[ai][pre_idx(t)];
            if (b->count < ST_PRE_MODEL_MIN) {
                complete = false;
                break;
            }
            minutes += b->sum_min / (double)b->count;
        }
        if (complete) {
            *ok = true;
            return minutes;
        }
    }
    double minutes = 0;
    for (int t = temp_c; t < 21; t++) {
        const preheat_bin_t *b = &g_pre_any[pre_idx(t)];
        if (b->count < ST_PRE_MODEL_MIN) return 0;
        minutes += b->sum_min / (double)b->count;
    }
    *ok = true;
    *any_ambient = true;
    return minutes;
}

static void update_live_predictions(const stats_input_t *in)
{
    if (!g_last_batt_valid || !g_last_soc_valid) {
        g_last_pred_kw = -1;
        g_last_pred_21_kw = -1;
        g_last_pred_n = 0;
        g_last_pred_21_n = 0;
        snprintf(g_last_pred_source, sizeof(g_last_pred_source), "none");
        snprintf(g_last_pred_21_source, sizeof(g_last_pred_21_source), "none");
        g_last_eta_s = g_last_eta_low_s = g_last_eta_high_s = -1;
        snprintf(g_last_eta_source, sizeof(g_last_eta_source), "none");
        return;
    }

    int n = 0, n21 = 0;
    char src[24], src21[24];
    int kw = predict_kw(g_last_temp, g_last_soc, &n, src, sizeof(src));
    int kw21 = predict_kw(21, g_last_soc, &n21, src21, sizeof(src21));
    g_last_pred_kw = kw;
    g_last_pred_21_kw = kw21;
    g_last_pred_n = n;
    g_last_pred_21_n = n21;
    snprintf(g_last_pred_source, sizeof(g_last_pred_source), "%s", src);
    snprintf(g_last_pred_21_source, sizeof(g_last_pred_21_source), "%s", src21);

    int eta = -1, low = -1, high = -1;
    const char *esrc = "none";
    bool model_ok = false, any_ambient = false;
    double mm = preheat_model_minutes(g_last_temp, &model_ok, &any_ambient);
    if (model_ok && mm >= 0 && mm < 360) {
        eta = (int)(mm * 60.0 + 0.5);
        low = (int)(eta * 0.8);
        high = (int)(eta * 1.25);
        esrc = any_ambient ? "model-any" : "model";
    } else {
        double remain = 21.0 - (double)g_last_temp;
        double r = 0;
        // The live fallback is the measured 2 C span, and only while the
        // BMS actually reports an active warm-up.  The 5 C span is a
        // trend/validation signal only; it never drives the ETA.
        bool live = precond_active(in->precond_raw) && in->batt_valid &&
                    in->batt_min_c <= 21;
        if (live && g_ps.rate_2c > 0) { r = g_ps.rate_2c; esrc = "2c"; }
        if (remain <= 0) {
            eta = low = high = 0;
            esrc = "reached";
        } else if (r > 0) {
            eta = (int)((remain / r) * 60.0 + 0.5);
            low = (int)(eta * 0.8);
            high = (int)(eta * 1.25);
        }
    }
    g_last_eta_s = eta;
    g_last_eta_low_s = low;
    g_last_eta_high_s = high;
    snprintf(g_last_eta_source, sizeof(g_last_eta_source), "%s", esrc);
}

static void merge_session_cell(const session_cell_t *sc, bool dc)
{
    if (!dc || !valid_session_cell(sc)) return;
    int ti = sc->key / ST_SOC_BINS;
    int si = sc->key % ST_SOC_BINS;
    charge_cell_t *c = cell_at(ti, si, true);
    if (!c || !c->hist) return;
    for (int i = 0; i < ST_POWER_BINS; i++)
        c->hist[i] += sc->hist[i];
    c->samples += sc->samples;
    c->sessions++;
}

static bool journal_append(const charge_session_t *s)
{
    char path[600];
    path_join(path, sizeof(path), "charge.journal");
    int fd = open(path, O_WRONLY | O_CREAT | O_APPEND, 0644);
    if (fd < 0) { g_state_ok = false; return false; }
    struct {
        uint32_t magic;
        uint16_t version;
        uint16_t n;
        uint64_t seq;
        uint64_t start_ms;
        uint32_t peak_kw;
    } h;
    memset(&h, 0, sizeof(h));
    h.magic = ST_MAGIC;
    h.version = ST_VERSION;
    h.n = (uint16_t)s->n;
    h.seq = s->seq;
    h.start_ms = (uint64_t)s->start_ms;
    h.peak_kw = (uint32_t)(s->peak_kw * 100.0);
    bool ok = write(fd, &h, sizeof(h)) == (ssize_t)sizeof(h);
    for (int i = 0; ok && i < s->n; i++) {
        ok = write(fd, &s->cells[i], sizeof(s->cells[i])) ==
             (ssize_t)sizeof(s->cells[i]);
    }
    if (ok) fsync(fd);
    close(fd);
    if (!ok) g_state_ok = false;
    return ok;
}

static void write_charge_agg(void)
{
    char path[600], tmp[620];
    path_join(tmp, sizeof(tmp), "charge_agg.tmp");
    path_join(path, sizeof(path), "charge_agg.bin");
    int fd = open(tmp, O_WRONLY | O_CREAT | O_TRUNC, 0644);
    if (fd < 0) { g_state_ok = false; return; }
    uint32_t magic = ST_AGG_MAGIC;
    uint16_t version = ST_VERSION;
    uint16_t pad = 0;
    uint32_t count = 0;
    for (int i = 0; i < ST_TEMP_BINS; i++)
        for (int j = 0; j < ST_SOC_BINS; j++)
            if (g_charge[i][j].samples) count++;
    uint64_t sessions = (uint64_t)g_stats_sessions;
    uint64_t samples = (uint64_t)g_stats_samples;
    uint64_t next_seq = g_next_seq;
    uint64_t last_seq = g_last_seq;
    bool ok = write(fd, &magic, 4) == 4 && write(fd, &version, 2) == 2 &&
              write(fd, &pad, 2) == 2 && write(fd, &count, 4) == 4 &&
              write(fd, &sessions, 8) == 8 && write(fd, &samples, 8) == 8 &&
              write(fd, &next_seq, 8) == 8 && write(fd, &last_seq, 8) == 8;
    for (int i = 0; ok && i < ST_TEMP_BINS; i++) {
        for (int j = 0; ok && j < ST_SOC_BINS; j++) {
            charge_cell_t *c = &g_charge[i][j];
            if (!c->samples) continue;
            uint16_t key = (uint16_t)(i * ST_SOC_BINS + j);
            ok = write(fd, &key, 2) == 2 &&
                 write(fd, &c->samples, 4) == 4 &&
                 write(fd, &c->sessions, 2) == 2 &&
                 write(fd, c->hist, sizeof(uint32_t) * ST_POWER_BINS) ==
                     (ssize_t)(sizeof(uint32_t) * ST_POWER_BINS);
        }
    }
    if (ok) fsync(fd);
    close(fd);
    if (!ok) { g_state_ok = false; unlink(tmp); return; }
    if (rename(tmp, path) < 0) { g_state_ok = false; unlink(tmp); return; }
    char jpath[600];
    path_join(jpath, sizeof(jpath), "charge.journal");
    int jfd = open(jpath, O_WRONLY | O_CREAT | O_TRUNC, 0644);
    if (jfd < 0) {
        g_state_ok = false;
    } else {
        if (ftruncate(jfd, 0) < 0) g_state_ok = false;
        close(jfd);
    }
    g_model_version++;
}

static void load_charge_agg(void)
{
    char path[600];
    path_join(path, sizeof(path), "charge_agg.bin");
    int fd = open(path, O_RDONLY);
    if (fd < 0) return;
    uint32_t magic, count;
    uint16_t version, pad;
    uint64_t sessions = 0, samples = 0, next_seq = 0, last_seq = 0;
    if (read(fd, &magic, 4) != 4 || magic != ST_AGG_MAGIC ||
        read(fd, &version, 2) != 2 || version != ST_VERSION ||
        read(fd, &pad, 2) != 2 || read(fd, &count, 4) != 4 ||
        read(fd, &sessions, 8) != 8 || read(fd, &samples, 8) != 8 ||
        read(fd, &next_seq, 8) != 8 || read(fd, &last_seq, 8) != 8) {
        close(fd);
        return;
    }
    g_stats_sessions = (int64_t)sessions;
    g_stats_samples = (int64_t)samples;
    g_next_seq = next_seq;
    g_last_seq = last_seq;
    bool bad = false;
    for (uint32_t i = 0; i < count; i++) {
        uint16_t key, cell_sessions;
        uint32_t cell_samples;
        if (read(fd, &key, 2) != 2 || read(fd, &cell_samples, 4) != 4 ||
            read(fd, &cell_sessions, 2) != 2) {
            bad = true;
            break;
        }
        int ti = key / ST_SOC_BINS, si = key % ST_SOC_BINS;
        if (ti >= ST_TEMP_BINS || si >= ST_SOC_BINS) {
            bad = true;
            break;
        }
        charge_cell_t *c = cell_at(ti, si, true);
        if (!c || !c->hist) {
            bad = true;
            break;
        }
        if (read(fd, c->hist, sizeof(uint32_t) * ST_POWER_BINS) !=
            (ssize_t)(sizeof(uint32_t) * ST_POWER_BINS)) {
            bad = true;
            break;
        }
        c->samples = cell_samples;
        c->sessions = cell_sessions;
    }
    close(fd);
    if (bad) {
        clear_charge_grid();
        g_stats_sessions = 0;
        g_stats_samples = 0;
        g_next_seq = 0;
        g_last_seq = 0;
        g_state_ok = false;
    }
}

/* Replay complete journal records.  A partial tail (power loss during an
 * append) is truncated so the next append starts on a record boundary.  A
 * record is merged only after all of its cells have been read; a record whose
 * sequence is already folded into the aggregate is skipped (crash between
 * aggregate rename and journal truncation). */
static void replay_charge_journal(void)
{
    char path[600];
    path_join(path, sizeof(path), "charge.journal");
    int fd = open(path, O_RDWR);
    if (fd < 0) return;
    off_t good = 0;
    for (;;) {
        struct {
            uint32_t magic;
            uint16_t version;
            uint16_t n;
            uint64_t seq;
            uint64_t start_ms;
            uint32_t peak_kw;
        } h;
        ssize_t r = read(fd, &h, sizeof(h));
        if (r != (ssize_t)sizeof(h) || h.magic != ST_MAGIC ||
            h.version != ST_VERSION || h.n > ST_MAX_SESSION_CELLS)
            break;
        session_cell_t cells[ST_MAX_SESSION_CELLS];
        bool ok = true;
        for (uint16_t i = 0; i < h.n; i++) {
            if (read(fd, &cells[i], sizeof(cells[i])) !=
                (ssize_t)sizeof(cells[i]) ||
                !valid_session_cell(&cells[i])) {
                ok = false;
                break;
            }
        }
        if (!ok) break;
        bool dc = h.peak_kw / 100.0 >= ST_DC_MIN_KW;
        bool duplicate = h.seq != 0 && h.seq <= g_last_seq;
        if (dc && !duplicate) {
            uint32_t samples = 0;
            for (uint16_t i = 0; i < h.n; i++) {
                merge_session_cell(&cells[i], true);
                samples += cells[i].samples;
            }
            g_stats_sessions++;
            g_stats_samples += samples;
        }
        if (h.seq != 0) {
            if (h.seq > g_last_seq) g_last_seq = h.seq;
            if (h.seq >= g_next_seq) g_next_seq = h.seq + 1;
        }
        good = lseek(fd, 0, SEEK_CUR);
    }
    if (good >= 0) {
        off_t end = lseek(fd, 0, SEEK_END);
        if (end > good) {
            if (ftruncate(fd, good) < 0) g_state_ok = false;
        }
    }
    close(fd);
}

static void write_preheat_agg(void)
{
    char path[600], tmp[620];
    path_join(tmp, sizeof(tmp), "preheat_agg.tmp");
    path_join(path, sizeof(path), "preheat_agg.bin");
    int fd = open(tmp, O_WRONLY | O_CREAT | O_TRUNC, 0644);
    if (fd < 0) { g_state_ok = false; return; }
    uint32_t magic = ST_PRE_MAGIC;
    uint16_t version = ST_VERSION, pad = 0;
    bool ok = write(fd, &magic, 4) == 4 && write(fd, &version, 2) == 2 &&
              write(fd, &pad, 2) == 2;
    for (int a = 0; ok && a < ST_AMB_BINS; a++)
        for (int t = 0; ok && t < ST_PRE_BINS; t++)
            ok = write(fd, &g_pre[a][t], sizeof(preheat_bin_t)) ==
                 (ssize_t)sizeof(preheat_bin_t);
    for (int t = 0; ok && t < ST_PRE_BINS; t++)
        ok = write(fd, &g_pre_any[t], sizeof(preheat_bin_t)) ==
             (ssize_t)sizeof(preheat_bin_t);
    if (ok) fsync(fd);
    close(fd);
    if (!ok) { g_state_ok = false; unlink(tmp); return; }
    if (rename(tmp, path) < 0) { g_state_ok = false; unlink(tmp); }
}

static void load_preheat_agg(void)
{
    char path[600];
    path_join(path, sizeof(path), "preheat_agg.bin");
    int fd = open(path, O_RDONLY);
    if (fd < 0) return;
    uint32_t magic;
    uint16_t version, pad;
    if (read(fd, &magic, 4) != 4 || magic != ST_PRE_MAGIC ||
        read(fd, &version, 2) != 2 || version != ST_VERSION ||
        read(fd, &pad, 2) != 2) {
        close(fd);
        return;
    }
    bool bad = false;
    for (int a = 0; a < ST_AMB_BINS; a++)
        for (int t = 0; t < ST_PRE_BINS; t++)
            if (read(fd, &g_pre[a][t], sizeof(preheat_bin_t)) !=
                (ssize_t)sizeof(preheat_bin_t)) {
                bad = true;
                goto out;
            }
    for (int t = 0; t < ST_PRE_BINS; t++)
        if (read(fd, &g_pre_any[t], sizeof(preheat_bin_t)) !=
            (ssize_t)sizeof(preheat_bin_t)) {
            bad = true;
            goto out;
        }
out:
    close(fd);
    if (bad) {
        memset(g_pre, 0, sizeof(g_pre));
        memset(g_pre_any, 0, sizeof(g_pre_any));
        g_state_ok = false;
    }
}

static void atomic_text(const char *name, const char *text)
{
    char path[600], tmp[620];
    path_join(tmp, sizeof(tmp), name);
    snprintf(tmp + strlen(tmp), sizeof(tmp) - strlen(tmp), ".tmp");
    path_join(path, sizeof(path), name);
    int fd = open(tmp, O_WRONLY | O_CREAT | O_TRUNC, 0644);
    if (fd < 0) { g_state_ok = false; return; }
    size_t n = strlen(text);
    bool ok = write(fd, text, n) == (ssize_t)n;
    if (ok) fsync(fd);
    close(fd);
    if (!ok || rename(tmp, path) < 0) { g_state_ok = false; unlink(tmp); }
}

static void compute_models(void)
{
    char buf[65536];
    size_t off = 0;
    int cells = 0, bins = 0;
    off += (size_t)snprintf(buf + off, sizeof(buf) - off,
                            "# SCOURGE battery charge model v1\n"
                            "# temp_c\tsoc_pct\tmedian_kw\tp10_kw\tp90_kw\tsamples\tsessions\n");
    for (int i = 0; i < ST_TEMP_BINS && off < sizeof(buf) - 256; i++) {
        for (int j = 0; j < ST_SOC_BINS && off < sizeof(buf) - 256; j++) {
            charge_cell_t *c = &g_charge[i][j];
            if (!c->samples) continue;
            off += (size_t)snprintf(buf + off, sizeof(buf) - off,
                                    "%d\t%d\t%u\t%u\t%u\t%u\t%u\n",
                                    ST_TEMP_MIN + i, j * 5,
                                    cell_quantile(c, 0.5),
                                    cell_quantile(c, 0.1),
                                    cell_quantile(c, 0.9),
                                    c->samples, c->sessions);
            cells++;
        }
    }
    atomic_text("charge_model.tsv", buf);

    off = 0;
    off += (size_t)snprintf(buf + off, sizeof(buf) - off,
                            "# SCOURGE battery preheat model v1\n"
                            "# ambient_c=-999: unknown band; -998: all-ambient aggregate\n"
                            "# ambient_c\ttemp_c\tminutes_per_c\twh_per_c\tavg_w\tn\n");
    for (int a = 0; a < ST_AMB_BINS && off < sizeof(buf) - 256; a++) {
        for (int t = 0; t < ST_PRE_BINS && off < sizeof(buf) - 256; t++) {
            preheat_bin_t *b = &g_pre[a][t];
            if (b->count < ST_PRE_MODEL_MIN) continue;
            double min = b->sum_min / b->count;
            double wh = b->count_w ? b->sum_wh / b->count_w : 0;
            double w = b->count_w ? b->sum_w / b->count_w : 0;
            off += (size_t)snprintf(buf + off, sizeof(buf) - off,
                                    "%d\t%d\t%.3f\t%.3f\t%.1f\t%u\n",
                                    a == 7 ? -999 :
                                    ST_AMB_MIN + a * ST_AMB_STEP + ST_AMB_STEP / 2,
                                    ST_PRE_MIN + t, min, wh, w, b->count);
            bins++;
        }
    }
    for (int t = 0; t < ST_PRE_BINS && off < sizeof(buf) - 256; t++) {
        preheat_bin_t *b = &g_pre_any[t];
        if (b->count < ST_PRE_MODEL_MIN) continue;
        double min = b->sum_min / b->count;
        double wh = b->count_w ? b->sum_wh / b->count_w : 0;
        double w = b->count_w ? b->sum_w / b->count_w : 0;
        off += (size_t)snprintf(buf + off, sizeof(buf) - off,
                                "-998\t%d\t%.3f\t%.3f\t%.1f\t%u\n",
                                ST_PRE_MIN + t, min, wh, w, b->count);
    }
    atomic_text("preheat_model.tsv", buf);

    char meta[512];
    snprintf(meta, sizeof(meta),
             "{\"v\":1,\"generated\":%lld,\"charge_cells\":%d,"
             "\"preheat_bins\":%d,\"sessions\":%lld,\"samples\":%lld,"
             "\"temp_bin_c\":1,\"soc_bin_pct\":5,\"power_bin_kw\":5,"
             "\"preheat_temp_bin_c\":1,\"preheat_max_c\":21}\n",
             (long long)(now_wall() / 1000), cells, bins,
             (long long)g_stats_sessions, (long long)g_stats_samples);
    atomic_text("model_meta.json", meta);
    g_model_version++;
}

static void end_charge_session(const stats_input_t *in)
{
    if (!g_cs.active) return;
    g_cs.active = false;
    if (g_curve_charge.active)
        curve_session_end(&g_curve_charge, in, CURVE_END_INACTIVE);
    g_curve_charge_last_on_ms = 0;
    char inprog[600];
    path_join(inprog, sizeof(inprog), "charge.inprogress");
    if (g_cs.n == 0) {
        unlink(inprog);
        memset(&g_cs, 0, sizeof(g_cs));
        return;
    }
    char log[256];
    bool dc = g_cs.peak_kw >= ST_DC_MIN_KW;
    if (dc) {
        journal_append(&g_cs);
        for (int i = 0; i < g_cs.n; i++)
            merge_session_cell(&g_cs.cells[i], true);
        g_stats_sessions++;
        g_stats_samples += g_cs.samples;
        if (g_cs.seq > g_last_seq) g_last_seq = g_cs.seq;
        if (g_cs.seq >= g_next_seq) g_next_seq = g_cs.seq + 1;
        snprintf(log, sizeof(log),
                 "charge start=%lld seq=%llu samples=%u peak_kw=%.1f type=dc\n",
                 (long long)(g_cs.start_ms / 1000),
                 (unsigned long long)g_cs.seq, g_cs.samples,
                 g_cs.peak_kw);
    } else {
        snprintf(log, sizeof(log),
                 "charge start=%lld samples=%u peak_kw=%.1f type=ac skipped\n",
                 (long long)(g_cs.start_ms / 1000), g_cs.samples,
                 g_cs.peak_kw);
    }
    char path[600];
    path_join(path, sizeof(path), "sessions.log");
    int fd = open(path, O_WRONLY | O_CREAT | O_APPEND, 0644);
    if (fd >= 0) { (void)write(fd, log, strlen(log)); close(fd); }
    unlink(inprog);
    if (dc) {
        char jpath[600];
        path_join(jpath, sizeof(jpath), "charge.journal");
        struct stat st;
        if (stat(jpath, &st) == 0 && st.st_size > ST_JOURNAL_COMPACT_BYTES)
            write_charge_agg();
        compute_models();
    }
    memset(&g_cs, 0, sizeof(g_cs));
}

static void charge_add_sample(const stats_input_t *in)
{
    if (!in->charge_kw_valid || in->charge_kw <= 0.5) return;
    if (!in->batt_valid || !in->soc_valid) return;
    int ti = temp_idx(in->batt_min_c);
    int si = soc_idx(in->soc_pct);
    int pi = power_idx(in->charge_kw);
    if (ti < 0 || si < 0 || pi < 0) return;
    uint16_t key = (uint16_t)(ti * ST_SOC_BINS + si);
    session_cell_t *sc = NULL;
    for (int i = 0; i < g_cs.n; i++)
        if (g_cs.cells[i].key == key) { sc = &g_cs.cells[i]; break; }
    if (!sc) {
        if (g_cs.n >= ST_MAX_SESSION_CELLS) return;
        sc = &g_cs.cells[g_cs.n++];
        memset(sc, 0, sizeof(*sc));
        sc->key = key;
    }
    if (sc->hist[pi] < 65535) sc->hist[pi]++;
    if (sc->samples < 65535) sc->samples++;
    g_cs.samples++;
    if (in->charge_kw > g_cs.peak_kw) g_cs.peak_kw = in->charge_kw;
    g_cs.last_sample_ms = in->now_ms;
    g_cs.last_kw = in->charge_kw;
    g_cs.last_soc_bin = si;
    g_cs.last_temp_bin = ti;
    g_cs.last_charge_ms = in->now_ms;
}

static void checkpoint_charge_session(int64_t now)
{
    if (!g_cs.active || g_cs.n == 0) return;
    char path[600], tmp[620];
    path_join(tmp, sizeof(tmp), "charge.inprogress.tmp");
    path_join(path, sizeof(path), "charge.inprogress");
    int fd = open(tmp, O_WRONLY | O_CREAT | O_TRUNC, 0644);
    if (fd < 0) { g_state_ok = false; return; }
    struct {
        uint32_t magic;
        uint16_t version;
        uint16_t n;
        uint64_t seq;
        uint64_t start_ms;
        uint32_t peak_kw;
    } h;
    memset(&h, 0, sizeof(h));
    h.magic = ST_MAGIC;
    h.version = ST_VERSION;
    h.n = (uint16_t)g_cs.n;
    h.seq = g_cs.seq;
    h.start_ms = (uint64_t)g_cs.start_ms;
    h.peak_kw = (uint32_t)(g_cs.peak_kw * 100.0);
    bool ok = write(fd, &h, sizeof(h)) == (ssize_t)sizeof(h);
    for (int i = 0; ok && i < g_cs.n; i++)
        ok = write(fd, &g_cs.cells[i], sizeof(g_cs.cells[i])) ==
             (ssize_t)sizeof(g_cs.cells[i]);
    if (ok) fsync(fd);
    close(fd);
    if (ok) rename(tmp, path);
    else { unlink(tmp); g_state_ok = false; }
    g_cs.checkpoint_ms = now;
}

static void recover_inprogress(void)
{
    char path[600];
    path_join(path, sizeof(path), "charge.inprogress");
    int fd = open(path, O_RDONLY);
    if (fd < 0) return;
    struct {
        uint32_t magic;
        uint16_t version;
        uint16_t n;
        uint64_t seq;
        uint64_t start_ms;
        uint32_t peak_kw;
    } h;
    if (read(fd, &h, sizeof(h)) == (ssize_t)sizeof(h) &&
        h.magic == ST_MAGIC && h.version == ST_VERSION &&
        h.n <= ST_MAX_SESSION_CELLS) {
        session_cell_t cells[ST_MAX_SESSION_CELLS];
        bool ok = true;
        for (uint16_t i = 0; i < h.n; i++) {
            if (read(fd, &cells[i], sizeof(cells[i])) !=
                (ssize_t)sizeof(cells[i]) ||
                !valid_session_cell(&cells[i])) {
                ok = false;
                break;
            }
        }
        bool dc = h.peak_kw / 100.0 >= ST_DC_MIN_KW;
        bool duplicate = h.seq == 0 || h.seq <= g_last_seq;
        if (ok && dc && !duplicate) {
            /* Resume the interrupted session instead of folding and
             * counting it now.  A restart during one physical charge must
             * still count as one session when it finally ends. */
            memset(&g_cs, 0, sizeof(g_cs));
            g_cs.active = true;
            g_cs.seq = h.seq;
            g_cs.start_ms = (int64_t)h.start_ms;
            g_cs.last_sample_ms = 0;
            g_cs.last_charge_ms = 0;
            g_cs.checkpoint_ms = 0;
            g_cs.peak_kw = h.peak_kw / 100.0;
            g_cs.n = h.n;
            for (uint16_t i = 0; i < h.n; i++) {
                g_cs.cells[i] = cells[i];
                g_cs.samples += cells[i].samples;
            }
            if (h.seq >= g_next_seq) g_next_seq = h.seq + 1;
            close(fd);
            return;
        }
    }
    close(fd);
    unlink(path);
}

static void preheat_add_interval(int temp, double minutes, double wh, int64_t now)
{
    if (temp < ST_PRE_MIN || temp > 21 || minutes < 0) return;
    double w = minutes > 0 ? wh / (minutes / 60.0) : 0;
    int ai = g_ambient_valid ? amb_idx(g_ambient_c) : 7;
    preheat_bin_t *b = &g_pre[ai][pre_idx(temp)];
    b->count++;
    b->sum_min += minutes;
    b->sum_min2 += minutes * minutes;
    if (w > 0) {
        b->count_w++;
        b->sum_wh += wh;
        b->sum_w += w;
    }
    preheat_bin_t *a = &g_pre_any[pre_idx(temp)];
    a->count++;
    a->sum_min += minutes;
    a->sum_min2 += minutes * minutes;
    if (w > 0) {
        a->count_w++;
        a->sum_wh += wh;
        a->sum_w += w;
    }
    (void)now;
}

static void update_rate_from_history(void)
{
    g_ps.rate_2c = 0;
    g_ps.rate_5c = 0;
    if (g_ps.hist_n < 2) return;
    int cur_temp = g_ps.hist_temp[g_ps.hist_n - 1];
    int64_t cur_ms = g_ps.hist_ms[g_ps.hist_n - 1];
    for (int span = 2; span <= 5; span += 3) {
        for (int i = g_ps.hist_n - 2; i >= 0; i--) {
            int dt = cur_temp - g_ps.hist_temp[i];
            if (dt < span) continue;
            double mins = (double)(cur_ms - g_ps.hist_ms[i]) / 60000.0;
            if (mins <= 0) continue;
            double rate = (double)dt / mins;
            if (span == 2) g_ps.rate_2c = rate;
            else g_ps.rate_5c = rate;
            break;
        }
    }
}

/* End the current warm-up session and drop its live span rates.  The model
 * ETA survives; a cooling pack must not keep showing the last session's
 * "live" rate. */
static void preheat_end_session(const stats_input_t *in)
{
    if (!g_ps.active) return;
    g_ps.active = false;
    g_ps.rate_1c = 0;
    g_ps.rate_2c = 0;
    g_ps.rate_5c = 0;
    if (g_curve_pre.active) {
        uint8_t reason = (in && in->batt_valid && in->batt_min_c > 21)
                         ? CURVE_END_TARGET : CURVE_END_INACTIVE;
        curve_session_end(&g_curve_pre, in, reason);
    }
    write_preheat_agg();
    compute_models();
}

static void preheat_tick(const stats_input_t *in)
{
    if (!in->batt_valid) return;
    bool active = precond_active(in->precond_raw) && in->batt_min_c <= 21;

    if (g_ps.active && in->batt_min_c > 21) {
        preheat_end_session(in);
    }
    if (!g_ps.active) {
        if (!active) return;
        memset(&g_ps, 0, sizeof(g_ps));
        g_ps.active = true;
        g_ps.start_ms = in->now_ms;
        g_ps.last_ms = in->now_ms;
        g_ps.last_tick_ms = in->now_ms;
        g_ps.last_temp = in->batt_min_c;
        g_ps.hist_n = 1;
        g_ps.hist_ms[0] = in->now_ms;
        g_ps.hist_temp[0] = in->batt_min_c;
        g_ps.inactive_ms = 0;
        (void)curve_session_start(&g_curve_pre, in);
        return;
    }
    if (!active) {
        if (g_ps.inactive_ms == 0) g_ps.inactive_ms = in->now_ms;
        if (in->now_ms - g_ps.inactive_ms > 60000) {
            preheat_end_session(in);
        }
        return;
    }
    g_ps.inactive_ms = 0;

    int64_t dt = in->now_ms - g_ps.last_tick_ms;
    if (dt < 0) dt = 0;
    g_ps.last_tick_ms = in->now_ms;
    if (in->heat_w_valid && in->heat_trusted && in->heat_w > 0 &&
        dt < 5000)
        g_ps.energy_wh += in->heat_w * (double)dt / 3600000.0;

    if (in->batt_min_c < g_ps.last_temp) {
        /* A cooling step invalidates the current span; measure the next
         * rise from the lower temperature instead of skipping buckets. */
        g_ps.last_temp = in->batt_min_c;
        g_ps.last_ms = in->now_ms;
        g_ps.energy_wh = 0;
        g_ps.hist_n = 1;
        g_ps.hist_ms[0] = in->now_ms;
        g_ps.hist_temp[0] = in->batt_min_c;
        g_ps.rate_1c = 0;
        g_ps.rate_2c = 0;
        g_ps.rate_5c = 0;
        return;
    }

    if (in->batt_min_c > g_ps.last_temp) {
        int steps = in->batt_min_c - g_ps.last_temp;
        double mins = (double)(in->now_ms - g_ps.last_ms) / 60000.0;
        if (mins < 0) mins = 0;
        for (int k = 0; k < steps; k++) {
            int bucket = g_ps.last_temp + k;
            if (bucket < ST_PRE_MIN || bucket > 21) continue;
            double step_min = mins / steps;
            double step_wh = g_ps.energy_wh / steps;
            preheat_add_interval(bucket, step_min, step_wh, in->now_ms);
        }
        if (mins > 0) {
            g_ps.rate_1c = (double)steps / mins;
            if (g_ps.hist_n >= 8) {
                for (int i = 1; i < 8; i++) {
                    g_ps.hist_ms[i - 1] = g_ps.hist_ms[i];
                    g_ps.hist_temp[i - 1] = g_ps.hist_temp[i];
                }
                g_ps.hist_n = 7;
            }
            g_ps.hist_ms[g_ps.hist_n] = in->now_ms;
            g_ps.hist_temp[g_ps.hist_n] = in->batt_min_c;
            g_ps.hist_n++;
            update_rate_from_history();
        }
        g_ps.last_temp = in->batt_min_c;
        g_ps.last_ms = in->now_ms;
        g_ps.energy_wh = 0;
    }
}

void stats_init(const char *dir)
{
    if (!dir || !dir[0]) dir = "/rw_data/battery/stats";
    if (!g_curve_dir_explicit)
        snprintf(g_curve_dir, sizeof(g_curve_dir), "%s", CURVE_DEFAULT_DIR);
    reset_state();
    curve_init_all();
    snprintf(g_dir, sizeof(g_dir), "%s", dir);
    if (!ensure_dir()) return;
    load_charge_agg();
    replay_charge_journal();
    recover_inprogress();
    load_preheat_agg();
    g_loaded = true;
    compute_models();
}

void stats_set_env(double ambient_c, bool ambient_valid,
                   double heat_w, bool heat_w_valid, int64_t now_ms)
{
    g_ambient_c = ambient_c;
    g_ambient_valid = ambient_valid;
    g_heat_w = heat_w;
    g_heat_w_valid = heat_w_valid;
    g_env_set_ms = now_ms;
}

void stats_tick(const stats_input_t *in)
{
    if (!g_loaded || !in) return;
    g_charge_kw = in->charge_kw;
    g_charge_kw_valid = in->charge_kw_valid;
    if (in->batt_valid) {
        g_last_temp = in->batt_min_c;
        g_last_batt_valid = true;
    } else {
        g_last_batt_valid = false;
    }
    if (in->soc_valid && isfinite(in->soc_pct)) {
        g_last_soc = in->soc_pct;
        g_last_soc_valid = true;
    } else {
        g_last_soc_valid = false;
    }
    if (in->ambient_valid) {
        g_ambient_c = in->ambient_c;
        g_ambient_valid = true;
    } else if (g_env_set_ms == 0 || in->now_ms - g_env_set_ms > 30000) {
        g_ambient_valid = false;
    }

    /* Battery-care wattage is a proxy, not a dedicated heater measurement.
     * Only trust it while preconditioning is active and the pack is at or
     * below the 21 C target. */
    bool trusted = in->heat_w_valid && in->heat_trusted &&
                   precond_active(in->precond_raw) && in->batt_valid &&
                   in->batt_min_c <= 21;
    if (in->heat_w_valid)
        g_heat_w = in->heat_w;
    g_heat_w_valid = in->heat_w_valid;
    g_heat_trusted = trusted;

    if (in->charging) {
        g_curve_charge_last_on_ms = in->now_ms;
        if (!g_curve_charge.active)
            (void)curve_session_start(&g_curve_charge, in);
    }

    if (in->charging && in->charge_kw_valid) {
        if (!g_cs.active) {
            memset(&g_cs, 0, sizeof(g_cs));
            g_cs.active = true;
            if (g_next_seq == 0) g_next_seq = 1;
            g_cs.seq = g_next_seq++;
            if (g_next_seq == 0) g_next_seq = 1;
            g_cs.start_ms = in->now_ms;
            g_cs.last_sample_ms = 0;
            g_cs.last_charge_ms = in->now_ms;
            g_cs.checkpoint_ms = in->now_ms;
        }
        bool due = g_cs.last_sample_ms == 0 ||
                   in->now_ms - g_cs.last_sample_ms >= ST_CHARGE_SAMPLE_MS;
        int si = soc_idx(in->soc_pct);
        if (!due && si >= 0 && si != g_cs.last_soc_bin) due = true;
        if (!due && fabs(in->charge_kw - g_cs.last_kw) >= 5.0) due = true;
        if (due && in->now_ms - g_cs.last_sample_ms >= 2000)
            charge_add_sample(in);
        if (in->now_ms - g_cs.checkpoint_ms >= ST_CHARGE_CHECKPOINT_MS) {
            checkpoint_charge_session(in->now_ms);
        }
    } else if (g_cs.active) {
        if (g_cs.last_charge_ms == 0)
            g_cs.last_charge_ms = in->now_ms;
        else if (in->now_ms - g_cs.last_charge_ms > ST_CHARGE_END_MS)
            end_charge_session(in);
    }
    if (!in->charging && g_curve_charge.active && !g_cs.active) {
        if (g_curve_charge_last_on_ms == 0)
            g_curve_charge_last_on_ms = in->now_ms;
        else if (in->now_ms - g_curve_charge_last_on_ms > ST_CHARGE_END_MS) {
            curve_session_end(&g_curve_charge, in, CURVE_END_INACTIVE);
            g_curve_charge_last_on_ms = 0;
        }
    }

    preheat_tick(in);
    if (g_curve_pre.active) curve_session_sample(&g_curve_pre, in, false);
    if (g_curve_charge.active) curve_session_sample(&g_curve_charge, in, false);
    update_live_predictions(in);
}

static const char *curve_state_text(void)
{
    if (g_curve_pre.state == CURVE_STATE_ERROR ||
        g_curve_charge.state == CURVE_STATE_ERROR)
        return "error";
    if (g_curve_pre.state == CURVE_STATE_OK ||
        g_curve_charge.state == CURVE_STATE_OK)
        return "ok";
    return "disabled";
}

static bool json_append(char *buf, size_t sz, size_t *off, const char *fmt, ...)
{
    if (!buf || sz == 0 || *off >= sz) return false;
    char tmp[1024];
    va_list ap;
    va_start(ap, fmt);
    int n = vsnprintf(tmp, sizeof(tmp), fmt, ap);
    va_end(ap);
    if (n < 0 || (size_t)n >= sizeof(tmp)) return false;
    if (*off + (size_t)n >= sz) return false;
    memcpy(buf + *off, tmp, (size_t)n);
    *off += (size_t)n;
    buf[*off] = '\0';
    return true;
}

static void curve_json_object(char *buf, size_t sz, size_t *off,
                              const char *name, const curve_session_t *s)
{
    if (!json_append(buf, sz, off, ",\"%s\":{\"active\":%s,"
                     "\"available\":%s,\"complete\":%s,"
                     "\"elapsed_s\":%lld,\"start_temp_c\":%d,"
                     "\"end_temp_c\":%d,\"start_soc_pct\":%.1f,"
                     "\"end_soc_pct\":%.1f,\"energy_wh\":%u,",
                     name,
                     s->active ? "true" : "false",
                     (s->have_session && s->n_points >= 2) ? "true" : "false",
                     s->complete ? "true" : "false",
                     (long long)((s->active
                                  ? (s->n_points > 0
                                     ? s->points[s->n_points - 1].elapsed_ms
                                     : s->last_sample_mono_ms - s->mono_start_ms)
                                  : (s->end_mono_ms - s->mono_start_ms)) / 1000),
                     (int)s->start_temp, (int)s->end_temp,
                     (double)s->start_soc_dpct / 10.0,
                     (double)s->end_soc_dpct / 10.0,
                     (unsigned)curve_energy_u32(s)))
        return;
    if (s->kind == CURVE_KIND_PREHEAT)
        (void)json_append(buf, sz, off, "\"peak_w\":%u,\"points\":[",
                          (unsigned)s->peak_power);
    else
        (void)json_append(buf, sz, off, "\"peak_kw\":%.1f,\"points\":[",
                          (double)s->peak_power / 10.0);
    int n = s->n_points;
    int limit = n > CURVE_UI_POINTS ? CURVE_UI_POINTS : n;
    for (int i = 0; i < limit; i++) {
        int idx = (limit < 2) ? 0 : (int)((long long)i * (n - 1) / (limit - 1));
        const curve_point_t *p = &s->points[idx];
        char pt[128];
        int pn;
        if (s->kind == CURVE_KIND_PREHEAT) {
            pn = snprintf(pt, sizeof(pt), "%s[%lld,%d,%u,%.1f]",
                          i ? "," : "", (long long)(p->elapsed_ms / 1000),
                          (int)p->temp_c, (unsigned)p->heat_w,
                          (double)p->ambient_dc / 10.0);
        } else {
            pn = snprintf(pt, sizeof(pt), "%s[%.1f,%.1f,%lld,%d]",
                          i ? "," : "", (double)p->soc_dpct / 10.0,
                          (double)p->charge_kw_dc / 10.0,
                          (long long)(p->elapsed_ms / 1000), (int)p->temp_c);
        }
        if (pn < 0 || (size_t)pn >= sizeof(pt) || *off + (size_t)pn >= sz) {
            break;
        }
        memcpy(buf + *off, pt, (size_t)pn);
        *off += (size_t)pn;
        buf[*off] = '\0';
    }
    (void)json_append(buf, sz, off, "]}");
}

void stats_status_json(char *buf, size_t sz)
{
    snprintf(buf, sz,
             "{\"charge_kw\":%.1f,\"charge_kw_valid\":%s,"
             "\"ambient_c\":%.1f,\"ambient_valid\":%s,"
             "\"heat_w\":%.0f,\"heat_w_valid\":%s,\"heat_trusted\":%s,"
             "\"model_temp_c\":%d,"
             "\"charge_model_kw\":%d,\"charge_model_kw_21\":%d,"
             "\"charge_model_n\":%d,\"charge_model_source\":\"%s\","
             "\"charge_model_21_n\":%d,\"charge_model_21_source\":\"%s\","
             "\"charge_model_valid\":%s,"
             "\"eta_21c_s\":%d,\"eta_low_s\":%d,\"eta_high_s\":%d,"
             "\"eta_source\":\"%s\","
             "\"warm_rate_1c\":%.3f,\"warm_rate_2c\":%.3f,"
             "\"warm_rate_5c\":%.3f,"
             "\"model_version\":%d,\"stats_sessions\":%lld,"
             "\"stats_samples\":%lld,\"stats_state\":\"%s\","
             "\"curve_state\":\"%s\"}",
             g_charge_kw_valid ? g_charge_kw : 0.0,
             g_charge_kw_valid ? "true" : "false",
             g_ambient_valid ? g_ambient_c : 0.0,
             g_ambient_valid ? "true" : "false",
             g_heat_w_valid ? g_heat_w : 0.0,
             g_heat_w_valid ? "true" : "false",
             g_heat_trusted ? "true" : "false",
             g_last_batt_valid ? g_last_temp : 0,
             g_last_pred_kw, g_last_pred_21_kw, g_last_pred_n,
             g_last_pred_source,
             g_last_pred_21_n, g_last_pred_21_source,
             (g_last_pred_kw >= 0 || g_last_pred_21_kw >= 0) ? "true" : "false",
             g_last_eta_s, g_last_eta_low_s,
             g_last_eta_high_s, g_last_eta_source,
             g_ps.rate_1c, g_ps.rate_2c, g_ps.rate_5c,
             g_model_version, (long long)g_stats_sessions,
             (long long)g_stats_samples, g_state_ok ? "ok" : "error",
             curve_state_text());
}

void stats_model_json(char *buf, size_t sz)
{
    if (!buf || sz == 0) return;
    if (sz < 512) { buf[0] = '\0'; return; }
    size_t off = 0;
    int si = g_last_soc_valid ? soc_idx(g_last_soc) : -1;
    off += (size_t)snprintf(buf + off, sz - off,
                            "{\"v\":1,\"model_version\":%d,\"soc_pct\":%.1f,"
                            "\"model_soc_valid\":%s,\"model_temp_c\":%d,"
                            "\"charge_model_kw\":%d,\"charge_model_kw_21\":%d,"
                            "\"charge_model_n\":%d,\"charge_model_source\":\"%s\","
                            "\"charge_model_21_n\":%d,"
                            "\"charge_model_21_source\":\"%s\","
                            "\"charge_model_valid\":%s,\"charge_curve\":[",
                            g_model_version, g_last_soc_valid ? g_last_soc : 0.0,
                            g_last_soc_valid ? "true" : "false",
                            g_last_batt_valid ? g_last_temp : 0,
                            g_last_pred_kw, g_last_pred_21_kw,
                            g_last_pred_n, g_last_pred_source,
                            g_last_pred_21_n, g_last_pred_21_source,
                            (g_last_pred_kw >= 0 || g_last_pred_21_kw >= 0)
                                ? "true" : "false");
    if (off > sz) off = sz;
    bool first = true;
    if (si >= 0) {
        for (int i = 0; i < ST_TEMP_BINS && off < sz - 64; i++) {
            charge_cell_t *c = &g_charge[i][si];
            if (!cell_supported(c)) continue;
            if (!first) off += (size_t)snprintf(buf + off, sz - off, ",");
            first = false;
            off += (size_t)snprintf(buf + off, sz - off, "[%d,%u]",
                                    ST_TEMP_MIN + i, cell_quantile(c, 0.5));
        }
    }
    if (off >= sz) off = sz - 1;
    off += (size_t)snprintf(buf + off, sz - off,
                            "],\"eta_21c_s\":%d,"
                            "\"eta_low_s\":%d,\"eta_high_s\":%d,"
                            "\"eta_source\":\"%s\"",
                            g_last_eta_s, g_last_eta_low_s,
                            g_last_eta_high_s, g_last_eta_source);
    if (off >= sz) off = sz - 1;
    curve_json_object(buf, sz, &off, "preheat_curve", &g_curve_pre);
    curve_json_object(buf, sz, &off, "charge_live_curve", &g_curve_charge);
    (void)json_append(buf, sz, &off, "}");
}

static bool copy_file(const char *src, const char *dst)
{
    int in = open(src, O_RDONLY);
    if (in < 0) return false;
    int out = open(dst, O_WRONLY | O_CREAT | O_EXCL | O_NOFOLLOW, 0644);
    if (out < 0) { close(in); return false; }
    char b[8192];
    ssize_t r;
    bool ok = true;
    while ((r = read(in, b, sizeof(b))) > 0) {
        if (write(out, b, r) != r) { ok = false; break; }
    }
    if (r < 0) ok = false;
    close(in); close(out);
    return ok;
}

static int copy_curve_dir(const char *src_dir, const char *dst_dir)
{
    DIR *d = opendir(src_dir);
    if (!d) return 0;
    if (mkdir(dst_dir, 0755) < 0 && errno != EEXIST) {
        closedir(d);
        return 0;
    }
    int copied = 0;
    struct dirent *de;
    while ((de = readdir(d)) != NULL) {
        size_t nl = strlen(de->d_name);
        if (nl < 4 || strcmp(de->d_name + nl - 4, ".sbc") != 0) continue;
        char src[1024], dst[1400];
        if (!path_join2(src, sizeof(src), src_dir, de->d_name)) continue;
        if (!path_join2(dst, sizeof(dst), dst_dir, de->d_name)) continue;
        if (copy_file(src, dst)) copied++;
    }
    closedir(d);
    return copied;
}

bool stats_export_to(const char *dir, char *msg, size_t msgsz)
{
    if (!dir || !dir[0]) {
        snprintf(msg, msgsz, "no export directory");
        return false;
    }
    const char *required[] = {
        "charge_model.tsv", "preheat_model.tsv", "model_meta.json"
    };
    for (size_t i = 0; i < sizeof(required) / sizeof(required[0]); i++) {
        char src[700];
        path_join(src, sizeof(src), required[i]);
        if (access(src, R_OK) != 0) {
            snprintf(msg, msgsz, "stats model files missing (%s)", required[i]);
            return false;
        }
    }
    char sub[900];
    time_t t = time(NULL);
    struct tm tm;
    gmtime_r(&t, &tm);
    snprintf(sub, sizeof(sub), "%s/battery_stats_%04d%02d%02dT%02d%02d%02dZ",
             dir, tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday,
             tm.tm_hour, tm.tm_min, tm.tm_sec);
    if (mkdir(sub, 0755) < 0) {
        snprintf(msg, msgsz, "cannot create %s: %s", sub, strerror(errno));
        return false;
    }
    const char *files[] = {
        "charge_agg.bin", "charge.journal", "preheat_agg.bin",
        "charge_model.tsv", "preheat_model.tsv", "model_meta.json",
        "sessions.log"
    };
    int copied = 0, required_ok = 0;
    const char *missing = "";
    for (size_t i = 0; i < sizeof(files) / sizeof(files[0]); i++) {
        char src[700], dst[1100];
        path_join(src, sizeof(src), files[i]);
        snprintf(dst, sizeof(dst), "%s/%s", sub, files[i]);
        bool is_required = false;
        for (size_t r = 0; r < sizeof(required) / sizeof(required[0]); r++)
            if (!strcmp(files[i], required[r])) is_required = true;
        bool ok = copy_file(src, dst);
        if (ok) {
            copied++;
            if (is_required) required_ok++;
        } else if (is_required) {
            missing = files[i];
        }
    }
    if (g_curve_dir[0]) {
        char csrc[600], cdst[1000];
        for (int k = CURVE_KIND_PREHEAT; k <= CURVE_KIND_CHARGE; k++) {
            snprintf(csrc, sizeof(csrc), "%s/%s", g_curve_dir,
                     curve_kind_name(k));
            snprintf(cdst, sizeof(cdst), "%s/%s", sub, curve_kind_name(k));
            copied += copy_curve_dir(csrc, cdst);
        }
    }
    char readme[1100];
    snprintf(readme, sizeof(readme), "%s/README.txt", sub);
    int fd = open(readme, O_WRONLY | O_CREAT | O_EXCL | O_NOFOLLOW, 0644);
    bool readme_ok = false;
    if (fd >= 0) {
        const char *text =
            "SCOURGE Battery stats export (local-only)\n"
            "charge_model.tsv: DC sessions, 1 C x 5% SoC cells, 5 kW bins\n"
            "preheat_model.tsv: 1 C buckets up to 21 C, ambient bins\n"
            "charge.journal / charge_agg.bin: compact session aggregates\n"
            "preheat/ and charge/: change-driven raw curve logs (.sbc)\n"
            "No VIN, GPS or charger location is recorded.\n";
        ssize_t wn = write(fd, text, strlen(text));
        readme_ok = wn == (ssize_t)strlen(text);
        close(fd);
        if (readme_ok) copied++;
    }
    sync();
    if (required_ok < 3 || !readme_ok) {
        snprintf(msg, msgsz, "stats export incomplete (%s)",
                 missing[0] ? missing : "README");
        return false;
    }
    snprintf(msg, msgsz, "exported %d files to %s", copied, sub);
    return true;
}

void stats_shutdown(void)
{
    if (!g_loaded) return;
    if (g_curve_charge.active)
        curve_session_end(&g_curve_charge, NULL, CURVE_END_SHUTDOWN);
    if (g_curve_pre.active)
        curve_session_end(&g_curve_pre, NULL, CURVE_END_SHUTDOWN);
    if (g_cs.active) end_charge_session(NULL);
    if (g_ps.active) {
        g_ps.active = false;
        g_ps.rate_1c = 0;
        g_ps.rate_2c = 0;
        g_ps.rate_5c = 0;
        write_preheat_agg();
    }
    write_charge_agg();
    write_preheat_agg();
    compute_models();
}
