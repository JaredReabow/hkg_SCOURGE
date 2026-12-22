/*
 * SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
 * SPDX-License-Identifier: AGPL-3.0-only
 *
 * Host test for the compact statistics and model layer.  Time is driven by
 * the caller, so two full DC sessions and two preheat sessions run in a
 * fraction of a second.
 */
#define _GNU_SOURCE
#include <dirent.h>
#include <fcntl.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <unistd.h>

#include "battery_stats.h"

static int failures;

static void check(bool ok, const char *what)
{
    if (!ok) {
        fprintf(stderr, "FAIL: %s\n", what);
        failures++;
    }
}

static long long status_int(const char *buf, const char *key)
{
    const char *p = strstr(buf, key);
    return p ? atoll(p + strlen(key)) : -1;
}

static void stats_init_test(const char *dir)
{
    char curves[700];
    snprintf(curves, sizeof(curves), "%s/curves", dir);
    stats_set_curve_dir(curves);
    stats_init(dir);
}

static bool copy_path(const char *src, const char *dst)
{
    FILE *in = fopen(src, "rb");
    if (!in) return false;
    FILE *out = fopen(dst, "wb");
    if (!out) { fclose(in); return false; }
    char b[4096];
    size_t n;
    bool ok = true;
    while ((n = fread(b, 1, sizeof(b), in)) > 0)
        if (fwrite(b, 1, n, out) != n) { ok = false; break; }
    if (ferror(in)) ok = false;
    fclose(in);
    if (fclose(out) != 0) ok = false;
    return ok;
}

static bool append_prefix(const char *path, size_t n)
{
    FILE *in = fopen(path, "rb");
    if (!in) return false;
    char frag[64];
    if (n > sizeof(frag)) n = sizeof(frag);
    size_t got = fread(frag, 1, n, in);
    fclose(in);
    if (got != n) return false;
    FILE *out = fopen(path, "ab");
    if (!out) return false;
    bool ok = fwrite(frag, 1, n, out) == n;
    fclose(out);
    return ok;
}

static void tick(stats_input_t *in, int64_t *now, int temp, double soc,
                 bool charging, double kw, int precond, double heat_w,
                 bool heat_trusted)
{
    *now += 5000;
    memset(in, 0, sizeof(*in));
    in->now_ms = *now;
    in->batt_valid = true;
    in->batt_min_c = temp;
    in->soc_valid = true;
    in->soc_pct = soc;
    in->charging = charging;
    in->charge_kw_valid = charging;
    in->charge_kw = kw;
    in->precond_raw = precond;
    in->ambient_valid = true;
    in->ambient_c = -5;
    in->heat_w_valid = true;
    in->heat_w = heat_w;
    in->heat_trusted = heat_trusted;
    stats_tick(in);
}

/* One DC session: ten 10 s samples in each of six temperature cells at a
 * fixed 50 % SoC.  The daemon samples on the 10 s boundary. */
static void dc_session(stats_input_t *in, int64_t *now)
{
    for (int temp = 17; temp <= 22; temp++) {
        for (int i = 0; i < 11; i++) {
            *now += i == 0 ? 5000 : 10000;
            memset(in, 0, sizeof(*in));
            in->now_ms = *now;
            in->batt_valid = true;
            in->batt_min_c = temp;
            in->soc_valid = true;
            in->soc_pct = 50;
            in->charging = true;
            in->charge_kw_valid = true;
            in->charge_kw = 100;
            stats_tick(in);
        }
    }
    *now += 70000;
    memset(in, 0, sizeof(*in));
    in->now_ms = *now;
    in->batt_valid = true;
    in->batt_min_c = 22;
    in->soc_valid = true;
    in->soc_pct = 50;
    in->charging = false;
    stats_tick(in);
}

/* One preheat from 10 C to 21 C, 1 C per simulated minute, 1800 W. */
static void preheat_session(stats_input_t *in, int64_t *now)
{
    for (int temp = 10; temp <= 21; temp++) {
        /* Twelve 5 s ticks per degree to accumulate the heater energy. */
        for (int i = 0; i < 12; i++)
            tick(in, now, temp, 50, false, 0, 0x10, 1800, true);
    }
    tick(in, now, 21, 50, false, 0, 0x01, 0, false);
    for (int i = 0; i < 13; i++)
        tick(in, now, 21, 50, false, 0, 0x01, 0, false);
}

/* A cooling step 10 -> 8 C followed by a rise to 10 C.  The buckets 8/9
 * must be recorded from the lower temperature. */
static void preheat_drop_session(stats_input_t *in, int64_t *now)
{
    tick(in, now, 10, 50, false, 0, 0x10, 1800, true);
    tick(in, now, 8, 50, false, 0, 0x10, 1800, true);
    for (int temp = 9; temp <= 10; temp++)
        for (int i = 0; i < 12; i++)
            tick(in, now, temp, 50, false, 0, 0x10, 1800, true);
    tick(in, now, 10, 50, false, 0, 0x01, 0, false);
    for (int i = 0; i < 13; i++)
        tick(in, now, 10, 50, false, 0, 0x01, 0, false);
}

/* A corrupt journal record with a valid header but an out-of-range cell key
 * must be treated as a torn tail, not indexed into the fixed grid. */
static void corrupt_key_test(void)
{
    char dir[] = "/tmp/battery-stats-corrupt-XXXXXX";
    if (!mkdtemp(dir)) {
        check(false, "corrupt-key temp dir");
        return;
    }
    struct hdr {
        uint32_t magic;
        uint16_t version;
        uint16_t n;
        uint64_t seq;
        uint64_t start_ms;
        uint32_t peak_kw;
    } h;
    struct cell {
        uint16_t key;
        uint16_t samples;
        uint16_t hist[50];
    } c;
    memset(&h, 0, sizeof(h));
    memset(&c, 0, sizeof(c));
    h.magic = 0x53435431u;
    h.version = 2;
    h.n = 1;
    h.seq = 999;
    h.start_ms = 123;
    h.peak_kw = 10000;
    c.key = 0xFFFF;
    c.samples = 1;
    c.hist[0] = 1;
    char path[700], buf[8192];
    snprintf(path, sizeof(path), "%s/charge.journal", dir);
    FILE *f = fopen(path, "wb");
    if (f) {
        fwrite(&h, sizeof(h), 1, f);
        fwrite(&c, sizeof(c), 1, f);
        fclose(f);
    }
    stats_init_test(dir);
    stats_status_json(buf, sizeof(buf));
    check(strstr(buf, "\"stats_sessions\":0") != NULL,
          "corrupt cell key is not merged");
    check(strstr(buf, "\"stats_samples\":0") != NULL,
          "corrupt cell key adds no samples");
    struct stat st;
    check(stat(path, &st) == 0 && st.st_size == 0,
          "corrupt journal record is truncated");
    stats_shutdown();
    char cmd[600];
    snprintf(cmd, sizeof(cmd), "rm -rf '%s'", dir);
    (void)system(cmd);
}

/* A restart during one physical charge must resume the same session, not
 * fold the checkpoint and count it as a second session. */
static void restart_midcharge_test(void)
{
    char dir[] = "/tmp/battery-stats-restart-XXXXXX";
    if (!mkdtemp(dir)) {
        check(false, "restart temp dir");
        return;
    }
    stats_input_t in;
    int64_t now = 1000000;
    char buf[8192];
    memset(&in, 0, sizeof(in));
    stats_init_test(dir);
    for (int i = 0; i < 36; i++) {          /* six minutes, checkpoint at 5 */
        now += 10000;
        in.now_ms = now;
        in.batt_valid = true;
        in.batt_min_c = 10;
        in.soc_valid = true;
        in.soc_pct = 50;
        in.charging = true;
        in.charge_kw_valid = true;
        in.charge_kw = 100;
        stats_tick(&in);
    }
    stats_init_test(dir);                        /* simulate a mid-charge reboot */
    for (int i = 0; i < 3; i++) {
        now += 10000;
        in.now_ms = now;
        stats_tick(&in);
    }
    now += 70000;
    in.now_ms = now;
    in.charging = false;
    in.charge_kw_valid = false;
    stats_tick(&in);
    stats_status_json(buf, sizeof(buf));
    check(strstr(buf, "\"stats_sessions\":1") != NULL,
          "mid-charge restart stays one session");
    stats_shutdown();
    char cmd[600];
    snprintf(cmd, sizeof(cmd), "rm -rf '%s'", dir);
    (void)system(cmd);
}

/* Out-of-range pack data is rejected, not clamped into an edge cell. */
static void out_of_range_test(void)
{
    char dir[] = "/tmp/battery-stats-range-XXXXXX";
    if (!mkdtemp(dir)) {
        check(false, "range temp dir");
        return;
    }
    stats_input_t in;
    int64_t now = 1000000;
    char buf[8192];
    memset(&in, 0, sizeof(in));
    stats_init_test(dir);
    for (int i = 0; i < 4; i++) {
        now += 10000;
        in.now_ms = now;
        in.batt_valid = true;
        in.batt_min_c = 45;               /* outside the 1 C grid */
        in.soc_valid = true;
        in.soc_pct = 127.5;               /* 0xFF raw */
        in.charging = true;
        in.charge_kw_valid = true;
        in.charge_kw = 100;
        stats_tick(&in);
    }
    stats_status_json(buf, sizeof(buf));
    check(strstr(buf, "\"stats_samples\":0") != NULL,
          "out-of-range temperature/SoC is not sampled");
    stats_shutdown();
    char cmd[600];
    snprintf(cmd, sizeof(cmd), "rm -rf '%s'", dir);
    (void)system(cmd);
}

/* The export must fail when a required model file is missing, and succeed
 * when all required files and the README are written. */
static void export_test(const char *dir)
{
    char model[700], bak[720], msg[512];
    snprintf(model, sizeof(model), "%s/charge_model.tsv", dir);
    snprintf(bak, sizeof(bak), "%s/charge_model.tsv.bak", dir);
    check(rename(model, bak) == 0, "hide required model file");
    check(!stats_export_to(dir, msg, sizeof(msg)),
          "export fails when a required model file is missing");
    check(rename(bak, model) == 0, "restore required model file");
    check(stats_export_to(dir, msg, sizeof(msg)),
          "export succeeds with required files");
}

/* A live 2 C rate must not be reused once the BMS reports idle, even during
 * the 60 s persistence debounce. */
static void live_rate_idle_test(void)
{
    char dir[] = "/tmp/battery-stats-live-XXXXXX";
    if (!mkdtemp(dir)) {
        check(false, "live-rate temp dir");
        return;
    }
    stats_input_t in;
    int64_t now = 1000000;
    char buf[8192];
    stats_init_test(dir);
    memset(&in, 0, sizeof(in));

    for (int temp = 10; temp <= 12; temp++)
        for (int i = 0; i < 12; i++)
            tick(&in, &now, temp, 50, false, 0, 0x10, 1800, true);
    stats_status_json(buf, sizeof(buf));
    check(strstr(buf, "\"eta_source\":\"2c\"") != NULL,
          "live 2 C rate is used while preheating");

    tick(&in, &now, 12, 50, false, 0, 0x01, 0, false);
    stats_status_json(buf, sizeof(buf));
    check(strstr(buf, "\"eta_source\":\"none\"") != NULL,
          "idle BMS does not reuse the live rate");

    stats_shutdown();
    char cmd[600];
    snprintf(cmd, sizeof(cmd), "rm -rf '%s'", dir);
    (void)system(cmd);
}

/* A long DC session must checkpoint more than once.  The atomic rename
 * gives each checkpoint a new inode. */
static void checkpoint_test(void)
{
    char dir[] = "/tmp/battery-stats-cp-XXXXXX";
    if (!mkdtemp(dir)) {
        check(false, "checkpoint temp dir");
        return;
    }
    stats_input_t in;
    int64_t now = 1000000;
    char path[700], buf[8192];
    snprintf(path, sizeof(path), "%s/charge.inprogress", dir);
    stats_init_test(dir);

    memset(&in, 0, sizeof(in));
    for (int i = 0; i < 36; i++) {          /* six minutes */
        now += 10000;
        in.now_ms = now;
        in.batt_valid = true;
        in.batt_min_c = 10;
        in.soc_valid = true;
        in.soc_pct = 50;
        in.charging = true;
        in.charge_kw_valid = true;
        in.charge_kw = 100;
        stats_tick(&in);
    }
    struct stat first;
    check(stat(path, &first) == 0, "first checkpoint exists");
    for (int i = 0; i < 36; i++) {          /* twelve minutes total */
        now += 10000;
        in.now_ms = now;
        stats_tick(&in);
    }
    struct stat second;
    check(stat(path, &second) == 0, "second checkpoint exists");
    check(first.st_ino != second.st_ino, "checkpoint repeats after five minutes");
    stats_status_json(buf, sizeof(buf));
    check(strstr(buf, "\"stats_state\":\"ok\"") != NULL,
          "checkpoint store stays healthy");

    stats_shutdown();
    char cmd[600];
    snprintf(cmd, sizeof(cmd), "rm -rf '%s'", dir);
    (void)system(cmd);
}

static int count_curve_files(const char *dir, const char *kind)
{
    char sub[700];
    snprintf(sub, sizeof(sub), "%s/curves/%s", dir, kind);
    DIR *d = opendir(sub);
    if (!d) return 0;
    int n = 0;
    struct dirent *de;
    while ((de = readdir(d)) != NULL) {
        size_t len = strlen(de->d_name);
        if (len > 4 && strcmp(de->d_name + len - 4, ".sbc") == 0) n++;
    }
    closedir(d);
    return n;
}

static bool latest_curve_path(const char *dir, const char *kind,
                              char *out, size_t outsz)
{
    char sub[700];
    snprintf(sub, sizeof(sub), "%s/curves/%s", dir, kind);
    DIR *d = opendir(sub);
    if (!d) return false;
    char best[128] = "";
    struct dirent *de;
    while ((de = readdir(d)) != NULL) {
        size_t len = strlen(de->d_name);
        if (len <= 4 || strcmp(de->d_name + len - 4, ".sbc") != 0) continue;
        if (strcmp(de->d_name, best) > 0) {
            size_t cp = len < sizeof(best) - 1 ? len : sizeof(best) - 1;
            memcpy(best, de->d_name, cp);
            best[cp] = '\0';
        }
    }
    closedir(d);
    if (!best[0]) return false;
    snprintf(out, outsz, "%s/%s", sub, best);
    return true;
}

static long latest_curve_size(const char *dir, const char *kind)
{
    char path[900];
    if (!latest_curve_path(dir, kind, path, sizeof(path))) return -1;
    struct stat st;
    if (stat(path, &st) != 0) return -1;
    return (long)st.st_size;
}

static long curve_dir_total_size(const char *dir, const char *kind)
{
    char sub[700];
    snprintf(sub, sizeof(sub), "%s/curves/%s", dir, kind);
    DIR *d = opendir(sub);
    if (!d) return 0;
    long total = 0;
    struct dirent *de;
    while ((de = readdir(d)) != NULL) {
        size_t len = strlen(de->d_name);
        if (len <= 4 || strcmp(de->d_name + len - 4, ".sbc") != 0) continue;
        char path[900];
        snprintf(path, sizeof(path), "%s/%s", sub, de->d_name);
        struct stat st;
        if (stat(path, &st) == 0) total += (long)st.st_size;
    }
    closedir(d);
    return total;
}

static void curve_tick(stats_input_t *in, int64_t *now, int temp, int precond,
                       double heat, bool charging, double kw, double ambient)
{
    *now += 5000;
    memset(in, 0, sizeof(*in));
    in->now_ms = *now;
    in->batt_valid = true;
    in->batt_min_c = temp;
    in->soc_valid = true;
    in->soc_pct = 50.0;
    in->precond_raw = precond;
    in->heat_w_valid = true;
    in->heat_w = heat;
    in->heat_trusted = precond != 0;
    in->ambient_valid = true;
    in->ambient_c = ambient;
    in->charging = charging;
    in->charge_kw_valid = charging;
    in->charge_kw = kw;
    stats_tick(in);
}

static void curve_logging_test(void)
{
    char dir[] = "/tmp/battery-curve-XXXXXX";
    if (!mkdtemp(dir)) {
        check(false, "curve temp dir");
        return;
    }
    stats_init_test(dir);
    stats_input_t in;
    int64_t now = 2000000;
    memset(&in, 0, sizeof(in));

    /* A 2-minute flat hold produces no new disk bytes after the baseline. */
    curve_tick(&in, &now, 12, 0x10, 1800, false, 0, 15.0);
    long flat_size = latest_curve_size(dir, "preheat");
    check(flat_size > 32, "preheat curve file created");
    for (int i = 0; i < 24; i++)
        curve_tick(&in, &now, 12, 0x10, 1800, false, 0, 15.0);
    check(latest_curve_size(dir, "preheat") == flat_size,
          "unchanged preheat hold writes no new bytes");

    /* Nonlinear warm-up: slow low, faster mid, slower at the top. */
    for (int temp = 13; temp <= 21; temp++) {
        int dwell = 12;
        if (temp >= 15 && temp <= 17) dwell = 4;
        if (temp == 21) dwell = 2;
        for (int i = 0; i < dwell; i++)
            curve_tick(&in, &now, temp, 0x10, 1800, false, 0, 15.0);
    }
    stats_input_t last = in;
    for (int i = 0; i < 14; i++)
        curve_tick(&in, &now, 21, 0x01, 0, false, 0, 15.0);
    (void)last;
    long curve_bytes = latest_curve_size(dir, "preheat");
    check(curve_bytes > flat_size, "preheat curve has records after changes");
    check(curve_bytes < 1024, "change-driven preheat curve stays compact");

    char *big = malloc(32768);
    check(big != NULL, "curve json buffer");
    if (big) {
        stats_model_json(big, 32768);
        check(strstr(big, "\"preheat_curve\":{\"active\":false") != NULL,
              "preheat curve JSON is inactive after end");
        check(strstr(big, "\"available\":true") != NULL,
              "preheat curve JSON is available");
        check(strstr(big, "\"complete\":true") != NULL,
              "preheat curve JSON is complete");
        check(strstr(big, "\"start_temp_c\":12") != NULL,
              "preheat curve JSON start temp");
        check(strstr(big, "\"end_temp_c\":21") != NULL,
              "preheat curve JSON end temp");
        check(strstr(big, "\"peak_w\":1800") != NULL,
              "preheat curve JSON peak power");
        check(strstr(big, "\"points\":[[") != NULL,
              "preheat curve JSON points");
        stats_status_json(big, 32768);
        check(strstr(big, "\"curve_state\":\"ok\"") != NULL,
              "curve state reports ok");
    }

    /* The last session survives a daemon restart from /log_data (or the
     * configured curve dir), not from /rw_data stats state. */
    stats_shutdown();
    stats_init_test(dir);
    if (big) {
        stats_model_json(big, 32768);
        check(strstr(big, "\"preheat_curve\":{\"active\":false") != NULL &&
              strstr(big, "\"start_temp_c\":12") != NULL,
              "last preheat curve reloads after restart");
    }

    /* Charging curve: power vs SoC, summary energy and peak. */
    now += 10000;
    for (int i = 0; i < 24; i++) {
        int temp = 25 + i / 8;
        double soc = 50.0 + i * 0.25;
        double kw = 120.0 - i * 1.5;
        now += 5000;
        memset(&in, 0, sizeof(in));
        in.now_ms = now;
        in.batt_valid = true;
        in.batt_min_c = temp;
        in.soc_valid = true;
        in.soc_pct = soc;
        in.precond_raw = 0;
        in.ambient_valid = true;
        in.ambient_c = 15.0;
        in.charging = true;
        in.charge_kw_valid = true;
        in.charge_kw = kw;
        stats_tick(&in);
    }
    if (big) {
        stats_model_json(big, 32768);
        check(strstr(big, "\"charge_live_curve\":{\"active\":true") != NULL,
              "charge live curve active while charging");
        check(strstr(big, "\"points\":[[") != NULL,
              "charge live curve points present");
    }
    for (int i = 0; i < 14; i++) {
        now += 5000;
        memset(&in, 0, sizeof(in));
        in.now_ms = now;
        in.batt_valid = true;
        in.batt_min_c = 27;
        in.soc_valid = true;
        in.soc_pct = 56.0;
        stats_tick(&in);
    }
    check(count_curve_files(dir, "charge") == 1, "one charge curve file exists");
    if (big) {
        stats_model_json(big, 32768);
        check(strstr(big, "\"charge_live_curve\":{\"active\":false") != NULL,
              "charge live curve inactive after end");
        check(strstr(big, "\"peak_kw\":120.0") != NULL,
              "charge live curve peak power");
        check(strstr(big, "\"energy_wh\":") != NULL,
              "charge live curve energy summary");
    }
    /* A truncated footer is loaded as an incomplete curve, never a crash. */
    char pre_path[900];
    if (latest_curve_path(dir, "preheat", pre_path, sizeof(pre_path))) {
        struct stat pst;
        if (stat(pre_path, &pst) == 0 && pst.st_size > 12)
            (void)truncate(pre_path, pst.st_size - 8);
    }
    stats_shutdown();
    stats_init_test(dir);
    if (big) {
        stats_model_json(big, 32768);
        check(strstr(big, "\"preheat_curve\":{\"active\":false") != NULL,
              "truncated preheat footer still loads a curve");
        stats_status_json(big, 32768);
        check(strstr(big, "\"curve_state\":\"ok\"") != NULL,
              "truncated curve does not break the logger state");
    }
    free(big);

    /* Rotation keeps the newest 10 sessions per kind. */
    stats_shutdown();
    for (int n = 0; n < 11; n++) {
        stats_init_test(dir);
        curve_tick(&in, &now, 10, 0x10, 1800, false, 0, 15.0);
        for (int i = 0; i < 2; i++)
            curve_tick(&in, &now, 11, 0x10, 1800, false, 0, 15.0);
        for (int i = 0; i < 14; i++)
            curve_tick(&in, &now, 11, 0x01, 0, false, 0, 15.0);
        stats_shutdown();
    }
    check(count_curve_files(dir, "preheat") == 10,
          "preheat curve rotation keeps the newest ten sessions");
    check(count_curve_files(dir, "preheat") >= 1,
          "preheat curve rotation keeps recent sessions");

    /* Starting charge sessions must not delete the preheat set. */
    for (int n = 0; n < 11; n++) {
        stats_init_test(dir);
        for (int i = 0; i < 2; i++) {
            now += 5000;
            memset(&in, 0, sizeof(in));
            in.now_ms = now;
            in.batt_valid = true;
            in.batt_min_c = 25;
            in.soc_valid = true;
            in.soc_pct = 50;
            in.precond_raw = 0x01;
            in.charging = true;
            in.charge_kw_valid = true;
            in.charge_kw = 100;
            stats_tick(&in);
        }
        for (int i = 0; i < 14; i++) {
            now += 5000;
            memset(&in, 0, sizeof(in));
            in.now_ms = now;
            in.batt_valid = true;
            in.batt_min_c = 25;
            in.soc_valid = true;
            in.soc_pct = 50;
            stats_tick(&in);
        }
        stats_shutdown();
    }
    check(count_curve_files(dir, "charge") == 10,
          "charge curve rotation keeps ten sessions");
    check(count_curve_files(dir, "preheat") == 10,
          "charge rotation does not delete preheat sessions");

    stats_shutdown();
    char cmd[700];
    snprintf(cmd, sizeof(cmd), "rm -rf '%s'", dir);
    (void)system(cmd);
}

static void curve_energy_zero_heat_test(void)
{
    char dir[] = "/tmp/battery-curve-energy-XXXXXX";
    if (!mkdtemp(dir)) {
        check(false, "curve energy temp dir");
        return;
    }
    stats_init_test(dir);
    stats_input_t in;
    int64_t now = 3000000;
    memset(&in, 0, sizeof(in));

    /* 500 W over 120 s must integrate to ~16.7 Wh, not round to 24 Wh. */
    for (int i = 0; i < 25; i++)
        curve_tick(&in, &now, 10, 0x10, 500, false, 0, 15.0);
    for (int i = 0; i < 14; i++)
        curve_tick(&in, &now, 10, 0x01, 0, false, 0, 15.0);
    char *big = malloc(32768);
    if (big) {
        stats_model_json(big, 32768);
        check(strstr(big, "\"energy_wh\":17") != NULL,
              "preheat energy integrates without per-sample rounding");
    }

    /* A valid 0 W heater reading is recorded as zero, not held at 1800 W. */
    curve_tick(&in, &now, 10, 0x10, 1800, false, 0, 15.0);
    curve_tick(&in, &now, 10, 0x10, 1800, false, 0, 15.0);
    curve_tick(&in, &now, 10, 0x10, 0, false, 0, 15.0);
    if (big) {
        stats_model_json(big, 32768);
        check(strstr(big, "10,0,15.0]") != NULL,
              "valid zero heat watts are recorded as zero");
    }
    free(big);
    stats_shutdown();
    char cmd[700];
    snprintf(cmd, sizeof(cmd), "rm -rf '%s'", dir);
    (void)system(cmd);
}

static void curve_charge_invalid_kw_test(void)
{
    char dir[] = "/tmp/battery-curve-chg-XXXXXX";
    if (!mkdtemp(dir)) {
        check(false, "curve charge temp dir");
        return;
    }
    stats_init_test(dir);
    stats_input_t in;
    int64_t now = 4000000;
    memset(&in, 0, sizeof(in));
    for (int i = 0; i < 4; i++) {
        now += 5000;
        memset(&in, 0, sizeof(in));
        in.now_ms = now;
        in.batt_valid = true;
        in.batt_min_c = 25;
        in.soc_valid = true;
        in.soc_pct = 50;
        in.charging = true;
        in.charge_kw_valid = false;
        stats_tick(&in);
    }
    char *big = malloc(32768);
    if (big) {
        stats_model_json(big, 32768);
        check(strstr(big, "\"charge_live_curve\":{\"active\":true") != NULL,
              "charging without valid kW still starts the raw charge curve");
        check(count_curve_files(dir, "charge") == 1,
              "charging without valid kW creates a charge curve file");
    }
    for (int i = 0; i < 14; i++) {
        now += 5000;
        memset(&in, 0, sizeof(in));
        in.now_ms = now;
        in.batt_valid = true;
        in.batt_min_c = 25;
        in.soc_valid = true;
        in.soc_pct = 50;
        stats_tick(&in);
    }
    if (big) {
        stats_model_json(big, 32768);
        check(strstr(big, "\"charge_live_curve\":{\"active\":false") != NULL,
              "raw charge curve ends after charging stops");
    }
    free(big);
    stats_shutdown();
    char cmd[700];
    snprintf(cmd, sizeof(cmd), "rm -rf '%s'", dir);
    (void)system(cmd);
}

static void curve_cap_test(void)
{
    char dir[] = "/tmp/battery-curve-cap-XXXXXX";
    if (!mkdtemp(dir)) {
        check(false, "curve cap temp dir");
        return;
    }
    char cdir[700];
    snprintf(cdir, sizeof(cdir), "%s/curves/preheat", dir);
    char cmd[800];
    snprintf(cmd, sizeof(cmd), "mkdir -p '%s'", cdir);
    (void)system(cmd);
    for (int i = 1; i <= 5; i++) {
        char path[900];
        snprintf(path, sizeof(path), "%s/0000000000001-%020d.sbc", cdir, i);
        int fd = open(path, O_WRONLY | O_CREAT | O_TRUNC, 0644);
        if (fd >= 0) {
            (void)ftruncate(fd, 1024 * 1024);
            close(fd);
        }
    }
    for (int i = 6; i <= 11; i++) {
        char path[900];
        snprintf(path, sizeof(path), "%s/0000000000001-%020d.sbc", cdir, i);
        int fd = open(path, O_WRONLY | O_CREAT | O_TRUNC, 0644);
        if (fd >= 0) {
            (void)write(fd, "x", 1);
            close(fd);
        }
    }
    stats_init_test(dir);
    stats_input_t in;
    int64_t now = 5000000;
    memset(&in, 0, sizeof(in));
    curve_tick(&in, &now, 10, 0x10, 1800, false, 0, 15.0);
    for (int i = 0; i < 14; i++)
        curve_tick(&in, &now, 10, 0x01, 0, false, 0, 15.0);
    check(curve_dir_total_size(dir, "preheat") <= 4 * 1024 * 1024,
          "curve pruning enforces the total byte cap");
    char *big = malloc(32768);
    if (big) {
        stats_model_json(big, 32768);
        check(strstr(big, "\"preheat_curve\":{\"active\":false") != NULL &&
              strstr(big, "\"complete\":true") != NULL,
              "multi-file prune does not prematurely cap the active session");
    }
    free(big);
    stats_shutdown();
    snprintf(cmd, sizeof(cmd), "rm -rf '%s'", dir);
    (void)system(cmd);
}

int main(void)
{
    char dir[] = "/tmp/battery-stats-test-XXXXXX";
    if (!mkdtemp(dir)) {
        perror("mkdtemp");
        return 1;
    }
    char buf[8192];
    stats_input_t in;
    int64_t now = 1000000;
    memset(&in, 0, sizeof(in));

    stats_init_test(dir);

    dc_session(&in, &now);
    stats_status_json(buf, sizeof(buf));
    check(strstr(buf, "\"stats_sessions\":1") != NULL, "one DC session counted");
    check(strstr(buf, "\"charge_model_valid\":false") != NULL,
          "model needs two sessions");

    /* Crash between the journal append and the in-progress unlink: the same
     * sequence must not be counted as a second session. */
    char jpath[700], ipath[700];
    snprintf(jpath, sizeof(jpath), "%s/charge.journal", dir);
    snprintf(ipath, sizeof(ipath), "%s/charge.inprogress", dir);
    check(copy_path(jpath, ipath), "copy journal to in-progress");
    stats_shutdown();
    stats_init_test(dir);
    stats_status_json(buf, sizeof(buf));
    check(strstr(buf, "\"stats_sessions\":1") != NULL,
          "duplicate in-progress sequence is skipped");
    check(access(ipath, F_OK) != 0, "duplicate in-progress is consumed");

    dc_session(&in, &now);
    stats_status_json(buf, sizeof(buf));
    check(strstr(buf, "\"stats_sessions\":2") != NULL, "two DC sessions counted");
    check(strstr(buf, "\"charge_model_valid\":true") != NULL,
          "model supported after two sessions");
    stats_model_json(buf, sizeof(buf));
    check(strstr(buf, "[17,102]") != NULL, "curve point at 17 C");
    check(strstr(buf, "[21,102]") != NULL, "curve point at 21 C");

    /* A torn journal tail must not be merged before the truncate. */
    stats_status_json(buf, sizeof(buf));
    long long samples_before = status_int(buf, "\"stats_samples\":");
    struct stat js;
    check(stat(jpath, &js) == 0, "journal exists for partial-tail test");
    off_t journal_size = js.st_size;
    check(append_prefix(jpath, 20), "append a partial journal header");
    stats_init_test(dir);
    stats_status_json(buf, sizeof(buf));
    check(strstr(buf, "\"stats_sessions\":2") != NULL,
          "partial tail does not add a session");
    check(status_int(buf, "\"stats_samples\":") == samples_before,
          "partial tail does not add samples");
    check(stat(jpath, &js) == 0 && js.st_size == journal_size,
          "partial journal tail is truncated");

    /* Live prediction: exact cell, then the one-bin nearest fallback. */
    tick(&in, &now, 21, 50, false, 0, 0, 0, false);
    stats_status_json(buf, sizeof(buf));
    check(strstr(buf, "\"charge_model_kw_21\":102") != NULL,
          "21 C marker from exact cell");
    tick(&in, &now, 16, 50, false, 0, 0, 0, false);
    stats_status_json(buf, sizeof(buf));
    check(strstr(buf, "\"charge_model_source\":\"nearest\"") != NULL,
          "nearest supported cell is labelled");
    check(strstr(buf, "\"charge_model_kw\":102") != NULL,
          "nearest cell value is used");

    /* An AC session must not enter the DC grid. */
    for (int i = 0; i < 20; i++) {
        now += 7000;
        memset(&in, 0, sizeof(in));
        in.now_ms = now;
        in.batt_valid = true;
        in.batt_min_c = 15;
        in.soc_valid = true;
        in.soc_pct = 50;
        in.charging = true;
        in.charge_kw_valid = true;
        in.charge_kw = 11;
        stats_tick(&in);
    }
    now += 70000;
    memset(&in, 0, sizeof(in));
    in.now_ms = now;
    in.batt_valid = true;
    in.batt_min_c = 15;
    in.soc_valid = true;
    in.soc_pct = 50;
    stats_tick(&in);
    stats_status_json(buf, sizeof(buf));
    check(strstr(buf, "\"stats_sessions\":2") != NULL,
          "AC session does not count as DC");

    /* A stale/invalid temperature or SoC must not train the grid. */
    stats_status_json(buf, sizeof(buf));
    samples_before = status_int(buf, "\"stats_samples\":");
    memset(&in, 0, sizeof(in));
    now += 10000;
    in.now_ms = now;
    in.charging = true;
    in.charge_kw_valid = true;
    in.charge_kw = 100;
    in.batt_valid = false;
    in.soc_valid = true;
    in.soc_pct = 50;
    stats_tick(&in);
    memset(&in, 0, sizeof(in));
    now += 10000;
    in.now_ms = now;
    in.charging = true;
    in.charge_kw_valid = true;
    in.charge_kw = 100;
    in.batt_valid = true;
    in.batt_min_c = 15;
    in.soc_valid = false;
    stats_tick(&in);
    stats_status_json(buf, sizeof(buf));
    check(status_int(buf, "\"stats_samples\":") == samples_before,
          "invalid battery/SoC samples are skipped");

    preheat_session(&in, &now);
    preheat_session(&in, &now);
    preheat_drop_session(&in, &now);
    preheat_drop_session(&in, &now);
    char model_path[700];
    snprintf(model_path, sizeof(model_path), "%s/preheat_model.tsv", dir);
    FILE *mf = fopen(model_path, "r");
    bool has8 = false, has9 = false;
    if (mf) {
        char line[256];
        while (fgets(line, sizeof(line), mf)) {
            if (strstr(line, "\t8\t")) has8 = true;
            if (strstr(line, "\t9\t")) has9 = true;
        }
        fclose(mf);
    }
    check(has8 && has9, "temperature drop records the lower buckets");
    tick(&in, &now, 10, 50, false, 0, 0x10, 1800, true);
    stats_status_json(buf, sizeof(buf));
    check(strstr(buf, "\"eta_21c_s\":660") != NULL, "preheat ETA 11 minutes");
    check(strstr(buf, "\"eta_source\":\"model\"") != NULL,
          "preheat ETA uses the model");
    check(strstr(buf, "\"heat_trusted\":true") != NULL,
          "battery-care watts trusted while preheating");

    /* Above 21 C the preheat tracker must not add data. */
    tick(&in, &now, 22, 50, false, 0, 0x10, 1800, true);
    stats_status_json(buf, sizeof(buf));
    check(strstr(buf, "\"eta_21c_s\":0") != NULL, "22 C is already at target");

    stats_shutdown();
    stats_init_test(dir);
    tick(&in, &now, 10, 50, false, 0, 0x10, 1800, true);
    stats_status_json(buf, sizeof(buf));
    check(strstr(buf, "\"stats_sessions\":2") != NULL,
          "DC sessions survive a restart");
    check(strstr(buf, "\"eta_21c_s\":660") != NULL,
          "preheat model survives a restart");

    stats_shutdown();
    export_test(dir);
    corrupt_key_test();
    restart_midcharge_test();
    out_of_range_test();
    live_rate_idle_test();
    checkpoint_test();
    curve_logging_test();
    curve_energy_zero_heat_test();
    curve_charge_invalid_kw_test();
    curve_cap_test();
    char cmd[600];
    snprintf(cmd, sizeof(cmd), "rm -rf '%s'", dir);
    (void)system(cmd);
    if (failures) {
        fprintf(stderr, "%d statistics checks failed\n", failures);
        return 1;
    }
    printf("statistics/model tests passed\n");
    return 0;
}
