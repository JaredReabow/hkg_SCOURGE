/*
 * SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
 * SPDX-License-Identifier: AGPL-3.0-only
 */
/* Host-side decode tests: include the daemon translation unit with main
 * renamed so static decoders can be exercised without a CAN interface. */
#define main power_telemetryd_daemon_main
#include "../src/power_telemetryd.c"
#undef main

#include <assert.h>
#include <math.h>
#include <string.h>

static void frame(uint16_t id, const uint8_t d[8])
{
    struct can_frame f;
    memset(&f, 0, sizeof(f));
    f.can_id = id;
    f.can_dlc = 8;
    memcpy(f.data, d, 8);
    handle_frame(&f, mono_ms());
}

int main(void)
{
    int64_t now = mono_ms();
    power_telemetry_record_t r;

    /* 0x2FC: SoC byte7/2, b2 min temp, b4 alternate; byte3 must not become
     * a fabricated max temperature. */
    uint8_t soc[8] = {0x0A, 0, 7, 8, 0, 0, 0x90, 0x9D};
    frame(ID_SOC, soc);
    assert(g_soc_valid && fabs(g_soc_pct - 78.5) < 0.01);
    assert(g_temp_b2 == 7 && g_temp_b4 == 0);
    assert(g_speed_valid == false);
    build_record(&r, mono_ms());
    assert((r.valid_mask & PT_VALID_SOC) != 0);
    assert((r.valid_mask & PT_VALID_TEMP_MIN) != 0);
    assert((r.valid_mask & PT_VALID_TEMP_MAX) == 0);
    assert(fabs(r.batt_min_c - 7.0) < 0.001);
    assert(r.has_raw_2fc && memcmp(r.raw_2fc, soc, 8) == 0);

    /* Invalid SoC/temperature are dropped, not clamped. */
    uint8_t bad_soc[8] = {0x0A, 0, 70, 8, 0, 0, 0x90, 0xFF};
    frame(ID_SOC, bad_soc);
    assert(!g_soc_valid);
    build_record(&r, mono_ms());
    assert((r.valid_mask & (PT_VALID_SOC | PT_VALID_TEMP_MIN)) == 0);

    /* Speed: (d6 + ((d7 & 3) << 8) + 1) / 2 km/h. */
    uint8_t speed[8] = {0, 0, 0, 0, 0, 0x60, 0x39, 0x00};
    frame(ID_SPEED, speed);
    assert(g_speed_valid && fabs(g_speed_kmh - 29.0) < 0.001);
    build_record(&r, mono_ms());
    assert((r.valid_mask & PT_VALID_SPEED) != 0);
    assert(fabs(r.speed_kmh - 29.0) < 0.001);

    /* Outside temp and charging/power. */
    uint8_t outside[8] = {0, 0, 0, 12, 0, 0, 0, 0};
    frame(ID_OUTSIDE, outside);
    uint8_t charge[8] = {0xE9, 0x03, 0x33, 0x14, 0x01, 0, 0, 0};
    frame(ID_CHARGE, charge);
    uint8_t power[8] = {0, 0, 0x30, 0x06, 0x21, 0, 0x61, 0x06};
    frame(ID_CHARGE_POWER, power);
    uint8_t gear[8] = {0, 0, 0, 0, 0x05, 0, 0, 0};
    frame(ID_GEAR, gear);
    uint8_t precond[8] = {0, 0x10, 0, 0x40, 0xFF, 0xFF, 0xFF, 0x0F};
    frame(ID_PRECOND, precond);
    uint8_t batt_cond[8] = {0, 0, 0, 0, 0, 0xC0, 0, 0};
    frame(ID_BATT_COND, batt_cond);
    uint8_t door[8] = {0xFF, 0, 0xD0, 0, 0x52, 0, 0, 0};
    frame(ID_CHARGEDOOR, door);
    uint8_t ready[8] = {0x04, 0, 0, 0, 0, 0, 0, 0};
    frame(ID_POWER, ready);
    uint8_t util[8] = {1, 0, 0, 0, 6, 0, 0, 0};
    frame(ID_UTIL, util);
    build_record(&r, mono_ms());
    assert((r.valid_mask & PT_VALID_OUTSIDE) && fabs(r.outside_temp_c - 12.0) < 0.001);
    assert((r.valid_mask & PT_VALID_CABLE) && r.cable == 1);
    assert((r.valid_mask & PT_VALID_CHARGING) && r.charging == 1);
    assert((r.valid_mask & PT_VALID_CHARGE_KW) && fabs(r.charge_kw - 97.0) < 0.001);
    assert((r.valid_mask & PT_VALID_GEAR) && r.gear == 5 && r.parked == 0);
    assert((r.valid_mask & PT_VALID_PRECOND) && r.precond_raw == 0x10);
    assert((r.valid_mask & PT_VALID_BATT_COND) && r.batt_cond == 3);
    assert((r.valid_mask & PT_VALID_DOOR) && r.door_state == 1);
    assert((r.valid_mask & PT_VALID_READY) && r.ready == 1);
    assert((r.valid_mask & PT_VALID_UTILITY) && r.utility == 1);

    /* GPS DMS parsing and compass signal handling. */
    double v = 0.0;
    assert(parse_dms("   string \"N: 10° 20' 30.00\\\"\"", &v));
    assert(fabs(v - (10.0 + 20.0 / 60.0 + 30.0 / 3600.0)) < 1e-6);
    assert(parse_dms("   string \"S: 12° 0' 0.00\\\"\"", &v) && fabs(v + 12.0) < 1e-6);
    assert(parse_dms("   string \"W: 5° 0' 0.00\\\"\"", &v) && fabs(v + 5.0) < 1e-6);
    assert(parse_altitude("   string \"48 m\"", &v) && fabs(v - 48.0) < 1e-6);
    monitor_line("signal member=SetRotate", now);
    monitor_line("   int32 292", now);
    monitor_line("   string \"N: 10° 20' 30.00\\\"\"", now);
    monitor_line("   string \"E: 5° 0' 0.00\\\"\"", now);
    monitor_line("   string \"48 m\"", now);
    assert(g_gps_valid && g_alt_valid && g_heading_valid);
    assert(fabs(g_lat - (10.0 + 20.0 / 60.0 + 30.0 / 3600.0)) < 1e-4 &&
           fabs(g_lon - 5.0) < 1e-4);
    assert(fabs(g_elevation_m - 48.0) < 0.001);
    build_record(&r, mono_ms());
    assert((r.valid_mask & PT_VALID_GPS) != 0);
    assert((r.valid_mask & PT_VALID_ELEVATION) != 0);
    assert((r.valid_mask & PT_VALID_HEADING) != 0);

    /* 0x4E8 raw frame round-trips so battery can distinguish its own echo. */
    uint8_t cluster[8] = {0x01, 0, 0, 0, 0x12, 0, 0, 0};
    frame(ID_CLUSTER, cluster);
    build_record(&r, mono_ms());
    assert((r.valid_mask & PT_VALID_FACTORY_NAV) != 0);
    assert(r.has_raw_cluster && memcmp(r.raw_cluster, cluster, 8) == 0);
    printf("record size=%zu\n", sizeof(power_telemetry_record_t));
    assert(sizeof(power_telemetry_record_t) == 368);

    /* Version/size validation rejects a truncated record. */
    assert(pt_record_ok(&r));
    r.size = 1;
    assert(!pt_record_ok(&r));
    printf("power-telemetry decode tests ok\n");
    return 0;
}
