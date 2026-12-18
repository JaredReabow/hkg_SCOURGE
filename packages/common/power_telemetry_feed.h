/*
 * SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
 * SPDX-License-Identifier: AGPL-3.0-only
 */
#ifndef POWER_TELEMETRY_FEED_H
#define POWER_TELEMETRY_FEED_H

#include <stdint.h>

#define POWER_TELEMETRY_SOCKET "/run/power-telemetry/feed.sock"
#define POWER_TELEMETRY_MAGIC 0x31544650u /* "PTF1" little-endian */
#define POWER_TELEMETRY_VERSION 1u
#define POWER_TELEMETRY_TEMP_SOURCE_LEN 24

/* Field validity bits.  A producer sets a bit only when the value is fresh
 * per the field's source policy; consumers must still check the source
 * timestamp when they need a tighter age bound. */
enum {
    PT_VALID_SPEED       = 1u << 0,
    PT_VALID_GPS         = 1u << 1,
    PT_VALID_ELEVATION   = 1u << 2,
    PT_VALID_HEADING     = 1u << 3,
    PT_VALID_SOC         = 1u << 4,
    PT_VALID_TEMP_MIN    = 1u << 5,
    PT_VALID_TEMP_MAX    = 1u << 6,
    PT_VALID_HV          = 1u << 7,
    PT_VALID_OUTSIDE     = 1u << 8,
    PT_VALID_CHARGE_KW   = 1u << 9,
    PT_VALID_GEAR        = 1u << 10,
    PT_VALID_PRECOND     = 1u << 11,
    PT_VALID_BATT_COND   = 1u << 12,
    PT_VALID_DOOR        = 1u << 13,
    PT_VALID_CABLE       = 1u << 14,
    PT_VALID_CHARGING    = 1u << 15,
    PT_VALID_READY       = 1u << 16,
    PT_VALID_UTILITY     = 1u << 17,
    PT_VALID_FACTORY_NAV = 1u << 18,
};

/* All timestamps are CLOCK_MONOTONIC milliseconds from the producer; both
 * daemons run on the same unit/boot, so consumers can compare them directly
 * against their own CLOCK_MONOTONIC.  utc_ms is the wall-clock sample time. */
typedef struct power_telemetry_record {
    uint32_t magic;
    uint16_t version;
    uint16_t size;
    uint32_t seq;
    uint32_t valid_mask;
    int64_t utc_ms;
    int64_t mono_ms;

    double speed_kmh;
    double lat;
    double lon;
    double elevation_m;
    double heading_deg;

    double soc_pct;
    double batt_min_c;
    double batt_max_c;
    double batt_temp_b2_c;
    double batt_temp_b4_c;

    double hv_voltage_v;
    double hv_current_a;
    double hv_power_kw;
    double outside_temp_c;
    double charge_kw;

    int32_t gear;
    int32_t precond_raw;
    int32_t batt_cond;
    int32_t door_state;
    int32_t door_warn;
    int32_t door_opt;
    int32_t ready;
    int32_t utility;
    int32_t cable;
    int32_t charging;
    int32_t parked;
    int32_t factory_nav;

    uint8_t raw_2fc[8];
    uint8_t raw_gear[8];
    uint8_t raw_cluster[8];
    uint8_t has_raw_2fc;
    uint8_t has_raw_gear;
    uint8_t has_raw_cluster;
    uint8_t reserved[5];
    char temp_source[POWER_TELEMETRY_TEMP_SOURCE_LEN];

    int64_t src_speed_ms;
    int64_t src_gps_ms;
    int64_t src_soc_ms;
    int64_t src_temp_ms;
    int64_t src_outside_ms;
    int64_t src_charge_ms;
    int64_t src_charge_kw_ms;
    int64_t src_gear_ms;
    int64_t src_precond_ms;
    int64_t src_batt_cond_ms;
    int64_t src_door_ms;
    int64_t src_ready_ms;
    int64_t src_utility_ms;
    int64_t src_cluster_ms;
} power_telemetry_record_t;

static inline int pt_record_ok(const power_telemetry_record_t *r)
{
    return r && r->magic == POWER_TELEMETRY_MAGIC &&
           r->version == POWER_TELEMETRY_VERSION &&
           r->size == sizeof(*r);
}

#endif
