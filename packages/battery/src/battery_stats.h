/*
 * SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
 * SPDX-License-Identifier: AGPL-3.0-only
 */
#ifndef BATTERY_STATS_H
#define BATTERY_STATS_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

typedef struct {
    int64_t now_ms;
    bool batt_valid;
    int batt_min_c;
    bool soc_valid;
    double soc_pct;
    bool charging;
    bool charge_kw_valid;
    double charge_kw;
    int precond_raw;
    bool heat_w_valid;
    double heat_w;
    bool heat_trusted;
    bool ambient_valid;
    double ambient_c;
} stats_input_t;

void stats_set_curve_dir(const char *dir);
void stats_init(const char *dir);
void stats_tick(const stats_input_t *in);
void stats_set_env(double ambient_c, bool ambient_valid,
                   double heat_w, bool heat_w_valid, int64_t now_ms);
void stats_status_json(char *buf, size_t sz);
void stats_model_json(char *buf, size_t sz);
bool stats_export_to(const char *dir, char *msg, size_t msgsz);
void stats_shutdown(void);

#endif
