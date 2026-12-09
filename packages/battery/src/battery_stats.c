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

#include <errno.h>
#include <fcntl.h>
#include <math.h>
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

static char g_dir[512];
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

static void end_charge_session(void)
{
    if (!g_cs.active) return;
    g_cs.active = false;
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
static void preheat_end_session(void)
{
    if (!g_ps.active) return;
    g_ps.active = false;
    g_ps.rate_1c = 0;
    g_ps.rate_2c = 0;
    g_ps.rate_5c = 0;
    write_preheat_agg();
    compute_models();
}

static void preheat_tick(const stats_input_t *in)
{
    if (!in->batt_valid) return;
    bool active = precond_active(in->precond_raw) && in->batt_min_c <= 21;

    if (g_ps.active && in->batt_min_c > 21) {
        preheat_end_session();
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
        return;
    }
    if (!active) {
        if (g_ps.inactive_ms == 0) g_ps.inactive_ms = in->now_ms;
        if (in->now_ms - g_ps.inactive_ms > 60000) {
            preheat_end_session();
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
    reset_state();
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
            compute_models();
        }
    } else if (g_cs.active) {
        if (g_cs.last_charge_ms == 0)
            g_cs.last_charge_ms = in->now_ms;
        else if (in->now_ms - g_cs.last_charge_ms > ST_CHARGE_END_MS)
            end_charge_session();
    }

    preheat_tick(in);
    update_live_predictions(in);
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
             "\"stats_samples\":%lld,\"stats_state\":\"%s\"}",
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
             (long long)g_stats_samples, g_state_ok ? "ok" : "error");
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
                            "\"eta_source\":\"%s\"}",
                            g_last_eta_s, g_last_eta_low_s,
                            g_last_eta_high_s, g_last_eta_source);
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
    if (g_cs.active) end_charge_session();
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
