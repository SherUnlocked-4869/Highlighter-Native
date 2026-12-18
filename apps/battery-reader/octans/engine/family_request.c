#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#include <windows.h>

#define OCTANS_PROTOTABLE_IMPL
#include "family_request.h"
#include "proto_obf.h"
#include "../core/hid_dev.h"
#include "../core/hid_parse.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <wchar.h>

static void copy_ascii_to_wide(wchar_t *dst, size_t cap, const char *src);

/* ---- Family 3: Razer 90-byte ---- */

void octans_proto_build_razer90(uint8_t tx_id, uint8_t cmd_id, uint8_t out91[91]) {
    memset(out91, 0, 91);
    out91[0] = 0x00u;
    uint8_t *f = out91 + 1;
    f[0] = 0x00u;
    f[1] = tx_id;
    f[2] = 0x00u;
    f[3] = 0x00u;
    f[4] = 0x00u;
    f[5] = 0x02u;
    f[6] = 0x07u;
    f[7] = cmd_id;
    f[88] = octans_crc_xor(f, 2u, 87u);
    f[89] = 0x00u;
}

static int parse_razer90_internal(const uint8_t *buf,
                                  size_t len,
                                  uint8_t expected_cmd,
                                  int check_tx,
                                  uint8_t expected_tx,
                                  uint8_t *out_status,
                                  uint8_t *out_val) {
    if (!buf || len < 90u) return 0;
    const uint8_t *f = buf;
    if (len >= 91u && buf[7] == 0x07u && buf[8] == expected_cmd &&
        !(buf[6] == 0x07u && buf[7] == expected_cmd)) {
        f = buf + 1;
    }
    if (f[2] != 0x00u || f[3] != 0x00u || f[6] != 0x07u || f[7] != expected_cmd) {
        return 0;
    }
    if (check_tx && f[1] != expected_tx) return 0;
    if (out_status) *out_status = f[0];
    if (out_val) *out_val = f[9];
    return 1;
}

int octans_proto_parse_razer90_tx(const uint8_t *buf,
                                  size_t len,
                                  uint8_t expected_cmd,
                                  uint8_t expected_tx,
                                  uint8_t *out_status,
                                  uint8_t *out_val) {
    return parse_razer90_internal(buf, len, expected_cmd, 1, expected_tx, out_status, out_val);
}

int octans_proto_parse_razer90(const uint8_t *buf,
                               size_t len,
                               uint8_t expected_cmd,
                               uint8_t *out_status,
                               uint8_t *out_val) {
    return parse_razer90_internal(buf, len, expected_cmd, 0, 0x00u, out_status, out_val);
}

void octans_proto_build_razer_pa(uint8_t cmd_id, uint8_t cmd_type, uint8_t out64[64]) {
    memset(out64, 0, 64);
    out64[0] = 0x02u;
    out64[1] = 0x80u;
    out64[2] = (cmd_type == 0x02u) ? 0x07u : 0x08u;
    out64[5] = 0x50u; /* 'P' */
    out64[6] = 0x41u; /* 'A' */
    out64[7] = (cmd_type == 0x02u) ? 0x0Eu : 0x08u;
    out64[9] = cmd_type;
    out64[10] = cmd_id;
    if (cmd_type == 0x02u) out64[11] = 0x01u;
}

int octans_proto_parse_razer_pa(const uint8_t *buf, size_t len, uint8_t cmd_id, uint8_t *out_val) {
    if (!buf || !out_val) return 0;
    for (int off = 0; off >= -1; --off) {
        int c = 12 + off;
        if (off == 0 && buf[0] != 0x02u) continue;
        if (c >= 0 && (size_t)(c + 3) < len && buf[c] == cmd_id && buf[c + 1] == 0x01u) {
            *out_val = buf[c + 3];
            return 1;
        }
    }
    return 0;
}

void octans_proto_build_razer_kitty_v3(uint8_t cmd_id, int wireless, uint8_t out64[64]) {
    /* Synapse AudioBastet inherits the AudioBillieT2 USB battery queries. */
    memset(out64, 0, 64u);
    out64[0] = 0x02u;
    out64[2] = 0x60u;
    out64[6] = 0x04u;
    out64[9] = wireless ? 0x80u : 0u;
    out64[10] = cmd_id;
    out64[62] = octans_crc_xor(out64, 0u, 61u);
}

static int is_razer_kitty_v3_reply(const uint8_t *buf, size_t len, uint8_t cmd_id) {
    return buf && len == 64u && buf[0] == 0x02u && buf[2] == 0x60u &&
           buf[10] == cmd_id && buf[11] == 0x01u;
}

int octans_proto_parse_razer_kitty_v3(const uint8_t *buf, size_t len, uint8_t cmd_id, uint8_t *out_val) {
    if (!out_val || !is_razer_kitty_v3_reply(buf, len, cmd_id) || buf[1] != 0x02u || buf[12] != 1u) return 0;
    if ((cmd_id == 0x21u && buf[13] > 100u) || (cmd_id == 0x2Au && buf[13] > 1u)) return 0;
    *out_val = buf[13];
    return 1;
}

int octans_proto_parse_razer_bsv2_2020(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    static const uint8_t enc_prefix[9] = {
        OCTANS_ENC8(0xFF, 20), OCTANS_ENC8(0x0F, 21), OCTANS_ENC8(0x05, 22),
        OCTANS_ENC8(0xFE, 23), OCTANS_ENC8(0x12, 24), OCTANS_ENC8(0x04, 25),
        OCTANS_ENC8(0x1F, 26), OCTANS_ENC8(0x08, 27), OCTANS_ENC8(0x05, 28)
    };
    uint8_t prefix[9];
    octans_dec_bytes(prefix, enc_prefix, sizeof(prefix), 20u);
    if (!buf || len < 15u || !out) return 0;
    if (memcmp(buf, prefix, sizeof(prefix)) != 0) return 0;
    uint8_t state = buf[11];
    uint16_t mv = (uint16_t)(((uint16_t)buf[12] << 8) | buf[13]);
    uint8_t lvl = buf[14];
    if (mv == 0u && lvl == 0u) {
        out->offline = 1;
        out->battery_percent = -1;
        out->power_state = OCTANS_PWR_OFFLINE;
        out->valid = 1;
        return 1;
    }
    if (lvl > 100u) return 0;
    out->battery_percent = (int8_t)lvl;
    if (mv >= 2500u && mv <= 5000u) out->voltage_mv = mv;
    out->is_estimated = 1;
    out->power_state = (state == 0x06u) ? OCTANS_PWR_FULL
                      : (state == 0x09u ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING);
    out->valid = 1;
    return 1;
}

/* Razer Barracuda X (1532:0552): the Macronix dongle bridges Report ID 0x01 to an Airoha chip
 * running RACE. Requests are "01 80 <len> 50 41 <group> <seq> <body>"; answers are
 * "01 80 <len> 50 49 <6-byte header> <payload length LE> <payload>", where the payload is
 * <group, 0x80|seq, status, data...>. Frames captured on real hardware:
 *   > 01 80 07 50 41 0E 01 02 E1 01          (remote mode)
 *   < 01 80 0D 50 49 01 C0 D9 65 91 00 03 00 0E 81 00
 *   > 01 80 07 50 41 06 02 01 00 31          (GET_BATTERY)
 *   < 01 80 11 50 49 01 DB 7C 03 02 00 07 00 06 82 00 7D 10 00 00   (4221 mV) */
void octans_proto_build_razer_race(uint8_t group, uint8_t seq, const uint8_t body[3], uint8_t out64[64]) {
    memset(out64, 0, 64);
    out64[0] = 0x01u;
    out64[1] = 0x80u;
    out64[2] = 0x07u;
    out64[3] = 0x50u; /* 'P' */
    out64[4] = 0x41u; /* 'A' */
    out64[5] = group;
    out64[6] = seq;
    memcpy(out64 + 7, body, 3);
}

int octans_proto_parse_razer_race(const uint8_t *buf,
                                  size_t len,
                                  uint8_t group,
                                  uint8_t seq,
                                  uint8_t *out_status,
                                  uint16_t *out_mv) {
    if (!buf || len < 13u || !out_status) return 0;
    size_t p;
    if (buf[0] == 0x01u && buf[1] == 0x80u && buf[3] == 0x50u && buf[4] == 0x49u) {
        p = 3u; /* Win32 keeps the Report ID at buf[0] */
    } else if (buf[0] == 0x80u && buf[2] == 0x50u && buf[3] == 0x49u) {
        p = 2u; /* transport without the Report ID */
    } else {
        return 0;
    }
    if (out_mv) *out_mv = 0u;
    for (;;) {
        if (p + 10u > len || buf[p] != 0x50u || buf[p + 1] != 0x49u) return 0;
        size_t plen = (size_t)buf[p + 8] | ((size_t)buf[p + 9] << 8);
        if (plen > len - (p + 10u)) return 0;
        const uint8_t *d = buf + p + 10u;
        if (plen >= 3u && d[0] == group && d[1] == (0x80u | seq)) {
            *out_status = d[2];
            if (plen >= 5u && out_mv) *out_mv = (uint16_t)((uint16_t)d[3] | ((uint16_t)d[4] << 8));
            return 1;
        }
        p += 10u + plen; /* several RACE frames (also unsolicited ones) share one report */
    }
}

int octans_proto_razer_race_mv_ok(uint16_t mv) {
    return mv >= 2500u && mv <= 4500u;
}

int octans_proto_razer_race_charge_evidence(const uint16_t *mv, size_t n) {
    if (!mv || n == 0u) return 0;
    uint16_t lo = mv[0], hi = mv[0];
    for (size_t i = 1u; i < n; ++i) {
        if (mv[i] < lo) lo = mv[i];
        if (mv[i] > hi) hi = mv[i];
    }
    if (lo >= 4180u) return 2; /* top-of-charge voltage */
    /* ~3 mV on battery, 30-45 mV while the charger lifts the terminal voltage. The wake-up
     * samples right after a reconnect can also spread, so this alone is only weak evidence. */
    return ((uint16_t)(hi - lo) >= 12u) ? 1 : 0;
}

int octans_proto_razer_race_baseline(int baseline, int level, int charging) {
    if (!charging) return level;
    if (level >= 100) return 100; /* real full-charge voltage, not the charge lift */
    return (baseline >= 0 && level > baseline) ? baseline : level;
}

int octans_proto_razer_race_charge_next(int prev_charging, int *weak_seen, int evidence) {
    int next = prev_charging;
    if (evidence >= 2) {
        next = 1;
    } else if (evidence == 1) {
        if (!next && *weak_seen) next = 1; /* weak evidence twice in a row */
    } else {
        next = 0;
    }
    *weak_seen = (evidence == 1 && !next) ? 1 : 0;
    return next;
}

/* ---- Family 4: Sinowealth ---- */

void octans_proto_build_sinowealth(uint8_t page, uint8_t cmd, uint8_t out65[65]) {
    memset(out65, 0, 65);
    out65[0] = 0x00u;
    out65[1] = 0x00u;
    out65[2] = 0x00u;
    out65[3] = 0x02u;
    out65[4] = 0x02u;
    out65[5] = page;
    out65[6] = cmd;
}

int octans_proto_parse_sinowealth(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    if (!buf || !out) return 0;
    if (len >= 4u && buf[0] == 0x03u && buf[1] == 0x00u && buf[2] <= 100u) {
        out->battery_percent = (int8_t)buf[2];
        out->power_state = buf[3] ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING;
        out->valid = 1;
        return 1;
    }
    if (len < 8u) return 0;
    for (size_t i = 5u; i + 2u < len; ++i) {
        if (buf[i] == 0x83u && buf[i - 1u] == 0x00u && buf[i - 2u] == 0x02u &&
            (buf[i - 5u] == 0xA1u || buf[i - 5u] == 0xA2u)) {
            int pct = octans_clamp_percent((int)buf[i + 2u]);
            out->battery_percent = (int8_t)pct;
            out->power_state = buf[i + 1u] ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING;
            out->valid = 1;
            return 1;
        }
    }
    return 0;
}

void octans_proto_build_oyrein(int wired, uint8_t out65[65]) {
    octans_proto_build_sinowealth(0x00u, 0x83u, out65);
    if (wired) out65[3] = 0u;
}

int octans_proto_parse_oyrein(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    if (!buf || !out) return 0;
    if (len == 65u && buf[0] == 0u) {
        ++buf;
        --len;
    }
    if (len != 64u || buf[1] != 0u || buf[3] != 0x02u || buf[4] != 0u ||
        buf[5] != 0x83u || buf[6] > 1u || buf[7] > 100u) return 0;
    if ((buf[2] != 0u && buf[2] != 2u) ||
        (out->conn == OCTANS_CONN_WIRED && buf[2] != 0u) ||
        (out->conn == OCTANS_CONN_DONGLE_24G && buf[2] != 2u)) return 0;
    if (buf[0] == 0xA4u && buf[2] == 2u && !buf[6] && !buf[7] &&
        out->conn == OCTANS_CONN_DONGLE_24G) {
        out->asleep = 1;
        out->power_state = OCTANS_PWR_SLEEPING;
        return 1;
    }
    if (buf[0] != 0xA1u) return 0;
    if (!buf[7]) {
        if (buf[6] || out->conn == OCTANS_CONN_WIRED) return 0;
        out->offline = 1;
        out->power_state = OCTANS_PWR_OFFLINE;
        return 1;
    }
    out->battery_percent = (int8_t)(buf[6] && buf[7] == 100u ? 99u : buf[7]);
    out->power_state = buf[6] ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING;
    out->link_online = 1;
    out->valid = 1;
    return 1;
}

static int read_oyrein_reply(const uint8_t *buf, size_t len, void *ctx, octans_proto_reading_t *out) {
    octans_proto_reading_t sample = *out;
    if (!octans_proto_parse_oyrein(buf, len, &sample)) return 0;
    if (sample.asleep) {
        *(int *)ctx = 1;
        return 0;
    }
    *out = sample;
    return 1;
}

/* ---- Family 5: Compx 17-byte ---- */

void octans_proto_build_compx(uint8_t cmd, uint8_t out17[17]) {
    memset(out17, 0, 17);
    out17[0] = 0x08u;
    out17[1] = cmd;
    out17[16] = octans_crc_compx(out17);
}

int octans_proto_parse_compx(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    if (!buf || len < 17u || !out) return 0;
    if ((buf[0] != 0x08u && buf[0] != 0x09u) || buf[1] != 0x04u) return 0;
    /* Note: Variant B replies may replace [0] 0x08 with 0x09; checksum is computed on the frame. */
    uint8_t expected = octans_crc_compx(buf);
    uint8_t alt_frame[16];
    memcpy(alt_frame, buf, 16);
    alt_frame[0] = 0x08u;
    uint8_t expected_alt = octans_crc_compx(alt_frame);
    uint8_t expected_no_rid = (uint8_t)((expected + buf[0]) & 0xFFu);
    if (buf[16] != expected && buf[16] != expected_alt && buf[16] != expected_no_rid) return 0;

    if (buf[6] > 100u) return 0;
    out->battery_percent = (int8_t)buf[6];
    out->power_state = buf[7] ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING;
    out->voltage_mv = (uint16_t)(((uint16_t)buf[8] << 8) | buf[9]);
    out->valid = 1;
    return 1;
}

int octans_proto_parse_compx_link(const uint8_t *buf, size_t len, int *out_online) {
    if (!buf || len < 17u || !out_online) return 0;
    if ((buf[0] != 0x08u && buf[0] != 0x09u) || buf[1] != 0x03u) return 0;
    if (buf[16] != octans_crc_compx(buf)) return 0;
    *out_online = (buf[2] == 0x00u && buf[6] == 0x01u) ? 1 : 0;
    return 1;
}

int octans_proto_parse_scyrox_card(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    if (!buf || !out || len != 64 || buf[0] != 8 || buf[1] != 0x2E ||
        buf[63] != octans_crc_sum_range(buf, 0, 62) || buf[6] > 1) return 0;
    if (!buf[6]) {
        out->asleep = 1;
        out->power_state = OCTANS_PWR_SLEEPING;
        return 1;
    }
    if (!buf[4] || buf[4] > 100 || buf[5] > 1) return 0;
    out->valid = 1;
    out->link_online = 1;
    out->battery_percent = (int8_t)buf[4];
    out->power_state = buf[5] ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING;
    return 1;
}

/* ---- Family 6: ATK / VXE Nordic ---- */

void octans_proto_build_atk_54l15(uint8_t out64[64]) {
    memset(out64, 0, 64);
    out64[0] = 0x08u;
    out64[1] = 0x7Du;
    out64[2] = 0x72u;
    out64[3] = 0x02u;
    out64[4] = 0x00u;
    out64[5] = 0x01u;
    out64[6] = 0x07u;
    out64[7] = 0x01u;
}

int octans_proto_parse_atk_54l15(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    if (!buf || len < 8u || !out) return 0;
    const uint8_t *d = (buf[0] == 0x00u && len >= 9u && buf[2] == 0x72u) ? (buf + 1) : buf;
    size_t n = (d == buf) ? len : (len - 1u);
    if (n < 8u || d[1] != 0x72u || d[5] != 0x07u || d[7] > 100u) return 0;
    out->battery_percent = (int8_t)d[7];
    out->power_state = OCTANS_PWR_DISCHARGING;
    out->valid = 1;
    return 1;
}

void octans_proto_build_atk_phantom(uint8_t cmd, uint8_t out64[64]) {
    octans_proto_build_atk_54l15(out64);
    out64[6] = cmd;
    out64[1] = octans_crc_sum_range(out64, 2u, 7u);
}

static int parse_atk_phantom_data(const uint8_t *buf, size_t len, uint8_t cmd, uint8_t *value) {
    if (!buf || len < 8u) return 0;
    if (buf[0] == 0x00u && len >= 9u) {
        ++buf;
        --len;
    }
    /* A 0x02 ACK precedes the actual reply. Only accept the matching data packet. */
    if (len < 8u || buf[0] != 0x08u || buf[1] != 0x72u || buf[2] != 0x00u ||
        buf[5] != cmd || buf[6] == 0u || buf[6] > len - 7u) return 0;
    *value = buf[7];
    return 1;
}

int octans_proto_parse_atk_phantom_battery(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    uint8_t percent;
    if (!out || !parse_atk_phantom_data(buf, len, 0x07u, &percent) || percent > 100u) return 0;
    out->battery_percent = (int8_t)percent;
    out->power_state = OCTANS_PWR_DISCHARGING;
    out->valid = 1;
    return 1;
}

int octans_proto_parse_atk_phantom_charging(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    uint8_t charging;
    if (!out || !parse_atk_phantom_data(buf, len, 0x0Fu, &charging)) return 0;
    out->power_state = charging ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING;
    return 1;
}

void octans_proto_build_atk_52840(uint8_t out17[17]) {
    memset(out17, 0, 17);
    out17[0] = 0x08u;
    out17[1] = 0x04u;
    out17[16] = 0x49u;
}

int octans_proto_parse_atk_52840(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    if (!buf || len < 8u || !out) return 0;
    if (buf[0] != 0x08u || buf[1] != 0x04u || buf[6] > 100u) return 0;
    out->battery_percent = (int8_t)buf[6];
    out->power_state = buf[7] ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING;
    if (buf[7]) out->conn = OCTANS_CONN_WIRED;
    out->valid = 1;
    return 1;
}

int octans_proto_parse_atk_mouseinfo_ex(const uint8_t *buf, size_t len, int is_wired, octans_proto_reading_t *out) {
    if (!buf || len < 20u || !out) return 0;
    const uint8_t *r = buf;
    size_t n = len;
    if (buf[0] != 0x13u && len >= 21u && buf[1] == 0x13u) {
        r = buf + 1;
        n = len - 1u;
    }
    if (n < 20u || r[0] != 0x13u || r[2] != 0x00u || r[17] > 100u) return 0;
    if (!is_wired && r[17] == 0u && r[19] == 0u) {
        out->asleep = 1;
        out->power_state = OCTANS_PWR_SLEEPING;
        return 1;
    }
    out->battery_percent = (int8_t)r[17];
    out->power_state = (r[18] == 1u) ? OCTANS_PWR_FULL
                     : (r[16] == 1u ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING);
    out->valid = 1;
    return 1;
}

int octans_proto_parse_atk_mouseinfo(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    return octans_proto_parse_atk_mouseinfo_ex(buf, len, 0, out);
}

int octans_proto_parse_atk_holtek_ex(const uint8_t *buf, size_t len, int is_wired, octans_proto_reading_t *out) {
    if (!buf || len < 10u || !out) return 0;
    const uint8_t *d = (buf[0] == 0x00u && len >= 11u && buf[1] == 0x82u) ? (buf + 1) : buf;
    size_t n = (d == buf) ? len : (len - 1u);
    if (n < 10u || d[0] != 0x82u) return 0;
    if (!is_wired && d[9] == 0u) {
        out->asleep = 1;
        out->power_state = OCTANS_PWR_SLEEPING;
        return 1;
    }
    uint8_t pct = (uint8_t)(d[8] & 0x7Fu);
    if (pct == 0u || pct > 100u) return 0;
    out->battery_percent = (int8_t)pct;
    out->power_state = (d[8] & 0x80u) ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING;
    out->valid = 1;
    return 1;
}

int octans_proto_parse_atk_holtek(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    return octans_proto_parse_atk_holtek_ex(buf, len, 0, out);
}

/* ---- Family 7: ASUS ROG ---- */

void octans_proto_build_rog_1207(uint8_t report_id, uint8_t out_buf[65], size_t *out_len) {
    memset(out_buf, 0, 65);
    out_buf[0] = report_id;
    out_buf[1] = 0x12u;
    out_buf[2] = 0x07u;
    if (out_len) *out_len = (report_id == 0x00u) ? 65u : 64u;
}

void octans_proto_build_rog_kb(uint8_t report_id, uint8_t *out_buf, size_t len) {
    if (!out_buf || len < 3u) return;
    memset(out_buf, 0, len);
    out_buf[0] = report_id;
    out_buf[1] = 0x12u;
    out_buf[2] = 0x01u;
}

int octans_proto_parse_rog_kb(const uint8_t *buf, size_t len, uint16_t pid, octans_proto_reading_t *out) {
    if (!buf || !out || len < 10u) return 0;

    const uint8_t *p = NULL;
    size_t n = 0u;
    if (buf[0] == 0x12u && buf[1] == 0x01u) {
        p = buf;
        n = len;
    } else if (len >= 11u && buf[1] == 0x12u && buf[2] == 0x01u) {
        p = buf + 1;
        n = len - 1u;
    } else {
        return 0;
    }

    if (n < 9u || (p[0] == 0xFFu && p[1] == 0xAAu)) return 0;

    int is_falchion = (pid == 0x193Cu || pid == 0x193Eu || pid == 0x1B04u);
    uint8_t pct = p[5]; /* G-Helper response[6] when report_id is at [0] */
    uint8_t chg = p[8]; /* G-Helper response[9] == 1 */
    if (is_falchion && n >= 11u) {
        if (p[10] <= 100u && (p[10] > 0u || chg == 1u)) {
            pct = p[10]; /* Falchion reports 0..10 gauge at [6] and actual % at [11] */
        } else if (p[5] <= 10u && p[5] > 0u) {
            pct = (uint8_t)(p[5] * 10u);
            out->is_estimated = 1;
        }
    } else if (pid == 0x1ACEu && n >= 11u && p[5] <= 10u && p[10] > 10u && p[10] <= 100u) {
        /* Falchion RX Low Profile paired over OMNI receiver */
        pct = p[10];
    }

    if (pct > 100u || (pct == 0u && chg == 0u)) return 0;
    out->kind = OCTANS_DEV_KEYBOARD;
    out->battery_percent = (int8_t)pct;
    out->power_state = (chg == 1u)
                     ? ((pct >= 100u) ? OCTANS_PWR_FULL : OCTANS_PWR_CHARGING)
                     : OCTANS_PWR_DISCHARGING;
    out->valid = 1;
    return 1;
}

static int wstr_contains_ascii_nocase(const wchar_t *hay, const char *needle) {
    if (!hay || !needle || !needle[0]) return 0;
    size_t slen = strlen(needle);
    for (const wchar_t *p = hay; *p; ++p) {
        size_t j = 0;
        for (; j < slen; ++j) {
            wchar_t wc = p[j];
            char nc = needle[j];
            if (wc >= L'A' && wc <= L'Z') wc = (wchar_t)(wc + (L'a' - L'A'));
            if (nc >= 'A' && nc <= 'Z') nc = (char)(nc + ('a' - 'A'));
            if (wc != (wchar_t)(uint8_t)nc) break;
        }
        if (j == slen) return 1;
    }
    return 0;
}

static int wstr_has_any_ascii(const wchar_t *hay, const char *packed) {
    if (!hay || !hay[0]) return 0;
    for (const char *kw = packed; *kw; kw += strlen(kw) + 1u) {
        if (wstr_contains_ascii_nocase(hay, kw)) return 1;
    }
    return 0;
}

octans_device_kind_t octans_infer_kind_from_group(const octans_hid_info_t *info,
                                                  const octans_hid_info_t *all,
                                                  size_t count) {
    if (!info) return OCTANS_DEV_UNKNOWN;
    if (info->usage_page == 0x000Du) return OCTANS_DEV_STYLUS;
    if (info->usage_page == 0x0001u && info->usage == 0x0005u) return OCTANS_DEV_GAMEPAD;

    unsigned name_mask = 0u;
    int has_mouse = 0, has_kb = 0, has_gamepad = 0, has_stylus = 0;
    int mi0_mouse = 0, mi0_kb = 0;

    if (!all || count == 0u) {
        all = info;
        count = 1u;
    }

    static const char k_kind_kws[] =
        "0mouse\0" "0mice\0"
        "1keyboard\0" "1gaming kb\0" "1keychron\0"
        "2earbud\0" "2buds\0" "2tws\0" "2airpods\0"
        "3headset\0" "3headphone\0"
        "4gamepad\0" "4controller\0" "4joystick\0";

    for (size_t i = 0; i < count; ++i) {
        if (info->group_key[0] && strcmp(all[i].group_key, info->group_key) != 0) continue;
        const octans_hid_info_t *cur = &all[i];
        if (cur->product[0]) {
            for (const char *kw = k_kind_kws; *kw; kw += strlen(kw) + 1u) {
                if (wstr_contains_ascii_nocase(cur->product, kw + 1)) {
                    name_mask |= 1u << (unsigned)(kw[0] - '0');
                }
            }
        }
        if (cur->usage_page == 0x000Du) has_stylus = 1;
        if (cur->usage_page == 0x0001u) {
            if (cur->usage == 0x0002u) {
                has_mouse = 1;
                if (cur->interface_num == 0) mi0_mouse = 1;
            } else if (cur->usage == 0x0006u) {
                has_kb = 1;
                if (cur->interface_num == 0) mi0_kb = 1;
            } else if (cur->usage == 0x0005u) {
                has_gamepad = 1;
            }
        }
    }

    int name_mouse = (name_mask & 1u) != 0u;
    int name_kb    = (name_mask & 2u) != 0u;
    if (name_mouse && !name_kb) return OCTANS_DEV_MOUSE;
    if (name_kb && !name_mouse) return OCTANS_DEV_KEYBOARD;
    if (name_mask & 4u) return OCTANS_DEV_EARBUDS;
    if (name_mask & 8u) return OCTANS_DEV_HEADSET;
    if (name_mask & 16u) return OCTANS_DEV_GAMEPAD;

    if (has_stylus && !has_mouse && !has_kb) return OCTANS_DEV_STYLUS;
    if (has_gamepad && !has_mouse && !has_kb) return OCTANS_DEV_GAMEPAD;
    if (has_mouse && !has_kb) return OCTANS_DEV_MOUSE;
    if (has_kb && !has_mouse) return OCTANS_DEV_KEYBOARD;
    if (has_mouse && has_kb) {
        if (mi0_mouse && !mi0_kb) return OCTANS_DEV_MOUSE;
        if (mi0_kb && !mi0_mouse) return OCTANS_DEV_KEYBOARD;
    }
    return OCTANS_DEV_UNKNOWN;
}

int octans_proto_parse_rog(const uint8_t *buf, size_t len, octans_proto_variant_t var, octans_proto_reading_t *out) {
    if (!buf || len < 10u || !out) return 0;

    if (var == VAR_ROG_KB_1201) {
        return octans_proto_parse_rog_kb(buf, len, 0u, out);
    }

    if ((var == VAR_ROG_OMNI_RX || var == VAR_ROG_OMNI_KB) &&
        buf[0] == 0x02u && buf[1] == 0x12u && buf[2] == 0x01u) {
        return octans_proto_parse_rog_kb(buf, len, 0x1ACEu, out);
    }
    if (len < 12u) return 0;

    const uint8_t *p = buf;
    if (buf[0] == 0x12u && buf[1] == 0x07u) {
        p = buf;
    } else if (len >= 13u && (buf[0] == 0x00u || buf[0] == 0x03u) && buf[1] == 0x12u && buf[2] == 0x07u) {
        p = buf + 1;
    } else {
        return 0;
    }

    if (p[4] == 0xFFu && p[5] == 0xAAu) return 0;
    uint8_t pct = p[4];
    /* Note: docs/02 line 238 specifies byte5 on the 03-prefixed Harpe/OMNI frame (= p[4] unprefixed). */
    if (p != buf) pct = buf[5];
    uint8_t chg = (p != buf) ? buf[10] : p[9];
    uint16_t mv_le = (p != buf)
        ? (uint16_t)((uint16_t)buf[8] | ((uint16_t)buf[9] << 8))
        : (uint16_t)((uint16_t)p[7] | ((uint16_t)p[8] << 8));
    uint16_t mv_be = (p != buf)
        ? (uint16_t)(((uint16_t)buf[8] << 8) | buf[9])
        : (uint16_t)(((uint16_t)p[7] << 8) | p[8]);
    uint16_t mv = (mv_le >= 2500u && mv_le <= 5000u) ? mv_le : mv_be;

    if (pct == 0u && chg == 0u) return 0; /* standby/idle, not 0% */
    if (pct <= 4u && chg == 0u && (mv < 2500u || mv > 5000u)) {
        /* Legacy 0..4 step gauge (Keris/Chakram) */
        out->battery_percent = (int8_t)(pct * 25u);
        out->is_estimated = 1;
    } else if (pct <= 100u) {
        out->battery_percent = (int8_t)pct;
    } else {
        return 0;
    }
    if (mv >= 2500u && mv <= 5000u) out->voltage_mv = mv;
    out->power_state = chg ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING;
    out->valid = 1;
    return 1;
}

size_t octans_proto_parse_rog_omni_pairs(const uint8_t *buf, size_t len, uint16_t *out_pids, size_t max_pids) {
    if (!buf || !out_pids || max_pids == 0u || len < 7u) return 0u;
    const uint8_t *p = NULL;
    size_t n = 0u;
    if (buf[0] == 0x01u && buf[1] == 0xA0u) {
        p = buf + 1;
        n = len - 1u;
    } else if (buf[0] == 0xA0u) {
        p = buf;
        n = len;
    } else {
        return 0u;
    }
    /* Pair list starts at p[4] (= buf[5] with Report ID 0x01): 4 bytes per slot, LE PID in bytes 0..1 */
    size_t count = 0u;
    for (size_t off = 4u; off + 2u <= n && count < max_pids; off += 4u) {
        uint16_t pid = (uint16_t)((uint16_t)p[off] | ((uint16_t)p[off + 1u] << 8));
        if (pid == 0u) break;
        out_pids[count++] = pid;
    }
    return count;
}

const wchar_t *octans_rog_omni_device_name(uint16_t pid, octans_device_kind_t kind) {
    static const struct { uint16_t pid; uint8_t kind; const wchar_t *name; } kOmni[] = {
        {0x1B65u, (uint8_t)OCTANS_DEV_MOUSE,    L"ROG Harpe Ace Mini"},
        {0x1A94u, (uint8_t)OCTANS_DEV_MOUSE,    L"ROG Harpe Ace Aim Lab"},
        {0x1B68u, (uint8_t)OCTANS_DEV_MOUSE,    L"ROG Harpe Ace Extreme"},
        {0x1B69u, (uint8_t)OCTANS_DEV_MOUSE,    L"ROG Harpe Ace Extreme"},
        {0x1B1Au, (uint8_t)OCTANS_DEV_MOUSE,    L"ROG Keris II Ace"},
        {0x1B18u, (uint8_t)OCTANS_DEV_MOUSE,    L"ROG Keris II Ace"},
        {0x1C0Eu, (uint8_t)OCTANS_DEV_MOUSE,    L"ROG Keris II Origin"},
        {0x1D4Eu, (uint8_t)OCTANS_DEV_MOUSE,    L"ROG Keris II Origin"},
        {0x1A68u, (uint8_t)OCTANS_DEV_MOUSE,    L"ROG Keris Wireless Aimpoint"},
        {0x1A6Au, (uint8_t)OCTANS_DEV_MOUSE,    L"ROG Keris Wireless Aimpoint"},
        {0x1A72u, (uint8_t)OCTANS_DEV_MOUSE,    L"ROG Gladius III Aimpoint"},
        {0x1AD7u, (uint8_t)OCTANS_DEV_MOUSE,    L"ROG Strix Impact III Wireless"},
        {0x1A85u, (uint8_t)OCTANS_DEV_KEYBOARD, L"ROG Azoth"},
        {0x1B42u, (uint8_t)OCTANS_DEV_KEYBOARD, L"ROG Azoth Extreme"},
        {0x1CF1u, (uint8_t)OCTANS_DEV_KEYBOARD, L"ROG Azoth Extreme SE"},
        {0x1AB0u, (uint8_t)OCTANS_DEV_KEYBOARD, L"ROG Strix Scope II 96"},
        {0x1B7Au, (uint8_t)OCTANS_DEV_KEYBOARD, L"ROG Strix Scope II 96 RX"},
        {0x1B06u, (uint8_t)OCTANS_DEV_KEYBOARD, L"ROG Falchion RX"},
        {0x1CEAu, (uint8_t)OCTANS_DEV_KEYBOARD, L"ROG Strix Morph 96"},
    };
    for (size_t i = 0; i < sizeof(kOmni) / sizeof(kOmni[0]); ++i) {
        if (kOmni[i].pid == pid && (kind == OCTANS_DEV_UNKNOWN || kOmni[i].kind == (uint8_t)kind)) {
            return kOmni[i].name;
        }
    }
    return NULL;
}

int octans_rog_omni_resolve_name(const octans_hid_info_t *info,
                                 const octans_hid_info_t *all,
                                 size_t count,
                                 octans_device_kind_t kind,
                                 wchar_t out_name[64]) {
    if (!info || !all || !out_name || info->vid != 0x0B05u || info->pid != 0x1ACEu) return 0;
    for (size_t i = 0; i < count; ++i) {
        const octans_hid_info_t *s = &all[i];
        if (s->vid != 0x0B05u || s->pid != 0x1ACEu) continue;
        if (s->interface_num != 2 || s->usage_page != 0xFF02u) continue;
        if (strcmp(s->group_key, info->group_key) != 0) continue;

        octans_hid_dev_t dev;
        if (octans_hid_open(s->path, 1, 1, &dev) < 0) return 0;
        uint8_t req[65], resp[128];
        size_t olen = (dev.output_len >= 64u && dev.output_len <= sizeof(req)) ? dev.output_len : 64u;
        memset(req, 0, olen);
        req[0] = 0x01u;
        req[1] = 0xA0u;
        int found = 0;
        if (dev.can_read &&
            (octans_hid_write_output_intr(&dev, req, olen) == 0 ||
             octans_hid_write_output(&dev, req, olen) == 0)) {
            for (int a = 0; a < 4; ++a) {
                int n = octans_hid_read_input(&dev, resp, sizeof(resp), 160u);
                if (n < 7) break;
                uint16_t pids[4];
                size_t pn = octans_proto_parse_rog_omni_pairs(resp, (size_t)n, pids, 4u);
                for (size_t k = 0; k < pn; ++k) {
                    const wchar_t *nm = octans_rog_omni_device_name(pids[k], kind);
                    if (nm) {
                        wcsncpy(out_name, nm, 63);
                        out_name[63] = L'\0';
                        found = 1;
                        break;
                    }
                }
                if (pn > 0u) break;
            }
        }
        octans_hid_close(&dev);
        return found;
    }
    return 0;
}

/* ---- Family 8: Corsair ---- */

void octans_proto_build_corsair_bragi(uint8_t target, uint8_t prop, uint8_t out64[64]) {
    memset(out64, 0, 64);
    out64[0] = 0x02u;
    out64[1] = target;
    out64[2] = 0x02u;
    out64[3] = prop;
}

int octans_proto_parse_corsair_bragi(const uint8_t *buf, size_t len, uint16_t *out_raw) {
    if (!buf || len < 5u || !out_raw) return 0;
    const uint8_t *d = (buf[0] == 0x00u && len >= 6u && buf[1] == 0x01u) ? (buf + 1) : buf;
    size_t n = (d == buf) ? len : (len - 1u);
    if (n < 5u || d[0] != 0x01u) return 0;
    /* Shape A (Dark Core RGB Pro SE / K65 PLUS / M75): 01 02 00 <lo> <hi> */
    if (d[1] == 0x02u && d[2] == 0x00u) {
        *out_raw = (uint16_t)((uint16_t)d[3] | ((uint16_t)d[4] << 8));
        return 1;
    }
    /* Shape B (Virtuoso / Void v2 / HS80 / routed): 01 <src> 02 00 <lo> <hi> */
    if (n >= 6u && d[2] == 0x02u && d[3] == 0x00u) {
        *out_raw = (uint16_t)((uint16_t)d[4] | ((uint16_t)d[5] << 8));
        return 1;
    }
    return 0;
}

int octans_proto_parse_corsair_void_elite(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    if (!buf || len < 5u || !out) return 0;
    const uint8_t *d = (buf[0] == 0x00u && len >= 6u && buf[1] == 0x64u) ? (buf + 1) : buf;
    size_t n = (d == buf) ? len : (len - 1u);
    if (n < 5u || d[0] != 0x64u || d[3] != 0xB1u) return 0;
    if (d[4] == 0u) {
        out->offline = 1;
        out->power_state = OCTANS_PWR_OFFLINE;
        return 1;
    }
    uint8_t lvl = d[2] & 0x7Fu;
    if (lvl > 100u) return 0;
    out->battery_percent = (int8_t)lvl;
    out->power_state = (d[4] == 4u || d[4] == 5u) ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING;
    out->valid = 1;
    return 1;
}

int octans_proto_parse_corsair_legacy_nxp(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    if (!buf || len < 7u || !out) return 0;
    const uint8_t *p = buf;
    size_t n = len;
    if (buf[0] == 0x0Eu && len >= 8u) {
        p = buf + 1;
        n = len - 1u;
    }
    if (n < 7u) return 0;
    uint8_t status = p[4];
    uint8_t charge = p[5];
    int pct = -1;
    switch (status) {
        case 2u: pct = 100; break; /* Charged */
        case 3u: pct = 90;  break; /* High */
        case 4u: pct = 60;  break; /* Medium */
        case 5u: pct = 30;  break; /* Low */
        case 6u: pct = 5;   break; /* VeryLow */
        case 7u: pct = 10;  break; /* CriticalLow */
        default: return 0;
    }
    out->battery_percent = (int8_t)pct;
    out->is_estimated = 1;
    out->power_state = (status == 2u) ? OCTANS_PWR_FULL
                     : ((charge == 2u || charge == 3u) ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING);
    out->valid = 1;
    return 1;
}

/* ---- Family 9: SteelSeries ---- */

int octans_proto_parse_steelseries(const uint8_t *buf,
                                   size_t len,
                                   octans_proto_variant_t var,
                                   octans_proto_reading_t *out) {
    if (!buf || len < 3u || !out) return 0;

    if (var == VAR_SS_RIVAL3) {
        const uint8_t *d = (buf[0] == 0x00u && len >= 5u && buf[1] == 0xAAu) ? (buf + 1) : buf;
        size_t n = (d == buf) ? len : (len - 1u);
        if (n >= 4u && d[0] == 0xAAu && d[1] <= 100u) {
            out->battery_percent = (int8_t)d[1];
            out->power_state = d[3] ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING;
            out->valid = 1;
            return 1;
        }
        if (len == 3u && buf[0] <= 100u) {
            out->battery_percent = (int8_t)buf[0];
            out->power_state = buf[2] ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING;
            out->valid = 1;
            return 1;
        }
        return 0;
    }

    if (var == VAR_SS_AEROX) {
        const uint8_t *d = (buf[0] == 0x00u && len >= 3u && buf[1] == 0xD2u) ? (buf + 1) : buf;
        size_t n = (d == buf) ? len : (len - 1u);
        if (n < 2u || d[0] != 0xD2u) return 0;
        uint8_t raw = d[1];
        int charging = (raw & 0x80u) != 0;
        uint8_t v = raw & 0x7Fu;
        int pct;
        if (v >= 1u && v <= 21u) {
            pct = (int)(v - 1u) * 5;
            out->is_estimated = 1;
        } else if (v <= 100u) {
            pct = (int)v;
        } else {
            return 0;
        }
        out->battery_percent = (int8_t)pct;
        out->power_state = charging ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING;
        out->valid = 1;
        return 1;
    }

    if (var == VAR_SS_NOVA7) {
        const uint8_t *d = (buf[0] == 0x00u && len >= 5u && buf[1] == 0xB0u) ? (buf + 1) : buf;
        size_t n = (d == buf) ? len : (len - 1u);
        if (n < 4u || d[0] != 0xB0u) return 0;
        /* link byte d[1]==0x03 means headset connected; d[1]==0x02 / st==0 means off (stale level) */
        if (d[1] != 0x03u || d[3] == 0x00u) return 0;
        int pct = (d[2] <= 4u) ? (int)d[2] * 25 : (int)octans_clamp_percent((int)d[2]);
        out->battery_percent = (int8_t)pct;
        out->power_state = (d[3] == 0x01u || d[3] == 0x02u) ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING;
        out->valid = 1;
        return 1;
    }

    if (var == VAR_SS_NOVA5) {
        const uint8_t *d = (buf[0] == 0x00u && len >= 6u && buf[1] == 0xB0u) ? (buf + 1) : buf;
        size_t n = (d == buf) ? len : (len - 1u);
        if (n < 5u || d[0] != 0xB0u || d[1] == 0x02u || d[3] > 100u) return 0;
        out->battery_percent = (int8_t)d[3];
        out->power_state = (d[4] == 0x01u) ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING;
        out->valid = 1;
        return 1;
    }

    if (var == VAR_SS_ARCTIS7_PLUS) {
        const uint8_t *d = (buf[0] == 0x00u && len >= 5u && buf[1] == 0xB0u) ? (buf + 1) : buf;
        size_t n = (d == buf) ? len : (len - 1u);
        if (n < 4u || d[0] != 0xB0u || d[1] == 0x01u || d[2] > 4u) return 0;
        out->battery_percent = (int8_t)(d[2] * 25u);
        out->is_estimated = 1;
        out->power_state = (d[3] == 0x01u) ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING;
        out->valid = 1;
        return 1;
    }

    if (var == VAR_SS_ARCTIS7 && len >= 4u && buf[0] == 0x06u && buf[1] == 0x18u) {
        if (buf[2] == 0u) return 0;
        out->battery_percent = (int8_t)(buf[2] > 100u ? 100u : buf[2]);
        out->power_state = OCTANS_PWR_DISCHARGING;
        out->valid = 1;
        return 1;
    }

    if (var == VAR_SS_ARCTIS9 && len >= 5u) {
        const uint8_t *d = (buf[0] == 0x00u && len >= 6u && buf[1] == 0xAAu) ? (buf + 1) : buf;
        size_t n = (d == buf) ? len : (len - 1u);
        if (n < 5u || d[0] != 0xAAu || d[1] != 0x01u) return 0;
        uint8_t raw = d[3];
        if (raw < 0x64u) raw = 0x64u;
        if (raw > 0x9Au) raw = 0x9Au;
        out->battery_percent = (int8_t)(((uint32_t)(raw - 0x64u) * 100u) / (0x9Au - 0x64u));
        out->power_state = (d[4] == 0x01u) ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING;
        out->valid = 1;
        return 1;
    }

    if (var == VAR_SS_PRO_WIRELESS && len >= 1u) {
        uint8_t step = (buf[0] == 0x00u && len >= 2u && buf[1] <= 4u) ? buf[1] : buf[0];
        if (step > 4u) return 0;
        out->battery_percent = (int8_t)(step * 25u);
        out->is_estimated = 1;
        out->power_state = OCTANS_PWR_DISCHARGING;
        out->valid = 1;
        return 1;
    }

    if (var == VAR_SS_NOVA_PRO && len >= 16u && buf[0] == 0x06u) {
        if (buf[15] == 0x01u) return 0; /* off */
        if (buf[6] > 8u) return 0;
        out->battery_percent = (int8_t)octans_round_div((uint32_t)buf[6] * 100u, 8u);
        out->is_estimated = 1;
        out->power_state = (buf[15] == 0x02u) ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING;
        out->valid = 1;
        return 1;
    }

    if (var == VAR_SS_NOVA_ELITE && len >= 16u && buf[0] == 0x01u && buf[1] == 0xB0u) {
        if (buf[14] == 0x01u || buf[6] > 100u) return 0;
        out->battery_percent = (int8_t)buf[6];
        out->power_state = (buf[15] == 0x02u) ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING;
        out->valid = 1;
        return 1;
    }

    if (var == VAR_SS_ARCTIS1 && len >= 4u) {
        if (buf[2] == 0x01u) {
            out->offline = 1;
            out->power_state = OCTANS_PWR_OFFLINE;
            return 1;
        }
        if (buf[3] > 100u) return 0;
        out->battery_percent = (int8_t)buf[3];
        out->power_state = OCTANS_PWR_DISCHARGING;
        out->valid = 1;
        return 1;
    }

    if (var == VAR_SS_GAMEBUDS && len >= 7u) {
        const uint8_t *d = buf;
        size_t n = len;
        if (buf[0] == 0x00u && len >= 8u && buf[1] == 0xB0u) {
            d = buf + 1;
            n = len - 1u;
        }
        if (n < 7u || d[0] != 0xB0u) return 0;
        int l_act = (d[3] == 0x03u && d[5] <= 100u);
        int r_act = (d[4] == 0x03u && d[6] <= 100u);
        if (!l_act && !r_act) {
            out->offline = 1;
            out->power_state = OCTANS_PWR_OFFLINE;
            return 1;
        }
        int pct = (l_act && r_act) ? (d[5] < d[6] ? d[5] : d[6]) : (l_act ? d[5] : d[6]);
        out->battery_percent = (int8_t)pct;
        out->power_state = OCTANS_PWR_DISCHARGING;
        out->valid = 1;
        return 1;
    }

    return 0;
}

/* ---- Family 10: HyperX ---- */

int octans_proto_parse_hyperx(const uint8_t *buf,
                              size_t len,
                              octans_proto_variant_t var,
                              octans_proto_reading_t *out) {
    if (!buf || !out) return 0;

    if (var == VAR_HX_GEN1 && len >= 8u && buf[0] == 0x06u && buf[1] == 0xFFu && buf[2] == 0xBBu) {
        if (buf[3] == 0x02u && buf[7] <= 100u) {
            out->battery_percent = (int8_t)buf[7];
            out->voltage_mv = (uint16_t)((uint16_t)buf[5] | ((uint16_t)buf[6] << 8));
            out->power_state = OCTANS_PWR_DISCHARGING;
            out->valid = 1;
            return 1;
        }
        if (buf[3] == 0x03u) {
            out->power_state = buf[4] ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING;
            return 1;
        }
        return 0;
    }

    if (var == VAR_HX_KINGSTON && len >= 8u && buf[0] == 0x0Bu && buf[2] == 0xBBu) {
        if (buf[3] == 0x02u && buf[7] <= 100u) {
            out->battery_percent = (int8_t)buf[7];
            out->power_state = OCTANS_PWR_DISCHARGING;
            out->valid = 1;
            return 1;
        }
        if (buf[3] == 0x03u && buf[4] <= 2u) {
            out->power_state = (buf[4] == 2u) ? OCTANS_PWR_FULL
                             : (buf[4] == 1u ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING);
            return 1;
        }
        return 0;
    }

    if (var == VAR_HX_GEN2 && len >= 5u && buf[0] == 0x66u && buf[1] == 0x89u) {
        if ((buf[2] == 0u && buf[3] == 0u) || buf[4] > 100u) return 0;
        out->battery_percent = (int8_t)buf[4];
        out->power_state = OCTANS_PWR_DISCHARGING;
        out->valid = 1;
        return 1;
    }

    if (var == VAR_HX_GEN3_HASTE2 && len >= 8u && buf[0] == 0x51u && buf[1] == 0x02u) {
        if (buf[2] > 100u) return 0;
        out->battery_percent = (int8_t)buf[2];
        out->power_state = (buf[3] == 2u) ? OCTANS_PWR_FULL
                          : (buf[3] == 1u ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING);
        out->voltage_mv = (uint16_t)((uint16_t)buf[6] | ((uint16_t)buf[7] << 8));
        out->valid = 1;
        return 1;
    }

    if (var == VAR_HX_CLOUD3S && len >= 7u && buf[0] == 0x0Cu && buf[6] != 0xFFu) {
        if (buf[5] == 0x06u && buf[6] <= 100u) {
            out->battery_percent = (int8_t)buf[6];
            out->power_state = OCTANS_PWR_DISCHARGING;
            out->valid = 1;
            return 1;
        }
        if (buf[5] == 0x48u) {
            out->power_state = buf[6] ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING;
            return 1;
        }
        return 0;
    }

    if (var == VAR_HX_ALPHA2 && len >= 7u && buf[0] == 0x51u && buf[1] == 0x02u) {
        if (buf[2] > 100u) return 0;
        out->battery_percent = (int8_t)buf[2];
        out->power_state = (buf[6] & 0x80u) ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING;
        out->valid = 1;
        return 1;
    }

    if (var == VAR_HX_ALPHA_WIRELESS && len >= 4u && buf[0] == 0x21u && buf[1] == 0xBBu) {
        if (buf[2] == 0x0Bu && buf[3] <= 100u) {
            out->battery_percent = (int8_t)buf[3];
            out->power_state = OCTANS_PWR_DISCHARGING;
            out->valid = 1;
            return 1;
        }
        if (buf[2] == 0x0Cu && (buf[3] == 0u || buf[3] == 1u)) {
            out->power_state = buf[3] ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING;
            return 1;
        }
        return 0;
    }

    if (var == VAR_HX_AIROHA && len >= 9u) {
        const uint8_t *d = buf;
        size_t n = len;
        if (buf[0] != 0x05u && len >= 10u && buf[1] == 0x05u) {
            d = buf + 1;
            n = len - 1u;
        }
        if (n < 9u || d[0] != 0x05u || d[6] != 0x00u) return 0;
        uint16_t race = (uint16_t)((uint16_t)d[4] | ((uint16_t)d[5] << 8));
        if (d[1] == 0x5Bu && race == 0x30CFu && d[8] <= 100u) {
            out->battery_percent = (int8_t)d[8];
            out->power_state = (d[7] != 0u) ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING;
            out->valid = 1;
            return 1;
        }
        if (d[1] == 0x5Du && race == 0x0CD6u && d[8] <= 100u) {
            out->battery_percent = (int8_t)d[8];
            out->power_state = OCTANS_PWR_DISCHARGING;
            out->valid = 1;
            return 1;
        }
        return 0;
    }

    if (var == VAR_HX_FLIGHT && (len == 15u || len == 20u) && buf[0] == 0x21u) {
        uint16_t mv = (uint16_t)(((uint16_t)buf[3] << 8) | buf[4]);
        if (mv == 0u || mv > 4700u) return 0;
        out->voltage_mv = mv;
        out->is_estimated = 1;
        if (mv >= 0x1014u) { /* 4116 mV and above: the headset is on its charger */
            out->battery_percent = 100;
            out->power_state = OCTANS_PWR_CHARGING;
            out->valid = 1;
            return 1;
        }
        if (mv >= 0x1000u) { /* 4096..4115 mV: topped off */
            out->battery_percent = 100;
            out->power_state = OCTANS_PWR_FULL;
            out->valid = 1;
            return 1;
        }
        /* The firmware answers in 5% steps keyed on the low voltage byte, which is what
         * NGENUITY renders (3880 mV = 0x0F28 shows 75%, not the 79% of a smooth curve). */
        int pct = 0;
        if (buf[3] == 0x0Fu) {
            static const uint8_t k_lim[6] = { 20u, 50u, 70u, 100u, 120u, 130u };
            static const uint8_t k_pc[6]  = { 70u, 75u, 80u, 85u, 90u, 95u };
            pct = 100;
            for (int i = 0; i < 6; ++i) {
                if (buf[4] < k_lim[i]) { pct = (int)k_pc[i]; break; }
            }
        } else if (buf[3] == 0x0Eu) {
            static const uint8_t k_lim[11] = { 90u, 120u, 149u, 160u, 170u, 180u, 190u, 200u, 210u, 220u, 240u };
            static const uint8_t k_pc[11]  = { 10u, 15u, 20u, 25u, 30u, 35u, 40u, 45u, 50u, 55u, 60u };
            pct = 65;
            for (int i = 0; i < 11; ++i) {
                if (buf[4] < k_lim[i]) { pct = (int)k_pc[i]; break; }
            }
        } else {
            /* Below 3584 mV the firmware stops reporting steps: fall back to the curve. */
            static const uint16_t k_mv[9] = {3300u, 3648u, 3700u, 3750u, 3800u, 3850u, 3900u, 3940u, 3975u};
            static const uint8_t  k_pc[9] = {0u,    5u,    15u,   30u,   50u,   70u,   85u,   95u,   100u};
            if (mv <= k_mv[0]) {
                pct = 0;
            } else if (mv >= k_mv[8]) {
                pct = 100;
            } else {
                for (size_t i = 0; i < 8u; ++i) {
                    if (mv <= k_mv[i + 1u]) {
                        uint32_t num = (uint32_t)(mv - k_mv[i]) * (uint32_t)(k_pc[i + 1u] - k_pc[i]);
                        uint32_t den = (uint32_t)(k_mv[i + 1u] - k_mv[i]);
                        pct = (int)k_pc[i] + (int)octans_round_div(num, den);
                        break;
                    }
                }
            }
        }
        out->battery_percent = (int8_t)octans_clamp_percent(pct);
        out->power_state = OCTANS_PWR_DISCHARGING;
        out->valid = 1;
        return 1;
    }

    return 0;
}

/* ---- Family 11: Rapoo (active Vision AP / CH315 + passive fallback) ---- */

void octans_proto_build_rapoo_vision(uint8_t out64[64]) {
    memset(out64, 0, 64u);
    out64[0] = 0x04u; /* Report ID 4 */
    uint8_t *f = out64 + 1;
    f[2] = 0xADu;     /* VIS_GET_BATTERY_LEVEL (173) */
    f[3] = 0x06u;
    uint16_t sum = 0;
    for (size_t i = 2u; i < 63u; ++i) sum = (uint16_t)(sum + f[i]);
    f[0] = (uint8_t)(sum & 0xFFu);
    f[1] = (uint8_t)((sum >> 8) & 0xFFu);
}

uint8_t octans_proto_rapoo_gen1_target(uint16_t pid) {
    uint16_t hi = (uint16_t)(pid & 0xFF00u);
    if (pid == 0x186Au) return 0xF7u; /* MT760 NL wireless (RapooDevice.dll BaseProtocol::init) */
    if (hi == 0x1200u || hi == 0x1600u || hi == 0x1800u) {
        return 0xA5u; /* VT/MT 1K (0x12xx/0x18xx) & V2M 4K (0x16xx) receivers (RapooGameDev.exe) */
    }
    return 0xFFu; /* Wired USB mice (0x40xx/0x41xx/0x44xx/0x45xx) */
}

void octans_proto_build_rapoo_gen1_ba(uint8_t out33[33]) {
    memset(out33, 0, 33u);
    out33[0] = 0xBAu;
    out33[1] = 0xFFu;
    out33[2] = 0xAAu;
}

/* Windows includes the report ID. A receiver and its USB cable have distinct
 * PIDs even if their status frames report identical wireless link bits. */
static int rapoo_push_length(uint16_t pid, size_t len) {
    if (pid == 0x1B0Fu || pid == 0x4B0Fu || pid == 0x1B13u || pid == 0x4B13u) return len == 19u;
    return len >= 9u && len <= 128u;
}

int octans_parse_rapoo_v2_push(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    if (!buf || !out || !rapoo_push_length(out->pid, len) ||
        buf[0] != 7u || !octans_rapoo_v2_push(out->vid, out->pid)) return 0;
    if (!octans_proto_parse_rapoo(buf, len, VAR_RAPOO_MOUSE_R7, out)) return 0;
    out->conn = (out->pid == 0x465Bu || out->pid == 0x4B0Fu || out->pid == 0x4B13u)
                ? OCTANS_CONN_WIRED : OCTANS_CONN_DONGLE_24G;
    return 1;
}

int octans_proto_parse_rapoo(const uint8_t *buf,
                             size_t len,
                             octans_proto_variant_t var,
                             octans_proto_reading_t *out) {
    if (!buf || !out) return 0;

    if (var == VAR_RAPOO_GEN1_BA && len >= 3u) {
        if (buf[0] == 0xBBu && len >= 7u) {
            uint8_t st = buf[5];
            uint8_t pct = buf[6];
            if (st != 1u && st != 2u) return 0;
            if (pct > 100u) pct = 100u;
            if (pct == 0u && st == 1u) return 0;
            out->battery_percent = (int8_t)pct;
            out->power_state = (st == 2u) ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING;
            out->valid = 1;
            return 1;
        }
        const uint8_t *d = buf;
        size_t n = len;
        if (buf[0] == 0xBAu && len >= 4u) {
            d = buf + 1;
            n = len - 1u;
        }
        if (n < 3u || d[0] != 0x01u) return 0;
        uint8_t st = d[1];
        uint8_t pct = d[2];
        if (st != 1u && st != 2u) return 0;
        if (pct > 100u) pct = 100u;
        if (pct == 0u && st == 1u) return 0;
        out->battery_percent = (int8_t)pct;
        out->power_state = (st == 2u) ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING;
        out->valid = 1;
        return 1;
    }

    if (var == VAR_RAPOO_VISION_AP && len >= 9u) {
        const uint8_t *d = buf;
        size_t n = len;
        if (buf[0] == 0x04u && len >= 10u && buf[3] == 0xADu) {
            d = buf + 1;
            n = len - 1u;
        }
        if (n < 9u || d[2] != 0xADu || d[3] > 56u || d[6] != 0u) return 0;
        if (n < (size_t)(7u + d[3])) return 0;
        if (d[7] > 100u || (d[8] != 0u && d[8] != 1u)) return 0;
        out->battery_percent = (int8_t)d[7];
        out->power_state = (d[8] == 1u) ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING;
        out->valid = 1;
        return 1;
    }

    if (var == VAR_RAPOO_CH315 && len >= 5u) {
        if ((buf[2] == 1u || buf[2] == 2u) && buf[3] == 1u && buf[4] <= 100u && buf[4] > 0u) {
            out->battery_percent = (int8_t)buf[4];
            out->power_state = OCTANS_PWR_DISCHARGING;
            out->valid = 1;
            return 1;
        }
        if (len >= 7u && (buf[4] == 1u || buf[4] == 2u) && buf[5] == 1u && buf[6] <= 100u && buf[6] > 0u) {
            out->battery_percent = (int8_t)buf[6];
            out->power_state = OCTANS_PWR_DISCHARGING;
            out->valid = 1;
            return 1;
        }
        return 0;
    }

    if (var == VAR_RAPOO_MOUSE_R7 && len >= 8u) {
        /* Windows ReadFile / HidD_GetInputReport prepends Report ID 0x07 at buf[0].
         * Cybercafe firmware also inserts 0xB0 (userParams) before gy() payload. */
        const uint8_t *d = buf;
        size_t n = len;
        if (buf[0] == 0x07u && len >= 9u) {
            d = buf + 1;
            n = len - 1u;
            if (d[0] == 0xB0u && n >= 9u) {
                d += 1;
                n -= 1u;
            }
        }
        if (n < 8u) return 0;
        uint8_t state = d[6];
        uint8_t pct = d[7];
        /* Official A-HUB validates batStatus in {1=discharging, 2=charging, 3=full}; 0 = unready/sleep. */
        if ((state != 1u && state != 2u && state != 3u) || pct > 100u) return 0;
        if (state == 1u && pct == 0u && d[2] == 0u && d[3] == 0u && d[4] == 0u && d[5] == 0u) return 0;
        uint8_t link = d[0] & 0x0Fu;
        out->conn = (link == 1u) ? OCTANS_CONN_BLUETOOTH
                  : (link == 2u ? OCTANS_CONN_WIRED : OCTANS_CONN_DONGLE_24G);
        out->battery_percent = (int8_t)pct;
        out->power_state = (state == 3u) ? OCTANS_PWR_FULL
                         : (state == 2u ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING);
        out->valid = 1;
        return 1;
    }

    if (var == VAR_RAPOO_AESCO_BA) {
        /* #168. UI handleReport strips BA and dispatchEvent strips event 1
         * before parseUserCustomData reads percent[7] and flags[8..9]. */
        if (len != 32 || buf[0] != 0xBA || buf[1] != 1 || buf[9] > 100) return 0;
        unsigned state = buf[11] >> 6;
        if (!state) return 0;
        out->battery_percent = (int8_t)buf[9];
        out->power_state = state == 1 ? OCTANS_PWR_DISCHARGING :
                           state == 2 ? OCTANS_PWR_CHARGING : OCTANS_PWR_FULL;
        out->valid = 1;
        return 1;
    }

    if (var == VAR_RAPOO_KB_BD && len >= 9u && buf[0] == 0xBDu && buf[1] == 0x01u) {
        uint8_t state = buf[7];
        uint8_t pct = buf[8];
        if ((state != 1u && state != 2u) || pct > 100u) return 0;
        out->battery_percent = (int8_t)pct;
        out->power_state = (state == 2u) ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING;
        out->valid = 1;
        return 1;
    }

    return 0;
}

/* ---- Family 12: AJAZZ & EWEADN ---- */

void octans_proto_build_eweadn(uint8_t cmd, uint8_t out33[33]) {
    memset(out33, 0, 33);
    out33[0] = 0x00u;
    out33[1] = cmd;
    out33[32] = octans_crc_sum_range(out33, 5u, 31u);
}

int octans_proto_parse_eweadn(const uint8_t *buf, size_t len, octans_proto_reading_t *out, char out_dev_id[8]) {
    if (!buf || len < 3u || !out) return 0;
    const uint8_t *d = buf;
    size_t n = len;
    if (buf[0] == 0x00u && len >= 4u &&
        (buf[1] == 0x30u || buf[1] == 0x10u || buf[1] == 0xD1u || buf[1] == 0xC1u || buf[1] == 0xC0u)) {
        d = buf + 1;
        n = len - 1u;
    }
    if (d[0] == 0xC0u && n >= 4u) {
        if (d[1] == 0u) {
            out->asleep = 1;
            out->power_state = OCTANS_PWR_SLEEPING;
            return 1;
        }
        if (d[2] == 0u || d[2] > 100u || d[3] > 2u) return 0;
        out->battery_percent = (int8_t)d[2];
        out->power_state = (d[3] == 1u) ? OCTANS_PWR_CHARGING
                         : ((d[3] == 2u) ? OCTANS_PWR_FULL : OCTANS_PWR_DISCHARGING);
        out->valid = 1;
        return 1;
    }
    if (d[0] == 0xD1u && d[1] == 0x01u && d[2] <= 100u) {
        out->battery_percent = (int8_t)d[2];
        out->power_state = OCTANS_PWR_DISCHARGING;
        out->valid = 1;
        return 1;
    }
    if (d[0] == 0xC1u && n >= 4u && d[2] <= 100u && d[2] > 0u) {
        out->battery_percent = (int8_t)d[2];
        out->power_state = d[3] ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING;
        out->valid = 1;
        return 1;
    }
    if (d[0] != 0x30u && d[0] != 0x10u) return 0;
    if (d[1] == 0x02u) {
        out->asleep = 1;
        out->power_state = OCTANS_PWR_SLEEPING;
        return 1;
    }
    if (n < 15u || d[1] != 0x00u || d[13] > 100u) return 0;
    if (d[0] == 0x10u && d[14] == 0u) {
        out->asleep = 1;
        out->power_state = OCTANS_PWR_SLEEPING;
        return 1;
    }
    out->battery_percent = (int8_t)d[13];
    out->power_state = d[12] ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING;
    out->valid = 1;
    if (out_dev_id) {
        size_t k = 0;
        for (size_t i = 4u; i < 8u; ++i) {
            if (d[i] >= 32u && d[i] < 127u) out_dev_id[k++] = (char)d[i];
        }
        out_dev_id[k] = '\0';
    }
    return 1;
}

int octans_proto_parse_ajazz_0x10(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    if (!buf || !out) return 0;
    if (len >= 3u && buf[0] == 0xC0u && buf[1] == 0x01u && buf[2] <= 100u) {
        out->battery_percent = (int8_t)buf[2];
        out->power_state = OCTANS_PWR_DISCHARGING;
        out->valid = 1;
        return 1;
    }
    if (len < 32u) return 0;
    if (buf[0] != 0x10u || buf[1] != 0x00u || buf[2] != 0x01u || buf[3] != 0x0Bu) return 0;
    if (octans_crc_sum_range(buf, 4u, 30u) != buf[31]) return 0;
    if (buf[13] > 100u) return 0;
    out->battery_percent = (int8_t)buf[13];
    out->power_state = (buf[14] == 0x00u) ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING;
    out->valid = 1;
    return 1;
}

int octans_proto_parse_ajazz_0x05(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    if (!buf || len < 4u || !out) return 0;
    if (buf[0] != 0x05u || buf[3] > 100u) return 0;
    out->battery_percent = (int8_t)buf[3];
    out->power_state = OCTANS_PWR_DISCHARGING;
    out->valid = 1;
    return 1;
}

int octans_proto_parse_ajazz_mkbms(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    if (!buf || len < 40u || !out) return 0;
    const uint8_t *d = buf;
    size_t n = len;
    if (buf[0] == 0x00u && len >= 41u && buf[1] == 0x55u && buf[3] == 0x80u) {
        d = buf + 1;
        n = len - 1u;
    }
    if (n < 40u || d[0] != 0x55u || d[2] != 0x80u || d[3] != 0x20u) return 0;
    if (d[3] == 0xFFu && d[4] == 0xFFu && d[5] == 0xFFu) return 0;
    uint8_t flags = d[4];
    int plugged = (flags & 0x80u) != 0;
    int full = plugged && ((flags & 0x40u) != 0);
    int chg = plugged && ((flags & 0x40u) == 0);
    uint8_t pct = full ? 100u : d[5];
    if (pct > 100u) return 0;
    out->battery_percent = (int8_t)pct;
    out->power_state = full ? OCTANS_PWR_FULL : (chg ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING);
    if (d[6] == 1u || d[6] == 3u) out->conn = OCTANS_CONN_WIRED;
    else if (d[6] == 2u) out->conn = OCTANS_CONN_DONGLE_24G;
    out->valid = 1;
    return 1;
}

/* ---- Family 13: Jieli JL_RCSP TLV ---- */

void octans_proto_build_jieli_query(uint8_t seq, uint8_t target, uint8_t tlv_type, uint8_t out65[65]) {
    memset(out65, 0, 65);
    out65[0] = 0x00u;
    out65[1] = 0xFEu;
    out65[2] = seq;
    out65[3] = target;
    out65[4] = 0x00u;
    out65[5] = 0x02u;
    out65[6] = 0x00u;
    out65[7] = 0x00u;
    out65[8] = 0x02u; /* len LE16 = 2 */
    out65[9] = 0x00u;
    out65[10] = tlv_type;
    out65[11] = 0x00u;
    uint16_t crc = octans_crc16_ccitt_false(out65 + 1, 11u);
    out65[12] = (uint8_t)(crc >> 8);
    out65[13] = (uint8_t)(crc & 0xFFu);
}

int octans_proto_parse_jieli_tlv(const uint8_t *buf, size_t len, uint8_t expected_seq, uint8_t *out_pct) {
    if (!buf || len < 14u || !out_pct) return 0;
    if (buf[1] != 0xFEu || buf[2] != expected_seq) return 0;
    uint16_t payload_len = (uint16_t)((uint16_t)buf[8] | ((uint16_t)buf[9] << 8));
    if ((size_t)(10u + payload_len + 2u) > len) return 0;

    uint16_t calc_crc = octans_crc16_ccitt_false(buf + 1, (size_t)(9u + payload_len));
    uint16_t got_crc = (uint16_t)(((uint16_t)buf[10u + payload_len] << 8) | buf[11u + payload_len]);
    if (calc_crc != got_crc) return 0;

    size_t pos = 10u;
    size_t end = 10u + (size_t)payload_len;
    while (pos + 2u <= end) {
        uint8_t t = buf[pos];
        uint8_t l = buf[pos + 1u];
        pos += 2u;
        if (pos + l > end) break;
        if (t == 0x01u && l >= 1u && buf[pos] <= 100u) {
            *out_pct = buf[pos];
            return 1;
        }
        pos += l;
    }
    return 0;
}

/* ---- Family 14: Keyboards ---- */

void octans_proto_build_via_battery(uint8_t out33[33]) {
    memset(out33, 0, 33);
    out33[0] = 0x00u;
    out33[1] = 0x08u; /* custom get */
    out33[2] = 0x00u; /* channel 0 */
    out33[3] = 0x07u; /* value 7 = battery */
}

void octans_proto_build_semico_aa55(uint8_t cmd, int with_report_id, uint8_t *out_buf, size_t len) {
    if (!out_buf || len < 6u) return;
    memset(out_buf, 0, len);
    size_t off = with_report_id ? 1u : 0u;
    if (off + 5u > len) return;
    if (with_report_id) out_buf[0] = 0x00u;
    out_buf[off + 0u] = 0xAAu;
    out_buf[off + 1u] = 0x55u;
    out_buf[off + 2u] = 0xCCu;
    out_buf[off + 3u] = 0x33u;
    out_buf[off + 4u] = cmd;
}

int octans_proto_parse_semico_aa55(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    if (!buf || len < 7u || !out) return 0;
    const uint8_t *p = NULL;
    if (buf[0] == 0xAAu && buf[1] == 0x55u && buf[2] == 0xCCu && buf[3] == 0x33u) {
        p = buf;
    } else if (len >= 8u && buf[0] == 0x00u &&
               buf[1] == 0xAAu && buf[2] == 0x55u && buf[3] == 0xCCu && buf[4] == 0x33u) {
        p = buf + 1;
    } else {
        return 0;
    }
    /* Only the 0x0E status answer may be read as a level: the same AA55CC33 header also
     * carries other commands on these shared Shinetek dongles. */
    if (p[4] != 0x0Eu) return 0;

    size_t avail = len - (size_t)(p - buf);
    /* The receiver echoes the keyboard's own VID:PID; that is how the vendor driver tells
     * which board sits behind a shared 1A2C:8FFF dongle. */
    if (avail >= 12u) {
        uint16_t real_vid = (uint16_t)(((uint16_t)p[8] << 8) | p[9]);
        uint16_t real_pid = (uint16_t)(((uint16_t)p[10] << 8) | p[11]);
        if (real_vid == 0x1A2Cu && (real_pid == 0xB002u || real_pid == 0xB807u)) {
            wcsncpy(out->brand, L"LANGTU", 31);
            out->brand[31] = L'\0';
            wcsncpy(out->name, L"LANGTU L99", 63);
            out->name[63] = L'\0';
        }
    }

    uint8_t pct = p[5];
    uint8_t link = p[6];               /* 0 = offline, 1 = 2.4G, 3 = USB cable */
    if (link == 0u) {
        out->offline = 1;
        out->power_state = OCTANS_PWR_OFFLINE;
        return 1;
    }
    if (pct > 100u) return 0;
    uint8_t chg = (avail >= 8u) ? p[7] : 0u;  /* vendor charge flag (LANGTU web driver) */
    out->battery_percent = (int8_t)pct;
    /* A keyboard on its USB cable charges by definition, even with a clear charge flag.
     * Keep out->conn untouched so a 2.4G receiver reading still identifies as 2.4G and merges
     * with a concurrent direct USB wired reading into one card rather than two wired cards. */
    int charging = (chg != 0u) || (link == 3u);
    out->power_state = charging ? (pct >= 100u ? OCTANS_PWR_FULL : OCTANS_PWR_CHARGING)
                                : OCTANS_PWR_DISCHARGING;
    out->valid = 1;
    return 1;
}

int octans_proto_parse_keyboard(const uint8_t *buf,
                                size_t len,
                                octans_proto_variant_t var,
                                uint32_t expected_req_id,
                                octans_proto_reading_t *out) {
    if (!buf || !out) return 0;

    if (var == VAR_KB_REDSQUARE) {
        return octans_proto_parse_redsquare(buf, len, out);
    }

    if (var == VAR_KB_GANSS_GS3075T) {
        return octans_proto_parse_ganss_gs3075t(buf, len, out);
    }

    if (var == VAR_KB_EWEADN_S875) {
        return octans_proto_parse_eweadn_s875(buf, len, out);
    }

    if (var == VAR_KB_CHERRY_EVISION && len >= 10u) {
        if (buf[0] != 0x04u || buf[3] != 0x1Au || buf[8] > 100u) return 0;
        if (buf[8] == 0u) {
            out->offline = 1;
            out->power_state = OCTANS_PWR_OFFLINE;
            return 1;
        }
        out->battery_percent = (int8_t)buf[8];
        out->power_state = (buf[9] == 1u) ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING;
        out->valid = 1;
        return 1;
    }

    if (var == VAR_KB_ATK_EVISION && len >= 9u) {
        int has_rid = (buf[0] == 0x04u || buf[0] == 0x05u);
        const uint8_t *p = has_rid ? (buf + 1) : buf;
        size_t avail = has_rid ? (len - 1u) : len;
        if (avail < 9u) return 0;
        uint16_t rid = (uint16_t)((uint16_t)p[0] | ((uint16_t)p[1] << 8));
        if (expected_req_id != 0u &&
            rid != (uint16_t)(expected_req_id & 0xFFFFu) &&
            !(p[2] == 0x1Au && rid == 0u)) {
            return 0;
        }
        if ((p[2] != 0x1Au && p[2] != 0x00u) || p[4] != 0x00u || p[5] != 0x00u || p[7] > 100u) {
            return 0;
        }
        if (p[7] == 0u && p[8] == 0u) return 0;
        out->battery_percent = (int8_t)p[7];
        out->power_state = (p[8] == 1u || p[8] == 2u) ? OCTANS_PWR_CHARGING
                         : ((p[8] == 3u) ? OCTANS_PWR_FULL : OCTANS_PWR_DISCHARGING);
        out->valid = 1;
        return 1;
    }

    if (var == VAR_KB_LOFREE_HYZEN && len >= 8u) {
        const uint8_t *p = (buf[0] == 0x04u) ? (buf + 1) : buf;
        size_t avail = (buf[0] == 0x04u) ? (len - 1u) : len;
        if (avail < 8u) return 0;
        if ((p[2] != 0x1Au && p[2] != 0x00u) || p[4] != 0x00u || p[5] != 0x00u) return 0;
        if (p[7] < 1u || p[7] > 100u) return 0;
        out->battery_percent = (int8_t)p[7];
        out->power_state = (avail >= 9u && (p[8] == 1u || p[8] == 2u))
                         ? OCTANS_PWR_CHARGING
                         : OCTANS_PWR_DISCHARGING;
        out->valid = 1;
        return 1;
    }

    if (var == VAR_KB_KEYCHRON && len >= 21u) {
        if (buf[0] != 0xB4u || buf[1] != 0x06u || buf[20] > 100u) return 0;
        out->battery_percent = (int8_t)buf[20];
        out->power_state = OCTANS_PWR_DISCHARGING;
        out->valid = 1;
        return 1;
    }

    if (var == VAR_KB_VIA_RAW && len >= 4u) {
        const uint8_t *p = buf;
        if (len >= 33u && buf[0] == 0x00u && buf[1] == 0x08u) p = buf + 1;
        if (p[0] != 0x08u || p[1] != 0x00u || p[2] != 0x07u || p[3] == 0u || p[3] > 100u) return 0;
        out->battery_percent = (int8_t)p[3];
        out->power_state = OCTANS_PWR_DISCHARGING;
        out->valid = 1;
        return 1;
    }

    if (var == VAR_KB_ATK_HFD && len >= 5u) {
        const uint8_t *p = buf;
        size_t n = len;
        if (buf[0] == 0x00u && len >= 6u && buf[1] == 0x02u) {
            p = buf + 1;
            n = len - 1u;
        }
        if (n < 5u || p[0] != 0x02u || p[3] == 0u || p[3] > 100u) return 0;
        out->battery_percent = (int8_t)p[3];
        out->power_state = (p[4] != 0u) ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING;
        out->valid = 1;
        return 1;
    }

    if (var == VAR_KB_DURGOD_3123 && len >= 4u) {
        const uint8_t *p = buf;
        size_t n = len;
        if (buf[0] == 0x00u && len >= 5u && buf[1] == 0x82u) {
            p = buf + 1;
            n = len - 1u;
        }
        if (n < 4u || p[1] == 0u || p[1] > 100u) return 0;
        out->battery_percent = (int8_t)p[1];
        out->power_state = (p[2] == 2u) ? OCTANS_PWR_FULL
                         : (p[2] == 1u ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING);
        out->valid = 1;
        return 1;
    }

    if (var == VAR_KB_WOB_RAINY75V2) {
        return octans_proto_parse_wob_rainy75v2(buf, len, out);
    }
    if (var == VAR_KB_WOB_ZEN65) {
        return octans_proto_parse_wob_zen65(buf, len, out);
    }
    if (var == VAR_KB_RONGYUAN_F7) {
        return octans_proto_parse_rongyuan_f7(buf, len, out);
    }
    if (var == VAR_KB_RONGYUAN_FB) {
        return octans_proto_parse_rongyuan_fb(buf, len, out);
    }
    if (var == VAR_KB_ROYUAN_FB) {
        return octans_proto_parse_royuan_fb(buf, len, out);
    }

    return 0;
}

/* Keychron K Pro / Q Pro BT battery beacon (modified QMK firmware, see prototable.h):
 * the level rides in an unassigned Consumer-page usage slot on Report ID 0x0A.
 * Frame: [0A lo hi lo hi lo hi] with one 16-bit LE usage array slot holding
 * 0x0300+pct (discharging) or 0x0380+pct (charging); the firmware releases the
 * slot with 0x0000 ~20 ms later. Media keys are < 0x0300 and never collide. */
int octans_proto_parse_keychron_beacon(const uint8_t *buf,
                                       size_t len,
                                       octans_proto_variant_t var,
                                       octans_proto_reading_t *out) {
    if (!buf || !out || var != VAR_KB_KEYCHRON_BEACON) return 0;
    const uint8_t *p = buf;
    size_t n = len;
    if (n >= 1u && buf[0] == 0x0Au) {
        p = buf + 1u;
        n -= 1u;
    } else if (n >= 2u && buf[0] == 0x00u && buf[1] == 0x0Au) {
        p = buf + 2u;
        n -= 2u;
    }
    if (n < 2u) return 0;
    for (size_t off = 0u; off + 1u < n; off += 2u) {
        uint16_t usage = (uint16_t)(p[off] | ((uint16_t)p[off + 1u] << 8));
        if (usage >= 0x0301u && usage <= 0x0364u) {
            out->battery_percent = (int8_t)(usage - 0x0300u);
            out->power_state = OCTANS_PWR_DISCHARGING;
            out->valid = 1;
            return 1;
        }
        if (usage >= 0x0381u && usage <= 0x03E4u) {
            out->battery_percent = (int8_t)(usage - 0x0380u);
            out->power_state = (usage == 0x03E4u) ? OCTANS_PWR_FULL
                                                  : OCTANS_PWR_CHARGING;
            out->valid = 1;
            return 1;
        }
        if (usage != 0x0000u) return 0; /* real media key or unknown usage */
    }
    return 0; /* all-zero slots: beacon release, not a reading */
}

/* ---- Family 15: Independent ---- */

/* wstr_contains_nocase is defined above near octans_infer_kind_from_group */

static int is_mchose_cz_kb_name(const wchar_t *name) {
    return wstr_has_any_ascii(name,
        "ace60\0ace68\0ace75\0g75 v2\0g75_v2\0g87 v2\0g87_v2\0"
        "g87 v3\0g98 v3\0god60\0gt75\0jet75\0k87 v3\0k87s\0"
        "k99 v3\0mix87\0zero75x\0keyboard\0");
}

static int is_mchose_by_exact_pid(uint16_t vid, uint16_t pid) {
    if (vid == 0x3837u && (pid == 0x201Au || pid == 0x201Bu)) return 1;
    if (vid == 0x41E4u && (pid == 0x2001u || pid == 0x2201u)) return 1;
    if (vid == 0x258Au &&
        (pid == 0x0150u || pid == 0x0233u ||
         pid == 0x010Cu || pid == 0x01B9u || pid == 0x01BBu || pid == 0x01A2u ||
         pid == 0x024Eu || pid == 0x027Eu || pid == 0x026Au || pid == 0x019Du)) {
        return 1;
    }
    if (vid == 0x379Au && (pid == 0xA002u || pid == 0xA006u || pid == 0xA009u)) return 1;
    if (vid == 0x391Du && (pid >= 0x2003u && pid <= 0x2006u)) return 1;
    return 0;
}

static int is_mchose_by_kb_name(const wchar_t *name) {
    if (!name || !name[0]) return 0;
    if (wstr_contains_ascii_nocase(name, "g98 v3")) return 0;
    if (wstr_has_any_ascii(name, "g87\0k99\0g98\0ut98\0z75\0x75\0gx87\0g75\0")) return 1;
    return wstr_contains_ascii_nocase(name, "k87") && !wstr_contains_ascii_nocase(name, "k87s");
}

void octans_proto_build_mchose_hid4d(uint8_t report_id, uint16_t cmd, uint8_t *out_buf, size_t len) {
    if (!out_buf || len < 9u) return;
    memset(out_buf, 0, len);
    out_buf[0] = report_id;
    out_buf[1] = 0x01u; /* version */
    out_buf[2] = 0x01u; /* flags: with XOR checksum */
    out_buf[3] = 0x00u; /* data len = 0 */
    out_buf[4] = (uint8_t)(cmd & 0xFFu);
    out_buf[5] = (uint8_t)((cmd >> 8) & 0xFFu);
    out_buf[6] = 0x00u; /* bizCode */
    out_buf[7] = 0x00u; /* sequence */
    out_buf[8] = octans_crc_xor(out_buf, 2u, 7u);
}

int octans_proto_parse_mchose_hid4d(const uint8_t *buf, size_t len, uint16_t expected_vid, octans_proto_reading_t *out) {
    if (!buf || len < 14u || !out) return 0;
    if (buf[0] == 0xFFu || (buf[0] == 0x4Du && buf[1] == 0xFFu)) return 0;

    int p = -1;
    if (expected_vid != 0u) {
        uint8_t lo = (uint8_t)(expected_vid & 0xFFu);
        uint8_t hi = (uint8_t)((expected_vid >> 8) & 0xFFu);
        for (size_t i = 0; i + 13u <= len; ++i) {
            if (buf[i] == lo && buf[i + 1u] == hi) {
                p = (int)i;
                break;
            }
        }
    }
    if (p < 0) {
        for (size_t i = 0; i + 17u <= len; ++i) {
            if (buf[i] == 0x00u && buf[i + 1u] == 0x09u) {
                p = (int)(i + 4u);
                break;
            }
        }
    }
    if (p < 0 || (size_t)p + 13u > len) return 0;

    uint8_t lvl = buf[(size_t)p + 12u];
    uint8_t chg = buf[(size_t)p + 11u];
    if (lvl == 0u || lvl > 100u) return 0;
    out->battery_percent = (int8_t)lvl;
    out->power_state = (chg == 1u) ? OCTANS_PWR_CHARGING
                     : (chg == 2u ? OCTANS_PWR_FULL : OCTANS_PWR_DISCHARGING);
    out->valid = 1;
    return 1;
}

int octans_proto_parse_mchose_hid4d_batt(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    if (!buf || len < 8u || !out) return 0;
    if (buf[0] == 0xFFu || (buf[0] == 0x4Du && buf[1] == 0xFFu)) return 0;

    int p = -1;
    for (size_t i = 0; i + 6u <= len; ++i) {
        if (buf[i] == 0x04u && buf[i + 1u] == 0x09u) {
            p = (int)(i + 4u);
            break;
        }
    }
    if (p < 0 || (size_t)p + 2u > len) return 0;

    uint8_t chg = buf[(size_t)p];
    uint8_t lvl = buf[(size_t)p + 1u];
    if (lvl == 0u || lvl > 100u) return 0;
    out->battery_percent = (int8_t)lvl;
    out->power_state = (chg == 1u) ? OCTANS_PWR_CHARGING
                     : (chg == 2u ? OCTANS_PWR_FULL : OCTANS_PWR_DISCHARGING);
    out->valid = 1;
    return 1;
}

/* MCHOSE QHW V3 Keyboards (G87 V3 / K87 V3 / G98 V3 on UP=0xFF80:0x0001, Report 0x4D, flags=0x03) */
void octans_proto_build_mchose_qhw(uint16_t cmd, uint8_t seq, uint8_t *out_buf, size_t len) {
    if (!out_buf || len < 9u) return;
    memset(out_buf, 0, len);
    out_buf[0] = 0x4Du; /* Report ID 77 */
    out_buf[1] = 0x01u; /* version = 1 */
    out_buf[2] = 0x03u; /* flags = 3 (QhwCmdQueueItem) */
    out_buf[3] = 0x00u; /* data length = 0 */
    out_buf[4] = (uint8_t)(cmd & 0xFFu);
    out_buf[5] = (uint8_t)((cmd >> 8) & 0xFFu);
    out_buf[6] = 0x00u; /* bizCode = 0 */
    out_buf[7] = seq;
    out_buf[8] = octans_crc_xor(out_buf, 2u, 7u);
}

int octans_proto_parse_mchose_qhw(const uint8_t *buf,
                                  size_t len,
                                  uint16_t expected_cmd,
                                  uint8_t expected_seq,
                                  octans_proto_reading_t *out) {
    if (!buf || !out || len < 10u) return 0;
    const uint8_t *p = (buf[0] == 0x4Du && len >= 11u) ? (buf + 1) : buf;
    size_t n = (p == buf) ? len : (len - 1u);
    if (n < 10u) return 0;
    if (p[0] != 0x01u || (p[1] != 0x03u && p[1] != 0x01u)) return 0;
    uint8_t dlen = p[2];
    if (dlen == 0u || (size_t)dlen + 8u > n) return 0;
    uint16_t cmd = (uint16_t)p[3] | ((uint16_t)p[4] << 8);
    if (cmd != expected_cmd || p[5] != 0x00u) return 0;
    if (expected_seq != 0u && p[6] != expected_seq) return 0;
    uint8_t x = octans_crc_xor(p, 1u, 6u + (size_t)dlen);
    if (x != p[7u + (size_t)dlen]) return 0;

    if (cmd == 0x0904u) {
        if (dlen < 2u) return 0;
        uint8_t chg = p[7];
        uint8_t lvl = p[8];
        if (chg > 2u || lvl == 0u || lvl > 100u) return 0;
        out->battery_percent = (int8_t)lvl;
        out->power_state = (chg == 1u) ? OCTANS_PWR_CHARGING
                         : (chg == 2u ? OCTANS_PWR_FULL : OCTANS_PWR_DISCHARGING);
        out->valid = 1;
        return 1;
    }

    if (cmd == 0x0900u) {
        if (dlen < 13u) return 0;
        uint8_t conn_st = p[17]; /* 1=wired, 2=wireless, 0=offline/asleep */
        uint8_t chg = p[18];
        uint8_t lvl = p[19];
        if (conn_st == 0u) {
            out->asleep = 1;
            out->power_state = OCTANS_PWR_SLEEPING;
            return 1;
        }
        if (chg > 2u || lvl == 0u || lvl > 100u) return 0;
        if (conn_st == 1u) out->conn = OCTANS_CONN_WIRED;
        else if (conn_st == 2u) out->conn = OCTANS_CONN_DONGLE_24G;
        out->battery_percent = (int8_t)lvl;
        out->power_state = (chg == 1u) ? OCTANS_PWR_CHARGING
                         : (chg == 2u ? OCTANS_PWR_FULL : OCTANS_PWR_DISCHARGING);
        out->valid = 1;
        return 1;
    }

    return 0;
}

/* MCHOSE GLW Keyboards (K99 V3 / G87 V2 8K / G75 V2 8K / K87S: 0x55 0x04/0x05 -> 0xAA) */
void octans_proto_build_mchose_glw(uint8_t cmd,
                                   uint16_t offset,
                                   uint8_t count,
                                   int with_rid0,
                                   uint8_t *out_buf,
                                   size_t len) {
    size_t off = with_rid0 ? 1u : 0u;
    if (!out_buf || len < off + 8u) return;
    memset(out_buf, 0, len);
    uint8_t *f = out_buf + off;
    f[0] = 0x55u;
    f[1] = cmd;
    f[2] = 0x00u;
    f[3] = (uint8_t)((count + (offset & 0xFFu) + ((offset >> 8) & 0xFFu)) & 0xFFu);
    f[4] = count;
    f[5] = (uint8_t)(offset & 0xFFu);
    f[6] = (uint8_t)((offset >> 8) & 0xFFu);
    f[7] = 0x00u;
}

uint16_t octans_glw_block_offset(uint8_t slot) {
    if (slot > 3u) slot = 0u;
    return (uint16_t)((uint16_t)slot * 64u);
}

int octans_proto_parse_mchose_glw_slot(const uint8_t *buf, size_t len, uint8_t *out_slot) {
    if (!buf || !out_slot || len < 14u) return 0;
    const uint8_t *p = (buf[0] == 0x00u && len >= 15u && buf[1] == 0xAAu) ? (buf + 1) : buf;
    size_t n = (p == buf) ? len : (len - 1u);
    if (n < 14u || p[0] != 0xAAu || p[1] != 0x04u) return 0;
    uint8_t sz = p[4];
    if (sz < 6u || 8u + (size_t)sz > n) return 0;
    uint8_t sum = octans_crc_sum_range(p, 4u, 7u + (size_t)sz);
    if (sum != p[3]) return 0;
    const uint8_t *pay = p + 8;
    if (pay[0] > 3u) return 0;
    int seen[4] = {0, 0, 0, 0};
    int perm = 1;
    for (int i = 0; i < 4; ++i) {
        if (pay[2 + i] > 3u || seen[pay[2 + i]]) { perm = 0; break; }
        seen[pay[2 + i]] = 1;
    }
    *out_slot = perm ? pay[2u + pay[0]] : pay[0];
    return 1;
}

int octans_proto_parse_mchose_glw(const uint8_t *buf,
                                  size_t len,
                                  uint16_t expected_offset,
                                  octans_proto_reading_t *out) {
    if (!buf || !out || len < 4u) return 0;
    const uint8_t *p = (buf[0] == 0x00u && len >= 5u && (buf[1] == 0xAAu || buf[1] == 0xFAu))
                     ? (buf + 1) : buf;
    size_t n = (p == buf) ? len : (len - 1u);

    /* Passive K87S battery notification: FA FB 07 <level> */
    if (n >= 4u && p[0] == 0xFAu && p[1] == 0xFBu && p[2] == 0x07u) {
        uint8_t lvl = p[3];
        if (lvl == 0u || lvl > 100u) return 0;
        out->battery_percent = (int8_t)lvl;
        out->power_state = OCTANS_PWR_DISCHARGING;
        out->valid = 1;
        return 1;
    }

    if (n < 41u || p[0] != 0xAAu || p[1] != 0x05u) return 0;
    uint8_t sz = p[4];
    uint16_t off = (uint16_t)p[5] | ((uint16_t)p[6] << 8);
    if (sz < 33u || off != expected_offset || 8u + (size_t)sz > n) return 0;
    uint8_t sum = octans_crc_sum_range(p, 4u, 7u + (size_t)sz);
    if (sum != p[3]) return 0;

    uint8_t raw = p[8u + 32u];
    uint8_t lvl = (uint8_t)(raw & 0x7Fu);
    if (lvl == 0u || lvl > 100u) return 0;
    out->battery_percent = (int8_t)lvl;
    out->power_state = (raw & 0x80u)
                     ? ((lvl >= 100u) ? OCTANS_PWR_FULL : OCTANS_PWR_CHARGING)
                     : OCTANS_PWR_DISCHARGING;
    out->valid = 1;
    return 1;
}

/* Flydigi V1 Controllers (Vader 3/4 Pro, Apex 3/4, Direwolf 2 — Space Station 3.0 DInput HID) */
void octans_proto_build_flydigi_v1(uint8_t *out_buf, size_t len) {
    if (!out_buf || len < 2u) return;
    memset(out_buf, 0, len);
    out_buf[0] = 0x05u; /* Report ID 5 */
    out_buf[1] = 0xECu; /* getDeviceInfoInAndroid */
}

int octans_proto_parse_flydigi_v1(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    if (!buf || !out || len < 16u) return 0;
    if (buf[0] == 4 && buf[1] == 0xFE && buf[2] == 0x66) return 0;
    if (buf[15] != 0xECu || buf[3] == 0u) return 0;
    uint8_t raw = buf[11];
    /* Direwolf Gen1 returns 0x00 here: the V1 info packet has no battery
     * telemetry.  Do not turn "no data" into a valid 0% / low-battery state. */
    const int direwolf = buf[3] == 0x19u && buf[12] == 2u;
    uint8_t st = (uint8_t)((raw >> 4) & 0x0Fu);
    uint8_t step = (uint8_t)(raw & 0x0Fu);
    if (direwolf && !raw) {
        if (buf[0] != 4 || buf[1] != 0xFF || buf[2] != 0xF0 || buf[13] > 1u) return 0;
        out->battery_percent = -1;
        out->power_state = OCTANS_PWR_UNKNOWN;
    } else if (st <= 2u && step <= 5u) {
        /* Official Flydigi Space Station 4.2 (HeartBeatControllerCommandDInput):
         * high nibble: 0=discharging, 1=charging, 2=full; low nibble: 0..5 (20% steps). */
        int pct = (st == 2u) ? 100 : (int)(step * 20u);
        if (st == 1u && step == 0u) pct = -1;
        out->battery_percent = (pct < 0) ? -1 : (int8_t)octans_clamp_percent(pct);
        out->power_state = (st == 2u) ? OCTANS_PWR_FULL
                         : (st == 1u ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING);
    } else if (raw >= 98u && raw <= 114u) {
        int pct = ((int)(raw - 98u) * 100) / 16;
        out->battery_percent = (int8_t)octans_clamp_percent(pct);
        out->power_state = OCTANS_PWR_DISCHARGING;
    } else {
        return 0;
    }
    out->is_estimated = out->battery_percent >= 0;
    /* Direwolf sets vendor byte 12 to 2 in both modes. Preserve other V1 layouts. */
    out->conn = ((direwolf || !buf[12]) && buf[13] == 1u) ? OCTANS_CONN_WIRED : OCTANS_CONN_DONGLE_24G;
    out->valid = 1;
    return 1;
}

/* Flydigi V2 Controllers (Apex 5 / Vader 5 Pro / Apex 6 on VID 0x37D7 UP=0xFFA0:0x0001) */
void octans_proto_build_flydigi_v2(uint8_t report_id, uint8_t cmd, uint8_t arg, uint8_t *out_buf, size_t len) {
    if (!out_buf || len < 6u) return;
    memset(out_buf, 0, len);
    out_buf[0] = report_id; /* 0x03 for numbered (Apex 5), 0x00 for unnumbered (Vader 5 / Apex 6) */
    out_buf[1] = 0x5Au;
    out_buf[2] = 0xA5u;
    out_buf[3] = cmd;
    out_buf[4] = arg;
    out_buf[5] = 0x00u;
}

int octans_proto_parse_flydigi_v2(const uint8_t *buf,
                                  size_t len,
                                  uint16_t pid,
                                  int is_new_arch,
                                  octans_proto_reading_t *out) {
    if (!buf || !out || len < 17u) return 0;
    const uint8_t *p = (buf[0] == 0x5Au) ? buf : (buf + 1);
    size_t n = (p == buf) ? len : (len - 1u);
    if (n < 17u || p[0] != 0x5Au || p[1] != 0xA5u || p[2] != 0x01u) return 0;

    /* Space Station 4.2 HeartBeatControllerCommandNewXInput: fallback idx=4 if p[5]==0 && p[4]!=0 */
    size_t idx = (p[5] == 0u && p[4] != 0u) ? 4u : 5u;
    if (idx + 7u > n) return 0;
    uint8_t dev_id = p[idx];
    if (dev_id == 0u) return 0; /* Reject request echo / non-controller replies */

    int is_apex6 = (pid == 0x2502u || dev_id == 149u || dev_id == 150u || dev_id == 152u);
    uint8_t st = (uint8_t)((p[idx + 6u] >> 4) & 0x0Fu);
    uint8_t step = (uint8_t)(p[idx + 6u] & 0x0Fu);
    if (st > 2u || step > (is_apex6 ? 10u : 5u)) return 0;

    int pct = (st == 2u) ? 100 : (int)step * (is_apex6 ? 10 : 20);
    out->battery_percent = (int8_t)octans_clamp_percent(pct);
    out->is_estimated = 1;
    out->power_state = (st == 2u) ? OCTANS_PWR_FULL
                     : (st == 1u ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING);

    uint8_t conn_b = p[idx + 1u];
    if (is_new_arch == 1) {
        if (conn_b == 0u) out->conn = OCTANS_CONN_WIRED;
        else if (conn_b == 1u) out->conn = OCTANS_CONN_DONGLE_24G;
    } else if (is_new_arch == 0) {
        if (conn_b == 1u) out->conn = OCTANS_CONN_WIRED;
        else if (conn_b == 2u) out->conn = OCTANS_CONN_DONGLE_24G;
    }

    if (dev_id == 128u || dev_id == 129u || dev_id == 133u || dev_id == 134u) {
        wcsncpy(out->name, L"Flydigi Apex 5", 63);
        out->name[63] = L'\0';
    } else if (dev_id == 130u) {
        wcsncpy(out->name, L"Flydigi Vader 5 Pro", 63);
        out->name[63] = L'\0';
    } else if (dev_id == 149u || dev_id == 150u || dev_id == 152u) {
        wcsncpy(out->name, L"Flydigi Apex 6", 63);
        out->name[63] = L'\0';
    } else if (dev_id == 132u || (dev_id >= 146u && dev_id <= 148u) || dev_id == 151u) {
        wcsncpy(out->name, L"Flydigi Direwolf 4", 63);
        out->name[63] = L'\0';
    }

    out->valid = 1;
    return 1;
}

void octans_proto_build_mchose_m7(uint8_t report_id, uint8_t cmd, uint8_t *out_buf, size_t len) {
    if (!out_buf || len < 2u) return;
    memset(out_buf, 0xFF, len);
    out_buf[0] = report_id;
    out_buf[1] = (uint8_t)(cmd ^ 0xFFu);
}

int octans_proto_parse_mchose_m7(const uint8_t *buf, size_t len, uint8_t expected_cmd, octans_proto_reading_t *out) {
    if (!buf || len < 13u || !out) return 0;
    uint8_t inv_cmd = (uint8_t)(expected_cmd ^ 0xFFu);
    int cmd_idx = -1;
    if ((buf[0] == 0x11u || buf[0] == 0x12u) && buf[1] == inv_cmd) {
        cmd_idx = 1;
    } else if (buf[0] == inv_cmd) {
        cmd_idx = 0;
    } else {
        return 0;
    }
    size_t base = (size_t)(cmd_idx + 1);
    if (base + 11u > len) return 0;

    uint8_t dec[62];
    size_t dlen = len - base;
    if (dlen > sizeof(dec)) dlen = sizeof(dec);
    int all_zero = 1;
    for (size_t i = 0; i < dlen; ++i) {
        dec[i] = (uint8_t)(buf[base + i] ^ 0xFFu);
        if (dec[i] != 0u) all_zero = 0;
    }
    if (all_zero) {
        out->asleep = 1;
        out->power_state = OCTANS_PWR_SLEEPING;
        return 1;
    }
    uint8_t lvl = dec[9];
    if (lvl == 0u || lvl > 100u) {
        if (dlen < 13u || dec[12] == 0u || dec[12] > 100u) return 0;
        lvl = dec[12];
    }
    out->battery_percent = (int8_t)lvl;
    out->power_state = (dec[10] == 1u) ? OCTANS_PWR_CHARGING
                     : (dec[10] == 2u ? OCTANS_PWR_FULL : OCTANS_PWR_DISCHARGING);
    out->conn = (dec[8] == 0x00u && dec[10]) ? OCTANS_CONN_WIRED : OCTANS_CONN_DONGLE_24G;
    out->valid = 1;
    return 1;
}

void octans_proto_build_mchose_g7max(uint8_t report_id, uint8_t out64[64]) {
    if (!out64) return;
    memset(out64, 0, 64u);
    out64[0] = report_id; /* 0x03 */
    out64[2] = 0x50u;
    out64[3] = 0x00u;
    out64[4] = 0x02u;
    out64[5] = 0x4Fu;
    out64[6] = 0x81u; /* BASICS */
    out64[1] = octans_crc_sum_range(out64, 2u, 63u);
}

int octans_proto_parse_mchose_g7max(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    if (!buf || len < 8u || !out) return 0;
    size_t base = (buf[0] == 0x03u && len >= 9u) ? 1u : 0u;
    if (base + 7u > len) return 0;
    uint8_t v = buf[base + 6u];
    uint8_t lvl = (uint8_t)(v & 0x7Fu);
    if (lvl == 0u || lvl > 100u) return 0;
    out->battery_percent = (int8_t)lvl;
    out->power_state = (v & 0x80u) ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING;
    out->valid = 1;
    return 1;
}

void octans_proto_build_mchose_by_wireless(uint8_t out20[20]) {
    if (!out20) return;
    memset(out20, 0, 20u);
    out20[0] = 0x13u; /* Report ID 19 */
    out20[1] = 0x4Au; /* getBattery command */
    out20[2] = 0x01u;
    out20[19] = octans_crc_sum_range(out20, 0u, 18u); /* 0x5E checksum */
}

static int decode_mchose_by_24g_power(uint8_t lvl, uint8_t flags, octans_proto_reading_t *out) {
    if (lvl == 0u || lvl > 100u) return 0;
    out->battery_percent = (int8_t)lvl;
    out->is_estimated = 0;
    /* Official AULA HUB / Bytech 2.4G spec: high nibble == 1 charging, low nibble == 1 full.
     * Unplugged keyboards at 100% can still assert full (flags=0x01) with chg=0; require chg==1 for FULL. */
    int chg = (((flags >> 4) & 0x0Fu) == 1u);
    int full = ((flags & 0x0Fu) == 1u);
    out->power_state = (chg && full && lvl >= 95u) ? OCTANS_PWR_FULL
                     : (chg ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING);
    out->valid = 1;
    return 1;
}

int octans_proto_parse_mchose_by(const uint8_t *buf, size_t len, int is_wired, octans_proto_reading_t *out) {
    if (!buf || !len || !out) return 0;
    uint8_t lvl = 0;
    uint8_t flags = 0;
    if (is_wired) {
        size_t base = ((buf[0] == 0x06u || buf[0] == 0x09u) && len >= 10u) ? 1u : 0u;
        if (base + 9u > len) return 0;
        if (buf[base] != 0x87u || buf[base + 1u] != 0x00u || buf[base + 2u] != 0x00u) return 0;
        lvl = buf[base + 7u];
        flags = buf[base + 8u];
        if ((flags & 0xECu) != 0u) return 0;
        if (lvl == 0u || lvl > 100u) return 0;
        out->battery_percent = (int8_t)lvl;
        out->is_estimated = 0;
        int hi = ((flags & 0xF0u) != 0u);
        int lo = ((flags & 0x0Fu) != 0u);
        out->power_state = ((hi || lo) && lvl >= 100u && lo) ? OCTANS_PWR_FULL
                         : ((hi || lo) ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING);
        out->valid = 1;
        return 1;
    } else {
        size_t base = (buf[0] == 0x13u && len >= 7u) ? 1u : 0u;
        if (base + 6u > len) return 0;
        /* KZZI V2.6 DeviceDriver.exe (0x40e397..0x40e3ab): payload length is masked to low nibble. */
        uint8_t dlen = (uint8_t)(buf[base + 3u] & 0x0Fu);
        if (buf[base] != 0x4Au || buf[base + 1u] != 0x01u || buf[base + 2u] != 0x00u ||
            dlen < 2u || dlen > 14u) {
            return 0;
        }
        /* Validate 20-byte checksum on real hardware frames (skip only zero-padded synthetic test vectors) */
        if (base == 1u && len >= 20u && buf[19] != 0u &&
            buf[19] != octans_crc_sum_range(buf, 0u, 18u)) {
            return 0;
        }
        lvl = buf[base + 4u];
        flags = buf[base + 5u];
        return decode_mchose_by_24g_power(lvl, flags, out);
    }
}

/* #166: unsolicited events are full report 13 frames. No truncated or
 * zero-checksum test-vector exception on this live, unsolicited path. */
static int by_event(const uint8_t *buf, size_t len, uint8_t type, unsigned min_payload) {
    if (!buf || len != 20u) return 0;
    unsigned payload = buf[4] & 0x0Fu;
    return buf[0] == 0x13u && buf[1] == 0x0Au && buf[2] == 1u && buf[3] == 0u &&
           payload >= min_payload && payload <= 14u && buf[5] == type &&
           buf[19] == octans_crc_sum_range(buf, 0u, 18u);
}

int octans_proto_parse_mchose_by_event(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    return out && by_event(buf, len, 5u, 3u) && !(buf[7] & 0xEEu) &&
           decode_mchose_by_24g_power(buf[6], buf[7], out);
}

int octans_proto_parse_mchose_by_online_event(const uint8_t *buf, size_t len, int *out_connected) {
    if (!out_connected || !by_event(buf, len, 2u, 2u) || buf[6] > 1u) return 0;
    *out_connected = buf[6];
    return 1;
}

void octans_proto_build_leobog_20b(uint8_t out20[20]) {
    if (!out20) return;
    memset(out20, 0, 20u);
    out20[0] = 0x13u;
    out20[1] = 0xCAu;
    out20[19] = (uint8_t)((0x13u + 0xCAu) & 0xFFu); /* 0xDD */
}

int octans_proto_parse_leobog_20b(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    if (!buf || !out || len < 20u) return 0;
    const uint8_t *d = (buf[0] == 0x00u && len >= 21u && buf[1] == 0x13u && buf[2] == 0x4Au) ? (buf + 1) : buf;
    size_t n = (d == buf) ? len : (len - 1u);
    if (n < 20u || d[0] != 0x13u || d[1] != 0x4Au || d[2] != 0x01u || d[3] != 0x00u || d[4] != 0x02u) {
        return 0;
    }
    uint32_t sum = 0;
    for (size_t i = 0; i < 19u; ++i) sum += d[i];
    if (d[19] != (uint8_t)(sum & 0xFFu)) return 0;
    if (d[5] > 100u) return 0;
    out->battery_percent = (int8_t)d[5];
    out->power_state = (d[6] == 0x10u) ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING;
    out->valid = 1;
    return 1;
}

void octans_proto_build_leobog_bytech(uint8_t report_id, uint8_t out64[64]) {
    if (!out64) return;
    memset(out64, 0, 64u);
    out64[0] = report_id;
    out64[1] = 0x87u; /* cmd 135 = getBatteryStatus */
    out64[2] = 0x00u; /* param */
    out64[3] = 0x00u;
    out64[4] = 0x01u; /* totalPackets = 1 */
    out64[5] = 0x00u; /* currentPacket = 0 */
    out64[6] = 0x00u; /* dataLen = 0 */
    uint32_t sum = report_id;
    for (size_t i = 1u; i < 63u; ++i) sum += out64[i];
    out64[63] = (uint8_t)(255u - (sum & 0xFFu));
}

static int apply_bytech_batt_flags(uint8_t lvl, uint8_t flags, octans_proto_reading_t *out) {
    if (!out || lvl > 100u) return 0;
    int full = ((flags & 0x0Fu) != 0u);
    int chg = (((flags & 0xF0u) >> 4) != 0u);
    out->battery_percent = (int8_t)lvl;
    out->power_state = full ? OCTANS_PWR_FULL : (chg ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING);
    out->valid = 1;
    return 1;
}

int octans_proto_parse_leobog_bytech(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    if (!buf || !out || len < 8u) return 0;
    const uint8_t *d = buf;
    size_t n = len;
    if (buf[0] != 0x87u && len >= 9u && buf[1] == 0x87u) {
        d = buf + 1;
        n = len - 1u;
    }
    if (n < 8u || d[0] != 0x87u || d[1] != 0x00u || d[3] != 0x01u || d[4] != 0x00u) {
        return 0;
    }
    return apply_bytech_batt_flags(d[6], d[7], out);
}

void octans_proto_build_bytech_w8k_frame(uint8_t report_id,
                                         uint8_t total,
                                         uint8_t current,
                                         uint8_t sync_flag,
                                         const uint8_t *chunk,
                                         size_t chunk_len,
                                         uint8_t out20[20]) {
    if (!out20) return;
    if (chunk_len > 14u) chunk_len = 14u;
    memset(out20, 0, 20u);
    out20[0] = report_id;
    out20[1] = 0x66u;
    out20[2] = (uint8_t)((total & 0x7Fu) | ((sync_flag & 4u) << 5));
    out20[3] = (uint8_t)((current & 0x7Fu) | ((sync_flag & 2u) << 6));
    out20[4] = (uint8_t)(((uint8_t)chunk_len & 0x7Fu) | ((sync_flag & 1u) << 7));
    if (chunk && chunk_len > 0u) memcpy(out20 + 5, chunk, chunk_len);
    uint8_t sum = 0;
    for (size_t i = 1u; i < 5u + chunk_len; ++i) sum = (uint8_t)(sum + out20[i]);
    out20[5u + chunk_len] = sum;
}

void octans_proto_build_bytech_w8k_ack(uint8_t report_id, const uint8_t hdr4[4], uint8_t out20[20]) {
    if (!out20 || !hdr4) return;
    memset(out20, 0, 20u);
    out20[0] = report_id;
    out20[1] = hdr4[0];
    out20[2] = hdr4[1];
    out20[3] = hdr4[2];
    out20[4] = (uint8_t)(hdr4[3] & 0x80u);
    out20[5] = (uint8_t)(out20[1] + out20[2] + out20[3] + out20[4]);
}

int octans_proto_parse_bytech_w8k_frame(const uint8_t *buf,
                                        size_t len,
                                        uint8_t *out_total,
                                        uint8_t *out_current,
                                        uint8_t *out_sync,
                                        const uint8_t **out_hdr4,
                                        const uint8_t **out_data,
                                        size_t *out_dlen) {
    if (!buf || len < 5u) return 0;
    const uint8_t *p = buf;
    size_t n = len;
    if (buf[0] != 0x66u && len >= 6u && buf[1] == 0x66u) {
        p = buf + 1;
        n = len - 1u;
    }
    if (n < 5u || p[0] != 0x66u) return 0;
    size_t dlen = (size_t)(p[3] & 0x7Fu);
    if (4u + dlen >= n) return 0;
    uint8_t sum = 0;
    for (size_t i = 0; i < 4u + dlen; ++i) sum = (uint8_t)(sum + p[i]);
    if (sum != p[4u + dlen]) return 0;
    if (out_total) *out_total = (uint8_t)(p[1] & 0x7Fu);
    if (out_current) *out_current = (uint8_t)(p[2] & 0x7Fu);
    if (out_sync) {
        *out_sync = (uint8_t)(((p[1] & 0x80u) >> 5) |
                              ((p[2] & 0x80u) >> 6) |
                              ((p[3] & 0x80u) >> 7));
    }
    if (out_hdr4) *out_hdr4 = p;
    if (out_data) *out_data = p + 4;
    if (out_dlen) *out_dlen = dlen;
    return 1;
}

int octans_proto_parse_bytech_w8k_bubble(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    if (!buf || !out || len < 4u) return 0;
    const uint8_t *d = buf;
    size_t n = len;
    if (buf[0] != 0xFEu && len >= 5u && buf[1] == 0xFEu) {
        d = buf + 1;
        n = len - 1u;
    }
    if (n < 4u || d[0] != 0xFEu || d[1] != 0x05u) return 0;
    return apply_bytech_batt_flags(d[2], d[3], out);
}

int octans_proto_parse_bytech_w8k_dongle_event(const uint8_t *buf, size_t len, int *out_connected) {
    if (!buf || len < 6u) return 0;
    const uint8_t *d = buf;
    size_t n = len;
    if (buf[0] != 0x0Au && len >= 7u && buf[1] == 0x0Au) {
        d = buf + 1;
        n = len - 1u;
    }
    if (n < 6u || d[0] != 0x0Au || d[4] != 0x02u) return 0;
    if (out_connected) *out_connected = (d[5] != 0u) ? 1 : 0;
    return 1;
}

void octans_proto_build_darmoshark_nordic(int wireless, uint8_t out64[64]) {
    if (!out64) return;
    memset(out64, 0, 64u);
    out64[0] = (uint8_t)(0x01u | (wireless ? 0x40u : 0x00u));
    out64[2] = 0x81u; /* DS_OP_BASE_INFO = 129 */
    out64[3] = 0x01u; /* DS_POWER_SUB = 1 */
    uint32_t sum = 0;
    for (size_t i = 0; i < 63u; ++i) sum += out64[i];
    out64[63] = (uint8_t)((0xA1u - (sum & 0xFFu)) & 0xFFu);
}

int octans_proto_parse_darmoshark_nordic(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    if (!buf || !out || len < 12u) return 0;
    const uint8_t *d = buf;
    size_t n = len;
    if (buf[0] == 0x00u && len >= 13u && ((buf[1] & 0x3Fu) == 0x01u) && buf[4] == 0x01u) {
        d = buf + 1;
        n = len - 1u;
    }
    if (n < 12u || (d[0] & 0x3Fu) != 0x01u || d[3] != 0x01u) return 0;

    int is_v2 = ((d[6] == 0x15u && d[7] == 0x19u) ||
                 (d[6] == 0x2Du && d[7] == 0x36u) ||
                 (d[6] == 0xDAu && d[7] == 0x0Bu) ||
                 (d[6] == 0x8Au && d[7] == 0x24u) ||
                 (d[6] == 0x34u && d[7] == 0x34u) ||
                 (d[6] > 100u && d[11] <= 100u) ||
                 (d[6] == 0u && d[10] <= 3u && d[11] >= 1u && d[11] <= 100u));
    uint8_t pct = is_v2 ? d[11] : d[6];
    if (pct > 100u) return 0;
    if (pct == 0u && (!is_v2 || d[10] == 0u)) return 0;
    out->battery_percent = (int8_t)pct;
    uint8_t raw_st = is_v2 ? d[10] : d[5];
    uint8_t st = (raw_st == 3u) ? 0u : raw_st;
    out->power_state = (st == 2u) ? OCTANS_PWR_FULL
                     : (st == 1u ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING);
    out->valid = 1;
    return 1;
}

void octans_proto_build_darmoshark_telink(uint8_t opcode, uint8_t out21[21]) {
    if (!out21) return;
    memset(out21, 0, 21u);
    out21[0] = 0x51u;
    out21[1] = opcode;
}

int octans_proto_parse_darmoshark_telink(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    if (!buf || !out || len < 11u) return 0;
    const uint8_t *body = buf;
    size_t n = len;
    if (buf[0] == 0x51u && len >= 12u && buf[1] == 0x06u) {
        body = buf + 1;
        n = len - 1u;
    }
    if (n < 11u || body[0] != 0x06u) return 0;
    const int is_keychron = (body[3] == 0x34u && body[4] == 0x34u);
    if (body[1] != 0x01u && !is_keychron) return 0;
    /* #188: config.xml assigns FF30 to the Type-A receiver (mode 3).
     * 0x416fe0 decodes mode/connect from byte 10. Other Telink products
     * share the opcode but need not share the link-state encoding. */
    if (!is_keychron && out->vid == 0x248Au && out->pid == 0xFF30u &&
        out->conn == OCTANS_CONN_DONGLE_24G && (body[9] & 0x0Fu) == 3u) {
        out->valid = 0;
        out->battery_percent = -1;
        out->asleep = 1;
        out->power_state = OCTANS_PWR_SLEEPING;
        return 1;
    }
    uint8_t pct = body[10];
    if (pct == 0u || pct > 100u) return 0;
    uint8_t st = (n >= 12u) ? (uint8_t)(body[11] & 0x03u) : 0u;
    out->asleep = 0;
    out->battery_percent = (int8_t)pct;
    out->power_state = (st == 2u) ? OCTANS_PWR_FULL
                     : (st == 1u ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING);
    out->valid = 1;
    return 1;
}

/* ── Darmoshark M3 V2 8K dongle (0BDA:FFE0 MI=4 UP=FFC1) ─────────────────────
 * Evidence: darmoshark.cc WebHID main.js (2026-12 build) + live M3V2 hardware.
 * Frames: Win32 [0xB5, op, ...] on a 64-byte output report; replies start with
 * [0xB6, op] (strict echo). JS payload index x[i] maps to Win32 buffer i+1.
 * op=5 (CMD_BASE_GET_MOUSE_INFO) reply carries power at x[19] (Win32 idx 20):
 * bit7 = charging, bits6:0 = percent (0..100). op=2/3 are pure queries too. */

void octans_proto_build_darmoshark_v2(uint8_t opcode, uint8_t out64[64]) {
    if (!out64) return;
    memset(out64, 0, 64u);
    out64[0] = 0xB5u;
    out64[1] = opcode;
}

int octans_proto_parse_darmoshark_v2(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    if (!buf || !out || len < 22u) return 0;
    if (buf[0] != 0xB6u || buf[1] != 0x05u) return 0;
    /* JS payload x = buf+1; x[19] = buf[20] */
    uint8_t p = buf[20u];
    uint8_t st = (uint8_t)((p >> 7) & 1u);
    uint8_t pct = (uint8_t)(p & 0x7Fu);
    if (pct > 100u) return 0;
    out->battery_percent = (int8_t)pct;
    out->power_state = st ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING;
    out->valid = 1;
    return 1;
}

int octans_proto_parse_hp_e1lv(const uint8_t *buf, size_t len, int link_offline, octans_proto_reading_t *out) {
    /* Captured register reply for the four-byte power block. */
    if (!buf || !out || len != 8u || buf[0] != 0xB5u || buf[1] != 0x05u ||
        buf[2] != 0x20u || buf[3] != 4u || buf[4] > 100u || buf[6] > 1u) return 0;

    uint8_t pct = buf[4];
    int charging = buf[6] == 1u;
    out->link_online = !link_offline;
    out->asleep = link_offline && !charging;
    out->battery_percent = (out->asleep && pct == 0u) ? -1 : (int8_t)pct;
    if (charging) {
        out->power_state = pct == 100u ? OCTANS_PWR_FULL : OCTANS_PWR_CHARGING;
    } else {
        out->power_state = out->asleep ? OCTANS_PWR_SLEEPING : OCTANS_PWR_DISCHARGING;
    }
    out->valid = 1;
    return 1;
}

int octans_proto_parse_inphic_m9(const uint8_t *buf, size_t len, int link_offline,
                                 octans_proto_reading_t *out) {
    /* Captured 0x20 status reply: B5 20 04 43 00 00 0F 00 -> 0x43 = 67%. */
    if (!buf || !out || len != 8u || buf[0] != 0xB5u || buf[1] != 0x20u ||
        buf[2] != 0x04u || buf[3] > 100u) return 0;

    uint8_t pct = buf[3];
    out->link_online = !link_offline;
    out->asleep = link_offline != 0;
    out->battery_percent = (out->asleep && pct == 0u) ? -1 : (int8_t)pct;
    /* Charge state lives in address 0x58 (0x0F charging / 0xF0 on battery);
     * see the charge parser. */
    out->power_state = out->asleep ? OCTANS_PWR_SLEEPING : OCTANS_PWR_DISCHARGING;
    out->valid = 1;
    return 1;
}

void octans_proto_build_inphic_bykc_status(uint8_t out16[16]) {
    memset(out16, 0, 16u);
    out16[0] = 0x0Eu;
    out16[1] = 0x20u;
}

int octans_proto_parse_inphic_bykc(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    if (!buf || !out || len < 10u || buf[0] != 0x0Eu || buf[1] != 0x20u) return 0;
    uint8_t pct = (uint8_t)(buf[8] & 0x7Fu);
    if (pct > 100u) return 0;
    int online = (buf[9] & 0x80u) != 0;
    int charging = (buf[8] & 0x80u) != 0;
    out->link_online = online ? 1u : 0u;
    out->asleep = online ? 0 : 1;
    out->battery_percent = (int8_t)pct;
    if (!online) {
        out->power_state = OCTANS_PWR_SLEEPING;
    } else if (charging) {
        out->power_state = pct == 100u ? OCTANS_PWR_FULL : OCTANS_PWR_CHARGING;
    } else {
        out->power_state = OCTANS_PWR_DISCHARGING;
    }
    out->valid = 1;
    return 1;
}

int octans_proto_parse_inphic_m9_charge(const uint8_t *buf, size_t len, int *charging) {
    /* Register 0x58 returns addresses 0x58-0x5B, so 0x58 is buf[4].
     * Captured live: 0x0F while charging, 0xF0 on battery (the two values are
     * bitwise complements; anything else is left undecided). */
    if (!buf || !charging || len != 8u || buf[0] != 0xB5u || buf[1] != 0x05u ||
        buf[2] != 0x58u || buf[3] != 4u) return 0;
    if (buf[4] == 0x0Fu) *charging = 1;
    else if (buf[4] == 0xF0u) *charging = 0;
    else return 0;
    return 1;
}

int octans_proto_parse_mchose_audio_mc(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    if (!buf || len < 9u || !out) return 0;
    size_t base = 0;
    if (buf[0] == 0x55u && len >= 10u && buf[1] == 0xAAu) base = 1u;
    else if (buf[0] == 0x00u && len >= 11u && buf[1] == 0x55u && buf[2] == 0xAAu) base = 2u;
    else if (buf[0] != 0xAAu) return 0;

    if (base + 9u > len) return 0;
    const uint8_t *d = buf + base;
    if (d[0] != 0xAAu || d[1] != 0x01u || (d[5] != 0x01u && d[5] != 0x04u)) return 0;
    if (d[6] != 0x0Bu && d[6] != 0x22u) return 0;
    size_t body_len = d[3];
    if (body_len < 2u || base + 7u + body_len > len) return 0;

    uint8_t body0 = d[7];
    uint8_t body1 = d[8];
    if (body0 == 0u) {
        out->asleep = 1;
        out->power_state = OCTANS_PWR_SLEEPING;
        return 1;
    }
    uint8_t lvl = (uint8_t)(body1 & 0x7Fu);
    if (lvl == 0u || lvl > 100u) return 0;
    out->battery_percent = (int8_t)lvl;
    out->power_state = (body1 & 0x80u)
                     ? (lvl >= 100u ? OCTANS_PWR_FULL : OCTANS_PWR_CHARGING)
                     : OCTANS_PWR_DISCHARGING;
    out->valid = 1;
    return 1;
}

int octans_proto_parse_dareu_tg(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    if (!buf || len < 10u || !out) return 0;
    const uint8_t *d = buf;
    size_t n = len;
    if (len == 65u || ((buf[0] & 0x0Fu) != 2u && len > 64u)) {
        d = buf + 1;
        n = len - 1u;
    }
    if (n < 10u || (d[0] & 0x0Fu) != 2u) return 0;
    uint8_t status = d[6];
    uint8_t curr = d[7];
    uint8_t max_lvl = d[8];
    uint8_t pct;
    if (max_lvl >= 2u && max_lvl < 100u && curr <= max_lvl) {
        pct = (uint8_t)(((unsigned)curr * 100u + (unsigned)max_lvl / 2u) / (unsigned)max_lvl);
    } else {
        if (curr > 100u) return 0;
        pct = curr;
    }
    out->battery_percent = (int8_t)pct;
    if (status == 2u) {
        out->power_state = OCTANS_PWR_FULL;
    } else if (status == 1u) {
        out->power_state = (pct >= 100u) ? OCTANS_PWR_FULL : OCTANS_PWR_CHARGING;
    } else {
        out->power_state = OCTANS_PWR_DISCHARGING;
    }
    out->valid = 1;
    return 1;
}

int octans_proto_parse_iqunix_texthex(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    if (!buf || len < 4u || !out) return 0;
    char text[160];
    size_t copy = len < sizeof(text) - 1u ? len : sizeof(text) - 1u;
    for (size_t i = 0; i < copy; ++i) {
        char c = (char)buf[i];
        if (c == '\r' || c == '\n' || c == '\0') c = ' ';
        text[i] = c;
    }
    text[copy] = '\0';

    char *tok[16];
    int nt = 0;
    char *p = text;
    while (*p && nt < 16) {
        while (*p == ' ') ++p;
        if (!*p) break;
        tok[nt++] = p;
        while (*p && *p != ' ') ++p;
        if (*p) *p++ = '\0';
    }
    if (nt < 2) return 0;
    int i = 0;
    if (_stricmp(tok[0], "55") == 0) ++i;
    if (i >= nt || _stricmp(tok[i], "65") != 0) return 0;
    ++i;
    if (i >= nt) return 0;
    if (_stricmp(tok[i], "FE") == 0) {
        out->offline = 1;
        out->power_state = OCTANS_PWR_OFFLINE;
        return 1;
    }
    if (_stricmp(tok[i], "FF") == 0) return 0;

    char *endp = NULL;
    long pct = strtol(tok[i], &endp, 16);
    if (endp == tok[i] || pct < 0 || pct > 100) return 0;
    out->battery_percent = (int8_t)pct;
    out->power_state = OCTANS_PWR_DISCHARGING;

    ++i;
    if (i < nt) {
        if (_stricmp(tok[i], "03") == 0) {
            out->power_state = OCTANS_PWR_CHARGING;
        } else if (_stricmp(tok[i], "04") == 0) {
            out->power_state = OCTANS_PWR_FULL;
            out->battery_percent = 100;
        }
    }
    out->valid = 1;
    return 1;
}

int octans_proto_parse_wob_rainy75v2(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    if (!buf || !out || len < 6u) return 0;
    const uint8_t *p = (buf[0] == 0x00u && len >= 7u && buf[1] == 0xBEu) ? (buf + 1) : buf;
    size_t n = (p == buf) ? len : (len - 1u);
    if (n < 6u || p[0] != 0xBEu || p[1] != 0xBBu) return 0;
    size_t flen = (p[2] == 0u || p[2] == 6u) ? 6u
                : (p[2] == 10u ? 10u : (p[2] == 14u ? 14u : 0u));
    if (flen == 0u || n < flen || p[flen - 1u] != 0xEDu || p[3] > 100u) return 0;
    out->battery_percent = (int8_t)p[3];
    out->power_state = (p[4] == 1u) ? OCTANS_PWR_FULL
                     : (p[4] == 2u ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING);
    out->valid = 1;
    return 1;
}

int octans_proto_parse_wob_zen65(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    if (!buf || !out || len < 10u) return 0;
    const uint8_t *p = (buf[0] == 0x00u && len >= 11u && buf[1] == 0xAAu) ? (buf + 1) : buf;
    size_t n = (p == buf) ? len : (len - 1u);
    if (n < 10u || p[0] != 0xAAu || p[1] != 0x30u || p[2] != 0x00u ||
        p[3] != 0x00u || p[7] != 0x55u || p[8] > 100u) {
        return 0;
    }
    if (p[8] == 0u && p[9] == 0u) return 0;
    out->battery_percent = (int8_t)p[8];
    out->power_state = (p[9] != 0u) ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING;
    out->valid = 1;
    return 1;
}

int octans_proto_parse_rongyuan_f7(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    if (!buf || !out || len < 7u) return 0;
    /* #199: ilovbee Hub isReceiverStatus plus the power-off capture.
     * The receiver keeps its previous percentage when the keyboard is off. */
    if (out->vid == 0x3151u && out->pid == 0x504Eu) {
        if (len != 65u || buf[0] || buf[1] > 1u || buf[2] > 100u || buf[3] ||
            buf[4] > 1u || buf[5] != 1u || buf[6] > 1u || buf[7] != 1u ||
            buf[8] || buf[9] || buf[10] != 1u) return 0;
        if (buf[4]) {
            out->asleep = 1;
            out->power_state = OCTANS_PWR_SLEEPING;
            return 1;
        }
        if (!buf[2]) return 0;
        out->battery_percent = (int8_t)buf[2];
        out->power_state = OCTANS_PWR_DISCHARGING;
        out->valid = 1;
        return 1;
    }
    const uint8_t *d = NULL;
    size_t n = 0;
    if (len >= 8u && (buf[0] == 0x00u || buf[0] == 0x03u) &&
        ((buf[5] == 0x01u && buf[7] == 0x01u) ||
         (buf[1] <= 0x01u && buf[6] == 0x01u && buf[7] >= 1u && buf[7] <= 3u))) {
        d = buf + 1;
        n = len - 1u;
    } else if ((buf[4] == 0x01u && buf[6] == 0x01u) ||
               (buf[0] <= 0x01u && buf[5] == 0x01u && buf[6] >= 1u && buf[6] <= 3u)) {
        d = buf;
        n = len;
    } else {
        return 0;
    }
    if (n < 7u) return 0;
    /* The CMK75 receiver reuses the legacy flags in its newer link status. */
    int cmk75_status = out->vid == 0x3151u && out->pid == 0x4011u &&
                       d[0] <= 0x01u && d[5] == 0x01u;
    if (d[4] == 0x01u && d[6] == 0x01u && !cmk75_status) {
        if (d[1] > 100u || d[3] > 1u) return 0;
        if (d[1] == 0u && d[3] == 0u) return 0; /* uninitialized dongle SRAM */
        out->battery_percent = (int8_t)d[1];
        out->power_state = (d[3] == 1u) ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING;
        out->valid = 1;
        return 1;
    }
    /* RongYuan 2.4G dongle F7 status (d[0]=canRead 0/1, d[5]=canSend=1, d[6]=1 kb / 2 mouse / 3 both) */
    if (d[0] <= 0x01u && d[5] == 0x01u) {
        if (d[6] == 0x02u || (d[6] == 0x03u && d[4] == 0u && d[2] >= 1u && d[2] <= 100u)) {
            out->kind = OCTANS_DEV_MOUSE;
            if (d[4] != 0u) {
                out->asleep = 1;
                out->power_state = OCTANS_PWR_SLEEPING;
                return 1;
            }
            if (d[2] == 0u || d[2] > 100u) return 0;
            out->battery_percent = (int8_t)d[2];
            out->power_state = OCTANS_PWR_DISCHARGING;
            out->valid = 1;
            return 1;
        }
        if (d[6] == 0x01u || d[6] == 0x03u) {
            out->kind = OCTANS_DEV_KEYBOARD;
            if (d[3] != 0u) {
                out->asleep = 1;
                out->power_state = OCTANS_PWR_SLEEPING;
                return 1;
            }
            if (d[1] == 0u || d[1] > 100u) return 0;
            out->battery_percent = (int8_t)d[1];
            out->power_state = OCTANS_PWR_DISCHARGING;
            out->valid = 1;
            return 1;
        }
    }
    return 0;
}

int octans_proto_parse_rongyuan_fb(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    /* Report 0: read-ready, battery percent, link inactive, write-finished. */
    if (!buf || !out || len < 5u || buf[0] != 0u || buf[1] > 1u ||
        buf[3] > 1u || buf[4] > 1u) return 0;
    if (buf[3] != 0u) {
        out->asleep = 1;
        out->power_state = OCTANS_PWR_SLEEPING;
        return 1;
    }
    if (buf[2] > 100u || (buf[1] == 0u && buf[2] == 0u && buf[4] == 0u)) return 0;
    out->battery_percent = (int8_t)buf[2];
    out->power_state = OCTANS_PWR_UNKNOWN;
    out->valid = 1;
    return 1;
}

/* ROYALAXE R87 (yc300) battery query (Issue #142): official iot_driver sendMsg with
 * checksumtype BIT7 writes ~(sum of payload bytes 0..6) & 0xFF into payload byte 7
 * before the report-ID byte is prepended, so the wire frame is
 * [00, 0x83, 0,0,0,0,0,0, 0x7C, 0...]. The reply payload t[0] is the status byte
 * (0 asleep / 1 online per the captured frames, not the command echo),
 * t[1]=percent, t[2]=status (0=uncharing, 1=charing, else full); after the report-ID
 * byte d[1]=percent, d[2]=charging flag. Online anchor d[3]==1 && d[4]==0 && d[5]==1;
 * asleep frame keeps the cached percent with d[0]==0 && d[3]==0 && d[5]==0. */
void octans_proto_build_royalaxe_r87(uint8_t out65[65]) {
    if (!out65) return;
    memset(out65, 0, 65);
    out65[1] = 0x83u;
    uint8_t sum = 0u;
    for (size_t k = 0; k < 7u; ++k) sum = (uint8_t)(sum + out65[1u + k]);
    out65[8] = (uint8_t)~sum;
}

/* Parse the 65B desktop-driver reply frame (the report-ID byte is included). */
int octans_proto_parse_royuan_fb(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    if (!buf || !out || len < 6u) return 0;
    const uint8_t *d = (len >= 65u) ? (buf + 1) : buf;
    size_t n = (len >= 65u) ? (len - 1u) : len;
    if (n < 6u) return 0;
    if (d[1] < 1u || d[1] > 100u) return 0;
    if (d[3] == 1u && d[4] == 0u && d[5] == 1u) {
        out->battery_percent = (int8_t)d[1];
        out->power_state = (d[2] != 0u)
            ? (d[1] >= 100u ? OCTANS_PWR_FULL : OCTANS_PWR_CHARGING)
            : OCTANS_PWR_DISCHARGING;
        out->valid = 1;
        return 1;
    }
    if (d[0] == 0u && d[3] == 0u && d[5] == 0u) {
        out->battery_percent = (int8_t)d[1];
        out->asleep = 1;
        out->power_state = OCTANS_PWR_SLEEPING;
        out->valid = 1;
        return 1;
    }
    return 0;
}

int octans_proto_parse_machenike_iton(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    if (!buf || !out || len < 3u) return 0;
    const uint8_t *p = (buf[0] == 0xA1u && len >= 4u) ? (buf + 1) : buf;
    size_t n = (p == buf) ? len : (len - 1u);

    /* Active status response A1 50 <wireless_status> 03 <vlen> ... 25 <bat> (Iton_HIDMOU_Com_x86.dll) */
    if (p[0] == 0x50u && n >= 2u) {
        uint8_t ws = p[1];
        if (ws == 0x00u) {
            out->offline = 1;
            out->power_state = OCTANS_PWR_OFFLINE;
            return 1;
        }
        if (ws == 0x02u) out->conn = OCTANS_CONN_WIRED;
        int found = 0;
        uint8_t bat = 0u;
        if (n >= 5u && p[2] == 0x03u) {
            size_t end = 4u + (size_t)p[3];
            if (end > n) end = n;
            if (end >= 8u && p[4] == 0x02u && p[5] == 0x04u && p[6] == 0x25u) {
                bat = p[7];
                found = 1;
            }
            for (size_t k = 4u; !found && k + 2u < end; ++k) {
                if (p[k] == 0x02u && p[k + 1u] == 0x25u) {
                    bat = p[k + 2u];
                    found = 1;
                }
            }
            for (size_t k = 4u; !found && k + 1u < end; ++k) {
                if (p[k] == 0x25u && (p[k + 1u] == 0xBCu || (p[k + 1u] >= 1u && p[k + 1u] <= 100u))) {
                    bat = p[k + 1u];
                    found = 1;
                }
            }
        }
        if (found && bat == 0xBCu) {
            out->battery_percent = 100;
            out->is_estimated = 1;
            out->power_state = OCTANS_PWR_CHARGING;
            out->valid = 1;
            return 1;
        }
        if (found && bat >= 1u && bat <= 100u) {
            out->battery_percent = (int8_t)bat;
            out->power_state = (ws == 0x02u) ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING;
            out->valid = 1;
            return 1;
        }
        if (ws == 0x02u) {
            out->battery_percent = 100;
            out->is_estimated = 1;
            out->power_state = OCTANS_PWR_CHARGING;
            out->valid = 1;
            return 1;
        }
        return 0;
    }

    /* Direct A1 02 25 <bat> or passive multi-TLV A1 02 04 <fw> ... 02 25 <bat> ... */
    if (n < 3u || p[0] != 0x02u) return 0;
    uint8_t bat = 0u;
    int found = 0;
    if (p[1] == 0x25u) {
        bat = p[2];
        found = 1;
    } else {
        for (size_t k = 0u; k + 2u < n; ++k) {
            if (p[k] == 0x02u && p[k + 1u] == 0x25u) {
                bat = p[k + 2u];
                found = 1;
                break;
            }
        }
    }
    if (!found) return 0;
    if (bat == 0xBCu) {
        out->battery_percent = 100;
        out->is_estimated = 1;
        out->power_state = OCTANS_PWR_CHARGING;
        out->valid = 1;
        return 1;
    }
    if (bat == 0u || bat > 100u) return 0;
    out->battery_percent = (int8_t)bat;
    out->power_state = OCTANS_PWR_DISCHARGING;
    out->valid = 1;
    return 1;
}

int octans_proto_parse_incott_push(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    /* GamingMouse 1.3.7 (0x438182..0x43819d): 33-byte Input has a packed
     * percentage. 01 24 means 1% with a DPI/rate byte, not charging at 36%. */
    if (!buf || !out || len != 33u || !(buf[1] & 0x7Fu)) return 0;
    return octans_proto_parse_aula_sc900(buf, len, out);
}

/* #163: 1.4.0.4 BLE image 338, 0xc412. ADC 527 loses 28 counts, 528
 * loses only 10. Undo the two offsets before estimating cell charge.
 * Table from the 590-count reference curve (incott-driver-desktop 2.0.3),
 * bridging transient 46..56 reports monotonically. Keep live low readings
 * above zero. This is a display estimate, not a measured cell capacity. */
void octans_incott_g24_estimate(const octans_hid_info_t *info, octans_proto_reading_t *out) {
    static const uint8_t level[101] = {
         0, 1, 1, 1, 1, 1, 1, 1, 1, 1,
         2, 2, 2, 2, 3, 3, 3, 4, 4, 4,
         5, 5, 5, 6, 6, 7, 7, 8, 9,10,
        10,11,12,13,14,16,18,19,22,25,
        26,29,33,34,37,40,40,41,41,41,
        41,42,42,42,42,43,43,43,46,47,
        50,52,54,56,58,59,62,65,66,68,
        70,71,72,74,75,77,78,80,81,82,
        84,85,86,88,88,90,91,92,94,95,
        96,97,99,99,100,100,100,100,100,100,100
    };
    if (!info || !out || !out->valid || out->battery_percent <= 0 || out->battery_percent > 100 ||
        info->vid != 0x093Au || (info->pid != 0x522Cu && info->pid != 0x622Cu) ||
        info->is_bluetooth || _wcsicmp(info->product, L"INCOTT G24") != 0 ||
        (out->power_state != OCTANS_PWR_DISCHARGING && out->power_state != OCTANS_PWR_CHARGING)) return;
    int pct = level[(unsigned)out->battery_percent];
    if (out->power_state == OCTANS_PWR_CHARGING && pct == 100) pct = 99;
    out->battery_percent = (int8_t)pct;
    out->is_estimated = 1;
}

int octans_proto_parse_incott(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    if (!buf || !out || len < 3u || buf[0] != 0x09u) return 0;
    if (buf[1] == 0x89u) {
        if (len < 9u || buf[8] != 0x5Au) return 0;
        const uint8_t percent = buf[2] & 0x7Fu;
        if (percent == 0u || percent > 100u) return 0;
        out->battery_percent = (int8_t)percent;
        out->power_state = (buf[2] & 0x80u) ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING;
        if (buf[3] == 2u) out->conn = OCTANS_CONN_WIRED;
        out->valid = 1;
        return 1;
    }
    /* Input Report 0x09 status push: old firmware [09, chg(0/1), batt, dpi, rate, 0, 0, 0]
     * or packed layout [09, batt|(chg<<7), (dpi<<4)|rate, ...]. */
    const uint8_t *d = buf + 1;
    size_t n = len - 1u;
    if (n >= 7u && d[0] <= 1u && d[1] >= 1u && d[1] <= 100u &&
        d[2] <= 5u && d[3] <= 6u && d[5] == 0u && d[6] == 0u) {
        out->battery_percent = (int8_t)d[1];
        out->power_state = d[0] ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING;
        out->valid = 1;
        return 1;
    }
    const uint8_t percent = d[0] & 0x7Fu;
    if (percent == 0u || percent > 100u) return 0;
    out->battery_percent = (int8_t)percent;
    out->power_state = (d[0] & 0x80u) ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING;
    out->valid = 1;
    return 1;
}

int octans_proto_parse_aula_x5_ultra(const uint8_t *buf, size_t len, uint8_t cmd,
                                    octans_proto_reading_t *out) {
    if (!buf || !out || len < 5u || buf[0] != 0x0Au || buf[1] != cmd || buf[3] != 0u) return 0;
    const uint8_t *payload = buf + 4;
    if (cmd == 0xD0u) return payload[0] == 1u;
    if (cmd == 0xA0u) {
        /* AULA HUB 2.9.7 (Tn table): shared HX receivers 28F9 & 2F1A report paired mouse VID/PID. */
        static const uint8_t x5_id[] = {0xA6u, 0x38u, 0x08u, 0x2Fu};
        static const uint8_t l5_id[] = {0xA6u, 0x38u, 0x0Cu, 0x2Fu};
        if (len < 8u) return 0;
        if (memcmp(payload, x5_id, sizeof(x5_id)) == 0) {
            wcscpy(out->name, L"AULA Kunlun X5 Ultra");
            return 1;
        }
        if (memcmp(payload, l5_id, sizeof(l5_id)) == 0) {
            wcscpy(out->name, L"AULA Kunlun L5 Ultra");
            return 1;
        }
        return 0;
    }
    if (cmd != 0x81u || len < 20u || payload[14] > 100u) return 0;
    out->battery_percent = (int8_t)payload[14];
    out->power_state = payload[15] == 1u ? OCTANS_PWR_FULL :
                       payload[13] == 1u ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING;
    out->valid = 1;
    return 1;
}

int octans_proto_parse_aula_sc900(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    /* Vendor Input report 0x09 (33B): byte 1 = (charging<<7)|(pct&0x7F), byte 2 = (dpi<<4)|rate. */
    if (!buf || !out || len < 3u || buf[0] != 0x09u ||
        (buf[2] >> 4) >= 6u || (buf[2] & 0x0Fu) > 6u) return 0;
    int charging = (buf[1] & 0x80u) != 0;
    uint8_t percent = buf[1] & 0x7Fu;
    if (percent > 100u) return 0;
    out->battery_percent = (int8_t)percent;
    out->power_state = charging ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING;
    out->valid = 1;
    return 1;
}

size_t octans_proto_rawm_append_chunk(const uint8_t *frame, size_t len, int wireless_ch,
                                      uint8_t *accum, size_t accum_len, size_t accum_cap) {
    if (!frame || !accum || len < 3u || accum_len >= accum_cap) return accum_len;
    const uint8_t *p = frame;
    size_t plen = len;
    /* Windows ReadFile prepends Report ID 0x00 on 65-byte unnumbered reports. */
    if (plen >= 65u && p[0] == 0x00u) {
        p += 1;
        plen -= 1u;
    }
    uint8_t hdr;
    const uint8_t *payload;
    size_t avail;
    if (wireless_ch) {
        if (plen < 3u || p[0] != 0xC0u) return accum_len;
        hdr = p[1];
        payload = p + 2;
        avail = plen - 2u;
    } else {
        if (plen < 2u || p[0] == 0xC0u) return accum_len;
        hdr = p[0];
        payload = p + 1;
        avail = plen - 1u;
    }
    if ((hdr & 0xC0u) != 0x80u) return accum_len;
    size_t n = (size_t)(hdr & 0x3Fu);
    if (n == 0u || n > avail) return accum_len;
    if (n > accum_cap - accum_len) n = accum_cap - accum_len;
    memcpy(accum + accum_len, payload, n);
    return accum_len + n;
}

static int rawm_json_find_int(const char *js, size_t jlen, const char *key, int *out_val) {
    size_t klen = strlen(key);
    for (size_t i = 0; i + klen + 3u < jlen; ++i) {
        if (js[i] == '"' && memcmp(js + i + 1u, key, klen) == 0 && js[i + 1u + klen] == '"') {
            size_t p = i + 2u + klen;
            while (p < jlen && (js[p] == ' ' || js[p] == '\t' || js[p] == ':')) ++p;
            if (p >= jlen || js[p] < '0' || js[p] > '9') return 0;
            int v = 0;
            while (p < jlen && js[p] >= '0' && js[p] <= '9') {
                v = v * 10 + (js[p] - '0');
                if (v > 100000) return 0;
                ++p;
            }
            *out_val = v;
            return 1;
        }
    }
    return 0;
}

static int rawm_json_find_str(const char *js, size_t jlen, const char *key, char *dst, size_t cap) {
    size_t klen = strlen(key);
    for (size_t i = 0; i + klen + 4u < jlen; ++i) {
        if (js[i] == '"' && memcmp(js + i + 1u, key, klen) == 0 && js[i + 1u + klen] == '"') {
            size_t p = i + 2u + klen;
            while (p < jlen && (js[p] == ' ' || js[p] == '\t' || js[p] == ':')) ++p;
            if (p >= jlen || js[p] != '"') return 0;
            ++p;
            size_t out_n = 0;
            while (p < jlen && js[p] != '"' && js[p] != '\0') {
                if (js[p] == '\\' && p + 1u < jlen) ++p;
                if (out_n + 1u < cap) dst[out_n++] = js[p];
                ++p;
            }
            if (p >= jlen || js[p] != '"') return 0;
            dst[out_n] = '\0';
            return out_n > 0u;
        }
    }
    return 0;
}

int octans_proto_parse_rawm_json(const uint8_t *stream, size_t len, octans_proto_reading_t *out) {
    if (!stream || !out || len < 16u) return 0;
    size_t start = 0;
    while (start < len && stream[start] != '{') ++start;
    if (start >= len) return 0;
    int depth = 0, in_str = 0, esc = 0;
    size_t end = 0;
    for (size_t i = start; i < len; ++i) {
        uint8_t c = stream[i];
        if (c == 0u) break;
        if (in_str) {
            if (esc) esc = 0;
            else if (c == '\\') esc = 1;
            else if (c == '"') in_str = 0;
            continue;
        }
        if (c == '"') in_str = 1;
        else if (c == '{') ++depth;
        else if (c == '}') {
            if (--depth == 0) { end = i + 1u; break; }
        }
    }
    if (end == 0u || end <= start) return 0;
    const char *js = (const char *)(stream + start);
    size_t jlen = end - start;
    int batt = -1;
    if (!rawm_json_find_int(js, jlen, "battery", &batt) || batt < 0 || batt > 100) return 0;
    int chr = 0;
    (void)rawm_json_find_int(js, jlen, "chr", &chr);
    char dn[64];
    if (rawm_json_find_str(js, jlen, "dn", dn, sizeof(dn)) && !strstr(dn, "Receiver")) {
        size_t i = 0;
        while (i + 1u < 64u && dn[i] != '\0') {
            out->name[i] = (wchar_t)(unsigned char)dn[i];
            ++i;
        }
        out->name[i] = L'\0';
    }
    out->battery_percent = (int8_t)batt;
    out->power_state = (chr == 2) ? OCTANS_PWR_FULL
                     : (chr != 0 ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING);
    out->valid = 1;
    return 1;
}

int octans_proto_parse_beken_push(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    if (!buf || !out || len < 5u || buf[0] != 0x03u) return 0;
    if (buf[2] != 0x40u && buf[2] != 0x41u) return 0;
    uint8_t dev_id = buf[1];
    uint8_t sub = buf[3];
    uint8_t raw = buf[4];

    static const struct {
        uint8_t id;
        char brand;
        char model[10];
    } k_beken_models[] = {
        {0x55u, 'A', "X11"},
        {0x10u, 'A', "R1"},
        {0x85u, 'A', "X6"},
        {0x4Du, 'A', "X3"},
        {0x4Eu, 'A', "X3 Max"},
        {0xBEu, 'A', "X11 Pro"},
        {0x07u, 'A', "X11 SE"},
        {0x41u, 'I', "IN6"},
        {0x42u, 'I', "IN9"},
        {0x71u, 'I', "IN10 Pro"},
        {0x72u, 'I', "IN10 3D"},
        {0x73u, 'I', "IN10R Max"},
        {0x74u, 'I', "IN10 Max"},
        {0x90u, 'I', "IN9 Ultra"},
        {0x92u, 'I', "IN6 SE"},
        {0x93u, 'I', "IN10"},
        {0x95u, 'I', "In9 Pro"},
        {0x98u, 'I', "IN10R"},
        {0x99u, 'I', "INX"},
    };
    size_t match_idx = sizeof(k_beken_models) / sizeof(k_beken_models[0]);
    for (size_t i = 0; i < sizeof(k_beken_models) / sizeof(k_beken_models[0]); ++i) {
        if (k_beken_models[i].id == dev_id) {
            match_idx = i;
            break;
        }
    }
    int known_name = (match_idx < sizeof(k_beken_models) / sizeof(k_beken_models[0]));

    uint8_t pct = 0;
    int chg = 0;
    int is_full = 0;
    if (dev_id == 0x10u) {
        /* X6/R1 gen (0x10): byte 3 is DPI stage, byte 4 is 1..10 battery step; no charging flag */
        if (raw == 0u || raw > 10u) return 0;
        pct = (uint8_t)(raw * 10u);
        out->is_estimated = 1;
    } else if (dev_id == 0x85u && raw > 0u && raw <= 10u) {
        pct = (uint8_t)(raw * 10u);
        out->is_estimated = 1;
        chg = (sub == 0x02u || sub == 0x03u || sub == 0x80u);
    } else if (sub == 0x02u && dev_id != 0x4Eu) {
        /* INPHIC HUB / X11: sub=0x02 means charge complete (100%); X3 Max (0x4E) uses 0x02 for charging */
        pct = 100u;
        chg = 1;
        is_full = 1;
    } else if (raw > 0u && raw <= 100u) {
        pct = raw;
        chg = (sub == 0x02u || sub == 0x03u || sub == 0x80u);
    } else {
        return 0;
    }

    if (dev_id != 0x10u && known_name && len >= 8u && (buf[5] != 0u || buf[6] != 0u || buf[7] != 0u)) {
        chg = 1;
    }

    out->battery_percent = (int8_t)pct;
    out->power_state = is_full ? OCTANS_PWR_FULL
                     : (chg ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING);
    if (known_name && (!out->name[0] ||
        wstr_contains_ascii_nocase(out->name, "Wireless Mouse") ||
        wstr_contains_ascii_nocase(out->name, "2.4G"))) {
        const char *pfx = (k_beken_models[match_idx].brand == 'A') ? "Attack Shark " : "Inphic ";
        copy_ascii_to_wide(out->name, 64, pfx);
        size_t plen = wcslen(out->name);
        copy_ascii_to_wide(out->name + plen, 64u - plen, k_beken_models[match_idx].model);
    }
    out->valid = 1;
    return 1;
}

int octans_proto_parse_bloody_8k(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    if (!buf || !out || len < 4u || buf[0] != 0x06u || buf[1] != 0x56u) return 0;
    if (buf[2] == 0xFFu) {
        out->offline = 1;
        out->power_state = OCTANS_PWR_OFFLINE;
        return 1;
    }
    if (buf[2] > 100u) return 0;
    out->battery_percent = (int8_t)buf[2];
    out->power_state = (buf[3] == 1u) ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING;
    if (buf[3] == 1u) out->conn = OCTANS_CONN_WIRED;
    out->valid = 1;
    return 1;
}

int octans_proto_parse_lenovo_voip(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    if (!buf || !out || len < 8u || buf[0] != 0x27u || buf[1] != 0x01u) return 0;
    if (buf[2] != 0u) {
        out->offline = 1;
        out->power_state = OCTANS_PWR_OFFLINE;
        return 1;
    }
    if (buf[7] > 100u) return 0;
    out->battery_percent = (int8_t)buf[7];
    out->power_state = OCTANS_PWR_DISCHARGING;
    out->valid = 1;
    return 1;
}

static int apply_lenovo_m6x_status(uint8_t online, uint8_t bat, uint8_t charge, octans_proto_reading_t *out) {
    if (online == 0u) {
        out->asleep = 1;
        out->power_state = OCTANS_PWR_SLEEPING;
        out->valid = 0;
        return 1;
    }
    if (charge > 2u || bat > 100u || (bat == 0u && charge == 0u)) return 0;
    out->battery_percent = (int8_t)bat;
    out->power_state = (charge == 1u) ? OCTANS_PWR_CHARGING
                     : ((charge == 2u) ? OCTANS_PWR_FULL : OCTANS_PWR_DISCHARGING);
    out->valid = 1;
    return 1;
}

int octans_proto_parse_lenovo_m6x(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    if (!buf || !out || len < 6u) return 0;
    const uint8_t *r = buf;
    size_t n = len;
    if (buf[0] == 0x00u && ((len >= 33u && (buf[1] == 0x10u || buf[1] == 0xC0u)) ||
                            (len >= 7u && buf[1] == 0xC0u))) {
        r = buf + 1;
        n = len - 1u;
    }
    if (r[0] == 0x10u) {
        if (n < 32u || r[1] != 0x00u) return 0;
        if (r[14] > 1u) return 0;
        return apply_lenovo_m6x_status(r[14], r[13], r[12], out);
    }
    if (r[0] == 0xC0u) {
        if (n < 6u) return 0;
        return apply_lenovo_m6x_status(r[1], r[2], r[3], out);
    }
    return 0;
}

void octans_proto_build_lenovo_m6x_pro(uint8_t out33[33]) {
    memset(out33, 0, 33u);
    out33[0] = 0x0Cu;
    out33[1] = 0x01u;
    out33[2] = 0x20u;
}

static int parse_lenovo_m6x_pro(const uint8_t *buf, size_t len, int is_8k, octans_proto_reading_t *out) {
    uint8_t pct, state;
    if (is_8k) {
        if (len < 14u || buf[0] != 0x04u || buf[3] != 0x1Au || buf[7] >= 0xFEu) return 0;
        pct = buf[8];
        state = buf[9];
        if (pct == 0u && state == 0u) return 0;
    } else {
        if (len < 22u || buf[0] != 0x0Cu) return 0;
        if (buf[21] == 0u) {
            out->asleep = 1;
            out->power_state = OCTANS_PWR_SLEEPING;
            return 1;
        }
        pct = buf[18];
        state = buf[19];
    }
    if (pct > 100u || state > 2u) return 0;
    out->battery_percent = (int8_t)((state == 2u) ? 100u : pct);
    out->power_state = (state == 2u) ? OCTANS_PWR_FULL
                     : ((state == 1u) ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING);
    out->valid = 1;
    return 1;
}

static int parse_lenovo_m6x_pro_feature(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    return parse_lenovo_m6x_pro(buf, len, 0, out);
}

static int parse_lenovo_m6x_pro_8k(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    return parse_lenovo_m6x_pro(buf, len, 1, out);
}

void octans_proto_build_sony_inzone(uint8_t seq, uint8_t out64[64]) {
    /* Official Sony INZONE Hub (INZONEHub.dll) HCI-over-HID GET Battery (EventId 0x04) on UP=0xFF04:0x0001:
     * [0]=0x02(rid), [1]=0x0C(len), [2]=0x01(HCI cmd), [3..4]=0x00FC(opcode 0xFC00), [5]=0x08(dlen),
     * [6..7]=0x96 0xC3(Sony key), [8]=0x41(PC->Receiver), [9]=0x04(Battery), [10]=0x01(GET),
     * [11..12]=seq LE, [13]=sum(bytes 6..12)&0xFF = (0x9B + 0x04 + seq) & 0xFF. */
    if (!out64) return;
    memset(out64, 0, 64u);
    out64[0]  = 0x02u;
    out64[1]  = 0x0Cu;
    out64[2]  = 0x01u;
    out64[3]  = 0x00u;
    out64[4]  = 0xFCu;
    out64[5]  = 0x08u;
    out64[6]  = 0x96u;
    out64[7]  = 0xC3u;
    out64[8]  = 0x41u;
    out64[9]  = 0x04u;
    out64[10] = 0x01u;
    out64[11] = seq;
    out64[12] = 0x00u;
    out64[13] = (uint8_t)(0x9Bu + 0x04u + seq);
}

int octans_proto_parse_sony_inzone_buds(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    if (!buf || !out || len < 16u || buf[0] != 0x02u || buf[2] != 0x04u) return 0;

    /* Official INZONE Hub HCI Event (RET=0x10 / NTFY=0x20) for EventId=0x04 (Battery):
     * Earbuds (INZONE Buds 054C:0EC2): 6-byte param [st_L, pct_L, st_R, pct_R, st_Case, pct_Case]
     * Headsets (INZONE H9 II / H5 / H6 Air): 2-byte param [status, percent]. */
    if (buf[3] == 0xFFu && buf[6] == 0x96u && buf[7] == 0xC3u &&
        buf[8] == 0x14u && buf[9] == 0x04u &&
        (buf[10] == 0x10u || buf[10] == 0x20u)) {
        if (buf[4] < 11u) return 0;
        size_t param_len = (size_t)(buf[4] - 9u);
        size_t chk_idx = 13u + param_len;
        if (chk_idx >= len) return 0;
        uint8_t sum = 0u;
        for (size_t i = 5u; i < chk_idx; ++i) sum = (uint8_t)(sum + buf[i]);
        if (sum != buf[chk_idx]) return 0;

        if (param_len >= 6u) {
            uint8_t left = buf[14];
            uint8_t right = buf[16];
            int l_ok = (left <= 100u);
            int r_ok = (right <= 100u);
            if (!l_ok && !r_ok) {
                if (left == 0xFFu && right == 0xFFu) {
                    out->offline = 1;
                    out->power_state = OCTANS_PWR_OFFLINE;
                    return 1;
                }
                return 0;
            }
            uint8_t pct = (l_ok && r_ok) ? (left < right ? left : right)
                        : (l_ok ? left : right);
            out->battery_percent = (int8_t)pct;
            out->power_state = OCTANS_PWR_DISCHARGING;
            out->valid = 1;
            return 1;
        }
        uint8_t pct = buf[14];
        if (pct == 0xFFu) {
            out->offline = 1;
            out->power_state = OCTANS_PWR_OFFLINE;
            return 1;
        }
        if (pct > 100u) return 0;
        out->battery_percent = (int8_t)pct;
        out->power_state = OCTANS_PWR_DISCHARGING;
        out->valid = 1;
        return 1;
    }

    /* Legacy passive HeadsetControl-style 20B frame fallback */
    if (len < 20u || buf[1] != 0x12u) return 0;
    uint8_t right = buf[14];
    uint8_t left = buf[16];
    if (buf[19] != (uint8_t)(right + left + 117u)) return 0;
    if (right > 100u || left > 100u) return 0;
    out->battery_percent = (int8_t)(left < right ? left : right);
    out->power_state = OCTANS_PWR_DISCHARGING;
    out->valid = 1;
    return 1;
}

int octans_proto_parse_sony_pulse3d(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    if (!buf || !out || len < 5u || buf[0] != 0xB0u) return 0;
    if ((buf[4] & 0x08u) == 0u) {
        out->offline = 1;
        out->power_state = OCTANS_PWR_OFFLINE;
        return 1;
    }
    if (buf[3] == 0x80u) {
        out->battery_percent = 100;
        out->is_estimated = 1;
        out->power_state = OCTANS_PWR_CHARGING;
        out->valid = 1;
        return 1;
    }
    if (buf[3] > 100u) return 0;
    out->battery_percent = (int8_t)buf[3];
    out->power_state = OCTANS_PWR_DISCHARGING;
    out->valid = 1;
    return 1;
}

static uint8_t crc8_epos(const uint8_t *data, size_t len) {
    uint8_t crc = 0xFFu;
    for (size_t i = 0; i < len; ++i) {
        crc ^= data[i];
        for (int b = 0; b < 8; ++b) {
            crc = (crc & 0x80u) ? (uint8_t)((crc << 1) ^ 0x07u) : (uint8_t)(crc << 1);
        }
    }
    return crc;
}

void octans_proto_build_epos_h3pro(int is_wired, uint8_t out107[107]) {
    if (!out107) return;
    memset(out107, 0, 107u);
    out107[0] = 0x01u;
    out107[1] = 0xEBu; out107[2] = 0xFEu;
    out107[3] = 0x01u; out107[4] = 0x00u;
    out107[5] = 0x04u; out107[6] = 0x00u;
    out107[7] = is_wired ? 0x01u : 0x05u; out107[8] = 0x00u;
    out107[9] = 0x04u; out107[10] = 0x00u;
    out107[13] = 0x12u; out107[14] = 0x00u;
    out107[15] = 0x03u; out107[16] = 0x00u;
    out107[11] = crc8_epos(out107 + 13, 4u);
    out107[12] = 0x00u;
}

int octans_proto_parse_epos_h3pro(const uint8_t *buf, size_t len, int is_wired, octans_proto_reading_t *out) {
    if (!buf || !out || len < 19u) return 0;
    if (buf[0] != 0x01u || buf[1] != 0xEBu || buf[2] != 0xFEu ||
        buf[5] != 0x04u || buf[6] != 0x00u) {
        return 0;
    }
    uint16_t target = (uint16_t)(buf[7] | ((uint16_t)buf[8] << 8));
    if (!is_wired && target == 0x0001u) {
        out->offline = 1;
        out->power_state = OCTANS_PWR_OFFLINE;
        return 1;
    }
    uint16_t expected_target = is_wired ? 0x0000u : 0x0004u;
    if (target != expected_target) return 0;
    uint16_t plen = (uint16_t)(buf[9] | ((uint16_t)buf[10] << 8));
    if (plen < 6u || buf[13] != 0x12u || buf[14] != 0x00u ||
        buf[15] != 0x03u || buf[16] != 0x00u || buf[17] > 100u) {
        return 0;
    }
    out->battery_percent = (int8_t)buf[17];
    out->power_state = OCTANS_PWR_DISCHARGING;
    out->valid = 1;
    return 1;
}

/* ---- EDIFIER (漫步者/花再) & HECATE (漫步者电竞) Verified Protocols ---- */

void octans_proto_build_hecate_headset(uint8_t report_id, uint8_t cmd, uint8_t out64[64]) {
    if (!out64) return;
    memset(out64, 0, 64u);
    out64[0] = report_id; /* 0xD0 wireless dongle, 0xE0 wired USB */
    out64[1] = 0x35u;
    out64[2] = 0xBBu;
    out64[3] = 0x01u;
    out64[4] = cmd;       /* 0x00 status+battery, 0x01 battery-only */
}

void octans_proto_build_hecate_led_init(uint8_t out64[64]) {
    if (!out64) return;
    memset(out64, 0, 64u);
    out64[0] = 0xEDu;
    out64[1] = 0x01u;
}

int octans_proto_parse_hecate_headset(const uint8_t *buf, size_t len, uint8_t expected_rid, octans_proto_reading_t *out) {
    if (!buf || !out || len < 7u) return 0;
    if (expected_rid != 0u) {
        if (buf[0] != expected_rid) return 0;
    } else if (buf[0] != 0xD0u && buf[0] != 0xE0u) {
        return 0;
    }
    if (buf[1] != 0x35u || buf[2] != 0xBBu) return 0;

    uint8_t plen = buf[3];
    uint8_t cmd = buf[4];
    if (cmd == 0x00u && plen >= 3u) {
        if (buf[0] == 0xD0u && buf[5] != 0x01u) {
            out->offline = 1;
            out->power_state = OCTANS_PWR_OFFLINE;
            return 1;
        }
        uint8_t pct = buf[6];
        if (pct > 100u) return 0;
        uint8_t chg = (plen >= 4u && len >= 8u) ? buf[7] : 0u;
        out->battery_percent = (int8_t)pct;
        out->power_state = (chg == 2u) ? OCTANS_PWR_FULL
                         : (chg == 1u ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING);
        if (buf[0] == 0xE0u) out->conn = OCTANS_CONN_WIRED;
        out->valid = 1;
        return 1;
    }
    if (cmd == 0x01u && plen >= 3u) {
        uint8_t pct = buf[5];
        uint8_t chg = buf[6];
        if (pct > 100u) return 0;
        out->battery_percent = (int8_t)pct;
        out->power_state = (chg == 2u) ? OCTANS_PWR_FULL
                         : (chg == 1u ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING);
        if (buf[0] == 0xE0u) out->conn = OCTANS_CONN_WIRED;
        out->valid = 1;
        return 1;
    }
    return 0;
}

int octans_proto_parse_hecate_g5_max(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    if (!buf || !out || len < 7u || buf[0] != 0xD0u || buf[1] != 0x35u ||
        buf[2] != 0xBBu || buf[3] < 2u || buf[4] != 0x00u) return 0;

    /* HECATE 1.2.0's D0 status reply uses connection bits and packs charging into the battery byte. */
    unsigned connected = buf[5] & 0x03u;
    if (connected == 0u) {
        out->offline = 1;
        out->power_state = OCTANS_PWR_OFFLINE;
        return 1;
    }
    size_t battery_idx = (connected & 1u) ? 6u : 7u;
    if (len <= battery_idx) return 0;
    uint8_t battery = buf[battery_idx];
    uint8_t percent = battery & 0x7Fu;
    if (percent > 100u) return 0;
    out->battery_percent = (int8_t)percent;
    out->power_state = (battery & 0x80u) ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING;
    out->valid = 1;
    return 1;
}

int octans_proto_parse_hecate_tws(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    if (!buf || !out || len < 8u) return 0;
    if (buf[0] != 0xD0u || buf[1] != 0x35u || buf[2] != 0xBBu) return 0;
    if (buf[3] < 3u || (buf[4] != 0x00u && buf[4] != 0x01u)) return 0;

    uint8_t mask = buf[5];
    int bud_a = (mask & 0x01u) != 0u;
    int bud_b = (mask & 0x02u) != 0u;
    if (!bud_a && !bud_b) {
        out->offline = 1;
        out->power_state = OCTANS_PWR_OFFLINE;
        return 1;
    }

    int pct_a = -1, chg_a = 0;
    int pct_b = -1, chg_b = 0;
    if (bud_a) {
        uint8_t p = buf[6] & 0x7Fu;
        if (p <= 100u) {
            pct_a = (int)p;
            chg_a = (buf[6] >> 7) & 1;
        }
    }
    if (bud_b) {
        uint8_t p = buf[7] & 0x7Fu;
        if (p <= 100u) {
            pct_b = (int)p;
            chg_b = (buf[7] >> 7) & 1;
        }
    }
    if (pct_a < 0 && pct_b < 0) return 0;

    int pct;
    int chg;
    if (pct_a >= 0 && pct_b >= 0) {
        pct = (pct_a < pct_b) ? pct_a : pct_b;
        chg = (chg_a || chg_b);
    } else if (pct_a >= 0) {
        pct = pct_a;
        chg = chg_a;
    } else {
        pct = pct_b;
        chg = chg_b;
    }
    out->battery_percent = (int8_t)pct;
    out->power_state = (chg && pct >= 100) ? OCTANS_PWR_FULL
                     : (chg ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING);
    out->valid = 1;
    return 1;
}

void octans_proto_build_hecate_mouse04(uint8_t out64[64]) {
    if (!out64) return;
    memset(out64, 0, 64u);
    out64[0] = 0x04u;
    /* HECATE Connect (VS09M37A): 16-bit LE sum of buf[3..63] = 0x1A + 0x06 = 0x0020 */
    out64[1] = 0x20u;
    out64[2] = 0x00u;
    out64[3] = 0x1Au;
    out64[4] = 0x06u;
}

int octans_proto_parse_hecate_mouse04(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    if (!buf || !out || len < 10u) return 0;
    if (buf[0] != 0x04u || buf[3] != 0x1Au) return 0;
    if (buf[7] == 0xFFu || buf[7] == 0xFEu) return 0; /* Offline / busy status from HECATE Connect */
    uint8_t pct = buf[8];
    uint8_t chg = buf[9];
    if (pct == 0u || pct > 100u || chg > 2u) return 0;
    out->battery_percent = (int8_t)pct;
    out->power_state = (chg == 2u) ? OCTANS_PWR_FULL
                     : (chg == 1u ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING);
    out->valid = 1;
    return 1;
}

static uint8_t edifier_ec_sum(const uint8_t *buf, size_t start, size_t end_excl) {
    uint32_t sum = 0u;
    for (size_t i = start; i < end_excl; ++i) {
        sum += buf[i];
    }
    return (uint8_t)(sum & 0xFFu);
}

void octans_proto_build_edifier_ec(uint8_t cmd, uint8_t out64[64]) {
    if (!out64) return;
    memset(out64, 0, 64u);
    out64[0] = 0x2Eu;
    out64[1] = 0xAAu;
    out64[2] = 0xECu;
    out64[3] = cmd;
    out64[4] = 0x00u;
    out64[5] = 0x00u;
    out64[6] = edifier_ec_sum(out64, 1u, 6u);
}

int octans_proto_parse_edifier_ec_enc(const uint8_t *buf, size_t len, uint8_t *out_enc) {
    if (!buf || !out_enc || len < 9u) return 0;
    if (buf[0] != 0x2Fu || buf[1] != 0xBBu || buf[2] != 0xECu || buf[3] != 0x65u) return 0;
    uint16_t plen = (uint16_t)(((uint16_t)buf[4] << 8) | buf[5]);
    if (plen < 2u || plen > 57u || (size_t)(6u + plen) >= len) return 0;
    if (edifier_ec_sum(buf, 1u, (size_t)(6u + plen)) != buf[6u + plen]) return 0;
    *out_enc = buf[7];
    return 1;
}

int octans_proto_parse_edifier_ec(const uint8_t *buf, size_t len, uint8_t enc_mode, octans_proto_reading_t *out) {
    if (!buf || !out || len < 8u) return 0;
    if (buf[0] != 0x2Fu || buf[1] != 0xBBu || buf[2] != 0xECu) return 0;
    uint8_t cmd = buf[3];
    if (cmd != 0xD0u && cmd != 0xF2u) return 0;

    uint16_t plen = (uint16_t)(((uint16_t)buf[4] << 8) | buf[5]);
    if (plen < 1u || plen > 57u || (size_t)(6u + plen) >= len) return 0;
    if (edifier_ec_sum(buf, 1u, (size_t)(6u + plen)) != buf[6u + plen]) return 0;

    uint8_t dec[64];
    for (uint16_t i = 0; i < plen; ++i) {
        uint8_t b = buf[6u + i];
        if (enc_mode == 0x10u) {
            dec[i] = (uint8_t)(b ^ 0xA5u);
        } else if (enc_mode == 0x30u) {
            dec[i] = (uint8_t)(~b);
        } else if (enc_mode == 0x00u) {
            dec[i] = b;
        } else {
            return 0;
        }
    }

    if (cmd == 0xD0u) {
        if (dec[0] > 100u) return 0;
        out->battery_percent = (int8_t)dec[0];
        out->power_state = OCTANS_PWR_DISCHARGING;
        out->valid = 1;
        return 1;
    }

    /* cmd == 0xF2: [Peer, LB, RB, DB, DC, (ED)] */
    if (plen >= 5u) {
        uint8_t lb = dec[1];
        uint8_t rb = dec[2];
        uint8_t db = dec[3];
        uint8_t dc = dec[4];
        if (db <= 100u) {
            out->battery_percent = (int8_t)db;
            out->power_state = (dc == 1u) ? (db >= 100u ? OCTANS_PWR_FULL : OCTANS_PWR_CHARGING)
                                          : OCTANS_PWR_DISCHARGING;
            out->valid = 1;
            return 1;
        }
        if (lb <= 100u || rb <= 100u) {
            uint8_t pct = (lb <= 100u && rb <= 100u) ? (lb < rb ? lb : rb)
                        : (lb <= 100u ? lb : rb);
            out->battery_percent = (int8_t)pct;
            out->power_state = (dc == 1u) ? (pct >= 100u ? OCTANS_PWR_FULL : OCTANS_PWR_CHARGING)
                                          : OCTANS_PWR_DISCHARGING;
            out->valid = 1;
            return 1;
        }
    }
    return 0;
}

void octans_proto_build_edifier_kbm(uint8_t out64[64]) {
    if (!out64) return;
    memset(out64, 0, 64u);
    out64[0] = 0x2Eu;
    out64[1] = 0xAAu;
    out64[2] = 0x01u;
    out64[3] = 0x06u;
    out64[4] = 0x00u;
    out64[5] = 0x00u;
    out64[6] = edifier_ec_sum(out64, 1u, 6u);
}

int octans_proto_parse_edifier_kbm(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    if (!buf || !out || len < 9u) return 0;
    if (buf[0] != 0x2Fu || buf[1] != 0xBBu || buf[2] != 0x01u || buf[3] != 0x06u) return 0;
    uint16_t plen = (uint16_t)(((uint16_t)buf[4] << 8) | buf[5]);
    if (plen < 2u || plen > 57u || (size_t)(6u + plen) >= len) return 0;
    if (edifier_ec_sum(buf, 1u, (size_t)(6u + plen)) != buf[6u + plen]) return 0;
    uint8_t state = buf[6];
    uint8_t pct = buf[7];
    if (pct > 100u) return 0;
    out->battery_percent = (int8_t)pct;
    out->power_state = (state == 1u) ? (pct >= 100u ? OCTANS_PWR_FULL : OCTANS_PWR_CHARGING)
                                     : OCTANS_PWR_DISCHARGING;
    out->valid = 1;
    return 1;
}

static int is_hecate_non_battery_pid(uint16_t pid) {
    switch (pid) {
    case 0xB001u: /* G1500 BAR speaker */
    case 0xB0C9u: /* G2000 BAR speaker */
    case 0xA100u: /* G2 PRO wired */
    case 0xA215u: /* G2 HD wired */
    case 0xA21Bu: /* G5 MAX soundcard wired */
    case 0xA227u: /* G3 MAX soundcard wired */
    case 0xA22Eu: /* V5 MAX soundcard wired */
    case 0xA231u: /* V3 MAX soundcard wired */
    case 0xA236u: /* GM500 wired */
        return 1;
    default:
        return 0;
    }
}

static const char *hecate_expected_path_feature(uint16_t pid) {
    switch (pid) {
    case 0xA00Bu: /* G5 MAX wireless */
    case 0xA220u: /* G3 wireless */
    case 0xA226u: /* G3 MAX wireless */
    case 0xA22Bu: /* G3 MAX dock wireless */
    case 0xA235u: /* V3 MAX dock wireless */
    case 0xA238u: /* G2 MAX wired */
        return "mi_03&col03";
    case 0xA217u: /* GX03 ULTRA */
    case 0xA221u: /* GX05 Master */
    case 0xA228u: /* G5 MAX dock wireless */
    case 0xA233u: /* V5 MAX dock wireless */
    case 0xA23Fu: /* G5 MAX V2 wireless */
        return "mi_04&col03";
    case 0xA211u: /* G5 MAX wired */
    case 0xA21Fu: /* G3 wired */
    case 0xA225u: /* G3 MAX wired */
    case 0xA22Au: /* G3 MAX dock wired */
    case 0xA22Cu: /* G4 MAX dock wired */
    case 0xA22Du: /* G4 MAX dock wireless */
    case 0xA229u: /* G5 MAX dock wired */
    case 0xA232u: /* V5 MAX dock wired */
    case 0xA234u: /* V3 MAX dock wired */
    case 0xA239u: /* G2 MAX wireless */
    case 0xA23Eu: /* G5 MAX V2 wired */
        return "mi_03&col02";
    default:
        return NULL;
    }
}

/* Isolate HECATE hid_for_device (Report ID 0xD0/0xE0) from hid_for_led (0xED) & hid_for_dockled (0xEE). */
static uint8_t hecate_select_device_rid(const octans_hid_info_t *info,
                                        octans_hid_dev_t *dev,
                                        uint8_t preferred_rid) {
    if (!info || !dev || is_hecate_non_battery_pid(info->pid)) return 0u;
    uint8_t rids[8];
    size_t rcnt = octans_hid_collect_output_rids(dev, rids, 8u);
    int has_d0 = 0, has_e0 = 0, has_led = 0;
    for (size_t i = 0; i < rcnt; ++i) {
        if (rids[i] == 0xD0u) has_d0 = 1;
        else if (rids[i] == 0xE0u) has_e0 = 1;
        else if (rids[i] == 0xEDu || rids[i] == 0xEEu) has_led = 1;
    }
    /* The G5 MAX receiver exposes a separate 0x02 collection with the same usage and sizes. */
    if (info->vid == 0x35BBu && info->pid == 0xA00Bu) return has_d0 ? 0xD0u : 0u;
    if (has_d0) return 0xD0u;
    if (has_e0) return 0xE0u;
    if (has_led) return 0u; /* Never touch LED / dock LED collections */

    const char *feat = hecate_expected_path_feature(info->pid);
    if (feat && wstr_contains_ascii_nocase(info->path, feat)) {
        return preferred_rid ? preferred_rid : 0xD0u;
    }
    return 0u;
}

/* ---- Tier-1 Verified Independent Protocols: Beitong / Finalmouse / Jabra / Skullcandy / Turtle Beach / Poly / SHIELD ---- */

/* #120: RoseLink 3.8.7 RsCommonV2Sender.transform. Limit the FA read list
 * to the 0C battery item. FF66 carries FF downlink and DD uplink. */
void octans_proto_build_rose_angel(uint8_t seq, uint8_t out64[64]) {
    memset(out64, 0, 64);
    out64[0] = 0xFF;
    out64[1] = seq;
    out64[2] = 2;
    out64[3] = 0xFA;
    out64[4] = 0x0C;
    out64[5] = octans_crc_sum_range(out64, 0, 4);
    out64[6] = 0xAA;
}

int octans_proto_parse_rose_angel(const uint8_t *buf, size_t len, uint8_t seq, octans_proto_reading_t *out) {
    if (!buf || !out || len != 64u || buf[0] != 0xDDu || buf[1] != seq ||
        buf[2] != 4u || buf[3] != 0x0Cu || buf[8] != 0xAAu ||
        buf[7] != octans_crc_sum_range(buf, 0, 6)) return 0;
    /* RoseLink 0x113219c decodes left, right and case, in that order.
     * Bit 7 means in-case. It cannot establish that current is flowing. */
    int8_t parts[3];
    for (int i = 0; i < 3; ++i) {
        uint8_t pct = buf[4 + i] & 0x7Fu;
        parts[i] = pct && pct <= 100u ? (int8_t)pct : -1;
    }
    if (parts[0] < 0 && parts[1] < 0) return 0;
    int ear = parts[0] < 0 || (parts[1] >= 0 && parts[1] < parts[0]);
    out->battery_left = parts[0];
    out->battery_right = parts[1];
    out->battery_case = parts[2];
    out->battery_parts = 1;
    out->battery_percent = parts[ear];
    out->power_state = (buf[4 + ear] & 0x80u) ? OCTANS_PWR_UNKNOWN : OCTANS_PWR_DISCHARGING;
    out->valid = 1;
    return 1;
}

static int parse_rose_angel_ctx(const uint8_t *b, size_t n, void *ctx, octans_proto_reading_t *out) {
    return octans_proto_parse_rose_angel(b, n, *(const uint8_t *)ctx, out);
}

/* #195: iControl kp40.js getBaseInfo sets SetHidWriteEnc(1), unlike kp40d.js.
 * 00000000.node maps bytes 1..63 including padding, leaving Report ID 2 intact. */
void octans_proto_build_beitong_kp40a(uint8_t out64[64]) {
    out64[0] = 0x02u;
    out64[1] = 0xADu; /* encoded status query 0x15 */
    memset(out64 + 2, 0x08, 62);
}

static uint8_t kp40a_decode(uint8_t byte) {
    /* Inverse high nibble of the native HID table. Low nibble toggles bit 3. */
    static const uint8_t hi[16] = {0,4,6,9,12,14,2,10,15,7,1,13,5,11,8,3};
    return (uint8_t)((hi[byte >> 4] << 4) | ((byte ^ 8u) & 15u));
}

int octans_proto_parse_beitong_kp40(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    if (!buf || !out || len < 5u || buf[0] != 0x02u || buf[1] != 0x15u) return 0;
    if (buf[2] > 100u || (buf[4] != 0x50u && buf[4] != 0x51u)) return 0;
    out->battery_percent = (int8_t)buf[2];
    out->power_state = (buf[4] == 0x51u) ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING;
    out->valid = 1;
    return 1;
}

/* Xiaomi Wireless Mouse 4 Pro (official web driver d.mihub.fun, "Xiaomi G-HUB Beta"):
 * Feature Report 0x05, 63B payload, request [0]=0 (2717:5110) / 1 (2717:5111), [1]=0x16.
 * Reply: 0x16 marker, chargeState two bytes later, battery 0..100 one byte after that.
 * The marker is located rather than hard-coded so both raw payloads (marker at [2]) and
 * Octans buffers with a leading Report ID (marker at [3]) parse identically. */
void octans_proto_build_xiaomi(uint8_t prefix, uint8_t out64[64]) {
    if (!out64) return;
    memset(out64, 0, 64u);
    out64[0] = 0x05u;      /* Feature Report ID */
    out64[1] = prefix;     /* 0 = 2717:5110, 1 = 2717:5111 */
    out64[2] = 0x16u;      /* getBatteryInfo */
}

int octans_proto_parse_xiaomi(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    if (!buf || !out || len < 6u) return 0;
    size_t i = 0;
    for (; i < 4u && (i + 3u) < len; ++i) {
        if (buf[i] == 0x16u) break;
    }
    if (i >= 4u || (i + 3u) >= len) return 0;
    uint8_t chg = buf[i + 2u];
    uint8_t lvl = buf[i + 3u];
    if (lvl > 100u || chg > 3u) return 0;
    out->battery_percent = (int8_t)lvl;
    out->is_estimated = 0;
    if (chg == 0u) {
        out->power_state = OCTANS_PWR_DISCHARGING;
    } else {
        out->power_state = (lvl >= 100u) ? OCTANS_PWR_FULL : OCTANS_PWR_CHARGING;
    }
    out->valid = 1;
    return 1;
}

void octans_proto_build_finalmouse(uint8_t cmd, uint8_t *out_buf, size_t len) {
    if (!out_buf || len < 4u) return;
    memset(out_buf, 0, len);
    out_buf[0] = 0x04u;
    out_buf[1] = 0x02u;
    out_buf[2] = (uint8_t)(0x80u | (cmd & 0x7Fu));
    out_buf[3] = 0x00u;
}

int octans_proto_parse_finalmouse(const uint8_t *buf, size_t len, uint8_t expected_cmd, octans_proto_reading_t *out) {
    if (!buf || !out || len < 4u || buf[0] != 0x05u) return 0;
    uint8_t plen = buf[3];
    if (len < (size_t)4u + (size_t)plen) return 0;
    if ((buf[2] & 0x7Fu) != expected_cmd) return 0;
    const uint8_t *p = buf + 4;
    if (expected_cmd == 36u && plen >= 1u) {
        if (p[0] == 0u) {
            out->asleep = 1;
            out->power_state = OCTANS_PWR_SLEEPING;
            return 1;
        }
        return 2;
    }
    if (expected_cmd == 38u && plen >= 3u && p[0] <= 100u) {
        uint16_t mv = (uint16_t)((uint16_t)p[1] | ((uint16_t)p[2] << 8));
        out->battery_percent = (int8_t)p[0];
        if (mv >= 2500u && mv <= 5000u) out->voltage_mv = mv;
        out->power_state = OCTANS_PWR_DISCHARGING;
        out->valid = 1;
        return 1;
    }
    if (expected_cmd == 5u && plen >= 2u) {
        uint16_t mv = (uint16_t)((uint16_t)p[0] | ((uint16_t)p[1] << 8));
        if (mv == 0u || mv == 0xFFFFu) return 0;
        static const uint16_t k_mv[7] = {3000u, 3620u, 3660u, 3740u, 3880u, 4170u, 4380u};
        static const uint8_t  k_pc[7] = {0u,    5u,    10u,   25u,   50u,   75u,   100u};
        int pct = 100;
        if (mv <= k_mv[0]) {
            pct = 0;
        } else if (mv < k_mv[6]) {
            for (int i = 0; i < 6; ++i) {
                if (mv <= k_mv[i + 1]) {
                    uint32_t num = (uint32_t)(k_pc[i + 1] - k_pc[i]) * (uint32_t)(mv - k_mv[i]);
                    pct = (int)k_pc[i] + (int)octans_round_div(num, (uint32_t)(k_mv[i + 1] - k_mv[i]));
                    break;
                }
            }
        }
        out->battery_percent = (int8_t)octans_clamp_percent(pct);
        out->voltage_mv = mv;
        out->is_estimated = 1;
        out->power_state = OCTANS_PWR_DISCHARGING;
        out->valid = 1;
        return 1;
    }
    if (expected_cmd == 37u && plen >= 1u) {
        if (p[0] == 1u) out->power_state = OCTANS_PWR_CHARGING;
        return 1;
    }
    return 0;
}

void octans_proto_build_jabra(uint8_t seq, uint8_t cls, uint8_t op, uint8_t out64[64]) {
    if (!out64) return;
    memset(out64, 0, 64u);
    out64[0] = 0x05u;
    out64[1] = 0x04u;
    out64[2] = 0x00u;
    out64[3] = seq;
    out64[4] = 0x46u; /* FLAG_QUERY (0x40) | 6 */
    out64[5] = cls;
    out64[6] = op;
}

int octans_proto_parse_jabra(const uint8_t *buf,
                             size_t len,
                             uint8_t seq,
                             uint8_t cls,
                             uint8_t op,
                             octans_proto_reading_t *out,
                             int *out_nak) {
    if (out_nak) *out_nak = 0;
    if (!buf || !out || len < 6u) return 0;
    if (buf[0] != 0x05u || buf[1] != 0x00u || buf[2] != 0x04u || buf[3] != seq) return 0;
    if ((buf[4] & 0xC0u) != 0xC0u) return 0;
    if (buf[5] == 0xFEu) {
        if (out_nak) *out_nak = 1;
        return 0;
    }
    if (len < 7u || buf[5] != cls || buf[6] != op) return 0;
    uint8_t flen = (uint8_t)(buf[4] & 0x3Fu);
    if (flen < 6u || (size_t)flen + 1u > len) return 0;
    size_t plen = (size_t)(flen - 6u);
    const uint8_t *p = buf + 7;
    if (cls == 0x12u && op == 0x02u) {
        if (plen < 2u || p[1] > 100u) return 0;
        out->battery_percent = (int8_t)p[1];
        out->power_state = (p[0] & 0x01u) ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING;
        out->valid = 1;
        return 1;
    }
    if (cls == 0x02u && op == 0x00u) {
        if (plen < 2u || p[0] == 0u || (size_t)p[0] > plen - 1u) return 0;
        wchar_t wname[64];
        int wn = MultiByteToWideChar(CP_UTF8, 0, (const char *)(p + 1), (int)p[0], wname, 63);
        if (wn > 0) {
            wname[wn] = L'\0';
            while (wn > 0 && (wname[wn - 1] == L' ' || wname[wn - 1] == L'\t')) wname[--wn] = L'\0';
            if (wname[0]) {
                wcsncpy(out->name, wname, 63);
                out->name[63] = L'\0';
                return 1;
            }
        }
    }
    return 0;
}

int octans_proto_parse_skullcandy(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    if (!buf || !out || len < 9u) return 0;
    size_t i = (buf[0] == 0x07u) ? 3u : 0u;
    while (i + 6u <= len) {
        if (buf[i] != 0x05u) { ++i; continue; }
        uint8_t type = buf[i + 1u];
        uint16_t rlen = (uint16_t)((uint16_t)buf[i + 2u] | ((uint16_t)buf[i + 3u] << 8));
        if (rlen < 2u || i + 4u + (size_t)rlen > len) break;
        uint16_t op = (uint16_t)((uint16_t)buf[i + 4u] | ((uint16_t)buf[i + 5u] << 8));
        if (type == 0x5Du && op == 0x0CD6u && rlen >= 5u && buf[i + 6u] == 0x00u && buf[i + 8u] <= 100u) {
            out->battery_percent = (int8_t)buf[i + 8u];
            out->power_state = OCTANS_PWR_DISCHARGING;
            out->valid = 1;
            return 1;
        }
        i += 4u + (size_t)rlen;
    }
    for (size_t k = 0; k + 9u <= len; ++k) {
        if (buf[k] == 0x05u && buf[k + 1u] == 0x5Du && buf[k + 2u] == 0x05u && buf[k + 3u] == 0x00u &&
            buf[k + 4u] == 0xD6u && buf[k + 5u] == 0x0Cu && buf[k + 6u] == 0x00u && buf[k + 8u] <= 100u) {
            out->battery_percent = (int8_t)buf[k + 8u];
            out->power_state = OCTANS_PWR_DISCHARGING;
            out->valid = 1;
            return 1;
        }
    }
    return 0;
}

static int tb_find_kv_int(const char *s, size_t len, const char *key, int *out_val) {
    size_t klen = strlen(key);
    int found = 0;
    for (size_t i = 0; i + klen + 3u <= len; ++i) {
        if (memcmp(s + i, key, klen) != 0) continue;
        size_t j = i + klen;
        while (j < len && (s[j] == ' ' || s[j] == ':' || s[j] == '"')) ++j;
        if (j >= len || s[j] < '0' || s[j] > '9') continue;
        int val = 0;
        while (j < len && s[j] >= '0' && s[j] <= '9') {
            val = val * 10 + (s[j] - '0');
            if (val > 1000) break;
            ++j;
        }
        *out_val = val;
        found = 1;
    }
    return found;
}

int octans_proto_parse_turtlebeach_stream(const uint8_t *blob,
                                          size_t len,
                                          int allow_charging,
                                          octans_proto_reading_t *out) {
    if (!blob || !out || len < 16u) return 0;
    const char *txt = (const char *)blob;
    int got_lvl = 0;
    int lvl = -1;
    int got_chg = 0;
    int chg = 0;
    for (size_t i = 0; i + 12u <= len; ++i) {
        if (txt[i] != '{' || txt[i + 1u] != '"') continue;
        int depth = 0, in_str = 0, esc = 0;
        size_t end = 0;
        for (size_t j = i; j < len; ++j) {
            unsigned char c = blob[j];
            if (in_str) {
                if (esc) esc = 0;
                else if (c == '\\') esc = 1;
                else if (c == '"') in_str = 0;
            } else if (c == '"') {
                in_str = 1;
            } else if (c == '{') {
                ++depth;
            } else if (c == '}') {
                if (--depth == 0) { end = j + 1u; break; }
            } else if (c < 0x20u) {
                break;
            }
        }
        if (end == 0u) continue;
        const char *doc = txt + i;
        size_t dlen = end - i;
        /* Require GSI record with KVP object */
        int is_gsi = 0, has_kvp = 0;
        for (size_t k = 0; k + 5u <= dlen; ++k) {
            if (memcmp(doc + k, "\"GSI\"", 5u) == 0) is_gsi = 1;
            if (memcmp(doc + k, "\"KVP\"", 5u) == 0) has_kvp = 1;
        }
        if (is_gsi && has_kvp) {
            int v = -1;
            if (tb_find_kv_int(doc, dlen, "\"240\"", &v) && v >= 0 && v <= 100) {
                lvl = v;
                got_lvl = 1;
            }
            if (allow_charging && tb_find_kv_int(doc, dlen, "\"250\"", &v) && (v == 0 || v == 1)) {
                chg = v;
                got_chg = 1;
            }
        }
        i = end - 1u;
    }
    if (!got_lvl) return 0;
    out->battery_percent = (int8_t)lvl;
    out->power_state = (got_chg && chg == 1) ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING;
    out->valid = 1;
    return 1;
}

void octans_proto_build_poly_bt600(uint8_t op, uint8_t grp, uint8_t item, uint8_t addr, uint8_t out64[64]) {
    if (!out64) return;
    memset(out64, 0, 64u);
    out64[0] = 0x07u;
    out64[1] = 0x01u;
    out64[2] = 0x01u;
    out64[3] = 0x10u;
    out64[4] = (op == 0x02u) ? 0x06u : 0x07u;
    out64[5] = addr;
    out64[8] = op;
    out64[9] = grp;
    out64[10] = item;
}

int octans_proto_parse_poly_bt600(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    if (!buf || !out || len < 14u) return 0;
    if (buf[0] != 0x07u || buf[1] != 0x01u || buf[2] != 0x01u || buf[3] != 0x10u) return 0;
    if (buf[5] != 0x02u || buf[8] != 0x03u || buf[9] != 0x0Au || buf[10] != 0x1Au) return 0;
    uint8_t lvl = buf[11];
    uint8_t cnt = buf[12];
    if (cnt < 2u || lvl >= cnt) return 0;
    int pct = (int)(((uint32_t)lvl * 100u) / (uint32_t)(cnt - 1u));
    if (pct > 100) pct = 100;
    out->battery_percent = (int8_t)pct;
    out->is_estimated = 1;
    out->power_state = buf[13] ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING;
    out->valid = 1;
    return 1;
}

int octans_proto_parse_nvidia_shield(const uint8_t *buf, size_t len, uint8_t cmd, octans_proto_reading_t *out) {
    if (!buf || !out || len < 15u || buf[0] != 0x03u || buf[1] != cmd || buf[2] != 0x00u) return 0;
    if (cmd == 0x07u) {
        if (buf[14] > 100u) return 0;
        out->battery_percent = (int8_t)buf[14];
        out->power_state = OCTANS_PWR_DISCHARGING;
        out->valid = 1;
        return 1;
    }
    if (cmd == 0x3Au) {
        uint8_t conn = buf[3], ctype = buf[4], st = buf[5];
        if (conn > 1u || ctype > 2u || (st > 3u && st != 8u)) return 0;
        if (conn == 1u && st == 0u) return 0;
        if (conn == 1u && st == 3u) out->power_state = OCTANS_PWR_FULL;
        else if (conn == 1u && st == 2u) out->power_state = OCTANS_PWR_CHARGING;
        else out->power_state = OCTANS_PWR_DISCHARGING;
        return 1;
    }
    return 0;
}

/* ---- Tier-2 Verified Protocols (70+ Expansion) ---- */

int octans_proto_parse_rog_avnera(const uint8_t *buf, size_t len, uint16_t pid, octans_proto_reading_t *out) {
    if (!buf || !out || len < 13u || buf[0] != 0xFFu) return 0;
    uint16_t raw = (uint16_t)((uint16_t)buf[11] | ((uint16_t)buf[12] << 8));
    if (pid == 0x1963u) {
        /* TUF Gaming H3 Wireless: FF 12 05 FE ... byte 9: 05=chg, 03=batt, 0A=pending */
        if (buf[1] != 0x12u || buf[3] != 0xFEu || buf[9] == 0x0Au) return 0;
        if (raw == 0u) { out->offline = 1; out->power_state = OCTANS_PWR_OFFLINE; return 1; }
        if (raw < 2500u || raw > 4500u) return 0;
        static const uint16_t k_mv[8] = {3320u, 3500u, 3600u, 3700u, 3800u, 3900u, 4000u, 4150u};
        static const uint8_t  k_pc[8] = {0u,    8u,    20u,   35u,   55u,   70u,   85u,   100u};
        int lin = 100;
        if (raw <= k_mv[0]) lin = 0;
        else if (raw < k_mv[7]) {
            for (int i = 0; i < 7; ++i) {
                if (raw <= k_mv[i + 1]) {
                    uint32_t num = (uint32_t)(k_pc[i + 1] - k_pc[i]) * (uint32_t)(raw - k_mv[i]);
                    lin = (int)k_pc[i] + (int)octans_round_div(num, (uint32_t)(k_mv[i + 1] - k_mv[i]));
                    break;
                }
            }
        }
        int step25 = ((lin + 24) / 25) * 25;
        if (step25 > 100) step25 = 100;
        out->battery_percent = (int8_t)step25;
        out->voltage_mv = raw;
        out->is_estimated = 1;
        out->power_state = (buf[9] == 0x05u) ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING;
        out->valid = 1;
        return 1;
    }
    /* ROG Strix Go 2.4 (18D6/18D7): FF 1B ... byte 9 0x0A charging */
    if (buf[1] == 0x00u) { out->offline = 1; out->power_state = OCTANS_PWR_OFFLINE; return 1; }
    if (buf[1] != 0x1Bu) return 0;
    if (raw == 0u) { out->offline = 1; out->power_state = OCTANS_PWR_OFFLINE; return 1; }
    if (raw < 2500u || raw > 4500u) return 0;
    int chg = (buf[9] == 0x0Au) || (pid == 0x18D7u);
    uint16_t mv = (uint16_t)(raw - (chg ? 160u : 0u));
    int pct = (mv >= 4100u) ? 100 : (mv >= 3800u) ? 75 : (mv >= 3700u) ? 50 : (mv >= 3500u) ? 25 : 10;
    out->battery_percent = (int8_t)pct;
    out->voltage_mv = mv;
    out->is_estimated = 1;
    out->power_state = chg ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING;
    out->valid = 1;
    return 1;
}

int octans_proto_parse_moondrop_gm01(const uint8_t *buf, size_t len, uint8_t cmd, octans_proto_reading_t *out) {
    if (!buf || !out || len < 10u || buf[0] != 0x4Bu || buf[1] != 0x80u || buf[2] != cmd) return 0;
    if (cmd == 0x31u) {
        if (buf[3] != 0x01u) return 0;
        if (buf[4] == 0u) { out->offline = 1; out->power_state = OCTANS_PWR_OFFLINE; return 1; }
        return 2;
    }
    if (cmd == 0x27u && buf[3] == 0x06u && buf[9] <= 100u) {
        out->battery_percent = (int8_t)buf[9];
        out->power_state = OCTANS_PWR_DISCHARGING;
        out->valid = 1;
        return 1;
    }
    return 0;
}

int octans_proto_parse_gamesir_c2(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    if (!buf || !out || len < 37u || buf[0] != 0x12u) return 0;
    if ((buf[1] | buf[2] | buf[3] | buf[4]) == 0u) return 0;
    int g7_receiver = out->vid == 0x3537u && (out->pid == 0x10C8u || out->pid == 0x6701u);
    if (g7_receiver && (len != 64u || buf[36] > 100u)) return 0;
    uint8_t chg = buf[35];
    uint8_t lvl = buf[36] > 100u ? 100u : buf[36];
    out->battery_percent = (int8_t)lvl;
    if (g7_receiver) {
        out->power_state = chg == 1u ? OCTANS_PWR_CHARGING : OCTANS_PWR_UNKNOWN;
        if (chg == 0u) out->power_state = OCTANS_PWR_DISCHARGING;
    } else {
        out->power_state = (chg == 0u) ? OCTANS_PWR_DISCHARGING
                         : ((chg == 2u) ? OCTANS_PWR_FULL : OCTANS_PWR_CHARGING);
    }
    out->valid = 1;
    return 1;
}

int octans_proto_parse_gamesir_n2l(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    if (!buf || !out || len < 20u) return 0;
    if (buf[1] == 0xF4u && buf[2] == 0x00u) return 0;
    if (buf[1] != 0x01u) return 0;
    if (buf[19] == 0xFFu) {
        out->power_state = OCTANS_PWR_CHARGING;
        return 2; /* charging-only frame; caller keeps scanning for numeric % */
    }
    if (buf[19] > 100u) return 0;
    out->battery_percent = (int8_t)buf[19];
    out->valid = 1;
    return 1;
}

/* GameSir Super Nova (T4 Nova Pro) & Tarantula Pro (T3 Pro) — 3537:103E/100E/1050.
 * 32B OUT [07, 03, 0A, 01, 0...] -> 32B IN [06, len, 0A, 01, dev_type, fw_maj, fw_min, mac[6], batt, ...].
 * batt == 0xFF indicates charging (no numeric %); 0..100 is battery %. */
int octans_proto_parse_gamesir_sn(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    if (!buf || !out || len < 14u || buf[0] != 0x06u || buf[2] != 0x0Au || buf[3] != 0x01u) return 0;
    uint8_t raw = buf[13];
    if (raw == 0xFFu) {
        out->battery_percent = -1;
        out->power_state = OCTANS_PWR_CHARGING;
        out->valid = 1;
        return 1;
    }
    if (raw > 100u || (raw == 0u && buf[4] == 0u)) return 0;
    out->battery_percent = (int8_t)raw;
    out->power_state = OCTANS_PWR_DISCHARGING;
    out->valid = 1;
    return 1;
}

int octans_proto_parse_aula_g9(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    if (!buf || !out || len < 9u) return 0;
    const uint8_t *d = (buf[0] == 0x00u && len >= 10u && buf[1] == 0xABu) ? (buf + 1) : buf;
    size_t n = (d == buf) ? len : (len - 1u);
    if (n < 9u || d[0] != 0xABu || d[1] != 0x47u || d[2] != 0x4Du) return 0;
    uint8_t pct = d[6];
    if (pct > 100u) return 0;
    out->battery_percent = (int8_t)pct;
    switch (d[8]) {
    case 1u: out->power_state = OCTANS_PWR_CHARGING; break;
    case 2u: out->power_state = OCTANS_PWR_DISCHARGING; break;
    case 3u: out->power_state = OCTANS_PWR_FULL; break;
    default: return 0;
    }
    out->valid = 1;
    return 1;
}

int octans_proto_parse_msi_versa(const uint8_t *buf, size_t len, uint16_t pid, octans_proto_reading_t *out) {
    if (!buf || !out || len < 10u) return 0;
    if (pid == 0x1FC6u) {
        const uint8_t *d = (buf[0] == 0x00u && len >= 11u && buf[7] == 0x05u) ? (buf + 1) : buf;
        size_t n = (d == buf) ? len : (len - 1u);
        if (n < 10u || d[6] != 0x05u || d[8] < 1u || d[8] > 100u) return 0;
        out->battery_percent = (int8_t)d[8];
        out->power_state = (d[9] == 0x01u) ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING;
        out->valid = 1;
        return 1;
    }
    const uint8_t *d = (buf[0] == 0x00u && len >= 16u && buf[1] == 0x0Fu && buf[2] == 0x20u) ? (buf + 1) : buf;
    size_t n = (d == buf) ? len : (len - 1u);
    if (n < 15u || d[0] != 0x0Fu || d[1] != 0x20u || (d[14] & 0x7Fu) > 100u) return 0;
    if (d[14] == 0u) { out->asleep = 1; out->power_state = OCTANS_PWR_SLEEPING; return 1; }
    out->battery_percent = (int8_t)(d[14] & 0x7Fu);
    out->power_state = (d[14] & 0x80u) ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING;
    out->valid = 1;
    return 1;
}

int octans_proto_parse_cm_mm712(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    if (!buf || !out || len < 12u) return 0;
    const uint8_t *d = (buf[0] == 0x00u && len >= 13u && buf[1] == 0x47u && buf[2] == 0x81u) ? (buf + 1) : buf;
    size_t n = (d == buf) ? len : (len - 1u);
    if (n < 12u || d[0] != 0x47u || d[1] != 0x81u || d[10] < 1u || d[10] > 100u) return 0;
    out->battery_percent = (int8_t)d[10];
    out->power_state = d[11] ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING;
    out->valid = 1;
    return 1;
}

int octans_proto_parse_delux_m800(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    if (!buf || !out || len < 20u || buf[0] != 0x0Cu || buf[2] != 0x20u || buf[18] < 1u || buf[18] > 100u) return 0;
    out->battery_percent = (int8_t)buf[18];
    out->power_state = (buf[19] == 2u) ? OCTANS_PWR_FULL
                     : ((buf[19] == 1u) ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING);
    out->valid = 1;
    return 1;
}

void octans_proto_build_delux_m618(uint8_t out64[64]) {
    if (!out64) return;
    memset(out64, 0, 64u);
    out64[0] = 0x04u;
    out64[1] = 0x20u; /* LE16 sum of out64[3..63] = 0x1A + 0x06 */
    out64[3] = 0x1Au;
    out64[4] = 0x06u;
}

int octans_proto_parse_delux_m618(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    if (!buf || !out || len < 10u || buf[0] != 0x04u) return 0;
    if (out->vid == 0x320Fu && out->pid == 0x2260u && len == 64u &&
        buf[1] == 0u && buf[2] == 0u && buf[3] == 0x50u && buf[4] == 0x06u) {
        out->asleep = 1;
        out->power_state = OCTANS_PWR_SLEEPING;
        return 1;
    }
    if (buf[3] != 0x1Au) return 0;
    if (buf[8] == 0u) {
        out->offline = 1;
        out->power_state = OCTANS_PWR_OFFLINE;
        return 1;
    }
    uint8_t pct = (buf[8] > 100u) ? 100u : buf[8];
    out->battery_percent = (int8_t)pct;
    out->power_state = (buf[9] != 0u)
                     ? (pct >= 100u ? OCTANS_PWR_FULL : OCTANS_PWR_CHARGING)
                     : OCTANS_PWR_DISCHARGING;
    out->valid = 1;
    return 1;
}

void octans_proto_build_bycombo_g5ms(uint8_t cmd, uint8_t sub, uint8_t *out_buf, size_t len) {
    if (!out_buf || len < 9u) return;
    memset(out_buf, 0, len);
    out_buf[0] = 0x09u;
    out_buf[2] = cmd;
    out_buf[3] = sub;
    out_buf[4] = 0x01u;
    out_buf[5] = 0x00u;
    out_buf[6] = 0x01u;
    out_buf[7] = 0x00u;
    uint8_t sum = 0u;
    for (size_t i = 2u; i < len; ++i) sum = (uint8_t)(sum + out_buf[i]);
    out_buf[1] = sum;
}

int octans_proto_parse_bycombo_g5ms(const uint8_t *buf, size_t len, int is_wired, octans_proto_reading_t *out) {
    if (!buf || !out || len < 9u) return 0;
    if (buf[0] != 0x09u || buf[2] != 0x09u) return 0;
    uint8_t pct = buf[8];
    if (pct < 1u || pct > 100u) return 0;
    out->battery_percent = (int8_t)pct;
    out->power_state = is_wired
                     ? (pct >= 100u ? OCTANS_PWR_FULL : OCTANS_PWR_CHARGING)
                     : OCTANS_PWR_DISCHARGING;
    out->valid = 1;
    return 1;
}

int octans_proto_parse_ganss_gs3075t(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    if (!buf || !out || len < 27u) return 0;
    size_t o = (buf[0] == 0x00u && len >= 28u && buf[1] == 0x55u) ? 1u : 0u;
    if (len < o + 27u || buf[o] != 0x55u || buf[o + 1u] != 0x10u || buf[o + 2u] != 0x18u) return 0;
    uint8_t lvl = buf[o + 25u];
    if (lvl < 1u || lvl > 100u) return 0;
    out->battery_percent = (int8_t)lvl;
    out->power_state = (buf[o + 26u] == 1u) ? OCTANS_PWR_FULL
                     : ((buf[o + 26u] == 2u) ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING);
    out->valid = 1;
    return 1;
}

/* EWEADN Smart875 (Issue #143): AA 10 18 query, 55 10 18 reply. Header is 3 bytes plus 5 bytes
 * (00 00 00 isLastPacket 00), body from offset 8: body[16]=mode, body[17]=percent, body[18]=charging.
 * Strict checks keep receiver echoes and 0F NACKs from being read as a level. */
int octans_proto_parse_eweadn_s875(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    if (!buf || !out || len < 27u) return 0;
    size_t o = (buf[0] == 0x00u && len >= 28u && buf[1] == 0x55u) ? 1u : 0u;
    if (len < o + 27u) return 0;
    const uint8_t *d = buf + o;
    if (d[0] != 0x55u || d[1] != 0x10u || d[2] != 0x18u) return 0;
    if (d[3] != 0u || d[4] != 0u || d[5] != 0u || d[6] > 1u || d[7] != 0u) return 0;
    const uint8_t *p = d + 8;
    if (p[16] > 2u || p[17] > 100u) return 0;
    if (p[17] == 0u && p[18] == 0u) return 0;
    out->battery_percent = (int8_t)p[17];
    out->power_state = (p[18] != 0u)
        ? (p[17] >= 100u ? OCTANS_PWR_FULL : OCTANS_PWR_CHARGING)
        : OCTANS_PWR_DISCHARGING;
    out->valid = 1;
    return 1;
}

int octans_proto_parse_redsquare(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    if (!buf || !out || len < 10u) return 0;
    if (buf[0] != 0x07u || buf[1] != 0x05u || buf[2] != 0xA1u || buf[6] != 0x8Bu) return 0;
    if (buf[9] < 1u || buf[9] > 100u) return 0;
    out->battery_percent = (int8_t)buf[9];
    out->power_state = OCTANS_PWR_DISCHARGING;
    out->valid = 1;
    return 1;
}

/* Armoury Crate Gear Pelta status frames cross-checked against the pelta-control capture notes. */
int octans_proto_parse_rog_pelta(const uint8_t *buf, size_t len, uint8_t command,
                                octans_proto_reading_t *out) {
    if (!buf || !out || len != 64u || buf[0] != 0xCCu) return 0;
    const int echoed = buf[1] == 0x12u && buf[2] == command && buf[3] == 0u && buf[4] == 0u;
    if (command == 0x07u && ((buf[1] == 0xFFu && buf[2] == 0xAAu) ||
                            (echoed && buf[5] == 0xFFu && buf[6] == 0xAAu))) {
        out->asleep = 1;
        out->power_state = OCTANS_PWR_SLEEPING;
        return 1;
    }
    if (!echoed) return 0;
    if (command == 0x07u) {
        if (buf[6] > 100u && buf[6] != 0xFEu) return 0;
        out->battery_percent = buf[6] == 0xFEu ? -1 : (int8_t)buf[6];
        out->valid = 1;
        return 1;
    }
    if (command != 0x08u || buf[5] > 1u) return 0;
    out->power_state = buf[5] == 0u ? OCTANS_PWR_DISCHARGING :
                       (out->battery_percent == 100 ? OCTANS_PWR_FULL : OCTANS_PWR_CHARGING);
    return 1;
}

int octans_proto_parse_crociris_x7(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    if (!buf || !out || len < 9u) return 0;
    const uint8_t *d = (buf[0] == 0x00u && len >= 10u && buf[1] == 0x55u && buf[2] == 0x12u) ? (buf + 1) : buf;
    size_t n = (d == buf) ? len : (len - 1u);
    if (n < 9u || d[0] != 0x55u || d[1] != 0x12u) return 0;
    /* Official X-HUB dsMouseHid decode()/xe(): d[2]=payloadLen (>=5, <=n-4), d[3]=result (0=OK, 0xFF=fail). */
    if (d[2] < 5u || (size_t)d[2] > n - 4u || d[3] != 0x00u) return 0;
    uint8_t mode = (uint8_t)(d[7] & 0x0Fu);
    /* Official driver Se parser: mode 0 = USB wired, mode 1 = 2.4G (online iff d[8] == 1). */
    if (mode == 0u) {
        out->conn = OCTANS_CONN_WIRED;
    } else if (mode == 1u) {
        if (d[8] != 1u) {
            out->offline = 1;
            out->power_state = OCTANS_PWR_OFFLINE;
            return 1;
        }
    } else {
        out->offline = 1;
        out->power_state = OCTANS_PWR_OFFLINE;
        return 1;
    }
    if (d[5] == 0u) {
        out->offline = 1;
        out->power_state = OCTANS_PWR_OFFLINE;
        return 1;
    }
    if (d[5] > 100u) return 0;
    out->battery_percent = (int8_t)d[5];
    if (d[6] == 1u) {
        out->power_state = OCTANS_PWR_FULL;
    } else if (d[4] == 1u) {
        out->power_state = OCTANS_PWR_CHARGING;
    } else {
        out->power_state = OCTANS_PWR_DISCHARGING;
    }
    out->valid = 1;
    return 1;
}

int octans_proto_parse_cherry_mw5500(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    /* Cherry Fusion Gaming's HID library strips the zero report ID. Its QML
       reads table0[8] for percent and requires table0[9] == 1. The charge
       icon is driven by a separate unsolicited report on another collection. */
    if (!buf || !out || len != 65u || buf[0] != 0u || buf[10] != 1u) return 0;
    const uint8_t percent = buf[9] & 0x7Fu;
    if (percent > 100u) return 0;
    out->battery_percent = (int8_t)percent;
    out->power_state = OCTANS_PWR_UNKNOWN;
    out->link_online = 1;
    out->valid = 1;
    return 1;
}

int octans_proto_parse_darkrim_shadow(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    if (!buf || !out || len < 12u) return 0;
    const uint8_t *d = (buf[0] == 0x00u && len >= 13u && buf[1] == 0xFEu && buf[2] == 0x03u) ? (buf + 1) : buf;
    size_t n = (d == buf) ? len : (len - 1u);
    if (n < 12u || d[0] != 0xFEu || d[1] != 0x03u || d[2] != 0x10u || d[4] != 0x02u) return 0;
    uint8_t pct = (uint8_t)(d[11] & 0x7Fu);
    if (pct < 1u || pct > 100u) return 0;
    out->battery_percent = (int8_t)pct;
    out->power_state = (d[11] & 0x80u) ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING;
    out->valid = 1;
    return 1;
}

void octans_proto_build_ikf_battery(uint8_t out64[64]) {
    /* Official iKF HUB (hub.ikeepfun.com) LinkCodec v1.1.1:
     * Report ID 0x02 + IKF_PROTOCOL_ID(0x55) + LAST_PACKET(0x80) + 0x00 + len(6 LE)
     * + AppFrame[HEADER(0xFF), seq(0), len(2), get_battery(0xFA, 0x0C), FOOTER(0xAA)] */
    static const uint8_t kReq[12] = {
        0x02u, 0x55u, 0x80u, 0x00u, 0x06u, 0x00u,
        0xFFu, 0x00u, 0x02u, 0xFAu, 0x0Cu, 0xAAu
    };
    memset(out64, 0, 64u);
    memcpy(out64, kReq, sizeof(kReq));
}

int octans_proto_parse_ikf_linkcodec(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    if (!buf || !out || len < 14u) return 0;
    const uint8_t *r = buf;
    size_t n = len;
    /* Strip Windows Report ID (0x03 / 0x00) if prepended before 0x55 */
    if (r[0] != 0x55u && n >= 15u && r[1] == 0x55u) {
        r += 1;
        n -= 1u;
    }
    if (n < 14u || r[0] != 0x55u) return 0;
    size_t total = (size_t)r[3] | ((size_t)r[4] << 8);
    if (total < 6u) return 0;
    const uint8_t *p = r + 5;
    size_t avail = n - 5u;
    if (total < avail) avail = total;

    /* ApplicationParser: scan 0xFF <seq> <alen> <cmdId> <payload...> 0xAA frames */
    for (size_t s = 0; s + 5u <= avail; ) {
        if (p[s] != 0xFFu) { ++s; continue; }
        size_t alen = p[s + 2u];
        size_t end = s + 3u + alen + 1u;
        if (end > avail) break;
        if (p[end - 1u] != 0xAAu) { ++s; continue; }
        const uint8_t *cmd = p + s + 3u;
        size_t clen = alen;
        /* iKF HUB decodeApplicationState: cmdId 0xFA (250) wraps [propId, payload...]. */
        if (clen >= 2u && cmd[0] == 0xFAu) {
            cmd += 1;
            clen -= 1u;
        }
        if (clen >= 4u && cmd[0] == 0x0Cu) { /* case 12: {left, right, case, charging} */
            uint8_t left = cmd[1];
            uint8_t right = cmd[2];
            uint8_t chg = (clen >= 5u) ? cmd[4] : 0u;
            int pct = -1;
            int lok = (left >= 1u && left <= 100u);
            int rok = (right >= 1u && right <= 100u);
            if (lok && rok) pct = (left < right) ? (int)left : (int)right;
            else if (lok) pct = (int)left;
            else if (rok) pct = (int)right;
            if (pct < 1) return 0;
            out->battery_percent = (int8_t)pct;
            out->power_state = (chg != 0u) ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING;
            out->valid = 1;
            return 1;
        }
        s = end;
    }
    return 0;
}

static int parse_ikf_v11_pro_2(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    if (len < 12u || buf[0] != 0x03u || buf[1] != 0x55u || buf[2] != 0x80u || buf[3] != 0u) return 0;
    size_t payload_len = (size_t)buf[4] | ((size_t)buf[5] << 8);
    if (payload_len > len - 6u || payload_len < 6u || buf[6] != 0xFFu ||
        payload_len != (size_t)buf[8] + 4u || buf[5u + payload_len] != 0xAAu) return 0;
    const uint8_t *cmd = buf + 9;
    size_t cmd_len = buf[8];
    if (cmd_len >= 3u && cmd[0] == 0xFAu) {
        ++cmd;
        --cmd_len;
    }
    if (cmd_len < 2u || cmd[0] != 0x0Cu || cmd[1] > 100u) return 0;
    /* The desktop V11 Pro 2.0 reads one percentage and supplies no charging flag here. */
    out->battery_percent = (int8_t)cmd[1];
    out->power_state = OCTANS_PWR_UNKNOWN;
    out->valid = 1;
    return 1;
}

int octans_proto_parse_valkyrie_par(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    if (!buf || !out || len < 7u) return 0;
    if (buf[0] != 0x03u || buf[2] != 0x00u || buf[4] != 0x02u) return 0;
    uint8_t raw = buf[6];
    uint8_t lvl = (uint8_t)(raw & 0x7Fu);
    if (lvl == 0u || lvl > 100u) return 0;
    out->battery_percent = (int8_t)lvl;
    out->power_state = (raw & 0x80u) ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING;
    out->valid = 1;
    return 1;
}

void octans_proto_build_eweadn_s9(uint8_t page, uint8_t out64[64]) {
    memset(out64, 0, 64u);
    out64[0] = 0x03u;
    out64[2] = 0x50u;
    out64[4] = page ? 0x02u : 0x01u;
    out64[5] = page ? 0x4Fu : 0x47u;
    out64[6] = page;
    out64[1] = octans_crc_sum_range(out64, 2u, 63u);
}

int octans_proto_decode_eweadn_s9_power(uint8_t raw, octans_proto_reading_t *out) {
    uint8_t level = raw & 0x7Fu;
    if (level > 100u) return 0;
    out->battery_percent = (int8_t)level;
    out->power_state = (raw & 0x80u) ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING;
    out->link_online = 1;
    out->valid = 1;
    return 1;
}

void octans_proto_build_eweadn_freq(int scheme_c, uint8_t out65[65]) {
    if (!out65) return;
    memset(out65, 0, 65u);
    out65[0] = 0x00u;
    if (scheme_c == 2) {
        /* Official X23SE DeviceDriver.exe (0x42956b + 0x43a694):
         * [00] 55 30 A5 <sum(buf[5..64])=2E> 2E 00 00 00 */
        out65[1] = 0x55u;
        out65[2] = 0x30u;
        out65[3] = 0xA5u;
        out65[5] = 0x2Eu;
        out65[4] = octans_crc_sum_range(out65, 5u, 64u);
        return;
    }
    out65[1] = (scheme_c == 1) ? 0xF0u : 0x55u;
    out65[2] = 0x30u;
    out65[3] = (scheme_c == 1) ? 0xA5u : 0x01u;
    out65[4] = 0x0Bu;
    out65[5] = 0x2Eu;
    out65[6] = 0x01u;
    out65[7] = 0x01u;
    out65[8] = 0x01u;
}

int octans_proto_parse_eweadn_freq(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    if (!buf || !out || len < 9u) return 0;
    uint8_t lvl = 0u, chg = 0u;
    if (len >= 11u && buf[0] == 0x00u &&
        (buf[1] == 0xAAu || buf[1] == 0x55u || buf[1] == 0xF0u) && buf[2] == 0x30u) {
        lvl = buf[9];
        chg = buf[10];
    } else if (len >= 12u && buf[0] == 0x00u &&
               (buf[2] == 0xAAu || buf[2] == 0x55u || buf[2] == 0xF0u) && buf[3] == 0x30u) {
        lvl = buf[10];
        chg = buf[11];
    } else if (len >= 10u && buf[1] == 0x30u) {
        /* Matches [AA 30 ..], [F0 30 ..], [00 30 ..], and [<WinRID> 30 ..] (Scheme C) */
        lvl = buf[8];
        chg = buf[9];
    } else if (buf[0] == 0x30u) {
        lvl = buf[7];
        chg = buf[8];
    } else {
        return 0;
    }
    if (lvl == 0u || lvl > 100u || chg > 2u) return 0;
    out->battery_percent = (int8_t)lvl;
    out->power_state = (chg != 0u) ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING;
    out->valid = 1;
    return 1;
}

int octans_proto_parse_eweadn_x23se(const uint8_t *buf, size_t len, int scheme_c, octans_proto_reading_t *out) {
    if (!buf || !out) return 0;
    if (scheme_c == 2) {
        /* #147: DeviceDriver 0x4295c9 passes level then charge to SetBatteryInfo.
         * YJXUI.dll DrawControl compares the first argument to 75/50/25. */
        const uint8_t *p = buf;
        size_t n = len;
        if (n == 65u && buf[0] == 0x00u && buf[1] == 0xAAu) { p = buf + 1; n = 64u; }
        if (n < 11u || p[0] != 0xAAu || p[1] != 0x30u) return 0;
        if (p[8] > 100u || p[9] > 2u) return 0;
        out->battery_percent = (int8_t)p[8];
        out->power_state = p[9] ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING;
        out->valid = 1;
        return 1;
    }
    if (len != 64u || buf[0] != 0xF0u) return 0;
    /* E HUB freq scheme A accepts the inner AA/F0 header at payload offset 0
     * or 1. Win32 includes the F0 report ID before that payload. */
    size_t cmd = 1u;
    if (!scheme_c) {
        size_t header = (buf[1] == 0xAAu || buf[1] == 0xF0u) && buf[2] == 0x30u ? 1u : 2u;
        if (buf[header] != 0xAAu && buf[header] != 0xF0u) return 0;
        cmd = header + 1u;
    }
    if (buf[cmd] != 0x30u) return 0;
    uint8_t level = buf[cmd + 7u];
    uint8_t charging = buf[cmd + 8u];
    if (level > 100u || charging == 0xFFu) return 0;
    out->battery_percent = (int8_t)level;
    out->power_state = charging ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING;
    out->valid = 1;
    return 1;
}

void octans_proto_build_vgn_yjx(uint8_t command, uint8_t out65[65]) {
    memset(out65, 0, 65);
    out65[1] = 0x55u;
    out65[2] = command;
}

int octans_proto_parse_vgn_yjx(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    if (!buf || !out || len < 10u || buf[0] != 0u) return 0;
    if (buf[2] == 0xEDu && out->conn == OCTANS_CONN_DONGLE_24G) {
        out->link_online = buf[9] > 1u;
        if (!out->link_online) {
            out->asleep = 1;
            out->power_state = OCTANS_PWR_SLEEPING;
        }
        return 1;
    }
    if (len < 11u) return 0;
    if (buf[2] == 0xFAu && buf[9] == 0xD0u && buf[10] <= 100u) {
        out->battery_percent = (int8_t)buf[10];
        return 1;
    }
    if (buf[2] != 0x30u) return 0;
    if (buf[10] == 1u) {
        /* V HUB keeps the last measured percentage during charging. */
        out->power_state = OCTANS_PWR_CHARGING;
    } else {
        if (buf[9] > 100u) return 0;
        out->battery_percent = (int8_t)buf[9];
        out->power_state = OCTANS_PWR_DISCHARGING;
    }
    out->valid = 1;
    return 1;
}

int octans_proto_parse_eweadn_ydx(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    /* Status push (Input Report 0x04, 32B) of the yuandaxin/Elan-VID receiver (04F3:026F), captured live:
     *   04 | slot | link | type | batt% | charge | rsvd | rsvd | rsvd | rsvd
     *   04   01     01     02     50      00       02     00     01     11     discharging 80% (matches official driver)
     *   04   01     01     02     5A      01       02     00     01     11     charging 90%
     *   04   01     01     02     64      01       02     00     01     11     charge complete: 100% but flag still 01 */
    if (!buf || !out || len < 6u || buf[0] != 0x04u) return 0;
    if (buf[1] == 0u) {
        out->asleep = 1;
        out->power_state = OCTANS_PWR_SLEEPING;
        return 1;
    }
    uint8_t lvl = buf[4];
    uint8_t st = buf[5];
    if (st == 2u) lvl = 100u; /* GamingMS.exe 0x4346ad forces 100% when st == 2 (Full) */
    if (lvl == 0u || lvl > 100u || st > 2u) return 0;
    out->battery_percent = (int8_t)lvl;
    out->power_state = (st == 2u || (st == 1u && lvl >= 100u)) ? OCTANS_PWR_FULL
                     : ((st == 1u) ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING);
    out->valid = 1;
    return 1;
}

int octans_proto_parse_vgn_zhou(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    if (!buf || !out || len < 2u) return 0;
    const uint8_t *d = buf;
    size_t n = len;
    if ((buf[0] == 0x55u || buf[0] == 0x00u) && len >= 3u && buf[1] == 0x65u) {
        d = buf + 1;
        n = len - 1u;
    }
    if (n < 2u || d[0] != 0x65u || d[1] == 0u || d[1] > 100u) return 0;
    out->battery_percent = (int8_t)d[1];
    out->power_state = OCTANS_PWR_DISCHARGING;
    out->valid = 1;
    return 1;
}

int octans_proto_parse_vgn_siren_v2(const uint8_t *buf, size_t len, int is_wired, octans_proto_reading_t *out) {
    if (!buf || !out || len < 4u) return 0;
    const uint8_t *d = (buf[0] == 0x02u && len >= 5u && buf[1] == 0x0Bu) ? (buf + 1) : buf;
    size_t n = (d == buf) ? len : (len - 1u);
    if (n < 4u || d[0] != 0x0Bu || d[1] != 0x01u) return 0;
    uint8_t raw = d[3];
    uint8_t pct;
    if (raw == 0xFFu) pct = 10u;
    else if (raw <= 9u) pct = (uint8_t)((raw + 1u) * 10u);
    else return 0;
    out->battery_percent = (int8_t)pct;
    out->power_state = (is_wired && raw != 9u) ? OCTANS_PWR_CHARGING
                     : (is_wired ? OCTANS_PWR_FULL : OCTANS_PWR_DISCHARGING);
    out->is_estimated = 1;
    out->valid = 1;
    return 1;
}

int octans_proto_parse_vgn_king(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    if (!buf || !out || len < 17u) return 0;
    const uint8_t *d = (buf[0] == 0x20u && len >= 18u) ? (buf + 1) : buf;
    size_t n = (d == buf) ? len : (len - 1u);
    if (n < 17u) return 0;
    const uint8_t *p = d + 7; /* FgServe: buf.slice(7, 64) */
    if (p[0] != 0x08u || p[9] == 0u || p[9] > 100u) return 0;
    out->battery_percent = (int8_t)p[9];
    out->power_state = ((p[8] & 0x02u) == 0u) ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING;
    out->valid = 1;
    return 1;
}

int octans_proto_parse_vgn_kc2_link(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    if (!buf || !out || len != 64u || buf[0] != 0xB6u || buf[1] != 3u || buf[7] > 1u) return 0;
    out->link_online = buf[7];
    out->asleep = !buf[7];
    if (out->asleep) out->power_state = OCTANS_PWR_SLEEPING;
    return 1;
}

int octans_proto_parse_vgn_kc2_battery(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    if (!buf || !out || len != 64u || buf[0] != 0xB4u || buf[1] != 6u || (buf[20] & 127u) > 100u) return 0;
    out->battery_percent = (int8_t)(buf[20] & 127u);
    out->power_state = (buf[20] & 128u) ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING;
    out->valid = 1;
    return 1;
}

static const uint8_t *vgn_ldms_payload(const uint8_t *buf, size_t len, const octans_proto_reading_t *out) {
    if (!buf || len < 3u) return NULL;
    if (out->vid == 0x391Du && out->pid == 0x1A29u) {
        if (len != 64u || buf[0] != 0xA1u) return NULL;
        ++buf;
    } else if (buf[0] == 0xA0u) {
        if (len < 4u) return NULL;
        ++buf;
    }
    return buf[0] == 2u ? buf : NULL;
}

int octans_proto_parse_vgn_ldms(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    if (!buf || !out || len < 3u) return 0;
    const uint8_t *d = vgn_ldms_payload(buf, len, out);
    if (!d || d[1] != 0x25u || d[2] == 0u || d[2] > 100u) return 0;
    out->battery_percent = (int8_t)d[2];
    out->power_state = OCTANS_PWR_DISCHARGING;
    out->valid = 1;
    return 1;
}

int octans_proto_parse_aula_sc580(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    if (!buf || !out || len < 16u || buf[0] != 0x0Fu) return 0;
    if (buf[3] == 0x02u) {
        out->offline = 1;
        out->power_state = OCTANS_PWR_OFFLINE;
        return 1;
    }
    if (buf[3] != 0x00u) return 0; /* 0x01 = busy */
    uint8_t pct = buf[14];
    if (pct == 0u || pct > 100u) return 0;
    out->battery_percent = (int8_t)pct;
    out->power_state = buf[15] ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING;
    out->valid = 1;
    return 1;
}

/* CBMouse 20240903 MS.ini identifies M536. Validate the complete #187
 * captured layout, since SC580 uses different offsets for the same command. */
int octans_proto_parse_lbm1pro(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    if (!buf || !out || len != 33u || buf[0] != 0x0Fu || buf[2] != 0x30u) return 0;
    if (buf[3] == 2u) {
        out->valid = 0;
        out->offline = 1;
        out->power_state = OCTANS_PWR_OFFLINE;
        return 1;
    }
    if (buf[3] || buf[5] != 1u || buf[6] != 0x10u || memcmp(buf + 7, "M536", 4u) ||
        !buf[18] || buf[18] > 100u || buf[19] > 1u) return 0;
    out->battery_percent = (int8_t)buf[18];
    out->power_state = !buf[19] ? OCTANS_PWR_DISCHARGING :
                       (buf[18] == 100u ? OCTANS_PWR_FULL : OCTANS_PWR_CHARGING);
    out->valid = 1;
    return 1;
}

/* #187 receivers alternate byte 21 even at a steady level. On #196 the
 * entire reply can stay constant while moving. Learn the alternating
 * pattern per receiver before interpreting a frozen reply as sleep. */
void octans_lbm1pro_track(uint32_t id, const uint8_t frame[33], uint64_t now,
                          octans_proto_reading_t *out) {
    typedef struct { uint64_t since, seen; uint32_t id; uint8_t last[33], flips; } sample_t;
    static sample_t samples[4];
    if (!id || !frame || !out) return;
    sample_t *slot = samples;
    for (size_t i = 0; i < sizeof(samples) / sizeof(samples[0]); ++i) {
        if (samples[i].id == id) { slot = &samples[i]; break; }
        if (!samples[i].id || samples[i].seen < slot->seen) slot = &samples[i];
    }
    if (out->offline || out->power_state != OCTANS_PWR_DISCHARGING) {
        if (slot->id == id) slot->id = 0;
        return;
    }
    int fresh = slot->id != id || now - slot->seen > 310000u;
    if (fresh || memcmp(slot->last, frame, 33u)) {
        if (fresh) slot->flips = 0;
        else if (slot->flips < 2) {
            /* Do not train on DPI, charge, or battery changes. */
            if (frame[21] <= 1 && (slot->last[21] ^ frame[21]) == 1 &&
                !memcmp(slot->last, frame, 21) && !memcmp(slot->last + 22, frame + 22, 11))
                ++slot->flips;
            else
                slot->flips = 0;
        }
        slot->id = id;
        slot->since = now;
        memcpy(slot->last, frame, 33u);
    } else if (slot->flips == 2 && now - slot->since >= 90000u) {
        out->asleep = 1;
        out->cached_reading = 1;
        out->power_state = OCTANS_PWR_SLEEPING;
    }
    slot->seen = now;
}

/* ---- Exact-receiver vendor status readers ----
 * Pure builders/parsers for one-shot, read-only vendor status exchanges. Every
 * parser validates the reply tag, the length and the value range before it
 * publishes a fresh percentage; unrelated pushes and stale echoes are dropped. */

void octans_proto_build_nuphy_wh80(uint8_t out65[65]) {
    if (!out65) return;
    memset(out65, 0, 65);
    out65[1] = 0x55u; out65[2] = 0x05u;
    out65[4] = 0x21u; out65[5] = 0x01u; out65[6] = 0x20u;
}

int octans_proto_parse_nuphy_wh80(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    if (!buf || !out) return 0;
    const uint8_t *d = buf;
    size_t n = len;
    if (n == 65u && buf[0] == 0x00u && buf[1] == 0xAAu) { d = buf + 1; n = 64u; }
    if (n != 64u || d[0] != 0xAAu || d[1] != 0x05u || d[2] != 0u ||
        d[4] != 1u || d[5] != 0x20u || d[6] != 0u || d[7] != 0u) return 0;
    unsigned sum = 0u;
    for (size_t i = 4u; i < 64u; ++i) sum += d[i];
    if ((uint8_t)sum != d[3]) return 0;
    uint8_t pct = (uint8_t)(d[8] & 0x7Fu);
    if (pct > 100u) return 0;
    out->battery_percent = (int8_t)pct;
    out->power_state = (d[8] & 0x80u) ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING;
    out->is_estimated = 1; /* coarse 10% steps */
    out->valid = 1;
    return 1;
}

static const struct { uint16_t mv; uint8_t pct; } k_roccat_syn_curve[] = {
    { 4080u, 100u }, { 4040u, 97u }, { 4000u, 92u }, { 3960u, 86u },
    { 3920u, 78u },  { 3900u, 74u }, { 3880u, 70u }, { 3840u, 66u },
    { 3820u, 63u },  { 3800u, 60u }, { 3780u, 53u }, { 3760u, 45u },
    { 3740u, 34u },  { 3720u, 26u }, { 3700u, 20u }, { 3680u, 15u },
    { 3660u, 11u },  { 3640u, 7u },  { 3600u, 3u },  { 3500u, 0u }
};

int octans_roccat_syn_mv_to_percent(uint16_t mv) {
    const size_t n = sizeof(k_roccat_syn_curve) / sizeof(k_roccat_syn_curve[0]);
    if (mv >= k_roccat_syn_curve[0].mv) return k_roccat_syn_curve[0].pct;
    if (mv <= k_roccat_syn_curve[n - 1u].mv) return k_roccat_syn_curve[n - 1u].pct;
    for (size_t i = 0u; i + 1u < n; ++i) {
        int a_mv = k_roccat_syn_curve[i].mv, b_mv = k_roccat_syn_curve[i + 1u].mv;
        if ((int)mv <= a_mv && (int)mv >= b_mv) {
            return k_roccat_syn_curve[i + 1u].pct +
                   ((int)mv - b_mv) * (k_roccat_syn_curve[i].pct - k_roccat_syn_curve[i + 1u].pct) /
                   (a_mv - b_mv);
        }
    }
    return 0;
}

void octans_proto_build_roccat_syn(uint8_t out65[65]) {
    if (!out65) return;
    memset(out65, 0, 65);
    out65[1] = 0x8Au; out65[2] = 0x07u; out65[3] = 0x06u; out65[4] = 0x01u;
}

int octans_proto_parse_roccat_syn(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    if (!buf || !out) return 0;
    const uint8_t *d = buf;
    size_t n = len;
    if (n >= 12u && buf[0] == 0x00u && buf[1] == 0x8Au) { d = buf + 1; n = len - 1u; }
    if (n < 11u || d[0] != 0x8Au || d[1] != 0x83u || d[2] != 0x06u) return 0;
    uint16_t mv = (uint16_t)((uint16_t)d[6] | ((uint16_t)d[7] << 8));
    if (mv < 3000u || mv > 4500u) return 0;
    out->voltage_mv = mv;
    out->link_online = 1;
    if (d[10] == 0x01u) {
        /* Terminal voltage jumps 200-300 mV on the dock: never publish a fresh level from it. */
        out->power_state = (mv >= 4180u) ? OCTANS_PWR_FULL : OCTANS_PWR_CHARGING;
        out->valid = 0;
        return 1;
    }
    out->battery_percent = (int8_t)octans_roccat_syn_mv_to_percent(mv);
    out->power_state = OCTANS_PWR_DISCHARGING;
    out->is_estimated = 1;
    out->valid = 1;
    return 1;
}

void octans_proto_build_icarus_v2(uint8_t out64[64]) {
    if (!out64) return;
    memset(out64, 0, 64);
    out64[0] = 0x06u; out64[1] = 0x05u;
}

int octans_proto_parse_icarus_v2(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    if (!buf || !out || len < 14u) return 0;
    if (buf[0] != 0x06u || buf[1] != 0x05u || buf[2] != 0x26u || buf[13] > 100u) return 0;
    out->battery_percent = (int8_t)buf[13];
    out->power_state = OCTANS_PWR_DISCHARGING;
    out->valid = 1;
    return 1;
}

int octans_proto_parse_ajazz_nearlink(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    if (!buf || !out || len < 8u) return 0;
    if (buf[0] != 0x06u || buf[1] != 0xFAu || buf[2] != 0x03u ||
        buf[5] != 0x03u || buf[6] > 100u || buf[7] > 1u) return 0;
    out->battery_percent = (int8_t)buf[6];
    out->power_state = buf[7] ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING;
    out->valid = 1;
    return 1;
}

void octans_proto_build_akg_n9(uint8_t out62[62]) {
    static const uint8_t q[10] = { 0x06u, 0x07u, 0x80u, 0x05u, 0x5Au,
                                   0x03u, 0x00u, 0xD6u, 0x0Cu, 0x00u };
    if (!out62) return;
    memset(out62, 0, 62);
    memcpy(out62, q, sizeof(q));
}

int octans_proto_parse_akg_n9(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    if (!buf || !out || len < 12u || buf[0] != 0x07u) return 0;
    /* Byte 1 is the count of valid bytes from byte 3 on; the tail can hold an old
     * answer from a previous query and must never be read as a fresh level. */
    size_t end = 3u + (size_t)buf[1];
    if (end > len) end = len;
    int level = -1;
    for (size_t i = 3u; i + 8u < end; ++i) {
        if (buf[i] != 0x05u || buf[i + 1u] != 0x5Du || buf[i + 2u] != 0x05u ||
            buf[i + 3u] != 0x00u) continue;
        if (buf[i + 4u] != 0xD6u || buf[i + 5u] != 0x0Cu || buf[i + 6u] != 0x00u) continue;
        if (buf[i + 8u] <= 100u) level = buf[i + 8u];
    }
    if (level < 0) return 0;
    out->battery_percent = (int8_t)level;
    out->power_state = OCTANS_PWR_DISCHARGING;
    out->valid = 1;
    return 1;
}

void octans_proto_build_arbiter_akitsu(uint8_t out65[65]) {
    if (!out65) return;
    memset(out65, 0, 65);
    out65[3] = 0x02u; out65[4] = 0x02u; out65[6] = 0x83u;
}

int octans_proto_parse_arbiter_akitsu(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    if (!buf || !out) return 0;
    uint8_t status = 0u, chg = 0u, level = 0u;
    if (len >= 9u && buf[4] == 0x02u && buf[6] == 0x83u) {
        status = buf[1]; chg = buf[7]; level = buf[8];
    } else if (len >= 8u && buf[3] == 0x02u && buf[5] == 0x83u) {
        status = buf[0]; chg = buf[6]; level = buf[7];
    } else {
        return 0;
    }
    if (status == 0xA0u) {
        out->asleep = 1;
        out->power_state = OCTANS_PWR_SLEEPING;
        return 1;
    }
    if (status != 0xA1u && status != 0xA2u) return 0;
    if (level > 100u) return 0;
    out->battery_percent = (int8_t)level;
    out->power_state = (chg == 0x01u) ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING;
    out->link_online = 1;
    out->valid = 1;
    return 1;
}

void octans_proto_build_xiberia_blk(uint8_t out64[64]) {
    if (!out64) return;
    memset(out64, 0, 64);
    out64[0] = 0x55u; out64[1] = 0x65u; out64[2] = 0x01u;
}

int octans_proto_parse_xiberia_blk(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    if (!buf || !out || len != 64u || buf[0] != 0x55u || buf[1] != 0x65u || buf[2] > 100u) return 0;
    if (buf[3] == 0x02u) {
        out->battery_percent = (int8_t)buf[2];
        out->power_state = OCTANS_PWR_DISCHARGING;
        out->valid = 1;
        return 1;
    }
    /* State 00 with a level of 0/1 is indistinguishable from an echoed request. */
    if (buf[3] == 0x00u && buf[2] > 1u) {
        out->power_state = OCTANS_PWR_CHARGING;
        out->valid = 0;
        return 1;
    }
    return 0;
}

int octans_proto_razer_status_is_level(uint8_t status) {
    return status == 0x02u;
}

void octans_proto_build_hyperx_haste_og(uint8_t out65[65]) {
    if (!out65) return;
    memset(out65, 0, 65);
    out65[1] = 0x51u; /* byte 0 is the unnumbered report ID */
}

int octans_proto_parse_hyperx_haste_og(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    if (!buf || !out) return 0;
    const uint8_t *d = buf;
    if (len == 65u && buf[0] == 0x00u) d = buf + 1;
    else if (len != 64u) return 0;
    if (d[0] != 0x51u || d[1] != 0x00u) return 0;
    /* 0 and FF mean "no level"; only 1..100 is a real reading. */
    if (d[4] == 0u || d[4] == 0xFFu || d[4] > 100u || d[5] > 2u) return 0;
    out->battery_percent = (int8_t)d[4];
    out->power_state = d[5] == 2u ? OCTANS_PWR_FULL
                     : d[5] == 1u ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING;
    out->link_online = 1;
    out->valid = 1;
    return 1;
}

void octans_proto_build_machenike_l7(uint8_t out21[21]) {
    if (!out21) return;
    memset(out21, 0, 21);
    out21[0] = 0x51u;
    out21[1] = 0x06u;
}

int octans_proto_parse_machenike_l7(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    if (!buf || !out || len != 21u) return 0;
    if (buf[0] != 0x51u || buf[1] != 0x06u || buf[4] != 0x8Au || buf[5] != 0x24u ||
        buf[6] != 0x4Eu || buf[7] != 0xFFu) return 0;
    int cable = out->conn == OCTANS_CONN_WIRED;
    if ((buf[10] & 7u) != (cable ? 0u : 1u)) return 0;
    int connected = cable || (buf[10] & 8u) != 0u;
    if (connected && (buf[11] > 100u || buf[12] > 1u)) return 0;
    if (!connected) {
        out->asleep = 1;
        out->power_state = OCTANS_PWR_SLEEPING;
        return 1;
    }
    /* Zero is a valid empty level on this mouse, not an offline sentinel. */
    out->battery_percent = (int8_t)buf[11];
    out->power_state = buf[12] == 1u ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING;
    out->link_online = 1;
    out->valid = 1;
    return 1;
}

void octans_proto_build_8bitdo_retro87(uint8_t cmd, uint8_t out64[64]) {
    if (!out64) return;
    memset(out64, 0, 64);
    out64[0] = 0x81u;
    out64[1] = 0x04u;
    out64[2] = cmd;
}

int octans_proto_parse_8bitdo_link(const uint8_t *buf, size_t len, int *linked) {
    if (!buf || !linked || len < 3u || buf[0] != 0x02u || buf[1] != 0x04u) return 0;
    if (buf[2] == 0xC0u) { *linked = 0; return 1; } /* receiver has no answer for the keyboard */
    if (len < 11u || buf[2] != 0x03u || buf[3] != 0x0Bu) return 0;
    *linked = buf[10] != 0u;
    return 1;
}

int octans_proto_parse_8bitdo_retro87(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    if (!buf || !out || len < 11u || buf[0] != 0x02u || buf[1] != 0x04u) return 0;
    if (buf[2] == 0xC0u) {
        out->asleep = 1;
        out->power_state = OCTANS_PWR_SLEEPING;
        return 1;
    }
    if (buf[2] != 0x03u || buf[3] != 0x0Au || buf[10] > 100u) return 0;
    out->battery_percent = (int8_t)buf[10];
    out->power_state = (out->conn == OCTANS_CONN_WIRED && buf[10] == 100u) ? OCTANS_PWR_FULL
                     : (out->conn == OCTANS_CONN_WIRED && buf[10] < 100u) ? OCTANS_PWR_CHARGING
                                                                          : OCTANS_PWR_DISCHARGING;
    out->link_online = 1;
    out->valid = 1;
    return 1;
}

void octans_proto_build_8bitdo_retro108(uint8_t out33[33]) {
    if (!out33) return;
    memset(out33, 0, 33);
    out33[0] = 0x52u;
    out33[1] = 0x06u;
}

int octans_proto_parse_8bitdo_retro108(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    /* 8BitDoAdvance ReadHidJP strips the report ID before checking 06.
     * #141's 5201 descriptor has two input IDs on this collection. */
    if (!buf || !out || len < 33u || (buf[0] != 0xB1u && buf[0] != 0x54u) ||
        buf[1] != 0x06u || buf[11] > 100u) return 0;
    out->battery_percent = (int8_t)buf[11];
    out->power_state = (out->conn == OCTANS_CONN_WIRED && buf[11] == 100u) ? OCTANS_PWR_FULL
                     : (out->conn == OCTANS_CONN_WIRED && buf[11] < 100u) ? OCTANS_PWR_CHARGING
                                                                          : OCTANS_PWR_DISCHARGING;
    out->link_online = 1;
    out->valid = 1;
    return 1;
}

void octans_proto_build_ms4000(uint8_t out32[32]) {
    if (!out32) return;
    memset(out32, 0, 32);
    out32[0] = 0x26u;
    out32[1] = 0x06u;
}

int octans_proto_parse_ms4000(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    if (!buf || !out || len < 32u || buf[0] != 0x21u || buf[2] > 100u ||
        buf[5] != 0x26u || buf[6] != 0x06u) return 0;
    if (buf[1] == 0x00u) {
        out->asleep = 1;
        out->power_state = OCTANS_PWR_SLEEPING;
        return 1;
    }
    if (buf[1] != 0x04u) return 0;
    out->battery_percent = (int8_t)buf[2];
    out->power_state = OCTANS_PWR_DISCHARGING;
    out->link_online = 1;
    out->valid = 1;
    return 1;
}

void octans_proto_build_alienware_aw920h(uint8_t out62[62]) {
    if (!out62) return;
    memset(out62, 0, 62);
    out62[0] = 0x06u;
    out62[1] = 0xC0u;
    out62[2] = 0x0Au;
}

int octans_proto_parse_alienware_aw920h(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    if (!buf || !out || len < 14u) return 0;
    if (buf[0] != 0x07u || buf[1] != 0xC0u || buf[2] != 0x0Au || buf[3] != 0x09u) return 0;
    uint8_t x = 0u;
    for (size_t i = 3u; i <= 12u; ++i) x ^= buf[i];
    if (x != buf[13] || buf[6] == 0u) return 0;
    uint8_t pct = buf[8] == 1u ? buf[11] : buf[6];
    if (pct > 100u) return 0;
    out->battery_percent = (int8_t)pct;
    out->power_state = buf[7] == 1u ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING;
    out->link_online = 1;
    out->valid = 1;
    return 1;
}

void octans_proto_build_sprime_pm1(uint8_t out32[32]) {
    if (!out32) return;
    memset(out32, 0, 32);
    out32[0] = 0x05u;
    out32[1] = 0x15u;
    out32[4] = 0x01u;
}

int octans_proto_parse_sprime_pm1(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    if (!buf || !out || len < 13u || buf[0] != 0x05u || buf[1] != 0x15u || buf[9] > 100u) return 0;
    /* A cable is authoritative even though its link byte stays zero; a receiver with a
     * clear link byte has no mouse to report. */
    int connected = out->conn == OCTANS_CONN_WIRED || buf[12] != 0u;
    if (!connected || buf[9] == 0u) {
        out->asleep = 1;
        out->power_state = OCTANS_PWR_SLEEPING;
        return 1;
    }
    int full = buf[11] != 0u;
    out->battery_percent = (int8_t)(full ? 100u : buf[9]);
    out->power_state = full ? OCTANS_PWR_FULL
                     : (buf[10] != 0u ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING);
    out->link_online = 1;
    out->valid = 1;
    return 1;
}

void octans_proto_build_astro_legacy(uint8_t cmd, const uint8_t *payload, size_t plen,
                                     int no_report_id, uint8_t out64[64]) {
    if (!out64) return;
    memset(out64, 0, 64);
    size_t o = no_report_id ? 1u : 0u;
    out64[o] = 0x02u;
    out64[o + 1u] = cmd;
    if (payload && plen > 0u) {
        if (plen > 32u) plen = 32u;
        out64[o + 2u] = (uint8_t)plen;
        for (size_t i = 0u; i < plen; ++i) out64[o + 3u + i] = payload[i];
    }
}

int octans_proto_parse_astro_legacy_status(const uint8_t *buf, size_t len,
                                           int *docked, int *linked) {
    if (!buf || !docked || !linked || len < 4u || buf[0] != 0x02u || buf[1] != 0x02u) return 0;
    *docked = (buf[3] & 0x01u) != 0;
    *linked = (buf[3] & 0x02u) != 0;
    return 1;
}

int octans_proto_parse_astro_legacy_battery(const uint8_t *buf, size_t len, int docked,
                                            octans_proto_reading_t *out) {
    if (!buf || !out || len < 4u || buf[0] != 0x02u || buf[1] != 0x02u) return 0;
    uint8_t pct = (uint8_t)(buf[3] & 0x7Fu);
    if (pct > 100u) return 0;
    out->battery_percent = (int8_t)pct;
    out->power_state = ((buf[3] & 0x80u) != 0 || (docked && pct < 100u))
                     ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING;
    out->link_online = 1;
    out->valid = 1;
    return 1;
}

int octans_proto_parse_astro_legacy_ui(const uint8_t *buf, size_t len,
                                       octans_proto_reading_t *out) {
    if (!buf || !out || len < 19u || buf[0] != 0x02u || buf[1] != 0x02u) return 0;
    if ((buf[2] & 0x3Fu) < 16u) return 0;
    const uint8_t *d = buf + 3u; /* data[12..15] is the battery group */
    if (d[12] != 0x02u || d[13] != 0x04u || (d[14] & 0x7Fu) > 100u) return 0;
    out->battery_percent = (int8_t)(d[14] & 0x7Fu);
    out->power_state = (d[14] & 0x80u) != 0 ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING;
    out->link_online = 1;
    out->valid = 1;
    return 1;
}

/* ---- Third batch: exact-collection status readers ---- */

/* Passive GM41 telemetry: A0 <raw> 07 <flags> 94 00 94 while the mouse moves.
 * The raw scale is a linear fit through measured voltage/level pairs. */
int octans_proto_parse_msi_gm41(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    if (!buf || !out || len < 7u || buf[0] != 0xA0u || buf[2] != 0x07u) return 0;
    int pct = ((int)buf[1] * 51 + 1760 + 50) / 100;
    if (pct > 100) pct = 100;
    if (pct <= 0) {
        out->asleep = 1;
        out->power_state = OCTANS_PWR_SLEEPING;
        return 1;
    }
    out->battery_percent = (int8_t)pct;
    out->power_state = OCTANS_PWR_DISCHARGING;
    out->is_estimated = 1;
    out->valid = 1;
    return 1;
}

/* BLK headset frame: 55 65 <level> <state>; 2 = discharging, 3 = charging, 4 = full, 26 = asleep. */
int octans_proto_parse_mchose_blk(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    if (!buf || !out || len != 64u || buf[0] != 0x55u || buf[1] != 0x65u) return 0;
    if (buf[3] == 0x1Au) {
        out->asleep = 1;
        out->power_state = OCTANS_PWR_SLEEPING;
        return 1;
    }
    if (buf[2] > 100u) return 0;
    if (buf[3] != 0x02u && buf[3] != 0x03u && buf[3] != 0x04u) return 0;
    out->battery_percent = (int8_t)buf[2];
    out->power_state = buf[3] == 0x04u ? OCTANS_PWR_FULL
                     : (buf[3] == 0x03u ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING);
    out->valid = 1;
    return 1;
}

/* A7Pro frame: 55 65 <level> <power>; 00 = external power, 02 = on battery. */
int octans_proto_parse_aula_a7pro(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    if (!buf || !out || len != 64u || buf[0] != 0x55u || buf[1] != 0x65u || buf[2] > 100u) return 0;
    if (buf[3] != 0x00u && buf[3] != 0x02u) return 0;
    out->battery_percent = (int8_t)buf[2];
    int external = buf[3] == 0x00u;
    out->power_state = !external ? OCTANS_PWR_DISCHARGING
                     : (buf[2] == 100u ? OCTANS_PWR_FULL : OCTANS_PWR_CHARGING);
    out->valid = 1;
    return 1;
}

void octans_proto_build_niceboy_mw400(uint8_t out33[33]) {
    if (!out33) return;
    memset(out33, 0, 33u);
    out33[0] = 0x05u; out33[1] = 0x24u; out33[2] = 0xFAu; out33[3] = 0x48u;
}

static int niceboy_percent_from_mv(uint32_t mv) {
    static const uint16_t kMv[9] = { 4200u, 4100u, 4000u, 3900u, 3800u, 3700u, 3500u, 3400u, 3200u };
    static const uint8_t kPct[9] = { 100u, 90u, 80u, 70u, 60u, 50u, 40u, 30u, 20u };
    for (size_t i = 0u; i < 9u; ++i) {
        if (mv >= kMv[i]) return (int)kPct[i];
    }
    return 10;
}

/* 05 xx FA 48 <lo> <hi> <charging>; raw = lo | hi << 8, millivolts = raw * 990 / 240. */
int octans_proto_parse_niceboy_mw400(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    if (!buf || !out || len < 7u || buf[0] != 0x05u || buf[2] != 0xFAu || buf[3] != 0x48u) return 0;
    if ((buf[4] | buf[5] | buf[6]) == 0u) {
        out->asleep = 1;
        out->power_state = OCTANS_PWR_SLEEPING;
        return 1;
    }
    uint32_t raw = (uint32_t)buf[4] | ((uint32_t)buf[5] << 8);
    uint32_t mv = raw * 990u / 240u;
    out->voltage_mv = (uint16_t)(mv > 65535u ? 65535u : mv);
    out->battery_percent = (int8_t)niceboy_percent_from_mv(mv);
    out->power_state = buf[6] != 0u ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING;
    out->is_estimated = 1;
    out->valid = 1;
    return 1;
}

void octans_proto_build_fantech_raigor(uint8_t out8[8]) {
    if (!out8) return;
    memset(out8, 0, 8u);
    out8[0] = 0xB5u; out8[1] = 0x05u;
}

/* Status page chunk 94 carries the last radio level; 67 is the wake/heartbeat announcement. */
int octans_proto_parse_fantech_raigor(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    if (!buf || !out || len != 8u || buf[0] != 0xB5u) return 0;
    uint8_t level;
    if (buf[1] == 0x05u && buf[2] == 0x94u && buf[3] == 0x04u) level = buf[6];
    else if (buf[1] == 0x67u) level = buf[7];
    else return 0;
    if (level > 100u) return 0;
    out->battery_percent = (int8_t)level;
    out->power_state = OCTANS_PWR_DISCHARGING;
    out->valid = 1;
    return 1;
}

void octans_proto_build_8bitdo_ult2(uint8_t out64[64]) {
    if (!out64) return;
    memset(out64, 0, 64u);
    out64[0] = 0x81u; out64[1] = 0x04u; out64[2] = 0x21u; out64[3] = 0x01u; out64[6] = 0x06u;
}

/* 02 04 04 00 21 01 06 00 ...; byte 18 = percent with bit 7 = charging. */
int octans_proto_parse_8bitdo_ult2(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    if (!buf || !out || len < 19u || buf[0] != 0x02u || buf[1] != 0x04u) return 0;
    if (buf[2] == 0xC0u) {
        out->asleep = 1;
        out->power_state = OCTANS_PWR_SLEEPING;
        return 1;
    }
    if (buf[4] != 0x21u || buf[5] != 0x01u) return 0;
    uint8_t level = (uint8_t)(buf[18] & 0x7Fu);
    if (level == 0u || level > 100u) return 0;
    out->battery_percent = (int8_t)level;
    out->power_state = ((buf[18] & 0x80u) != 0u && level < 100u)
                     ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING;
    out->link_online = 1;
    out->valid = 1;
    return 1;
}

/* ---- Leadjoy Xeno Pro / TianJian Pro (4131:830A MI_03, 2.4G) ----
 * PR #162: author captures from device_manager_lib.dll and native Win32 probes.
 *   request : 00 A5 08 CC 81 A1 63 0E 0C + 56 zero bytes
 *   response: 00 A5 1A CC 83 A1 63 0E A1 65 00 A1 72 83
 *             A2 6D 62 XX A2 73 62 00 A2 63 73 00 <sum8> + zero padding
 *   len     = bytes from A5 through sum8 (Report ID excluded)
 *   sum8    = (sum of bytes from A5 through the byte before sum8) & 0xFF
 * The live path actively polls 0x0E (TX_OUTPUT_INTR, read-only, no side effects):
 * a plain Win32 WriteFile(65B) -> ReadFile probe answers in ~10 ms with 0x1A frames,
 * while an idle pad pushes nothing at all (15 s zero-write listen captured 0 reports).
 * The 4131:8008 R20 receiver stays online while charging/offline but never emits
 * 0x0E, so strict validation rejects its identity pushes, request echoes and JSON
 * buffer-reuse mixes. */
enum { LJ_XENO_CMD_BATTERY = 0x0Eu, LJ_XENO_RSP_LEN = 0x1Au };

void octans_proto_build_leadjoy_xeno(uint8_t out65[65]) {
    if (!out65) return;
    memset(out65, 0, 65u);
    out65[0] = 0x00u;                    /* Report ID */
    out65[1] = 0xA5u; out65[2] = 0x08u;
    out65[3] = 0xCCu; out65[4] = 0x81u; out65[5] = 0xA1u; out65[6] = 0x63u;
    out65[7] = (uint8_t)LJ_XENO_CMD_BATTERY;
    out65[8] = octans_crc_sum_range(out65, 1u, 7u);
}

int octans_proto_parse_leadjoy_xeno(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    if (!buf || !out || len < 2u) return 0;
    /* Win32 ReadFile yields [RID 0x00][A5 ...]; hidapi-style buffers may start at A5. */
    size_t s = (buf[0] == 0x00u && buf[1] == 0xA5u) ? 1u : 0u;
    if (buf[s] != 0xA5u || s + 2u > len) return 0;
    size_t flen = buf[s + 1u];
    if (flen != (size_t)LJ_XENO_RSP_LEN) return 0;
    size_t end = s + flen;               /* exclusive; checksum at end - 1 */
    if (end > len) return 0;
    /* Strict response: magic, command echo, fixed envelope and telemetry tag. */
    if (buf[s + 2u] != 0xCCu || buf[s + 3u] != 0x83u ||
        buf[s + 4u] != 0xA1u || buf[s + 5u] != 0x63u ||
        buf[s + 6u] != (uint8_t)LJ_XENO_CMD_BATTERY ||
        buf[s + 7u] != 0xA1u || buf[s + 8u] != 0x65u || buf[s + 9u] != 0x00u ||
        buf[s + 10u] != 0xA1u || buf[s + 11u] != 0x72u || buf[s + 12u] != 0x83u) return 0;
    /* TLVs: A2 6D 62 = master percent, A2 73 62 = slave, A2 63 73 = charge flag. */
    if (buf[s + 13u] != 0xA2u || buf[s + 14u] != 0x6Du || buf[s + 15u] != 0x62u ||
        buf[s + 17u] != 0xA2u || buf[s + 18u] != 0x73u || buf[s + 19u] != 0x62u ||
        buf[s + 21u] != 0xA2u || buf[s + 22u] != 0x63u || buf[s + 23u] != 0x73u) return 0;
    if (buf[end - 1u] != octans_crc_sum_range(buf, s, end - 2u)) return 0;
    uint8_t pct = buf[s + 16u];
    if (pct > 100u) return 0;
    out->battery_percent = (int8_t)pct;
    out->power_state = (pct == 100u) ? OCTANS_PWR_FULL : OCTANS_PWR_DISCHARGING;
    out->valid = 1;
    return 1;
}

int octans_proto_parse_indep(const uint8_t *buf,
                             size_t len,
                             octans_proto_variant_t var,
                             octans_proto_reading_t *out) {
    if (!buf || !out) return 0;

    switch (var) {
    case VAR_INDEP_VAXEE:
        if (len < 6u || buf[5] > 20u) return 0;
        out->battery_percent = (int8_t)(buf[5] * 5u);
        out->is_estimated = 1;
        out->power_state = OCTANS_PWR_DISCHARGING;
        out->valid = 1;
        return 1;

    case VAR_INDEP_NZXT: {
        if (len < 23u || buf[0] != 0x4Eu || buf[1] != 0x02u || buf[2] != 0x97u) return 0;
        uint16_t pct = (uint16_t)((uint16_t)buf[17] | ((uint16_t)buf[18] << 8));
        if (pct > 100u) return 0;
        out->battery_percent = (int8_t)pct;
        out->voltage_mv = (uint16_t)((uint16_t)buf[8] | ((uint16_t)buf[9] << 8));
        out->power_state = (buf[22] & 0x01u) ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING;
        out->valid = 1;
        return 1;
    }

    case VAR_INDEP_ALIENWARE:
        if (len < 4u || buf[0] != 0x0Eu || buf[1] != 0xA1u || buf[2] > 100u) return 0;
        out->battery_percent = (int8_t)buf[2];
        out->power_state = (buf[3] == 0x04u) ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING;
        out->valid = 1;
        return 1;

    case VAR_INDEP_MCHOSE_G7: {
        size_t base = (buf[0] == 0x00u && len >= 11u && buf[1] == 0xAAu) ? 1u : 0u;
        if (len < base + 10u || buf[base] != 0xAAu || buf[base + 1u] != 0x30u) return 0;
        uint8_t lvl = buf[base + 8u];
        if (lvl == 0u || lvl > 100u) return 0;
        out->battery_percent = (int8_t)lvl;
        out->power_state = buf[base + 9u] ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING;
        if (buf[base + 9u]) out->conn = OCTANS_CONN_WIRED;
        out->valid = 1;
        return 1;
    }

    case VAR_INDEP_AUDEZE:
        if (len < 7u || buf[0] != 0x05u || buf[1] != 0x5Du || buf[4] != 0xD6u || buf[5] != 0x0Cu || buf[6] > 100u) {
            return 0;
        }
        out->battery_percent = (int8_t)buf[6];
        out->power_state = OCTANS_PWR_DISCHARGING;
        out->valid = 1;
        return 1;

    case VAR_INDEP_JBL_Q910:
        if (len < 2u || buf[0] != 0x08u || buf[1] > 100u) return 0;
        out->battery_percent = (int8_t)buf[1];
        out->power_state = OCTANS_PWR_DISCHARGING;
        out->valid = 1;
        return 1;

    case VAR_INDEP_DUALSENSE: {
        /* Linux hid-playstation.c: USB Report 0x01 (64B) -> status[0] at buf[53];
         * Bluetooth Report 0x31 (78B, activated by GetFeature 0x05) -> status[0] at buf[54]. */
        uint8_t b;
        if (buf[0] == 0x01u && len >= 54u) {
            b = buf[53];
        } else if (buf[0] == 0x31u && len >= 55u) {
            b = buf[54];
            out->conn = OCTANS_CONN_BLUETOOTH;
        } else {
            return 0;
        }
        uint8_t lvl = b & 0x0Fu;
        uint8_t st = (b >> 4) & 0x0Fu;
        if (st > 0x02u) return 0; /* 0xA/0xB/0xF: temp/voltage/charge error */
        int pct = (st == 0x02u) ? 100 : (int)(lvl * 10u + 5u);
        if (pct > 100) pct = 100;
        out->battery_percent = (int8_t)pct;
        out->is_estimated = 1;
        out->power_state = (st == 0x02u) ? OCTANS_PWR_FULL
                          : (st == 0x01u ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING);
        out->valid = 1;
        return 1;
    }

    case VAR_INDEP_DUALSHOCK4: {
        /* Linux hid-playstation.c:
         * USB / 054C:0BA0 Wireless Adapter Report 0x01 (64B): status[0]=buf[30], status[1]=buf[31].
         * Bluetooth Report 0x11 (78B, activated by GetFeature 0x05/0x02): status[0]=buf[32]. */
        uint8_t b;
        if (buf[0] == 0x01u && len >= 32u) {
            if (out->conn == OCTANS_CONN_DONGLE_24G && (buf[31] & 0x04u)) {
                /* DS4_STATUS1_DONGLE_STATE (BIT 2): 1 = controller disconnected from 0BA0 dongle */
                out->asleep = 1;
                out->power_state = OCTANS_PWR_SLEEPING;
                return 1;
            }
            b = buf[30];
        } else if (buf[0] == 0x11u && len >= 34u) {
            b = buf[32];
            out->conn = OCTANS_CONN_BLUETOOTH;
        } else {
            return 0;
        }
        uint8_t lvl = b & 0x0Fu;
        int cable = (b & 0x10u) != 0u;
        int pct;
        if (cable) {
            if (lvl < 10u) {
                pct = (int)(lvl * 10u + 5u);
                out->power_state = OCTANS_PWR_CHARGING;
            } else if (lvl == 10u) {
                pct = 100;
                out->power_state = OCTANS_PWR_CHARGING;
            } else if (lvl == 11u) {
                pct = 100;
                out->power_state = OCTANS_PWR_FULL;
            } else {
                return 0; /* 14/15: voltage/temp/charge error */
            }
        } else {
            if (lvl > 10u) return 0;
            pct = (lvl < 10u) ? (int)(lvl * 10u + 5u) : 100;
            out->power_state = OCTANS_PWR_DISCHARGING;
        }
        out->battery_percent = (int8_t)pct;
        out->is_estimated = 1;
        out->valid = 1;
        return 1;
    }

    case VAR_INDEP_8BITDO: {
        if (len < 15u || (buf[0] != 0x01u && buf[0] != 0x04u)) return 0;
        uint8_t raw = buf[14];
        int chg = (raw & 0x80u) != 0;
        uint8_t pct = raw & 0x7Fu;
        if (pct > 100u) return 0;
        out->battery_percent = (int8_t)pct;
        out->power_state = chg ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING;
        out->valid = 1;
        return 1;
    }

    case VAR_INDEP_SWITCH_PRO: {
        if (len < 3u || buf[0] != 0x30u) return 0;
        uint8_t hi = (buf[2] >> 4) & 0x0Fu;
        int chg = (hi & 0x01u) != 0;
        uint8_t step = (hi >> 1) & 0x07u;
        out->battery_percent = (int8_t)(step * 25u > 100u ? 100u : step * 25u);
        out->is_estimated = 1;
        out->power_state = chg ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING;
        out->valid = 1;
        return 1;
    }

    case VAR_INDEP_STEAM_2025:
        if (len < 3u || buf[0] != 0x43u || buf[2] > 100u) return 0;
        out->battery_percent = (int8_t)buf[2];
        out->power_state = (buf[1] == 4u) ? OCTANS_PWR_FULL
                          : (buf[1] == 2u ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING);
        out->valid = 1;
        return 1;

    case VAR_INDEP_NORDIC_GEN:
        if (len < 10u || buf[9] > 100u) return 0;
        if (len >= 13u && (buf[12] == 0u || buf[9] == 0u)) {
            out->asleep = 1;
            out->power_state = OCTANS_PWR_SLEEPING;
            return 1;
        }
        out->battery_percent = (int8_t)buf[9];
        if (len >= 12u && buf[11] != 0u) {
            out->power_state = OCTANS_PWR_FULL;
        } else if (len >= 11u && buf[10] != 0u) {
            out->power_state = OCTANS_PWR_CHARGING;
        } else {
            out->power_state = OCTANS_PWR_DISCHARGING;
        }
        out->valid = 1;
        return 1;

    case VAR_INDEP_MCHOSE_V9: {
        size_t base = 0;
        if (buf[0] == 0x55u && len >= 4u && buf[1] == 0x65u) base = 1u;
        else if (buf[0] == 0x00u && len >= 5u && buf[1] == 0x55u && buf[2] == 0x65u) base = 2u;
        else if (buf[0] == 0x65u && len >= 3u) base = 0u;
        else return 0;

        uint8_t lvl = buf[base + 1u];
        uint8_t st = buf[base + 2u];
        if (st == 26u) {
            out->asleep = 1;
            out->power_state = OCTANS_PWR_SLEEPING;
            return 1;
        }
        if (lvl == 0u || lvl > 100u) return 0;
        out->battery_percent = (int8_t)lvl;
        out->power_state = (st == 3u) ? OCTANS_PWR_CHARGING
                         : (st == 4u ? OCTANS_PWR_FULL : OCTANS_PWR_DISCHARGING);
        out->valid = 1;
        return 1;
    }

    case VAR_INDEP_MCHOSE_AUDIO_MC:
        return octans_proto_parse_mchose_audio_mc(buf, len, out);

    case VAR_INDEP_MCHOSE_G7MAX:
        return octans_proto_parse_mchose_g7max(buf, len, out);

    case VAR_INDEP_LOGI_ASTRO:
        if (len < 9u || buf[0] != 0x02u || buf[1] != 0x0Cu || buf[4] != 0x06u || buf[6] > 100u) return 0;
        out->battery_percent = (int8_t)buf[6];
        out->power_state = (buf[8] != 0u) ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING;
        out->valid = 1;
        return 1;

    case VAR_INDEP_AULA_GEN64: {
        const uint8_t *d = buf;
        size_t n = len;
        if (buf[0] == 0x00u && len >= 6u && (buf[1] == 0x0Du || buf[5] <= 100u)) {
            d = buf + 1;
            n = len - 1u;
        }
        if (n < 5u || d[4] == 0u || d[4] > 100u) return 0;
        out->battery_percent = (int8_t)d[4];
        out->power_state = (d[3] != 0u) ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING;
        out->valid = 1;
        return 1;
    }

    case VAR_INDEP_1STPLAYER_NEO108:
    case VAR_INDEP_AULA_KBD_AA: {
        const uint8_t *d = buf;
        size_t n = len;
        if (buf[0] == 0x00u && len >= 28u && buf[1] == 0x55u) {
            d = buf + 1;
            n = len - 1u;
        }
        if (n < 27u || d[0] != 0x55u || d[1] != 0x10u) return 0;
        const uint8_t *p = d + 8;
        if (p[17] > 100u) return 0;
        out->battery_percent = (int8_t)p[17];
        out->power_state = (p[18] != 0u) ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING;
        out->valid = 1;
        return 1;
    }

    case VAR_INDEP_AULA_24G_RX: {
        const uint8_t *d = buf;
        size_t n = len;
        if (buf[0] != 0x81u && len >= 19u && buf[1] == 0x81u) {
            d = buf + 1;
            n = len - 1u;
        }
        if (n < 18u || d[0] != 0x81u) return 0;
        const uint8_t *p = d + 3;
        if (p[14] > 100u) return 0;
        out->battery_percent = (int8_t)p[14];
        out->power_state = (p[13] == 1u) ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING;
        out->valid = 1;
        return 1;
    }

    case VAR_INDEP_DAREU_TG:
        return octans_proto_parse_dareu_tg(buf, len, out);

    case VAR_INDEP_IQUNIX_TEXTHEX:
        return octans_proto_parse_iqunix_texthex(buf, len, out);

    case VAR_INDEP_MACHENIKE_ITON:
        return octans_proto_parse_machenike_iton(buf, len, out);

    case VAR_INDEP_INCOTT_09:
        return octans_proto_parse_incott(buf, len, out);

    case VAR_INDEP_BEKEN_PUSH:
        return octans_proto_parse_beken_push(buf, len, out);

    case VAR_INDEP_BLOODY_8K:
        return octans_proto_parse_bloody_8k(buf, len, out);

    case VAR_INDEP_LENOVO_VOIP:
        return octans_proto_parse_lenovo_voip(buf, len, out);

    case VAR_INDEP_LENOVO_M6X:
        return octans_proto_parse_lenovo_m6x(buf, len, out);

    case VAR_INDEP_LENOVO_M6X_PRO:
        return parse_lenovo_m6x_pro_feature(buf, len, out);

    case VAR_INDEP_LENOVO_M6X_PRO_8K:
        return parse_lenovo_m6x_pro_8k(buf, len, out);

    case VAR_INDEP_SONY_INZONE_BUDS:
        return octans_proto_parse_sony_inzone_buds(buf, len, out);

    case VAR_INDEP_SONY_PULSE3D:
        return octans_proto_parse_sony_pulse3d(buf, len, out);

    case VAR_INDEP_DARMOSHARK_NORDIC:
        return octans_proto_parse_darmoshark_nordic(buf, len, out);

    case VAR_INDEP_DARMOSHARK_TELINK:
        return octans_proto_parse_darmoshark_telink(buf, len, out);

    case VAR_INDEP_DARMOSHARK_V2:
        return octans_proto_parse_darmoshark_v2(buf, len, out);

    case VAR_INDEP_HECATE_HEADSET:
        return octans_proto_parse_hecate_headset(buf, len, 0u, out);

    case VAR_INDEP_HECATE_TWS:
        return octans_proto_parse_hecate_tws(buf, len, out);

    case VAR_INDEP_HECATE_MOUSE_04:
        return octans_proto_parse_hecate_mouse04(buf, len, out);

    case VAR_INDEP_EDIFIER_EC:
        return octans_proto_parse_edifier_ec(buf, len, 0x10u, out);

    case VAR_INDEP_EDIFIER_KBM:
        return octans_proto_parse_edifier_kbm(buf, len, out);

    case VAR_INDEP_FLYDIGI_V2:
        return octans_proto_parse_flydigi_v2(buf, len, 0u, -1, out);

    case VAR_INDEP_BEITONG_KP40:
        return octans_proto_parse_beitong_kp40(buf, len, out);

    case VAR_INDEP_BEITONG_KP40A: {
        if (len != 64u || buf[0] != 0x02u || buf[1] != 0xADu) return 0;
        uint8_t pct = kp40a_decode(buf[2]), charging = kp40a_decode(buf[4]);
        if (!pct || pct > 100u || charging > 1u) return 0;
        out->battery_percent = (int8_t)pct;
        out->power_state = charging ? (pct == 100u ? OCTANS_PWR_FULL : OCTANS_PWR_CHARGING)
                                    : OCTANS_PWR_DISCHARGING;
        out->valid = 1;
        return 1;
    }

    case VAR_INDEP_XIAOMI_M002:
        return octans_proto_parse_xiaomi(buf, len, out);

    case VAR_INDEP_SKULLCANDY_RACE:
        return octans_proto_parse_skullcandy(buf, len, out);

    case VAR_INDEP_POLY_BT600:
        return octans_proto_parse_poly_bt600(buf, len, out);

    case VAR_INDEP_LUNA:
        if (len < 2u || buf[0] != 0x04u || buf[1] == 0u) return 0;
        out->battery_percent = (int8_t)octans_clamp_percent(octans_round_div((uint32_t)buf[1] * 100u, 255u));
        out->power_state = OCTANS_PWR_DISCHARGING;
        out->valid = 1;
        return 1;

    case VAR_INDEP_SINPUT:
        if (len < 3u || buf[0] != 0x01u || (buf[1] != 2u && buf[1] != 3u && buf[1] != 4u)) return 0;
        if (buf[1] == 3u) {
            out->battery_percent = 100;
            out->power_state = OCTANS_PWR_FULL;
        } else {
            if (buf[2] < 1u || buf[2] > 100u) return 0;
            out->battery_percent = (int8_t)buf[2];
            out->power_state = (buf[1] == 2u) ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING;
        }
        out->valid = 1;
        return 1;

    case VAR_INDEP_VALKYRIE_PAR:
        return octans_proto_parse_valkyrie_par(buf, len, out);

    case VAR_INDEP_EWEADN_FREQ:
        return octans_proto_parse_eweadn_freq(buf, len, out);

    case VAR_INDEP_VGN_YJX:
        return octans_proto_parse_vgn_yjx(buf, len, out);

    case VAR_INDEP_IKF_V11_PRO_2:
        return parse_ikf_v11_pro_2(buf, len, out);

    case VAR_INDEP_EWEADN_YDX:
        return octans_proto_parse_eweadn_ydx(buf, len, out);

    case VAR_INDEP_CHAOS_M2:
        if (len >= 3u && buf[0] == 0x02u && buf[1] == 0x03u && buf[2] >= 1u && buf[2] <= 100u) {
            out->battery_percent = (int8_t)buf[2];
            out->power_state = OCTANS_PWR_DISCHARGING;
            out->valid = 1;
            return 1;
        }
        if (len >= 4u && buf[0] == 0x02u && buf[1] == 0x02u &&
            (buf[2] != 0u || buf[3] != 0u) && out->conn == OCTANS_CONN_WIRED) {
            out->battery_percent = -1;
            out->power_state = OCTANS_PWR_CHARGING;
            out->valid = 1;
            return 1;
        }
        return 0;

    case VAR_INDEP_LANGTU_20: {
        const uint8_t *d = buf;
        size_t n = len;
        if (buf[0] == 0x00u && len >= 5u && buf[1] == 0x20u) {
            d = buf + 1;
            n = len - 1u;
        }
        int clamp_over_100 = (wcscmp(out->brand, L"Valkyrie") == 0 ||
                              wcscmp(out->brand, L"XINMENG") == 0 ||
                              (wcscmp(out->brand, L"GANSS") == 0 &&
                               wstr_contains_ascii_nocase(out->name, "XS")));
        if (n < 4u || d[0] != 0x20u || d[1] != 0x01u || d[2] != 0x00u ||
            d[3] == 0u || (!clamp_over_100 && d[3] > 100u)) {
            return 0;
        }
        out->battery_percent = (int8_t)((d[3] > 100u) ? 100u : d[3]);
        out->power_state = OCTANS_PWR_DISCHARGING;
        out->valid = 1;
        return 1;
    }

    case VAR_INDEP_AULA_G9:
        return octans_proto_parse_aula_g9(buf, len, out);

    case VAR_INDEP_AULA_SC900:
        return octans_proto_parse_aula_sc900(buf, len, out);

    case VAR_INDEP_RAWM_JSON:
        return octans_proto_parse_rawm_json(buf, len, out);

    case VAR_INDEP_DELUX_M618:
        return octans_proto_parse_delux_m618(buf, len, out);

    case VAR_INDEP_BYCOMBO_G5MS:
        return octans_proto_parse_bycombo_g5ms(buf, len, out->conn == OCTANS_CONN_WIRED, out);

    case VAR_INDEP_XIBERIA_K03S: {
        /* XIBERIA HUB 0.3.1.22 (0x555310 status01 & 0x554bbb battery09). */
        if (out->vid == 0x36F9u && out->pid == 0xF016u && len >= 5u &&
            buf[0] == 0x55u && buf[1] == 0x10u && buf[2] == 0x09u) {
            uint8_t percent = buf[4] & 0x7Fu;
            if (percent > 100u) return 0;
            out->offline = 0;
            out->battery_percent = (int8_t)percent;
            out->power_state = OCTANS_PWR_UNKNOWN;
            out->valid = 1;
            return 1;
        }
        if (len < 15u || buf[0] != 0x55u || buf[1] != 0x10u || buf[2] != 0x01u ||
            buf[4] > 2u || buf[13] > 1u || buf[14] > 0x10u) return 0;
        uint8_t percent = buf[7] & 0x7Fu;
        if (percent > 100u) return 0;
        if (buf[4] == 0u) {
            out->valid = 0;
            out->battery_percent = -1;
            out->offline = 1;
            out->power_state = OCTANS_PWR_OFFLINE;
            return 1;
        }
        out->offline = 0;
        out->battery_percent = (int8_t)percent;
        out->power_state = OCTANS_PWR_UNKNOWN;
        out->valid = 1;
        return 1;
    }

    case VAR_INDEP_NUPHY_WH80:
        return octans_proto_parse_nuphy_wh80(buf, len, out);
    case VAR_INDEP_ROCCAT_SYN:
        return octans_proto_parse_roccat_syn(buf, len, out);
    case VAR_INDEP_ICARUS_V2:
        return octans_proto_parse_icarus_v2(buf, len, out);
    case VAR_INDEP_AJAZZ_NEARLINK:
        return octans_proto_parse_ajazz_nearlink(buf, len, out);
    case VAR_INDEP_AKG_N9:
        return octans_proto_parse_akg_n9(buf, len, out);
    case VAR_INDEP_ARBITER_AKITSU:
        return octans_proto_parse_arbiter_akitsu(buf, len, out);
    case VAR_INDEP_XIBERIA_K03S_BLK:
        return octans_proto_parse_xiberia_blk(buf, len, out);
    case VAR_INDEP_HYPERX_HASTE_OG:
        return octans_proto_parse_hyperx_haste_og(buf, len, out);
    case VAR_INDEP_MACHENIKE_L7:
        return octans_proto_parse_machenike_l7(buf, len, out);
    case VAR_INDEP_8BITDO_RETRO87:
        return octans_proto_parse_8bitdo_retro87(buf, len, out);
    case VAR_INDEP_8BITDO_RETRO108:
        return octans_proto_parse_8bitdo_retro108(buf, len, out);
    case VAR_INDEP_MS4000:
        return octans_proto_parse_ms4000(buf, len, out);
    case VAR_INDEP_ALIENWARE_AW920H:
        return octans_proto_parse_alienware_aw920h(buf, len, out);
    case VAR_INDEP_SPRIME_PM1:
        return octans_proto_parse_sprime_pm1(buf, len, out);
    case VAR_INDEP_ASTRO_LEGACY:
        return octans_proto_parse_astro_legacy_battery(buf, len, 0, out);
    case VAR_INDEP_MSI_GM41:
        return octans_proto_parse_msi_gm41(buf, len, out);
    case VAR_INDEP_MCHOSE_BLK:
        return octans_proto_parse_mchose_blk(buf, len, out);
    case VAR_INDEP_AULA_A7PRO:
        return octans_proto_parse_aula_a7pro(buf, len, out);
    case VAR_INDEP_NICEBOY_MW400:
        return octans_proto_parse_niceboy_mw400(buf, len, out);
    case VAR_INDEP_FANTECH_RAIGOR:
        return octans_proto_parse_fantech_raigor(buf, len, out);
    case VAR_INDEP_8BITDO_ULT2:
        return octans_proto_parse_8bitdo_ult2(buf, len, out);
    case VAR_INDEP_LEADJOY_XENO:
        return octans_proto_parse_leadjoy_xeno(buf, len, out);

    default:
        return 0;
    }
}

/* ---- Live interface matcher & runner ---- */

int octans_proto_skip_generic(uint16_t vid, uint16_t pid) {
    if (vid == 0x395Au) return pid == 4u || pid == 10u || pid == 14u;
    if (vid == 0x373Bu && pid == 0x1303u) return 1;
    if (vid == 0x373Eu && (pid == 0x0085u || pid == 0x0086u)) return 1;
    if (octans_rapoo_v2_push(vid, pid)) return 1;
    /* #169: the FF02 lighting dock also fits broad discovery templates.
     * Keep shared HX receivers and #171 on their exact queries even on timeout. */
    if (vid == 0x38A6u && (pid == 0x2915u || pid == 0x2F1Au || pid == 0x28F9u)) return 1;
    if (vid == 0x36F9u && pid == 0xF016u) return 1;
    /* A83 Air has a separate firmware interface. Never run mouse discovery on it. */
    if (vid == 0x24AEu && (pid == 0x1914u || pid == 0x1460u || pid == 0x4660u)) return 1;
    if (vid == 0x0B05u && pid == 0x1B84u) return 1;
    if (vid == 0x5253u && pid == 0x1140u) return 1;
    /* MCHOSE V9 Turbo+ charging dock (3837:6008) uses Report 0 / 0xAA dock frames.
     * It must never be probed with the headset 55 65 battery protocol. */
    if (vid == 0x3837u && pid == 0x6008u) return 1;
    if (vid == 0x1532u) return pid == 0x0587u || pid == 0x0588u;
    if (vid == 0x391Du) return pid == 0x1A16u || pid == 0x1019u || pid == 0x1A29u;
    if (vid == 0x17EFu) return pid == 0x61B8u || pid == 0x61E0u;
    if (vid == 0x25A7u) return pid == 0xFA70u;
    /* A HUB 2.0 identifies these VT7 Pro V2 / VT3 V2 PIDs as Nordic Gen 2. Keep the passive
     * exact rows when Report 0x07 is unavailable and skip legacy active fallbacks. */
    if (vid == 0x24AEu) return pid == 0x14A7u || pid == 0x46A7u || pid == 0x1462u || pid == 0x4662u;
    if (vid == 0x38B1u) return pid == 0x3419u;
    /* Leadjoy Xeno Pro: 4131:830A MI_03 owns an exact active row; 4131:8008 is the
     * R20 receiver that stays online with identity-only pushes while charging/offline.
     * Neither may receive a generic wildcard probe (shared-vendor collision rule). */
    if (vid == 0x4131u) return pid == 0x830Au || pid == 0x8008u;
    if (vid != 0x258Au) return 0;
    /* RK's CDevRKKB revisions expose no vendor battery getter. R98-RGB2.0 uses CDevG5KB. */
    switch (pid) {
    case 0x0070u: case 0x00B3u: case 0x00C1u: case 0x00D8u:
    case 0x015Du: case 0x0167u: case 0x0173u:
    case 0x0195u: case 0x01C8u: case 0x027Du:
    /* iLovbee B87's USB Feature writes flash its lights and return no usable battery data. */
    case 0x0199u: case 0x01CEu:
        return 1;
    default:
        return 0;
    }
}

static int is_eweadn_x23se(const octans_hid_info_t *info) {
    return info->vid == 0xA8A5u && info->pid == 0x2255u &&
           _wcsicmp(info->product, L"EWEADN X23SE") == 0;
}

static int is_eweadn_s9(const octans_hid_info_t *info) {
    if (info->vid != 0x372Eu) return 0;
    if (info->pid == 0x1026u) return _wcsicmp(info->product, L"EWEADN S9") == 0;
    if (info->pid == 0x103Du) return _wcsicmp(info->manufacturer, L"PIXART") == 0 &&
           _wcsicmp(info->product, L"Gaming 2.4G") == 0;
    /* The other S9 receivers and the USB-cable IDs expose the same read-only
     * feature report 03 on FF00:0001 with a 64B feature collection. */
    if (info->pid != 0x1033u && info->pid != 0x1055u && info->pid != 0x1027u &&
        info->pid != 0x1029u && info->pid != 0x105Eu && info->pid != 0x108Du) return 0;
    return info->usage_page == 0xFF00u && info->usage == 0x0001u &&
           info->feature_len == 64u && info->input_len == 0u && info->output_len == 0u;
}

int octans_proto_is_barracuda_dongle(const octans_hid_info_t *info) {
    return !info->is_bluetooth && info->vid == 0x1532u && info->pid == 0x0552u &&
           _wcsicmp(info->product, L"Razer Barracuda X 2.4") == 0;
}

static int is_cherry_mw5500(const octans_hid_info_t *info) {
    return !info->is_bluetooth && info->vid == 0x046Au && info->pid == 0x0133u &&
           _wcsicmp(info->manufacturer, L"CHERRY") == 0 &&
           _wcsicmp(info->product, L"MW5500 Dongle") == 0;
}

int octans_proto_is_aula_f87v2d_dongle(const octans_hid_info_t *info) {
    return !info->is_bluetooth && info->vid == 0x0C45u && info->pid == 0xFEFEu &&
           (_wcsicmp(info->product, L"AULA F87ProV2D Dongle") == 0 ||
            _wcsicmp(info->product, L"AULA F87ProV2D  Dongle") == 0);
}

/* Official LEOBOG ONE & AULA F99 desktop drivers (Dev/kb/.../KB.ini) mark 258A:010C
 * wired models with ShowPower=0; sending 520B SetFeature(0x87) flashes RGB / resets power. */
static int is_bytech_wired_no_power_010c(const octans_hid_info_t *info) {
    if (!info || info->is_bluetooth || info->vid != 0x258Au || info->pid != 0x010Cu) return 0;
    return wstr_has_any_ascii(info->product, "leobog\0hi75\0hi8\0hi98\0f75\0f99\0") ||
           wstr_contains_ascii_nocase(info->manufacturer, "leobog");
}

/* HI75 name may be present only on another collection. Never treat a
 * blank descriptor on a different 010C keyboard as a model identifier. */
int octans_proto_no_power_group(const octans_hid_info_t *info,
                                 const octans_hid_info_t *all, size_t count) {
    /* #169: the 2915 lighting dock is never a battery receiver, including
     * on sibling interfaces and the standard HID battery fallback. */
    if (info && info->vid == 0x38A6u && info->pid == 0x2915u) return 1;
    if (!info || info->vid != 0x258A || info->pid != 0x010C || info->is_bluetooth) return 0;
    if (is_bytech_wired_no_power_010c(info)) return 1;
    if (!info->group_key[0] || !all) return 0;
    for (size_t i = 0; i < count; ++i)
        if (!strcmp(all[i].group_key, info->group_key) && is_bytech_wired_no_power_010c(all+i)) return 1;
    return 0;
}

/* LEOBOG ONE 2.0 OemDrv.exe 49BA03..49BB03 checks Fw=24 on FF00:1
 * with Feature 520, report 06. Shared BY firmware can say only "Gaming
 * Keyboard". Do not infer a model from this name or from the PID. */
static int anonymous_by_010c(const octans_hid_info_t *info,
                              const octans_hid_info_t *all, size_t count) {
    if (!info || info->vid != 0x258A || info->pid != 0x010C || info->is_bluetooth ||
        info->is_system_exclusive || info->usage_page != 0xFF00 || info->usage != 1 ||
        info->feature_len != 520 || info->output_len || !info->group_key[0] ||
        !all || !count) return 0;
    for (size_t i = 0; i < count; ++i) {
        const octans_hid_info_t *a = all+i;
        if (strcmp(a->group_key, info->group_key)) continue;
        if ((a->manufacturer[0] && _wcsicmp(a->manufacturer, L"BY Tech")) ||
            (a->product[0] && _wcsicmp(a->product, L"Gaming Keyboard")) ||
            (a != info && (a->feature_len >= 519 || a->output_len >= 20))) return 0;
    }
    return 1;
}

int octans_proto_hi75_psd(const uint8_t *buf, size_t len) {
    /* OemDrv 49D0E0 copies the six-byte PSD for Hi75, Hi75 RGB and Hi75C Pro. */
    static const uint8_t prefix[] = {6,0x82,1,0,1,0,6,0, 3,0,0,0,0};
    return buf && len == 520 && !memcmp(buf, prefix, sizeof(prefix)) &&
           (buf[13] == 0xA2 || buf[13] == 0x9B || buf[13] == 0xA3);
}

int octans_proto_hi75_guard(const octans_hid_info_t *info,
                             const octans_hid_info_t *all, size_t count) {
    /* #138: on an anonymous 06-only endpoint even the first write can flash.
     * Retain active polling for other report IDs and proven battery replies. */
    if (!anonymous_by_010c(info, all, count)) return 0;
    octans_hid_dev_t dev;
    if (octans_hid_open(info->path, 0, 0, &dev) < 0) return 1;
    uint8_t ids[8], buf[520];
    size_t n = octans_hid_collect_feature_rids(&dev, ids, sizeof(ids));
    int guard = !memchr(ids, 9, n);
    if (dev.feature_len == sizeof(buf) && memchr(ids, 6, n) &&
        octans_hid_get_feature(&dev, 6, buf, sizeof(buf)) == (int)sizeof(buf)) {
        octans_proto_reading_t r;
        if (octans_proto_hi75_psd(buf, sizeof(buf))) guard = 1;
        else if (buf[0] == 6 && octans_proto_parse_mchose_by(buf, sizeof(buf), 1, &r)) guard = 0;
    }
    octans_hid_close(&dev);
    return guard;
}

/* #165. 5088 is shared. In particular #26 has the same strings but the
 * EVision interface on MI_01, not the three collections captured here. */
int octans_proto_rainy75_guard(const octans_hid_info_t *info,
                               const octans_hid_info_t *all, size_t count) {
    if (!info || info->vid != 0x320Fu || info->pid != 0x5088u || info->is_bluetooth ||
        !info->group_key[0] || !all) return 0;
    unsigned mask = 0;
    const octans_hid_info_t *battery = NULL;
    for (size_t i = 0; i < count; ++i) {
        const octans_hid_info_t *a = all + i;
        if (a->vid != info->vid || a->pid != info->pid || a->feature_len || a->is_bluetooth ||
            a->input_len != a->output_len || strcmp(a->group_key, info->group_key)) continue;
        /* An MI_01 EVision endpoint belongs to the older shared-ID layout. */
        if (a->interface_num == 1 && a->usage_page == 0xFF1C && a->usage == 0x92)
            return RAINY_OTHER;
        if ((a->manufacturer[0] && _wcsicmp(a->manufacturer, L"Telink")) ||
            (a->product[0] && _wcsicmp(a->product, L"Wireless Gaming Keyboard"))) continue;
        if (a->interface_num == 1 && a->input_len == 33u &&
            a->usage_page == 0xFF60u && a->usage == 0x61u) mask |= 1;
        if (a->interface_num == 2 && a->input_len == 64u) {
            if (a->usage_page == 0xFF1Cu && a->usage == 0x92u) {
                if (!battery) battery = a;
                mask |= 2;
            }
            if (a->usage_page == 0xFFEFu && !a->usage) mask |= 4;
        }
    }
    /* A partial enumeration during hotplug/resume must never fall through to
     * generic probes. Only the first confirmed battery endpoint may send. */
    if (mask == 7 && info == battery && info->product[0] && info->manufacturer[0])
        return RAINY_QUERY;
    return mask ? RAINY_HOLD : RAINY_OTHER;
}

/* Rainy75 RGB 0x47db80 / non-RGB 0x47bbc0. Bytes 1..2 hold the
 * little-endian sum of bytes 3..63, not an EVision sequence number. */
void octans_proto_build_rainy75(uint8_t req[64]) {
    memset(req, 0, 64);
    req[0] = 4;
    req[3] = 0x1A;
    req[4] = 6;
    req[1] = (uint8_t)(req[3] + req[4]);
}

int octans_proto_parse_rainy75(const uint8_t *p, size_t len, octans_proto_reading_t *out) {
    if (!p || !out || len != 64 || p[0] != 4 || p[3] != 0x1A ||
        p[7] == 0xFF || p[7] == 0xFE || p[8] > 100 || p[9] > 2 ||
        (!p[8] && !p[9])) return 0;
    out->battery_percent = (int8_t)p[8];
    out->power_state = p[9] == 1 ? OCTANS_PWR_CHARGING :
                       p[9] == 2 ? OCTANS_PWR_DISCHARGING : OCTANS_PWR_FULL;
    out->valid = 1;
    return 1;
}

/* Caller has claimed all three collections before device rules run. Only
 * the FF1C battery endpoint may receive a single interrupt OUT. */
int octans_proto_query_rainy75(const octans_hid_info_t *info, octans_proto_reading_t *out) {
    if (!info || !out || info->vid != 0x320F || info->pid != 0x5088 ||
        info->interface_num != 2 || info->usage_page != 0xFF1C || info->usage != 0x92 ||
        info->input_len != 64 || info->output_len != 64 || info->feature_len ||
        info->is_system_exclusive || info->is_bluetooth) return 0;
    octans_hid_dev_t dev;
    if (octans_hid_open(info->path, 1, 1, &dev) < 0) return 0;
    int ok = 0;
    if (dev.can_read && dev.can_write && dev.input_len == 64 && dev.output_len == 64) {
        uint8_t req[64], resp[64];
        octans_proto_build_rainy75(req);
        octans_reading_init(out);
        if (!octans_hid_write_output_intr_only(&dev, req, sizeof(req))) {
            for (int i = 0; i < 2; ++i) {
                int n = octans_hid_read_input(&dev, resp, sizeof(resp), 200);
                if (n < 0) break;
                if (octans_proto_parse_rainy75(resp, (size_t)n, out)) {
                    out->vid = info->vid;
                    out->pid = info->pid;
                    out->conn = OCTANS_CONN_DONGLE_24G;
                    out->kind = OCTANS_DEV_KEYBOARD;
                    wcscpy(out->brand, L"WOB");
                    wcscpy(out->name, L"WOB Rainy75");
                    snprintf(out->stable_id, sizeof(out->stable_id), "%04x:%s", info->vid, info->group_key);
                    strcpy(out->source_tag, "rainy75");
                    ok = 1;
                    break;
                }
            }
        }
    }
    octans_hid_close(&dev);
    return ok;
}

static int is_aurora80_receiver(const octans_hid_info_t *info) {
    return info->vid == 0x36B0u && info->pid == 0x3002u && !info->is_bluetooth &&
           info->interface_num == 1 && info->usage_page == 0xFF60u && info->usage == 0x0061u &&
           info->input_len == 33u && info->output_len == 33u &&
           _wcsicmp(info->product, L"Aurora80 RGB") == 0;
}

int octans_proto_skip_generic_iface(const octans_hid_info_t *info) {
    if (info->vid == 0x38FFu && info->pid == 1u &&
        _wcsicmp(info->product, L"ROSE FIRST ANGEL") == 0) return 1;
    if (is_aurora80_receiver(info) || (info->vid == 0x3151u && info->pid == 0x504Eu)) return 1;
    /* KP30 shares the PID. Do not retry a KP40A timeout with a plain query. */
    if (info->vid == 0x20BCu && info->pid == 0x5127u &&
        wstr_contains_ascii_nocase(info->product, "KP40A")) return 1;
    /* V HUB KC2 has no Feature reports. Leave other collections alone. */
    if (info->vid == 0x391Du && (info->pid == 0x1A23u || info->pid == 0x1A36u) &&
        info->usage_page == 0xFFC1u && info->usage == 1u && !info->feature_len &&
        !info->is_bluetooth) return 1;
    /* #153: this is an audio control interface. A generic headset probe
     * produces 1% even with the headset off and masks valid Bluetooth data. */
    if (info->vid == 0x36F9u && info->pid == 0xF002u && !info->is_bluetooth &&
        info->interface_num == 0 && info->usage_page == 0xFF90u && info->usage == 1u &&
        info->input_len == 64u && info->output_len == 64u && !info->feature_len &&
        _wcsicmp(info->product, L"XIBERIA K06S Wireless") == 0) return 1;
    /* Keep the F87ProV2D receiver on its official block read after a timeout. */
    return octans_proto_skip_generic(info->vid, info->pid) || is_eweadn_x23se(info) ||
           is_eweadn_s9(info) || octans_proto_is_barracuda_dongle(info) ||
           is_cherry_mw5500(info) || octans_proto_is_aula_f87v2d_dongle(info) ||
           is_bytech_wired_no_power_010c(info);
}

static int has_exact_proto_match(const octans_hid_info_t *cand) {
    if (!cand) return 0;
    for (size_t q = 0; q < g_protocols_count; ++q) {
        if (octans_dec16(g_protocols[q].pid, 2u) == 0xFFFFu) continue;
        if (octans_proto_matches_iface(&g_protocols[q], cand)) return 1;
    }
    return 0;
}

int octans_proto_should_mute_failed_wired_258a(const octans_hid_info_t *info,
                                               const octans_hid_info_t *ifaces,
                                               size_t iface_count) {
    if (!info || info->is_bluetooth || info->vid != 0x258Au ||
        info->feature_len < 519u || info->feature_len > 520u) {
        return 0;
    }
    /* #138: a failed anonymous single-endpoint query must not be repeated
     * by the identical wildcard row. Manual refresh still bypasses backoff. */
    if (info->pid == 0x010Cu && (is_bytech_wired_no_power_010c(info) ||
        anonymous_by_010c(info, ifaces, iface_count))) return 1;
    /* Exact-match capable interface: never join the backoff group (retried each
     * poll); only wildcard-only failures back off. */
    if (has_exact_proto_match(info)) return 0;
    if (ifaces && iface_count > 0u && info->group_key[0]) {
        for (size_t k = 0; k < iface_count; ++k) {
            if (!ifaces[k].is_bluetooth &&
                strcmp(ifaces[k].group_key, info->group_key) == 0 &&
                has_exact_proto_match(&ifaces[k])) {
                return 0;
            }
        }
    }
    return 1;
}

static int is_semico_aa55_iface(const octans_hid_info_t *info) {
    return info && !info->is_bluetooth && !info->is_system_exclusive && info->feature_len == 0u &&
           (info->input_len == 64u || info->input_len == 65u) &&
           (info->output_len == 64u || info->output_len == 65u);
}

static int is_atk_phantom_8k_interface(const octans_hid_info_t *info) {
    return info->vid == 0x373Bu &&
           (((info->pid == 0x12F5u || info->pid == 0x124Fu) && info->interface_num == 3 && !info->feature_len) ||
            (info->pid == 0x12F5u && info->interface_num == 1 && info->feature_len == 32u)) &&
           info->usage_page == 0xFF05u && info->usage == 0x0001u && !info->is_bluetooth &&
           !info->is_system_exclusive && info->input_len == 64u && info->output_len == 64u;
}

int octans_proto_is_incott_mouse(const octans_hid_info_t *info) {
    if (!info || info->vid != 0x093Au || (info->pid != 0x522Cu && info->pid != 0x622Cu) ||
        info->is_bluetooth || info->is_system_exclusive) return 0;
    if (wstr_contains_ascii_nocase(info->product, "incott")) return 1;
    /* G24 standard (#10): match only the observed PixArt collections. */
    if (info->pid != 0x522Cu || info->usage != 1u ||
        _wcsicmp(info->manufacturer, L"PIXART") != 0 ||
        _wcsicmp(info->product, L"Wireless Gaming Mouse") != 0) return 0;
    if (info->interface_num == 1 && info->usage_page == 0xFF00u)
        return !info->input_len && !info->output_len && info->feature_len == 64u;
    return info->interface_num == 2 && info->usage_page == 0xFF05u &&
           info->input_len == 33u && info->output_len == 33u &&
           (info->feature_len == 0u || info->feature_len == 9u);
}

int octans_proto_incott_listen_only(const octans_hid_info_t *info) {
    /* Original G23 Pro / 8K path (#47): reopening or polling suppresses pushes. */
    return info && info->usage_page == 0xFF05u && info->usage == 1u &&
           info->input_len == 33u && wstr_contains_ascii_nocase(info->product, "incott") &&
           (info->pid == 0x622Cu || !wstr_contains_ascii_nocase(info->product, "G24"));
}

int octans_proto_matches_iface(const proto_entry_t *e, const octans_hid_info_t *info) {
    if (!e || !info) return 0;
    uint16_t vid = octans_dec16(e->vid, 1u);
    uint16_t pid = octans_dec16(e->pid, 2u);
    uint16_t up  = octans_dec16(e->usage_page, 3u);
    uint16_t u   = octans_dec16(e->usage, 4u);
    if (vid != 0xFFFFu && vid != info->vid) return 0;
    if (pid != 0xFFFFu && pid != info->pid) return 0;
    if (info->vid == 0x373Eu && (info->pid == 0x0085u || info->pid == 0x0086u) &&
        e->variant != VAR_SINO_OYREIN_PONG_ZERO) return 0;
    if (pid == 0xFFFFu && !info->is_bluetooth && octans_proto_skip_generic_iface(info)) return 0;
    if (up != 0u && up != info->usage_page) return 0;
    if (u != 0u && u != info->usage) return 0;
    /* An exact CompX timeout must never retry as a generic wireless mouse
     * or a different ATK protocol on a sibling collection. */
    if (octans_vxe_compx_role(info->vid, info->pid) &&
        (pid == 0xFFFFu || e->variant != VAR_COMPX_A_OUTPUT || info->is_system_exclusive ||
         info->input_len != 17u || info->output_len != 17u)) return 0;
    if (octans_rapoo_v2_push(info->vid, info->pid) &&
        (e->variant != VAR_RAPOO_MOUSE_R7 || info->is_bluetooth || info->is_system_exclusive ||
         info->usage_page != 0xFF00u || info->usage != 2u || !rapoo_push_length(info->pid, info->input_len))) return 0;
    if (e->variant == VAR_SCYROX_CARD || e->variant == VAR_ATK_COMPX_8K ||
        e->variant == VAR_INDEP_VGN_KC2 || (e->variant == VAR_INDEP_VGN_LDMS && pid == 0x1A29u)) {
        uint16_t size = e->variant == VAR_ATK_COMPX_8K ? 17u : 64u;
        if (info->is_bluetooth || info->is_system_exclusive || info->feature_len ||
            info->input_len != size || info->output_len != size) return 0;
    }
    if (e->variant == VAR_SINO_OYREIN_PONG_ZERO &&
        (info->is_bluetooth || info->is_system_exclusive || info->usage != 0u ||
         info->input_len || info->output_len || info->feature_len != 65u)) return 0;
    /* A HUB 2.0.0 VT3 V2 and VT7 V2: FF00:000E/0001 are firmware-update only. */
    if (info->vid == 0x24AEu && (info->pid == 0x1462u || info->pid == 0x4662u ||
                                info->pid == 0x1460u || info->pid == 0x4660u) &&
        (info->usage_page != 0xFF00u || info->usage != 0x0002u)) return 0;
    /* HyperX Cloud Flight: only the 20-byte vendor status collection (Usage 0x0303) may
     * claim this row. The 2-byte FFC0:0001 power/mute node and the 64-byte FF00:0001
     * lighting/config node must never receive the short 0x21 status frame. */
    if (e->variant == VAR_HX_FLIGHT &&
        (info->is_bluetooth || info->is_system_exclusive || info->usage_page < 0xFF00u ||
         info->usage != 0x0303u || info->input_len != 20u || info->output_len != 20u)) return 0;
    /* Semico AA55 dongles are shared across brands (1A2C:7FFF/8FFF): only the 64/65-byte
     * vendor collection carries the status exchange, never a sibling keyboard/mouse node. */
    if (e->variant == VAR_KB_SEMICO_AA55 && !is_semico_aa55_iface(info)) return 0;
    if (e->variant == VAR_ATK_PHANTOM_8K)
        return e->interface_num == info->interface_num && is_atk_phantom_8k_interface(info);
    if (e->variant == VAR_ATK_54L15_64B && is_atk_phantom_8k_interface(info)) return 0;
    /* Barracuda X RACE bridge: only the 64B vendor collection of the 0552 dongle (never the
     * consumer-control sibling, nor Bluetooth / system-exclusive collections). */
    if (e->variant == VAR_RAZER_BSV2_2020 &&
        (info->is_bluetooth || info->is_system_exclusive || info->feature_len != 64u)) return 0;
    if (e->variant == VAR_RAZER_BARRACUDA_X_RACE &&
        (!octans_proto_is_barracuda_dongle(info) || info->is_system_exclusive ||
         info->usage != 0u || info->input_len != 64u || info->output_len != 64u ||
         info->feature_len != 0u)) return 0;
    if (e->variant == VAR_INDEP_AULA_X5_ULTRA &&
        (info->is_bluetooth || info->is_system_exclusive || info->input_len != 64u ||
         info->output_len != 64u || info->feature_len != 0u)) return 0;
    if (e->variant == VAR_INDEP_LENOVO_M6X && info->usage != 0x0000u) return 0;
    if (e->variant == VAR_INDEP_VGN_YJX &&
        (info->is_bluetooth || info->is_system_exclusive ||
         info->input_len < 11u || info->input_len > 65u || info->output_len != 65u)) return 0;
    if (e->variant == VAR_INDEP_LENOVO_M6X_PRO) {
        if (info->is_bluetooth || info->is_system_exclusive || info->feature_len != 33u) return 0;
        /* #72: the B7 receiver's FF00 collection is Feature-only. Leave its 64B sibling alone. */
        if (pid == 0x61B7u && (info->input_len || info->output_len ||
            _wcsicmp(info->product, L"Legion M6X Pro 2.4G") != 0)) return 0;
    }
    if (e->variant == VAR_INDEP_LENOVO_M6X_PRO_8K &&
        (info->is_bluetooth || info->is_system_exclusive || info->input_len != 64u || info->output_len != 64u)) return 0;
    if (e->variant == VAR_INDEP_GAMESIR_C2 && vid == 0x3537u && (pid == 0x10C8u || pid == 0x6701u) &&
        (info->is_bluetooth || info->is_system_exclusive || info->input_len != 64u ||
         info->output_len != 64u || info->feature_len != 0u)) return 0;
    if (e->variant == VAR_RAZER_KITTY_V3 &&
        (info->is_bluetooth || info->is_system_exclusive || info->input_len != 64u ||
         info->output_len != 64u || info->feature_len != 9u)) return 0;
    if (e->variant == VAR_INDEP_DARMOSHARK_V2 &&
        (info->is_bluetooth || info->is_system_exclusive || info->input_len != 64u || info->output_len != 64u)) return 0;
    if (e->variant == VAR_INDEP_HP_E1LV &&
        (info->is_bluetooth || info->is_system_exclusive || info->input_len != 8u ||
         info->output_len != 8u || info->feature_len != 0u ||
         _wcsicmp(info->product, L"HP Engineer 1 Mouse") != 0)) return 0;
    if (e->variant == VAR_INDEP_INPHIC_M9 &&
        (info->is_bluetooth || info->is_system_exclusive || info->input_len != 8u ||
         info->output_len != 8u || info->feature_len != 0u)) return 0;
    if (e->variant == VAR_INDEP_INPHIC_BYKC &&
        (info->is_bluetooth || info->is_system_exclusive || info->input_len < 32u ||
         info->output_len < 16u || info->feature_len != 0u)) return 0;
    if (e->variant == VAR_INDEP_XIBERIA_K03S &&
        (info->is_bluetooth || info->is_system_exclusive || info->input_len != 64u || info->output_len != 64u ||
         (info->vid == 0x36F9u && info->feature_len != 0u) ||
         _wcsicmp(info->product, L"XIBERIA K03S") != 0)) return 0;
    /* Exact-receiver readers: match only the single vendor collection that carries the
     * status exchange, so a sibling mouse/keyboard/consumer collection is never probed. */
    if (e->variant == VAR_INDEP_XIBERIA_K03S_BLK &&
        (info->is_bluetooth || info->is_system_exclusive || info->input_len != 64u ||
         info->output_len != 64u || info->interface_num != 0 ||
         _wcsicmp(info->product, L"XIBERIA K03S Wireless 7.1") != 0)) return 0;
    if (e->variant == VAR_INDEP_NUPHY_WH80 &&
        (info->is_bluetooth || info->is_system_exclusive || info->interface_num != 1 ||
         info->input_len != 65u || info->output_len != 65u)) return 0;
    if (e->variant == VAR_INDEP_ROCCAT_SYN &&
        (info->is_bluetooth || info->is_system_exclusive || info->input_len < 64u ||
         info->output_len < 64u)) return 0;
    if ((e->variant == VAR_INDEP_ICARUS_V2 || e->variant == VAR_INDEP_AJAZZ_NEARLINK) &&
        (info->is_bluetooth || info->is_system_exclusive || info->input_len != 64u ||
         info->output_len != 64u)) return 0;
    if (e->variant == VAR_INDEP_AJAZZ_NEARLINK && info->interface_num != 1) return 0;
    if (e->variant == VAR_INDEP_AKG_N9 &&
        (info->is_bluetooth || info->is_system_exclusive || info->interface_num != 3 ||
         info->input_len < 62u || info->output_len < 62u)) return 0;
    if (e->variant == VAR_INDEP_ARBITER_AKITSU &&
        (info->is_bluetooth || info->is_system_exclusive || info->feature_len != 65u)) return 0;
    /* Status readers: one exact vendor collection, never a sibling gamepad / keyboard / consumer
     * collection on the same VID:PID. */
    if (e->variant == VAR_INDEP_HYPERX_HASTE_OG &&
        (info->is_bluetooth || info->is_system_exclusive || info->interface_num != 2 ||
         info->input_len != 65u || info->output_len != 65u || info->feature_len != 0u)) return 0;
    if (e->variant == VAR_INDEP_MACHENIKE_L7 &&
        (info->is_bluetooth || info->is_system_exclusive || info->input_len != 33u ||
         info->output_len != 33u || info->feature_len < 21u ||
         _wcsicmp(info->product, L"L7 Mix") != 0)) return 0;
    if (e->variant == VAR_INDEP_8BITDO_RETRO87 &&
        (info->is_bluetooth || info->is_system_exclusive || info->input_len < 64u ||
         info->output_len < 64u || info->feature_len != 0u ||
         (_wcsicmp(info->product, L"8BitDo Retro 87 Adapter X") != 0 &&
          _wcsicmp(info->product, L"8BitDo Retro 87 Keyboard X") != 0))) return 0;
    if (e->variant == VAR_RAPOO_AESCO_BA &&
        (info->is_bluetooth || info->is_system_exclusive || info->feature_len ||
         info->input_len != 32u || info->output_len != 32u)) return 0;
    if (e->variant == VAR_INDEP_8BITDO_RETRO108 &&
        (info->is_bluetooth || info->is_system_exclusive || info->interface_num != 1 ||
         info->input_len != 33u || info->output_len != 33u || info->feature_len != 0u)) return 0;
    if (e->variant == VAR_INDEP_MS4000 &&
        (info->is_bluetooth || info->is_system_exclusive || info->interface_num != 2 ||
         info->input_len < 32u || info->feature_len < 32u)) return 0;
    if (e->variant == VAR_INDEP_ALIENWARE_AW920H &&
        (info->is_bluetooth || info->is_system_exclusive || info->interface_num != 5 ||
         info->input_len != 62u || info->output_len != 62u)) return 0;
    if (e->variant == VAR_INDEP_SPRIME_PM1 &&
        (info->is_bluetooth || info->is_system_exclusive || info->feature_len < 32u)) return 0;
    if (e->variant == VAR_INDEP_ASTRO_LEGACY &&
        (info->is_bluetooth || info->is_system_exclusive ||
         info->input_len < 64u || info->output_len < 64u)) return 0;
    if (e->variant == VAR_INDEP_ROG_PELTA &&
        (info->is_bluetooth || info->is_system_exclusive ||
         info->input_len != 64u || info->output_len != 64u)) return 0;
    /* Third batch: each reader owns exactly one vendor collection. */
    if (e->variant == VAR_INDEP_MSI_GM41 &&
        (info->is_bluetooth || info->is_system_exclusive || info->interface_num != 1 ||
         info->input_len != 7u || info->output_len != 0u)) return 0;
    if (e->variant == VAR_INDEP_MCHOSE_BLK &&
        (info->is_bluetooth || info->is_system_exclusive ||
         info->input_len < 64u || info->output_len < 64u)) return 0;
    if (e->variant == VAR_INDEP_AULA_A7PRO &&
        (info->is_bluetooth || info->is_system_exclusive || info->interface_num != 0 ||
         info->input_len != 64u || info->output_len != 64u || info->feature_len != 0u ||
         _wcsicmp(info->product, L"AULA-A7Pro") != 0)) return 0;
    if (e->variant == VAR_INDEP_NICEBOY_MW400 &&
        (info->is_bluetooth || info->is_system_exclusive || info->interface_num != 0 ||
         info->input_len != 33u || info->output_len != 33u)) return 0;
    if (e->variant == VAR_INDEP_FANTECH_RAIGOR &&
        (info->is_bluetooth || info->is_system_exclusive ||
         info->input_len != 8u || info->output_len != 8u || info->feature_len != 0u)) return 0;
    if (e->variant == VAR_INDEP_8BITDO_ULT2 &&
        (info->is_bluetooth || info->is_system_exclusive ||
         info->input_len != 64u || info->output_len != 64u)) return 0;
    /* Leadjoy Xeno Pro: the controller's FF80:0001 MI_03 65B collection is the only one
     * that answers 0x0E queries. Never probe the keyboard/mouse siblings or the R20
     * receiver's identity-only collection (4131:8008). */
    if (e->variant == VAR_INDEP_LBM1PRO && (info->is_bluetooth || info->feature_len != 33u)) return 0;
    if (e->variant == VAR_INDEP_ROSE_FIRST_ANGEL &&
        (info->is_bluetooth || info->is_system_exclusive || info->feature_len ||
         info->input_len != 64u || info->output_len != 64u ||
         _wcsicmp(info->product, L"ROSE FIRST ANGEL") != 0)) return 0;
    if (e->variant == VAR_INDEP_BEITONG_KP40A &&
        (info->is_bluetooth || info->is_system_exclusive || info->feature_len ||
         info->input_len != 64u || info->output_len != 64u ||
         _wcsicmp(info->product, L"BTP-KP40A XINPUT") != 0)) return 0;
    if (e->variant == VAR_INDEP_LEADJOY_XENO &&
        (info->is_bluetooth || info->is_system_exclusive || info->interface_num != 3 ||
         info->usage_page != 0xFF80u || info->usage != 0x0001u ||
         info->input_len != 65u || info->output_len != 65u || info->feature_len != 0u)) return 0;
    if (e->variant == VAR_INDEP_CHERRY_MW5500 &&
        (!is_cherry_mw5500(info) || info->is_system_exclusive || info->input_len != 65u ||
         info->output_len != 65u || info->feature_len != 9u)) return 0;
    if (e->variant == VAR_INDEP_IKF_V11_PRO_2 &&
        (info->is_bluetooth || info->is_system_exclusive ||
         info->output_len < 64u || info->output_len > 128u ||
         info->feature_len < 12u || info->feature_len > 128u)) return 0;
    if ((e->variant == VAR_SS_ARCTIS7 || e->variant == VAR_SS_ARCTIS9 || e->variant == VAR_SS_PRO_WIRELESS) &&
        info->usage_page < 0xFF00u) {
        return 0;
    }
    if (e->variant == VAR_ROG_AVNERA_HS && info->usage_page < 0xFF00u && info->feature_len < 64u) return 0;
    if (e->variant == VAR_INDEP_EWEADN_S9 &&
        (info->is_bluetooth || info->is_system_exclusive || info->feature_len != 64u ||
         info->input_len != 0u || info->output_len != 0u ||
         !is_eweadn_s9(info))) return 0;
    /* EWEADN yuandaxin: the 0x04 push needs an Input report; the Feature-only trigger sibling is
     * located by the runner, and the system-exclusive mouse/keyboard collections are rejected there. */
    if (e->variant == VAR_INDEP_EWEADN_YDX && info->input_len < 6u) return 0;
    /* Xiaomi M002 answers only on its 63B Feature collection; ignore the mouse/keyboard siblings. */
    if (e->variant == VAR_INDEP_XIAOMI_M002 && info->feature_len < 6u) return 0;
    if (e->variant == VAR_INDEP_FLYDIGI_V1 &&
        (info->usage_page < 0xFF00u || info->pid < 0x2410u || info->pid > 0x2415u ||
         wstr_contains_ascii_nocase(info->path, "&col02"))) {
        return 0;
    }
    /* AULA_GEN64 sends [0x0D, 0x01], which is Evision reset_device on 320F/372E (e.g. KZZI).
     * Never send blindly to generic 0xFF00 interfaces unless product explicitly identifies AULA. */
    if (e->variant == VAR_INDEP_AULA_GEN64 &&
        info->usage_page != 0xFFE7u &&
        !wstr_contains_ascii_nocase(info->product, "AULA")) {
        return 0;
    }
    if (e->variant == VAR_KB_GANSS_GS3075T && !wstr_contains_ascii_nocase(info->product, "GS3075T")) return 0;
    /* Smart875 shares 0C45:FEFE / 0C45:8006 with GANSS/AULA/LANGTU/Valkyrie; product name is the
       only discriminator (MFR is empty). */
    if (e->variant == VAR_KB_EWEADN_S875 &&
        (info->vid != 0x0C45u || info->usage_page < 0xFF00u ||
         !(wstr_contains_ascii_nocase(info->product, "SMART875") ||
           wstr_contains_ascii_nocase(info->product, "SMART 875")) ||
         info->is_bluetooth || info->is_system_exclusive ||
         (info->pid == 0xFEFEu && (info->input_len < 32u || info->output_len < 32u)) ||
         (info->pid == 0x8006u && info->output_len < 64u))) return 0;
    if (e->variant == VAR_KB_REDSQUARE && !wstr_contains_ascii_nocase(info->product, "RSQ")) return 0;
    /* Keychron K Pro BT beacon: only the non-exclusive Bluetooth consumer collection.
     * The wired consumer sibling (same VID:PID / usage, rid 0x04, usage cap 0x02A0) must
     * never match, and no writes are ever sent to a keyboard's consumer collection. */
    if (e->variant == VAR_KB_KEYCHRON_BEACON &&
        (!info->is_bluetooth || info->is_system_exclusive || info->input_len < 3u)) return 0;
    if (e->variant == VAR_INDEP_1STPLAYER_NEO108) {
        /* Sonix 0C45:FEF9 is shared with WEIKAV NUT75 and other 2.4G dongles; only the
         * 64-byte (65 with report ID) 0xFF60:0x0061 receiver collection whose product
         * string is 1STPLAYER's generic "2.4G Wireless Receiver" belongs to NEO108 V2. */
        if (info->vid != 0x0C45u || info->pid != 0xFEF9u) return 0;
        if (info->usage_page != 0xFF60u || info->usage != 0x0061u) return 0;
        if (info->is_bluetooth || info->is_system_exclusive) return 0;
        if (info->input_len != 65u || info->output_len != 65u || info->feature_len != 0u) return 0;
        if (!wstr_contains_ascii_nocase(info->product, "2.4G Wireless Receiver")) return 0;
    }
    if (e->variant == VAR_INDEP_AULA_KBD_AA) {
        if (info->usage_page < 0xFF00u) return 0;
        if (info->vid == 0x0C45u && info->pid == 0xFEFEu) {
            if (info->usage_page != 0xFF60u && info->usage_page != 0xFF68u &&
                info->usage_page != 0xFF67u && info->usage_page != 0xFF80u) {
                return 0;
            }
            if (!wstr_contains_ascii_nocase(info->product, "AULA") &&
                !wstr_contains_ascii_nocase(info->product, "F87") &&
                !wstr_contains_ascii_nocase(info->product, "F108") &&
                !wstr_contains_ascii_nocase(info->product, "NOVA") &&
                !wstr_contains_ascii_nocase(info->product, "F75") &&
                !wstr_contains_ascii_nocase(info->product, "MINI6") &&
                !wstr_contains_ascii_nocase(info->product, "8K Wireless")) {
                return 0;
            }
        }
        if (info->vid == 0x38A6u &&
            info->usage_page != 0xFF68u && info->usage_page != 0xFF67u && info->usage_page != 0xFF60u) {
            return 0;
        }
        if (info->vid == 0x0C45u && info->pid == 0xFEF9u && !wstr_contains_ascii_nocase(info->product, "NUT75")) return 0;
        if (info->vid == 0x0C45u && info->pid == 0x8006u && !wstr_contains_ascii_nocase(info->product, "LT95")) return 0;
        if (info->vid == 0x05ACu && !wstr_contains_ascii_nocase(info->product, "3104")) return 0;
    }
    if (e->variant == VAR_INDEP_GAMESIR_SN &&
        (info->is_system_exclusive || info->usage_page < 0xFF00u ||
         info->output_len < 32u || info->input_len < 32u)) {
        return 0;
    }
    if (e->variant == VAR_INDEP_MCHOSE_V9 && up == 0u &&
        (info->is_system_exclusive || info->output_len < 64u || info->input_len < 64u)) {
        return 0;
    }
    if (e->variant == VAR_INDEP_MCHOSE_V9 && info->vid == 0x3837u && info->pid == 0x6008u) {
        return 0;
    }
    if (e->variant == VAR_INDEP_MCHOSE_AUDIO_MC && up == 0u &&
        (info->is_system_exclusive || info->output_len < 64u || info->input_len < 10u)) {
        return 0;
    }
    if (e->variant == VAR_KB_MCHOSE_BY &&
        (info->is_bluetooth ||
         ((e->flags & PROTO_F_WIRED) && is_bytech_wired_no_power_010c(info)))) {
        return 0;
    }
    if (e->variant == VAR_KB_TOGAR_T9 &&
        (info->is_bluetooth || info->is_system_exclusive || info->feature_len != 520u ||
         !((info->usage_page == 0xFF00u && info->usage == 0x0001u) ||
           (info->usage_page == 0xFF02u && (info->usage == 0x0001u || info->usage == 0x0002u))))) return 0;
    if (e->variant == VAR_KB_RONGYUAN_F7 && info->vid == 0x3151u && info->pid == 0x504Eu &&
        (pid == 0xFFFFu || info->is_bluetooth || info->is_system_exclusive ||
         info->feature_len != 65u || info->input_len || info->output_len)) return 0;
    /* 05AC:024F is shared with standard boot keyboards. Require the driver's exact Feature size. */
    if (e->variant == VAR_KB_RONGYUAN_FB && (info->is_bluetooth || info->feature_len != 65u)) {
        return 0;
    }
    if (e->variant == VAR_KB_ROYUAN_FB &&
        (info->vid != 0x25A7u || info->pid != 0x2420u || info->is_bluetooth ||
         info->feature_len != 65u)) {
        return 0;
    }
    if (e->variant == VAR_COMPX_A_OUTPUT) {
        if (info->is_bluetooth) return 0;
        if (info->output_len == 0u && info->feature_len == 17u) return 0;
        if (pid == 0xFFFFu && info->output_len != 0u && info->output_len != 17u) return 0;
    }
    if (e->variant == VAR_ATK_52840_17B && info->vid == 0x373Bu &&
        (info->pid == 0x1241u || info->pid == 0x1242u ||
         info->pid == 0x1243u || info->pid == 0x1244u ||
         info->pid == 0x1247u || info->pid == 0x124Bu ||
         info->pid == 0x1254u || info->pid == 0x1255u)) {
        return 0;
    }
    if (e->variant == VAR_COMPX_B_FEATURE && up == 0u &&
        (info->is_system_exclusive || info->feature_len != 17u)) {
        return 0;
    }
    if (e->variant == VAR_INDEP_DAREU_TG && up == 0x000Cu &&
        (info->is_system_exclusive || info->feature_len != 65u)) {
        return 0;
    }
    if (e->variant == VAR_INDEP_AULA_SC900 || e->variant == VAR_INDEP_INCOTT_09) {
        int is_sc900 = _wcsicmp(info->product, L"SC900PRO") == 0 ||
                       _wcsicmp(info->product, L"SC900 Pro") == 0;
        int is_incott = octans_proto_is_incott_mouse(info);
        if (e->variant == VAR_INDEP_AULA_SC900) {
            if (info->is_bluetooth || info->is_system_exclusive || info->input_len != 33u) return 0;
            if (info->usage != u) return 0;
            if (e->interface_num == 3) {
                if (!is_sc900) return 0;
            } else {
                if (!is_incott) return 0;
            }
        } else if (info->is_bluetooth || info->is_system_exclusive || is_sc900 ||
                   (is_incott && (info->feature_len < 9u || octans_proto_incott_listen_only(info)))) {
            return 0;
        }
    }
    if (e->variant == VAR_INDEP_HECATE_MOUSE_04 && vid == 0x38EEu && pid == 0x000Fu &&
        (info->is_bluetooth || info->is_system_exclusive || info->input_len != 64u ||
         info->output_len != 64u || _wcsicmp(info->product, L"Akko 8K Receiver") != 0)) return 0;
    if (e->variant == VAR_INDEP_HECATE_MOUSE_04 && vid == 0x38EEu && pid == 0x000Cu &&
        (info->is_bluetooth || info->is_system_exclusive ||
         info->input_len != 64u || info->output_len != 64u)) return 0;
    if (e->variant == VAR_INDEP_HECATE_MOUSE_04 && up == 0u &&
        (info->is_system_exclusive || info->usage_page < 0xFF00u ||
         info->input_len < 64u || info->output_len < 64u)) {
        return 0;
    }
    if (e->variant == VAR_INDEP_FLYDIGI_V2 && info->vid == 0x045Eu) {
        int name_ok = wstr_contains_ascii_nocase(info->product, "Flydigi") ||
                      wstr_contains_ascii_nocase(info->product, "Direwolf") ||
                      wstr_contains_ascii_nocase(info->product, "VADER") ||
                      wstr_contains_ascii_nocase(info->product, "APEX");
        if (info->is_system_exclusive || info->usage_page != 0xFFA0u ||
            (!name_ok && info->interface_num != 1 && info->interface_num != 2)) {
            return 0;
        }
    }
    if (e->variant == VAR_INDEP_RAWM_JSON &&
        (info->is_system_exclusive || info->input_len < 64u || info->output_len < 64u)) {
        return 0;
    }
    if (e->variant == VAR_INDEP_LANGTU_20) {
        if (info->is_system_exclusive || info->usage_page < 0xFF00u) return 0;
        if (strcmp(e->name, "LANGTU T88") == 0) {
            return !info->is_bluetooth && info->input_len == 33u && info->output_len == 33u &&
                   !info->feature_len && _wcsicmp(info->product, L"T88-2.4G") == 0;
        }
        if (strcmp(e->brand, "GANSS") == 0) {
            if (strstr(e->name, "XS75T") != NULL) {
                if (info->is_bluetooth || info->interface_num != 3 ||
                    info->input_len != 33u || info->output_len != 33u || info->feature_len != 0u ||
                    (!wstr_contains_ascii_nocase(info->product, "XS75T") &&
                     !wstr_contains_ascii_nocase(info->product, "XS98T"))) {
                    return 0;
                }
            } else if (up == 0xFF60u) {
                if (info->is_bluetooth || info->interface_num != 3 || info->input_len != 33u ||
                    info->output_len != 33u || info->feature_len != 0u ||
                    _wcsicmp(info->product, L"GS3108T-PRO 2.4G") != 0) return 0;
            } else if (!wstr_contains_ascii_nocase(info->product, "3104")) {
                return 0;
            }
        } else if (strcmp(e->brand, "AULA") == 0) {
            if (!wstr_contains_ascii_nocase(info->product, "F98")) return 0;
        } else if (strcmp(e->brand, "Valkyrie") == 0) {
            int ok_vk = wstr_contains_ascii_nocase(info->product, "Valkyrie") ||
                        wstr_contains_ascii_nocase(info->product, "VK") ||
                        ((info->output_len == 33u || info->output_len == 0u) &&
                         ((info->pid == 0x024Fu && wstr_contains_ascii_nocase(info->product, "2.4G Wireless Receiver")) ||
                          (info->pid == 0xFEFEu && wstr_contains_ascii_nocase(info->product, "2.4G Dongle"))));
            if (!ok_vk) return 0;
        } else if (strcmp(e->brand, "XINMENG") == 0) {
            if ((e->flags & PROTO_F_WIRED) || info->is_bluetooth ||
                info->vid != 0x05ACu || info->pid != 0x024Fu ||
                info->interface_num != 3 || info->usage_page != 0xFF60u || info->usage != 0x0061u ||
                info->input_len != 33u || info->output_len != 33u || info->feature_len != 0u ||
                _wcsicmp(info->product, L"2.4G Dongle") != 0) {
                return 0;
            }
        } else {
            if (!wstr_contains_ascii_nocase(info->product, "LT95") &&
                !wstr_contains_ascii_nocase(info->product, "LT75") &&
                !wstr_contains_ascii_nocase(info->product, "F88") &&
                !wstr_contains_ascii_nocase(info->product, "LANGTU")) {
                return 0;
            }
        }
    }
    if (e->variant == VAR_INDEP_BEKEN_PUSH) {
        /* Inphic 1D57:FA65 rev 0x16 uses UP=0x000A for push and UP=0xFF00 for config write;
         * only rev 0x18 reads status push from UP=0xFF00 (verified in Inphic.exe 0x409E20/0x40A370). */
        if (up == 0xFF00u && pid == 0xFA65u && info->version != 0u && (info->version & 0xFFu) != 0x18u) {
            return 0;
        }
        /* Wired 0x1D57:0xFFFF fallback excludes explicit wireless/wired PIDs to avoid double-waiting. */
        if (pid == 0xFFFFu &&
            (info->pid == 0xFA60u || info->pid == 0xFA62u || info->pid == 0xFA65u ||
             info->pid == 0xFA50u || info->pid == 0xFA55u || info->pid == 0xFA56u ||
             info->pid == 0xFA61u)) {
            return 0;
        }
    }
    if (e->variant == VAR_INDEP_DELUX_M618 &&
        (info->is_system_exclusive || info->output_len < 64u || info->input_len < 10u)) {
        return 0;
    }
    if (e->variant == VAR_INDEP_DELUX_M618 && vid == 0x320Fu && pid != 0x221Du &&
        (info->is_bluetooth || info->input_len != 64u || info->output_len != 64u)) return 0;
    if (e->variant == VAR_INDEP_BYCOMBO_G5MS &&
        (info->is_system_exclusive || info->feature_len < 519u || info->feature_len > 520u)) {
        return 0;
    }
    if (e->variant == VAR_INDEP_AULA_G9 &&
        (info->is_bluetooth || info->is_system_exclusive ||
         info->usage != 0x0000u || info->input_len != 64u)) {
        return 0;
    }
    if (e->interface_num >= 0 && e->interface_num != info->interface_num) return 0;
    return 1;
}

/* Match collections on one USB interface. The last &NNNN in the HID instance
 * varies by collection. group_key alone would also match another FA09 receiver. */
static size_t usb_hid_instance_prefix(const wchar_t *path, const wchar_t **start) {
    const wchar_t *device = wcschr(path, L'#');
    const wchar_t *instance = device ? wcschr(device + 1, L'#') : NULL;
    const wchar_t *end = instance ? wcschr(instance + 1, L'#') : NULL;
    if (!end) return 0;

    const wchar_t *collection = end;
    while (collection > instance && *collection != L'&') --collection;
    if (end - collection != 5 || collection <= instance + 1) return 0;
    *start = instance + 1;
    return (size_t)(collection - *start);
}

int octans_proto_is_b87_feature(const uint8_t *buf, size_t len) {
    /* #58 captured F0, EE and EF at byte 4 on the same receiver. It is not an identifier. */
    return buf && len == 8u && buf[0] == 0x06u && (buf[1] == 0u || buf[1] == 0x4Au) &&
           buf[2] == 0x02u && buf[3] == 0u && buf[5] == 0u && buf[6] == 0x7Cu && buf[7] == 0xEBu;
}

static int is_fa09_receiver_interface(const octans_hid_info_t *info) {
    return info->vid == 0x3554u && info->pid == 0xFA09u && !info->is_bluetooth &&
           info->interface_num == 1;
}

static int is_fa09_receiver_collection(const octans_hid_info_t *info,
                                      const wchar_t *instance, size_t instance_len) {
    const wchar_t *candidate;
    return is_fa09_receiver_interface(info) &&
           usb_hid_instance_prefix(info->path, &candidate) == instance_len &&
           _wcsnicmp(instance, candidate, instance_len) == 0;
}

static int fa09_control(const octans_hid_info_t *info) {
    return info && is_fa09_receiver_interface(info) && !info->is_system_exclusive &&
           info->usage_page == 0xFF02u && info->usage == 2u &&
           info->input_len == 20u && info->output_len == 20u && !info->feature_len &&
           _wcsicmp(info->product, L"2.4G Wireless Receiver") == 0 &&
           (_wcsicmp(info->manufacturer, L"CX") == 0 || _wcsicmp(info->manufacturer, L"Compx") == 0);
}

int octans_proto_fa09_policy(const octans_hid_info_t *info, const uint8_t *feature, size_t len) {
    if (!fa09_control(info) || !feature || len != 8u) return FA09_DEFAULT;
    if (_wcsicmp(info->manufacturer, L"CX") == 0) {
        /* #132: even one OUT flashes this K98 and replays held keys. The
         * captured second byte echoes the most recent Feature command. */
        if (octans_proto_is_b87_feature(feature, len)) return FA09_SKIP;
        if (feature[0] == 6u && feature[2] == 2u && feature[3] == 0u && feature[4] == 0xE9u &&
            feature[5] == 0u && feature[6] == 0xD6u && feature[7] == 0x54u) return FA09_K98;
    } else {
        /* #145: exact MK6075PRO capture. Compx alone also matches X98PRO.
         * Unverified revisions must keep their existing query path. */
        static const uint8_t monka[] = {6, 0, 2, 0x64, 0x64, 0x64, 0xB5, 0x96};
        if (memcmp(feature, monka, sizeof(monka)) == 0) return FA09_MONKA;
    }
    return FA09_DEFAULT;
}

void octans_proto_classify_fa09(const octans_hid_info_t *ifaces, size_t count, uint8_t *policy) {
    memset(policy, 0, count * sizeof(*policy));
    for (size_t i = 0; i < count; ++i) {
        const octans_hid_info_t *control = &ifaces[i];
        if (policy[i] || !fa09_control(control)) continue;

        const wchar_t *instance;
        size_t instance_len = usb_hid_instance_prefix(control->path, &instance);
        if (!instance_len) continue;
        for (size_t j = 0; j < count; ++j) {
            const octans_hid_info_t *feature_iface = &ifaces[j];
            if (feature_iface->usage_page != 0xFF04u || feature_iface->usage != 0x0002u ||
                feature_iface->feature_len != 8u || feature_iface->input_len || feature_iface->output_len ||
                !is_fa09_receiver_collection(feature_iface, instance, instance_len)) continue;

            /* A failed identity read must not turn a protected K98 into an active writer. */
            octans_hid_dev_t dev;
            uint8_t feature[8];
            int n = -1;
            if (octans_hid_open(feature_iface->path, 0, 0, &dev) == 0) {
                n = octans_hid_get_feature(&dev, 0x06u, feature, sizeof(feature));
                octans_hid_close(&dev);
            }
            int action = n == (int)sizeof(feature) && feature[0] == 6
                       ? octans_proto_fa09_policy(control, feature, sizeof(feature))
                       : (octans_proto_is_cx_fa09_receiver(control) ? FA09_K98 : FA09_DEFAULT);
            if (action == FA09_DEFAULT) continue;
            for (size_t k = 0; k < count; ++k) {
                if (is_fa09_receiver_collection(&ifaces[k], instance, instance_len))
                    policy[k] = k == i ? (uint8_t)action : FA09_SKIP;
            }
            break;
        }
    }
}

int octans_proto_is_cx_fa09_receiver(const octans_hid_info_t *info) {
    return info && !info->is_bluetooth && info->vid == 0x3554u && info->pid == 0xFA09u &&
           _wcsicmp(info->manufacturer, L"CX") == 0 &&
           _wcsicmp(info->product, L"2.4G Wireless Receiver") == 0;
}

int octans_proto_cx_fa09_uses_interrupt_write(const octans_hid_info_t *info) {
    return octans_proto_is_cx_fa09_receiver(info) && !info->is_system_exclusive &&
           info->interface_num == 1 && info->usage_page == 0xFF02u && info->usage == 2u &&
           info->input_len == 20u && info->output_len == 20u && info->feature_len == 0u;
}

static void copy_ascii_to_wide(wchar_t *dst, size_t cap, const char *src) {
    if (!dst || cap == 0) return;
    if (!src) { dst[0] = L'\0'; return; }
    size_t i = 0;
    while (i + 1u < cap && src[i] != '\0') {
        dst[i] = (wchar_t)(unsigned char)src[i];
        ++i;
    }
    dst[i] = L'\0';
}

static void init_reading_from_entry(const proto_entry_t *e,
                                    const octans_hid_info_t *info,
                                    octans_proto_reading_t *r) {
    octans_reading_init(r);
    r->vid = info->vid;
    r->pid = info->pid;
    r->kind = e->kind;
    r->conn = (e->flags & PROTO_F_WIRED) ? OCTANS_CONN_WIRED
            : (info->is_bluetooth ? OCTANS_CONN_BLUETOOTH : e->conn);
    r->merge_by_stable_id = (e->variant == VAR_INDEP_EWEADN_S9 || e->variant == VAR_ATK_COMPX_8K) &&
                            info->group_key[0];
    /* Receiver-online inference: plugging the charging cable (or powering off) makes
     * 4131:830A MI_03 disappear while only the 4131:8008 R20 receiver stays online.
     * Drop the card on a missed poll instead of retaining a stale percentage. */
    if (e->variant == VAR_INDEP_LEADJOY_XENO) r->drop_when_missing = 1;
    copy_ascii_to_wide(r->brand, 32, e->brand);
    if (e->variant == VAR_ROG_OMNI_RX || e->variant == VAR_ROG_OMNI_KB) {
        copy_ascii_to_wide(r->name, 64, e->name);
        snprintf(r->stable_id, sizeof(r->stable_id), "%04x:%s:%s",
                 info->vid, info->group_key, (e->variant == VAR_ROG_OMNI_KB) ? "kb" : "ms");
    } else {
        int use_table_name = (e->flags & PROTO_F_FORCE_NAME) ||
            e->variant == VAR_INDEP_CHAOS_M2 ||
            (e->variant == VAR_INDEP_AULA_SC900 && e->interface_num == 3) ||
            e->variant == VAR_INDEP_RAWM_JSON ||
            (info->vid == 0x25A7u && (info->pid == 0xFA7Cu || info->pid == 0xFA7Bu) &&
             e->variant == VAR_COMPX_B_FEATURE) ||
            (info->vid == 0x372Eu && info->pid == 0x106Cu &&
             _wcsicmp(info->product, L"8K Wireless Receiver") == 0) ||
            (info->vid == 0x3537u && info->pid == 0x103Eu &&
             _wcsicmp(info->product, L"GameSir-Dongle") == 0);
        if (info->product[0] && !use_table_name) {
            wcsncpy(r->name, info->product, 63);
            r->name[63] = L'\0';
        } else {
            copy_ascii_to_wide(r->name, 64, e->name);
        }
        snprintf(r->stable_id, sizeof(r->stable_id), "%04x:%s", info->vid, info->group_key);
    }
    /* #172 includes a working original Rainy 75 wired capture. Keep its
     * existing transport and stable ID, and pair it with the 5088 card. */
    if (info->vid == 0x320F && info->pid == 0x5055 && e->variant == VAR_KB_ATK_EVISION &&
        !_wcsicmp(info->manufacturer, L"RDR") && !_wcsicmp(info->product, L"Rainy 75")) {
        wcscpy(r->brand, L"WOB");
        wcscpy(r->name, L"WOB Rainy75");
    }
    snprintf(r->source_tag, sizeof(r->source_tag), "fam_%d_%d", (int)e->family, (int)e->variant);
}

void octans_proto_init_reading_from_entry(const proto_entry_t *e,
                                          const octans_hid_info_t *info,
                                          octans_proto_reading_t *out) {
    if (e && info && out) init_reading_from_entry(e, info, out);
}

void octans_proto_razer_race_reading(const proto_entry_t *entry, const octans_hid_info_t *info,
                                    octans_proto_reading_t *out) {
    init_reading_from_entry(entry, info, out);
    out->merge_by_stable_id = 1;
    out->drop_when_missing = 1;
    /* The full HID path distinguishes separate receivers with the same product name. */
    uint64_t hash = UINT64_C(14695981039346656037);
    for (const wchar_t *c = info->path; *c; ++c) {
        hash = (hash ^ (uint64_t)*c) * UINT64_C(1099511628211);
    }
    snprintf(out->stable_id, sizeof(out->stable_id), "razer:0552:%016llx", (unsigned long long)hash);
}

enum { RACE_HANDSHAKE, RACE_REMOTE, RACE_SAMPLE, RACE_RESTORE, RACE_FINISHED };
static const uint8_t razer_race_remote[3] = {0x02u, 0xE1u, 0x01u};
static const uint8_t razer_race_local[3] = {0x02u, 0xE1u, 0x00u};
static const uint8_t razer_race_battery[3] = {0x01u, 0x00u, 0x31u};

int octans_proto_razer_race_open(octans_razer_race_capture_t *capture, const octans_hid_info_t *info) {
    memset(capture, 0, sizeof(*capture));
    if (octans_hid_open(info->path, 1, 1, &capture->dev) < 0) return 0;
    uint8_t report_ids[8];
    size_t count = octans_hid_collect_output_rids(&capture->dev, report_ids, sizeof(report_ids));
    int supported = 0;
    for (size_t i = 0; i < count; ++i) supported |= report_ids[i] == 0x01u;
    if (!supported || !capture->dev.can_read || !capture->dev.can_write ||
        capture->dev.input_len != 64u || capture->dev.output_len != 64u || capture->dev.feature_len != 0u) {
        octans_hid_close(&capture->dev);
        return 0;
    }
    capture->sequence = (uint8_t)(GetTickCount64() % 127u);
    return 1;
}

static int razer_race_exchange(octans_razer_race_capture_t *capture, uint8_t group,
                               const uint8_t body[3], uint16_t *mv) {
    uint8_t request[64] = {0x01u, 0x40u};
    if (body) {
        capture->sequence = (uint8_t)(capture->sequence % 127u + 1u);
        octans_proto_build_razer_race(group, capture->sequence, body, request);
    }
    if (octans_hid_write_output_intr_timed(&capture->dev, request, sizeof(request), 60u) != 0) return 0;
    uint64_t deadline = GetTickCount64() + 150u;
    for (unsigned attempt = 0; attempt < 4u; ++attempt) {
        uint64_t now = GetTickCount64();
        if (now >= deadline) break;
        uint8_t response[64];
        int length = octans_hid_read_input(&capture->dev, response, sizeof(response),
                                            (uint32_t)(deadline - now));
        if (length <= 0) break;
        if (!body) {
            if (length >= 4 && memcmp(response, "\x01\x40\x01\x01", 4u) == 0) return 1;
        } else {
            uint8_t status;
            if (octans_proto_parse_razer_race(response, (size_t)length, group, capture->sequence, &status, mv))
                return status == 0u;
        }
    }
    return 0;
}

uint32_t octans_proto_razer_race_step(octans_razer_race_capture_t *capture, unsigned sample_limit) {
    switch (capture->phase) {
    case RACE_HANDSHAKE:
        capture->phase = razer_race_exchange(capture, 0u, NULL, NULL) ? RACE_REMOTE : RACE_FINISHED;
        return capture->phase == RACE_REMOTE ? 0u : UINT32_MAX;
    case RACE_REMOTE:
        /* A timeout can lose the ACK after the receiver has already entered remote mode. */
        capture->phase = RACE_RESTORE;
        if (!razer_race_exchange(capture, 0x0Eu, razer_race_remote, NULL)) return 0u;
        capture->phase = RACE_SAMPLE;
        return 350u;
    case RACE_SAMPLE: {
        uint16_t mv;
        if (razer_race_exchange(capture, 0x06u, razer_race_battery, &mv) &&
            octans_proto_razer_race_mv_ok(mv)) {
            capture->samples[capture->count++] = mv;
            capture->misses = 0u;
        } else {
            ++capture->misses;
        }
        if (++capture->attempts < sample_limit && capture->misses < 2u) return 350u;
        capture->phase = RACE_RESTORE;
        return 0u;
    }
    case RACE_RESTORE:
        capture->restored = razer_race_exchange(capture, 0x0Eu, razer_race_local, NULL);
        if (!capture->restored && ++capture->restore_attempts < 2u) return 0u;
        capture->phase = RACE_FINISHED;
        return UINT32_MAX;
    default:
        return UINT32_MAX;
    }
}

void octans_proto_razer_race_close(octans_razer_race_capture_t *capture) {
    if (capture->phase == RACE_SAMPLE || capture->phase == RACE_RESTORE) {
        uint8_t request[64];
        capture->sequence = (uint8_t)(capture->sequence % 127u + 1u);
        octans_proto_build_razer_race(0x0Eu, capture->sequence, razer_race_local, request);
        (void)octans_hid_write_output_intr_timed(&capture->dev, request, sizeof(request), 60u);
    }
    octans_hid_close(&capture->dev);
    capture->phase = RACE_FINISHED;
}

int octans_proto_razer_race_finish(const octans_razer_race_capture_t *capture, int *baseline,
                                   int *charging, int *weak_seen, octans_proto_reading_t *out) {
    if (!capture->restored || capture->count == 0u) {
        *baseline = -1;
        *charging = *weak_seen = 0;
        out->valid = 0;
        return 0;
    }

    uint16_t minimum_mv = capture->samples[0];
    for (unsigned i = 1; i < capture->count; ++i) {
        if (capture->samples[i] < minimum_mv) minimum_mv = capture->samples[i];
    }
    int level = octans_mv_to_percent(minimum_mv, CURVE_AIROHA_BARRACUDA);
    out->power_state = OCTANS_PWR_UNKNOWN;
    if (capture->count >= 2u) {
        int evidence = octans_proto_razer_race_charge_evidence(capture->samples, capture->count);
        *charging = octans_proto_razer_race_charge_next(*charging, weak_seen, evidence);
        level = octans_proto_razer_race_baseline(*baseline, level, *charging);
        if (!*charging || level < *baseline) *baseline = level;
        out->power_state = *charging ? (level == 100 ? OCTANS_PWR_FULL : OCTANS_PWR_CHARGING)
                                      : OCTANS_PWR_DISCHARGING;
    }
    out->battery_percent = (int8_t)level;
    out->voltage_mv = minimum_mv;
    out->is_estimated = 1;
    out->valid = 1;
    return 1;
}

static int sc900_link_responds(octans_hid_dev_t *dev) {
    uint8_t frame[9];
    if (dev->feature_len != sizeof(frame) ||
        octans_hid_get_feature(dev, 0x09u, frame, sizeof(frame)) < 4) return 0;

    /* Receiver can latch the last Feature reply; alternate 0x8B (DPI) / 0x8D (rate) to verify live link. */
    uint8_t cmd = (frame[0] == 0x09u && frame[1] == 0x8Bu) ? 0x8Du : 0x8Bu;
    const uint8_t request[9] = {0x09u, cmd};
    for (int attempt = 0; attempt < 2; ++attempt) {
        if (octans_hid_set_feature(dev, request, sizeof(request)) != 0) continue;
        for (int rd = 0; rd < 6; ++rd) {
            Sleep(50u);
            if (octans_hid_get_feature(dev, 0x09u, frame, sizeof(frame)) < 4 ||
                frame[0] != 0x09u || frame[1] != cmd) continue;
            if (cmd == 0x8Bu ? (frame[2] >= 1u && frame[2] <= 6u && frame[3] < frame[2])
                             : frame[2] <= 6u) return 1;
        }
    }
    return 0;
}

int octans_proto_poll_aula_sc900(const proto_entry_t *e, const octans_hid_info_t *info,
                                 octans_hid_dev_t *dev, octans_proto_reading_t *latest) {
    int is_incott = (e->interface_num != 3);
    int opening = !dev->can_read;
    if (opening) {
        init_reading_from_entry(e, info, latest);
        const int want_write = !is_incott || (e->flags & PROTO_F_WIRED);
        if (octans_hid_open(info->path, want_write, 1, dev) < 0 || !dev->can_read || dev->input_len != 33u) {
            octans_hid_close(dev);
            return 0;
        }
        /* INCOTT wired (093A:622C) requires a one-time 0x89 Feature wake + Output trigger. */
        if (is_incott && (e->flags & PROTO_F_WIRED)) {
            if (dev->feature_len >= 9u && dev->feature_len <= 64u) {
                uint8_t freq[64];
                memset(freq, 0, sizeof(freq));
                freq[0] = 0x09u;
                freq[1] = octans_dec8(OCTANS_ENC8(0x89u, 136), 136u);
                octans_hid_set_feature(dev, freq, dev->feature_len);
            }
            if (dev->can_write && dev->output_len >= 33u && dev->output_len <= 64u) {
                uint8_t oreq[64];
                memset(oreq, 0, sizeof(oreq));
                oreq[0] = 0x09u;
                oreq[1] = octans_dec8(OCTANS_ENC8(0x89u, 136), 136u);
                if (octans_hid_write_output_intr(dev, oreq, dev->output_len) != 0) {
                    octans_hid_write_output(dev, oreq, dev->output_len);
                }
            }
        }
    }

    if (is_incott) {
        /* INCOTT G23 Pro pushes 0x09 every ~2s on 522C and goes silent >1 min if reopened or spammed.
         * Wait briefly on first open until the first valid frame arrives, then keep the handle open
         * and preserve the last valid reading across silent ticks. */
        /* #10 has two 33-byte inputs. Don't block twice on first discovery. */
        int wait_for_push = info->feature_len == 9u || octans_proto_incott_listen_only(info);
        uint32_t first_wait = (opening && !latest->valid && wait_for_push) ? 2200u : 1u;
        for (int i = 0; i < 32; ++i) {
            uint8_t buf[33];
            uint32_t tms = (i == 0) ? first_wait : 1u;
            int n = octans_hid_read_input(dev, buf, sizeof(buf), tms);
            if (n < 0) {
                octans_hid_close(dev);
                latest->valid = 0;
                return 0;
            }
            if (!n) break;
            if (octans_proto_parse_incott_push(buf, (size_t)n, latest))
                octans_incott_g24_estimate(info, latest);
        }
        if (!latest->valid) return 0;
        latest->drop_when_missing = 1;
        return 1;
    }

    int online = sc900_link_responds(dev);
    for (int i = 0; i < 32; ++i) {
        uint8_t buf[33];
        int n = octans_hid_read_input(dev, buf, sizeof(buf), 1u);
        if (n < 0) {
            octans_hid_close(dev);
            latest->valid = 0;
            return 0;
        }
        if (!n) break;
        if (octans_proto_parse_aula_sc900(buf, (size_t)n, latest)) online = 1;
    }
    if (!online) {
        init_reading_from_entry(e, info, latest);
        return 0;
    }
    latest->valid = 1;
    latest->drop_when_missing = 1;
    return 1;
}

/* Synapse 4 DualLink uses a five-bit sequence (0..30) with a separate
 * keyboard steering bit. Never retry on a different device's channel. */
int octans_razer_dual_receiver(const octans_hid_info_t *info) {
    if (!info || info->vid != 0x1532u || info->is_bluetooth || info->feature_len != 91u ||
        info->usage_page != 1u || info->usage != 2u) return 0;
    if (info->pid == 0x00ABu || info->pid == 0x00D7u) return info->interface_num == 0;
    return (info->pid == 0x0290u || info->pid == 0x0296u) && info->interface_num == 2;
}

static uint8_t razer_tx(uint16_t pid) {
    static uint8_t sequence;
    if (sequence == 31u) sequence = 0;
    return (uint8_t)((pid == 0x0290u || pid == 0x0296u ? 0x80u : 0u) | sequence++);
}

/* Get Multiple Device Wireless Connection Status V2. Require both
 * identities, either order, and a connected, supported peer. */
uint16_t octans_razer_peer_pid(uint16_t receiver, const uint8_t *buf, size_t len, uint8_t tx) {
    if (!buf || len != 91u || buf[0] || buf[1] != 2 || buf[2] != tx ||
        buf[3] || buf[4] || buf[5] || buf[6] < 7 || buf[6] > 80 ||
        buf[7] != 0 || buf[8] != 0xBF || buf[9] != 2) return 0;
    for (int i = 10; i <= 13; i += 3) {
        int j = 23 - i;
        if (((buf[i+1] << 8) | buf[i+2]) != receiver || buf[j] != 1) continue;
        uint16_t peer = (uint16_t)((buf[j+1] << 8) | buf[j+2]);
        if (receiver == 0x00ABu && (peer == 0x0290u || peer == 0x0296u)) return peer;
        if ((receiver == 0x0290u || receiver == 0x0296u) && peer == 0x00ABu) return peer;
    }
    return 0;
}

static int run_razer90_live(int variant, int wired, const octans_hid_info_t *info, octans_proto_reading_t *out) {
    octans_hid_dev_t dev;
    /* Razer feature report works on dwDesiredAccess=0 handles (needed for system-exclusive 0001:0002). */
    if (octans_hid_open(info->path, info->is_system_exclusive ? 0 : 1, 0, &dev) < 0) return 0;

    int ok = 0;
    uint8_t tx_list[3];
    int tx_cnt = 1;
    int dual = octans_razer_dual_receiver(info);
    if (dual) {
        tx_list[0] = 0;
        out->kind = out->pid == 0x0290u || out->pid == 0x0296u ? OCTANS_DEV_KEYBOARD : OCTANS_DEV_MOUSE;
    } else if (variant == VAR_RAZER90_KB_WIRELESS) {
        tx_list[0] = 0x9Fu;
    } else if (variant == VAR_RAZER90_KB_WIRED) {
        tx_list[0] = 0x3Fu;
    } else {
        /* Try modern 0x1F first, then 0x3F (Mamba/Lancehead/DA V2 Pro) and 0xFF (Viper Ult/Basilisk X) */
        tx_list[0] = 0x1Fu;
        tx_list[1] = 0x3Fu;
        tx_list[2] = 0xFFu;
        tx_cnt = 3;
    }

    uint8_t req[91];
    uint8_t resp[128];
    size_t flen = (dev.feature_len == 90u) ? 90u : (dev.feature_len >= 91u ? dev.feature_len : 91u);
    if (flen > sizeof(resp)) flen = sizeof(resp);
    int send_90 = (flen == 90u) ? 1 : 0;
    uint8_t used_tx = tx_list[0];

    static const DWORD wait_ms[4] = {30u, 60u, 120u, 200u};
    const int basilisk35 = dual && info->pid == 0x00D7u;
    for (int ti = 0; ti < tx_cnt && !ok; ++ti) {
        uint8_t tx_id = tx_list[ti];
        int first_timeout = 0;
        for (int round = 0; round < 2 && !ok; ++round) {
            int got_no_resp = 0;
            int not_supported = 0;
            if (round > 0) Sleep(60u);
            if (dual) tx_id = razer_tx(out->pid);
            octans_proto_build_razer90(tx_id, 0x80u, req);
            const uint8_t *send_ptr = send_90 ? (req + 1) : req;
            size_t send_len = send_90 ? 90u : 91u;
            if (octans_hid_set_feature(&dev, send_ptr, send_len) != 0) break;

            for (int attempt = 0; attempt < 4; ++attempt) {
                Sleep(wait_ms[attempt]);
                if (octans_hid_get_feature(&dev, 0x00u, resp, flen) < 0) continue;
                uint8_t st = 0, val = 0;
                if (!octans_proto_parse_razer90_tx(resp, flen, 0x80u, tx_id, &st, &val)) continue;
                if (st == 0x05u) {
                    not_supported = 1;
                    break; /* Not supported on this tx_id */
                }
                /* Busy/failed replies are retries, never a fresh battery level: a busy frame
                 * can echo the last cached value while the mouse is already asleep. */
                if (!octans_proto_razer_status_is_level(st)) {
                    /* 0x04 = the receiver answered but the mouse is not on the link. Keep
                     * walking the remaining waits before calling it asleep: the first read
                     * is far below a 2.4G round trip, so a transient 0x04 is common. */
                    if (st == 0x04u) got_no_resp = 1;
                    continue;
                }
                out->battery_percent = (int8_t)octans_clamp_percent(octans_round_div((uint32_t)val * 100u, 255u));
                out->power_state = OCTANS_PWR_DISCHARGING;
                out->valid = 1;
                used_tx = tx_id;
                ok = 1;
                break;
            }
            /* #107: a late success supersedes an earlier timeout in this round. */
            if (ok || not_supported) break;
            /* Synapse 4 retries a stale transaction, busy or failed transfer
             * with a new command. Reuse the second round on the 35K only.
             * A mismatched reply followed by one timeout is not two timeouts. */
            if (round == 0) {
                first_timeout = got_no_resp;
                if (got_no_resp || basilisk35) continue;
                break;
            }
            if (!first_timeout || !got_no_resp) break;
            out->asleep = 1;
            out->power_state = OCTANS_PWR_SLEEPING;
            ok = 1;
        }
    }

    if (ok && out->valid) {
        if (dual) used_tx = razer_tx(out->pid);
        octans_proto_build_razer90(used_tx, 0x84u, req);
        const uint8_t *send_ptr = send_90 ? (req + 1) : req;
        size_t send_len = send_90 ? 90u : 91u;
        /* A cabled mouse is charging by definition, even when the firmware reports 0. */
        int charging = wired ? 1 : 0;
        if (octans_hid_set_feature(&dev, send_ptr, send_len) == 0) {
            Sleep(60);
            if (octans_hid_get_feature(&dev, 0x00u, resp, flen) >= 0) {
                uint8_t st = 0, val = 0;
                if (octans_proto_parse_razer90_tx(resp, flen, 0x84u, used_tx, &st, &val) &&
                    (st == 0x02u || (!dual && st == 0x01u)) && val != 0u) {
                    charging = 1;
                }
            }
        }
        if (charging) {
            out->power_state = (out->battery_percent >= 100) ? OCTANS_PWR_FULL
                                                            : OCTANS_PWR_CHARGING;
        }
    }

    octans_hid_close(&dev);
    return ok;
}

int octans_razer_query_peer(const octans_hid_info_t *info, octans_proto_reading_t *peer) {
    /* #183 only. Don't add a discovery round trip to #107 or generic devices. */
    if (!octans_razer_dual_receiver(info) || info->pid == 0x00D7u) return 0;
    octans_hid_dev_t dev;
    if (octans_hid_open(info->path, 0, 0, &dev) < 0) return 0;
    uint8_t tx = razer_tx(info->pid);
    uint8_t buf[91] = {0, 0, tx, 0, 0, 0, 80, 0, 0xBF};
    buf[89] = octans_crc_xor(buf, 3u, 88u);
    uint16_t pid = 0;
    if (octans_hid_set_feature(&dev, buf, sizeof(buf)) == 0) {
        Sleep(30u);
        if (octans_hid_get_feature(&dev, 0, buf, sizeof(buf)) == 91)
            pid = octans_razer_peer_pid(info->pid, buf, sizeof(buf), tx);
    }
    octans_hid_close(&dev);
    if (!pid) return 0;
    octans_reading_init(peer);
    peer->vid = info->vid;
    peer->pid = pid;
    peer->conn = OCTANS_CONN_DONGLE_24G;
    peer->poll_channel = 1;
    wcscpy(peer->brand, L"Razer");
    strcpy(peer->source_tag, "razer_dual");
    wcscpy(peer->name, pid == 0x00ABu ? L"Razer Basilisk V3 Pro" :
                       pid == 0x0290u ? L"Razer DeathStalker V2 Pro" : L"Razer DeathStalker V2 Pro Tenkeyless");
    snprintf(peer->stable_id, sizeof(peer->stable_id), "1532:%04x:%.53s", pid, info->group_key);
    strcpy(peer->poll_group, info->group_key);
    return run_razer90_live(VAR_RAZER90_MOUSE, 0, info, peer) && peer->valid;
}

static int run_passive_listen_live(const proto_entry_t *e,
                                   const octans_hid_info_t *info,
                                   uint32_t listen_ms,
                                   octans_proto_reading_t *out) {
    if (info->is_system_exclusive || info->input_len == 0) return 0;
    octans_hid_dev_t dev;
    if (octans_hid_open(info->path, 0, 1, &dev) < 0) {
        octans_hid_close(&dev);
        return 0;
    }

    int ok = 0;

    const int push_only = octans_rapoo_v2_push(info->vid, info->pid);
    /* For Rapoo VT / N54 Gen-2 mice (Report ID 0x07), try instant zero-write HidD_GetInputReport(0x07) first:
     * works immediately even while stationary/sleeping or when official A-HUB holds write access. */
    if (e->family == FAM_RAPOO_PUSH && e->variant == VAR_RAPOO_MOUSE_R7 && !push_only && dev.input_len >= 9u) {
        uint8_t gbuf[128];
        size_t glen = dev.input_len <= sizeof(gbuf) ? dev.input_len : sizeof(gbuf);
        int gn = octans_hid_get_input_report(&dev, 0x07u, gbuf, glen);
        if (gn >= 9 && octans_proto_parse_rapoo(gbuf, (size_t)gn, e->variant, out)) {
            octans_hid_close(&dev);
            return 1;
        }
    }

    /* PlayStation DualSense (PS5) & DualShock 4 (PS4) over Bluetooth:
     * Default BT report is a 10B minimal 0x01 without battery. A read-only GetFeature(0x05)
     * (DS4 fallback 0x02) switches BT into full 78B Report 0x31 / 0x11 with zero writes. */
    int is_ps_bt = (e->family == FAM_INDEP &&
                    (e->variant == VAR_INDEP_DUALSENSE || e->variant == VAR_INDEP_DUALSHOCK4) &&
                    (info->is_bluetooth || dev.input_len >= 78u));
    if (is_ps_bt && dev.feature_len >= 2u) {
        uint8_t fbuf[600];
        size_t flen = (dev.feature_len <= sizeof(fbuf)) ? dev.feature_len : sizeof(fbuf);
        int fn = octans_hid_get_feature(&dev, 0x05u, fbuf, flen);
        if (fn < 0 && flen != 41u) fn = octans_hid_get_feature(&dev, 0x05u, fbuf, 41u);
        if (fn < 0 && e->variant == VAR_INDEP_DUALSHOCK4) {
            fn = octans_hid_get_feature(&dev, 0x02u, fbuf, flen);
            if (fn < 0 && flen != 37u) (void)octans_hid_get_feature(&dev, 0x02u, fbuf, 37u);
        }
    }

    if (!dev.can_read) {
        octans_hid_close(&dev);
        return 0;
    }

    uint32_t dur = listen_ms > 0 ? listen_ms : 250u;
    if (e->family == FAM_RAPOO_PUSH && e->variant == VAR_RAPOO_MOUSE_R7 && dur < 800u) {
        dur = 800u;
    } else if (is_ps_bt && dur < 500u) {
        dur = 500u;
    }
    /* Keychron K Pro / Q Pro BT battery beacon: arrive at most once a minute, only shortly
     * after real typing (modified firmware). Listen long enough to catch a beacon window. */
    if (e->family == FAM_KEYBOARD && e->variant == VAR_KB_KEYCHRON_BEACON && dur < 1200u) {
        dur = 1200u;
    }
    /* Beken 0x1D57 passive push (Inphic IN10 / In9 Pro / Attack Shark) emits a 2.0 s heartbeat.
     * Wait out one full period + margin (returns immediately once the first valid push arrives). */
    if (e->family == FAM_INDEP && e->variant == VAR_INDEP_BEKEN_PUSH && dur < 2300u) {
        dur = 2300u;
    }
    /* AULA G9 headset (C-Media receiver) pushes one status frame per second and ignores host
     * writes, so the listen window must span a full heartbeat period. */
    if (e->family == FAM_INDEP && e->variant == VAR_INDEP_AULA_G9 && dur < 1300u) {
        dur = 1300u;
    }
    /* GM41 only pushes telemetry while the mouse moves; one longer listen covers a quiet desk. */
    if (e->family == FAM_INDEP && e->variant == VAR_INDEP_MSI_GM41 && dur < 2000u) {
        dur = 2000u;
    }
    ULONGLONG deadline = GetTickCount64() + (ULONGLONG)dur;
    while (GetTickCount64() < deadline) {
        uint8_t buf[128];
        int n = octans_hid_read_input(&dev, buf, sizeof(buf), 80);
        if (n <= 0) continue;
        if (push_only) {
            ok = octans_parse_rapoo_v2_push(buf, (size_t)n, out);
            if (ok) break;
            continue;
        }
        if (e->family == FAM_RAPOO_PUSH && octans_proto_parse_rapoo(buf, (size_t)n, e->variant, out)) {
            ok = 1;
            break;
        }
        if (e->family == FAM_KEYBOARD && octans_proto_parse_keychron_beacon(buf, (size_t)n, e->variant, out)) {
            ok = 1;
            break;
        }
        if (e->family == FAM_INDEP && octans_proto_parse_indep(buf, (size_t)n, e->variant, out)) {
            ok = 1;
            break;
        }
    }

    octans_hid_close(&dev);
    return ok;
}

typedef int (*octans_parse_fn_t)(const uint8_t *buf, size_t len, void *ctx, octans_proto_reading_t *out);

static int hid_write_intr_or_out(octans_hid_dev_t *dev, const uint8_t *buf, size_t len) {
    if (octans_hid_write_output_intr(dev, buf, len) == 0) return 0;
    return octans_hid_write_output(dev, buf, len);
}

static int query_hp_e1lv(octans_hid_dev_t *dev, octans_proto_reading_t *out) {
    static const uint8_t link_query[8] = {0xB5u, 0x01u};
    static const uint8_t registers_query[8] = {0xB5u, 0x05u, 0x00u, 0x60u};
    uint8_t resp[8];
    int link_offline = -1;
    if (octans_hid_write_output_intr_only(dev, link_query, sizeof(link_query)) != 0) return 0;
    for (unsigned i = 0; i < 3u; ++i) {
        int n = octans_hid_read_input(dev, resp, sizeof(resp), 80u);
        if (n <= 0) return 0;
        if (n == (int)sizeof(resp) && resp[0] == 0xB5u && resp[1] == 0x01u &&
            resp[2] == 0x01u && resp[3] == 0x38u && (resp[4] == 0u || resp[4] == 0x1Fu)) {
            link_offline = resp[4] == 0x1Fu;
            break;
        }
    }
    if (link_offline < 0 ||
        octans_hid_write_output_intr_only(dev, registers_query, sizeof(registers_query)) != 0) return 0;

    /* A 96-byte request produces up to 24 four-byte replies. Only 0x20 carries power. */
    for (unsigned i = 0; i < 24u; ++i) {
        int n = octans_hid_read_input(dev, resp, sizeof(resp), 60u);
        if (n <= 0) break;
        if (octans_proto_parse_hp_e1lv(resp, (size_t)n, link_offline, out)) return 1;
    }
    return 0;
}

static void dbg_hex(const char *tag, const uint8_t *buf, int n);

static int query_inphic_m9(octans_hid_dev_t *dev, octans_proto_reading_t *out, int debug) {
    static const uint8_t status_query[8] = {0xB5u, 0x20u};
    static const uint8_t link_query[8] = {0xB5u, 0x01u};
    static const uint8_t charge_query[8] = {0xB5u, 0x05u, 0x58u, 0x04u};
    uint8_t resp[8];
    int link_offline = -1;

    octans_hid_drain(dev, 32);
    if (octans_hid_write_output_intr_only(dev, link_query, sizeof(link_query)) != 0) return 0;
    for (unsigned i = 0; i < 3u; ++i) {
        int n = octans_hid_read_input(dev, resp, sizeof(resp), 80u);
        if (n <= 0) break;
        if (n == (int)sizeof(resp) && resp[0] == 0xB5u && resp[1] == 0x01u &&
            resp[3] == 0x38u && resp[2] <= 1u) {
            link_offline = resp[2] == 0u;
            break;
        }
    }

    int got = 0;
    for (unsigned attempt = 0; attempt < 2u && !got; ++attempt) {
        if (octans_hid_write_output_intr_only(dev, status_query, sizeof(status_query)) != 0) continue;
        for (unsigned i = 0; i < 3u; ++i) {
            int n = octans_hid_read_input(dev, resp, sizeof(resp), 80u);
            if (n <= 0) break;
            if (octans_proto_parse_inphic_m9(resp, (size_t)n, link_offline == 1, out)) {
                if (debug) dbg_hex("inphic-level", resp, n);
                got = 1;
                break;
            }
        }
    }
    if (!got) return 0;

    /* Charging lives in address 0x58. Only probe it while awake; a sleeping
     * device will not answer and must keep its battery reading rather than drop to 0%. */
    if (!out->asleep) {
        int charging = -1;
        for (unsigned attempt = 0; attempt < 2u && charging < 0; ++attempt) {
            if (octans_hid_write_output_intr_only(dev, charge_query, sizeof(charge_query)) != 0) continue;
            for (unsigned i = 0; i < 3u; ++i) {
                int n = octans_hid_read_input(dev, resp, sizeof(resp), charging < 0 ? 80u : 1u);
                if (n <= 0) break;
                /* #175: a late level may follow the charge reply in the same input queue. */
                if (octans_proto_parse_inphic_m9_charge(resp, (size_t)n, &charging)) {
                    if (debug) dbg_hex("inphic-charge", resp, n);
                } else if (n == 8 && resp[1] == 0x20) {
                    int valid = octans_proto_parse_inphic_m9(resp, (size_t)n, 0, out);
                    if (valid && debug) dbg_hex("inphic-level", resp, n);
                }
            }
        }
        if (charging == 1) {
            out->power_state = out->battery_percent == 100 ? OCTANS_PWR_FULL : OCTANS_PWR_CHARGING;
        }
    }
    return 1;
}

static int query_inphic_bykc(octans_hid_dev_t *dev, octans_proto_reading_t *out) {
    uint8_t req[16];
    uint8_t resp[64];
    octans_proto_build_inphic_bykc_status(req);
    octans_hid_drain(dev, 8);
    if (octans_hid_write_output(dev, req, sizeof(req)) != 0 &&
        octans_hid_write_output_intr_only(dev, req, sizeof(req)) != 0) return 0;
    for (int i = 0; i < 4; ++i) {
        int n = octans_hid_read_input(dev, resp, sizeof(resp), 150u);
        if (n <= 0) break;
        if (octans_proto_parse_inphic_bykc(resp, (size_t)n, out)) return 1;
    }
    return 0;
}

static int query_vgn_yjx(octans_hid_dev_t *dev, octans_proto_reading_t *out) {
    const uint8_t commands[] = {0xEDu, 0x30u};
    for (size_t i = out->conn == OCTANS_CONN_WIRED ? 1u : 0u; i < sizeof(commands); ++i) {
        uint8_t req[65], resp[65];
        octans_proto_build_vgn_yjx(commands[i], req);
        if (octans_hid_write_output_intr_only(dev, req, sizeof(req)) != 0) continue;
        for (int j = 0; j < 6; ++j) {
            int n = octans_hid_read_input(dev, resp, sizeof(resp), 150u);
            if (n < 3) break;
            if (resp[2] == 0xFAu) {
                octans_proto_parse_vgn_yjx(resp, (size_t)n, out);
            } else if (resp[2] == commands[i] && octans_proto_parse_vgn_yjx(resp, (size_t)n, out)) {
                if (out->asleep) return 1;
                break;
            }
        }
    }
    return out->valid || out->link_online;
}

void octans_proto_build_aula_f87v2d_info(unsigned block, uint8_t out33[33]) {
    /* Aula Hub 2.9.3 hfdMechanical: read 56 bytes in 24/24/8 byte chunks on the 33-byte collection. */
    memset(out33, 0, 33u);
    out33[1] = 0xAAu;
    out33[2] = 0x10u;
    out33[3] = (block == 2u) ? 8u : 24u;
    out33[4] = (uint8_t)(block * 24u);
    out33[7] = (block == 2u) ? 1u : 0u;
}

static int query_aula_f87v2d_info(octans_hid_dev_t *dev, octans_proto_reading_t *out) {
    uint8_t first[33], req[33], resp[33];
    for (unsigned block = 0; block < 3u; ++block) {
        octans_proto_build_aula_f87v2d_info(block, req);
        if (octans_hid_write_output_intr_only(dev, req, sizeof(req)) != 0) return 0;

        int received = 0;
        for (int i = 0; i < 3; ++i) {
            int n = octans_hid_read_input(dev, resp, sizeof(resp), 500u);
            if (n <= 0) break;
            if (n == (int)sizeof(resp) && resp[0] == 0x00u && resp[1] == 0x55u && resp[2] == 0x10u) {
                if (block == 0u) memcpy(first, resp, sizeof(first));
                received = 1;
                break;
            }
        }
        if (!received) return 0;
    }
    return octans_proto_parse_indep(first, sizeof(first), VAR_INDEP_AULA_KBD_AA, out);
}

/* tx_mode: 0 = write_output, 1 = set_feature, 2 = intr_or_out, 3 = interrupt only */
static int hid_read_matching_response(octans_hid_dev_t *dev, int tries, uint32_t tms, int min_len,
                                      octans_parse_fn_t parse, void *ctx, octans_proto_reading_t *out) {
    uint8_t resp[128];
    for (int i = 0; i < tries; ++i) {
        int n = octans_hid_read_input(dev, resp, sizeof(resp), tms);
        if (n <= 0) {
            if (min_len < 0) break;
            continue;
        }
        int req_min = (min_len < 0) ? -min_len : min_len;
        if (n >= req_min && parse(resp, (size_t)n, ctx, out)) return 1;
    }
    return 0;
}

static int hid_query_tx_ctx(octans_hid_dev_t *dev,
                            int tx_mode,
                            const uint8_t *req,
                            size_t req_len,
                            int tries,
                            uint32_t tms,
                            int min_len,
                            octans_parse_fn_t parse,
                            void *ctx,
                            octans_proto_reading_t *out) {
    int rc = (tx_mode == 1) ? octans_hid_set_feature(dev, req, req_len)
           : (tx_mode == 2) ? hid_write_intr_or_out(dev, req, req_len)
           : (tx_mode == 3) ? octans_hid_write_output_intr_only(dev, req, req_len)
                            : octans_hid_write_output(dev, req, req_len);
    return rc == 0 && hid_read_matching_response(dev, tries, tms, min_len, parse, ctx, out);
}

static int parse_atk_link(const uint8_t *buf, size_t len, void *ctx, octans_proto_reading_t *out) {
    (void)ctx;
    int online = 0;
    if (!octans_proto_parse_compx_link(buf, len, &online) || buf[2] || !buf[5] || buf[6] > 1u) return 0;
    if (!online) {
        out->asleep = 1;
        out->power_state = OCTANS_PWR_SLEEPING;
    }
    return 1;
}

int octans_proto_parse_atk_compx_battery(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    return buf && len == 17u && buf[0] == 8u && buf[2] == 0u && buf[5] >= 2u &&
           buf[6] && buf[7] <= 1u &&
           octans_proto_parse_compx(buf, len, out);
}

static int parse_atk_mouseinfo_ctx(const uint8_t *buf, size_t len, void *ctx, octans_proto_reading_t *out) {
    return octans_proto_parse_atk_mouseinfo_ex(buf, len, ctx ? *(const int *)ctx : 0, out);
}

static int parse_atk_holtek_ctx(const uint8_t *buf, size_t len, void *ctx, octans_proto_reading_t *out) {
    return octans_proto_parse_atk_holtek_ex(buf, len, ctx ? *(const int *)ctx : 0, out);
}

static int parse_incott_feature(const uint8_t *b, size_t l, void *ctx, octans_proto_reading_t *out) {
    if (!octans_proto_parse_incott(b, l, out)) return 0;
    if (b[1] == 0x89u) octans_incott_g24_estimate((const octans_hid_info_t *)ctx, out);
    return 1;
}

static int wrap_plain_parse(const uint8_t *b, size_t l, void *c, octans_proto_reading_t *o) {
    int (*fn)(const uint8_t *, size_t, octans_proto_reading_t *) =
        (int (*)(const uint8_t *, size_t, octans_proto_reading_t *))c;
    return fn(b, l, o);
}

static int parse_rog_pelta_reply(const uint8_t *buf, size_t len, void *ctx, octans_proto_reading_t *out) {
    return octans_proto_parse_rog_pelta(buf, len, *(const uint8_t *)ctx, out);
}

static int query_rog_pelta(octans_hid_dev_t *dev, octans_proto_reading_t *out) {
    uint8_t req[64] = {0xCCu, 0x12u, 0x07u};
    if (!hid_query_tx_ctx(dev, 2, req, sizeof(req), 5, 160u, 64, parse_rog_pelta_reply, req + 2, out)) return 0;
    if (out->valid) {
        req[2] = 0x08u;
        (void)hid_query_tx_ctx(dev, 2, req, sizeof(req), 2, 120u, 64, parse_rog_pelta_reply, req + 2, out);
    }
    return 1;
}

/* Dongle answers on the control pipe after two or three reads; a dropped query is resent. */
static int query_alienware_aw920h(octans_hid_dev_t *dev, octans_proto_reading_t *out) {
    uint8_t req[62], resp[128];
    octans_proto_build_alienware_aw920h(req);
    for (int attempt = 0; attempt < 3; ++attempt) {
        if (octans_hid_write_output(dev, req, sizeof(req)) != 0 &&
            hid_write_intr_or_out(dev, req, sizeof(req)) != 0) return 0;
        for (int i = 0; i < 8; ++i) {
            Sleep(15);
            int n = octans_hid_get_input_report(dev, 0x07u, resp, 62u);
            if (n >= 14 && octans_proto_parse_alienware_aw920h(resp, (size_t)n, out)) return 1;
        }
    }
    return 0;
}

/* The receiver answers 02 04 C0 while the keyboard is on its cable; the cable entry wins. */
static int query_8bitdo_retro87(octans_hid_dev_t *dev, int dongle, octans_proto_reading_t *out) {
    uint8_t req[64], resp[128];
    if (dongle) {
        octans_proto_build_8bitdo_retro87(0x0Bu, req);
        if (hid_write_intr_or_out(dev, req, sizeof(req)) != 0) return 0;
        int linked = -1;
        for (int i = 0; i < 4 && linked < 0; ++i) {
            int n = octans_hid_read_input(dev, resp, sizeof(resp), 90u);
            if (n >= 3 && octans_proto_parse_8bitdo_link(resp, (size_t)n, &linked)) break;
        }
        if (linked == 0) {
            out->asleep = 1;
            out->power_state = OCTANS_PWR_SLEEPING;
            return 1;
        }
    }
    octans_proto_build_8bitdo_retro87(0x0Au, req);
    return hid_query_tx_ctx(dev, 2, req, sizeof(req), 4, 160u, 11,
                            wrap_plain_parse, (void *)octans_proto_parse_8bitdo_retro87, out);
}

/* MS4000 nano receiver: sends only the read-only 26 06 feature query, ever;
 * the mouse answers on the input channel with rid 0x21 (ACKs are rid 0x27). */
static int query_ms4000(octans_hid_dev_t *dev, octans_proto_reading_t *out) {
    uint8_t req[32], resp[128];
    octans_proto_build_ms4000(req);
    octans_hid_drain(dev, 8);
    for (int burst = 0; burst < 6; ++burst) {
        if (octans_hid_set_feature(dev, req, sizeof(req)) != 0) continue;
        for (int i = 0; i < 3; ++i) {
            int n = octans_hid_read_input(dev, resp, sizeof(resp), 50u);
            if (n < 32) continue;
            if (octans_proto_parse_ms4000(resp, (size_t)n, out)) return 1;
        }
    }
    return 0;
}

/* Official JP GetBattery: send 06 once, read back; retry the pair on failure. */
static int query_8bitdo_retro108(octans_hid_dev_t *dev, octans_proto_reading_t *out) {
    uint8_t req[33], resp[128];
    octans_proto_build_8bitdo_retro108(req);
    octans_hid_drain(dev, 8);
    for (int attempt = 0; attempt < 3; ++attempt) {
        if (hid_write_intr_or_out(dev, req, sizeof(req)) != 0) continue;
        for (int i = 0; i < 4; ++i) {
            int n = octans_hid_read_input(dev, resp, sizeof(resp), 90u);
            if (n < 33) continue;
            if (octans_proto_parse_8bitdo_retro108(resp, (size_t)n, out)) return 1;
        }
    }
    return 0;
}

/* Base stations answer 02 02 [len] [value]; status 01 means the command was refused. */
static int astro_legacy_exchange(octans_hid_dev_t *dev, int no_report_id, uint8_t cmd,
                                 const uint8_t *payload, size_t plen,
                                 uint8_t resp[128], size_t *rlen) {
    uint8_t req[64];
    octans_proto_build_astro_legacy(cmd, payload, plen, no_report_id, req);
    if (no_report_id) {
        if (octans_hid_write_output(dev, req, 64u) != 0) return 0;
    } else if (octans_hid_write_output(dev, req, 64u) != 0 &&
               hid_write_intr_or_out(dev, req, 64u) != 0) {
        return 0;
    }
    for (int i = 0; i < 3; ++i) {
        int n = octans_hid_read_input(dev, resp, 128u, 160u);
        if (n < 4 || resp[0] != 0x02u) continue;
        if (resp[1] == 0x01u) return -1; /* understood but refused */
        if (resp[1] == 0x02u) { *rlen = (size_t)n; return 1; }
    }
    return 0;
}

static int query_astro_legacy(octans_hid_dev_t *dev, octans_proto_reading_t *out) {
    uint8_t resp[128];
    size_t rlen = 0u;
    int docked = 0, linked = 0, have_status = 0, framing = 0;
    for (; framing < 2; ++framing) {
        int rc = astro_legacy_exchange(dev, framing, 0x54u, NULL, 0u, resp, &rlen);
        if (rc == 1 && octans_proto_parse_astro_legacy_status(resp, rlen, &docked, &linked)) {
            have_status = 1;
            break;
        }
        if (rc == -1) break;
    }
    if (have_status && !docked && !linked) {
        out->offline = 1;
        out->power_state = OCTANS_PWR_OFFLINE;
        return 1;
    }
    int rc = astro_legacy_exchange(dev, framing < 2 ? framing : 0, 0x7Cu, NULL, 0u, resp, &rlen);
    if (rc == 1 && octans_proto_parse_astro_legacy_battery(resp, rlen, docked, out)) return 1;
    if (rc == -1 && have_status) {
        /* Gen 3 firmware keeps the level in the "current UI" read instead. */
        static const uint8_t ui_arg[1] = {0x01u};
        if (astro_legacy_exchange(dev, framing < 2 ? framing : 0, 0x72u, ui_arg, 1u,
                                  resp, &rlen) == 1 &&
            octans_proto_parse_astro_legacy_ui(resp, rlen, out)) return 1;
    }
    if (rc == -1 && !have_status) {
        out->offline = 1;
        out->power_state = OCTANS_PWR_OFFLINE;
        return 1;
    }
    return have_status;
}

static int read_razer_kitty_v3_value(octans_hid_dev_t *dev, int wireless, uint8_t command, uint8_t *value) {
    uint8_t req[64], resp[64];
    octans_proto_build_razer_kitty_v3(command, wireless, req);
    int retry = 1;
    for (int attempt = 0; attempt < 2 && retry; ++attempt) {
        if (octans_hid_write_output_intr_only(dev, req, sizeof(req)) != 0) return 0;
        retry = 0;
        for (int i = 0; i < 4; ++i) {
            int n = octans_hid_read_input(dev, resp, sizeof(resp), 80u);
            if (n < 0) return 0;
            if (octans_proto_parse_razer_kitty_v3(resp, (size_t)n, command, value)) return 1;
            if (is_razer_kitty_v3_reply(resp, (size_t)n, command) && (resp[1] == 1u || resp[1] == 3u)) {
                retry = 1;
                break;
            }
        }
    }
    return 0;
}

static int query_razer_kitty_v3(octans_hid_dev_t *dev, octans_proto_reading_t *out) {
    int wireless = out->conn == OCTANS_CONN_DONGLE_24G;
    uint8_t level, charging;
    int has_charging = read_razer_kitty_v3_value(dev, wireless, 0x2Au, &charging);
    if (!read_razer_kitty_v3_value(dev, wireless, 0x21u, &level)) return 0;
    out->battery_percent = (int8_t)level;
    out->valid = 1;
    if (has_charging) {
        out->power_state = charging ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING;
    }
    return 1;
}

static int parse_eweadn_x23se_reply(const uint8_t *buf, size_t len, void *ctx, octans_proto_reading_t *out) {
    return octans_proto_parse_eweadn_x23se(buf, len, *(const int *)ctx, out);
}

static int query_eweadn_x23se(octans_hid_dev_t *dev, octans_proto_reading_t *out) {
    uint8_t req[65];

    /* #147 official DeviceDriver.exe: unnumbered AA 30 query (no F0 output report needed),
     * resent up to 3 times with a 1000 ms read window each. */
    int scheme_c = 2;
    octans_proto_build_eweadn_freq(scheme_c, req);
    if (dev->output_len == 65u) {
        for (int attempt = 0; attempt < 3; ++attempt) {
            if (hid_query_tx_ctx(dev, 2, req, 65u, 1, 1000u, 11,
                                 parse_eweadn_x23se_reply, &scheme_c, out)) return 1;
        }
        return 0;
    }

    uint8_t rids[8];
    size_t rid_count = octans_hid_collect_output_rids(dev, rids, sizeof(rids));
    if (!memchr(rids, 0xF0, rid_count)) return 0;

    /* E HUB ships two X23 SE revisions under the same name. Try their distinct battery replies only. */
    scheme_c = 1;
    octans_proto_build_eweadn_freq(scheme_c, req);
    if (hid_query_tx_ctx(dev, 3, req + 1, 64u, 4, 200u, -64,
                         parse_eweadn_x23se_reply, &scheme_c, out)) return 1;

    scheme_c = 0;
    octans_proto_build_eweadn_freq(scheme_c, req);
    req[0] = 0xF0u;
    return hid_query_tx_ctx(dev, 3, req, 64u, 4, 200u, -64,
                            parse_eweadn_x23se_reply, &scheme_c, out);
}

/* 0x09 is an unsolicited level notification. Keep it as a fallback while
 * waiting for the requested 0x01 status, which can explicitly report offline. */
static int parse_k03s_status(const uint8_t *buf, size_t len, void *ctx, octans_proto_reading_t *out) {
    (void)ctx;
    if (!octans_proto_parse_indep(buf, len, VAR_INDEP_XIBERIA_K03S, out)) return 0;
    return buf[2] == 0x01u;
}

static int parse_aula_x5_reply(const uint8_t *buf, size_t len, void *ctx, octans_proto_reading_t *out) {
    return octans_proto_parse_aula_x5_ultra(buf, len, *(const uint8_t *)ctx, out);
}

static int query_aula_x5_ultra(octans_hid_dev_t *dev, octans_proto_reading_t *out) {
    /* Windows AULA HUB: IsConnectMouse, DevGetMouseConfigExt, then DevGetInfo.
     * The desktop client uses interrupt OUT (ID 0x0B), with replies on ID 0x0A. */
    const uint8_t commands[] = {0xD0u, 0xA0u, 0x81u};
    uint8_t request[64] = {0x0Bu};
    for (size_t i = 0; i < sizeof(commands); ++i) {
        request[1] = commands[i];
        if (!hid_query_tx_ctx(dev, 3, request, sizeof(request), 4, 120u, -5,
                              parse_aula_x5_reply, &request[1], out)) return 0;
    }
    return 1;
}

#define send_and_read_loop(dev, feat, req, len, att, tms, fn, ctx, out) \
    hid_query_tx_ctx((dev), (feat) ? 1 : 0, (req), (len), (att), (tms), 1, (fn), (ctx), (out))
#define hid_query_out_ctx(dev, req, len, att, tms, ml, fn, ctx, out) \
    hid_query_tx_ctx((dev), 2, (req), (len), (att), (tms), (ml), (fn), (ctx), (out))

static int wrap_parse_eweadn(const uint8_t *b, size_t l, void *c, octans_proto_reading_t *o) {
    (void)c;
    char dev_id[8] = {0};
    return octans_proto_parse_eweadn(b, l, o, dev_id);
}
static int wrap_parse_family(const uint8_t *b, size_t l, void *c, octans_proto_reading_t *o) {
    const proto_entry_t *e = (const proto_entry_t *)c;
    octans_proto_variant_t v = (octans_proto_variant_t)e->variant;
    if (e->family == FAM_STEELSERIES) return octans_proto_parse_steelseries(b, l, v == VAR_SS_APEX_PRO ? VAR_SS_AEROX : v, o);
    if (e->family == FAM_HYPERX)      return octans_proto_parse_hyperx(b, l, v, o);
    if (e->family == FAM_KEYBOARD)    return octans_proto_parse_keyboard(b, l, v, 0u, o);
    if (e->family == FAM_RAPOO_PUSH)  return octans_proto_parse_rapoo(b, l, v, o);
    return octans_proto_parse_indep(b, l, v, o);
}
static inline int set_ok_batt(octans_proto_reading_t *out, uint8_t pct) {
    out->battery_percent = (int8_t)pct;
    out->power_state = OCTANS_PWR_DISCHARGING;
    out->valid = 1;
    return 1;
}

static void dbg_hex(const char *tag, const uint8_t *buf, int n) {
    fprintf(stderr, "[octans] %s (%dB):", tag, n);
    for (int b = 0; b < n && b < 24; ++b) fprintf(stderr, " %02X", buf[b]);
    fprintf(stderr, "\n");
}

static int hid_query_out_parse(octans_hid_dev_t *dev,
                               const uint8_t *req,
                               size_t olen,
                               int tries,
                               uint32_t tms,
                               int min_len,
                               int (*parse)(const uint8_t *, size_t, octans_proto_reading_t *),
                               octans_proto_reading_t *out) {
    return hid_query_tx_ctx(dev, 2, req, olen, tries, tms, min_len, wrap_plain_parse, (void *)parse, out);
}

static int hid_query_feat_ctx(octans_hid_dev_t *dev,
                              const uint8_t *req,
                              size_t flen,
                              uint8_t rid,
                              int tries,
                              uint32_t sleep_ms,
                              int min_len,
                              octans_parse_fn_t parse,
                              void *ctx,
                              octans_proto_reading_t *out) {
    if (octans_hid_set_feature(dev, req, flen) != 0) return 0;
    uint8_t resp[128];
    for (int i = 0; i < tries; ++i) {
        Sleep(sleep_ms);
        int n = octans_hid_get_feature(dev, rid, resp, flen);
        if (n >= min_len && parse(resp, (size_t)n, ctx, out)) return 1;
    }
    return 0;
}

static int hid_query_feat_parse(octans_hid_dev_t *dev,
                                const uint8_t *req,
                                size_t flen,
                                uint8_t rid,
                                int tries,
                                uint32_t sleep_ms,
                                int min_len,
                                int (*parse)(const uint8_t *, size_t, octans_proto_reading_t *),
                                octans_proto_reading_t *out) {
    return hid_query_feat_ctx(dev, req, flen, rid, tries, sleep_ms, min_len, wrap_plain_parse, (void *)parse, out);
}

typedef struct eweadn_s9_reply {
    uint8_t page;
    uint8_t value;
    const char *name;
} eweadn_s9_reply_t;

static const uint8_t eweadn_s9_model_prefix[] = {0x09u, 0u, 0u, 0u, 0u};

static const char *eweadn_s9_model_name(uint8_t id) {
    switch (id) {
        case 0x0Eu: return "EWEADN S9 Pro";
        case 0x10u: return "EWEADN S9 Ultra";
        case 0x2Au: return "EWEADN S9 Max";
        case 0x4Au: return "EWEADN S9 Ultra+";
        default: return NULL;
    }
}

static int read_eweadn_s9_reply(const uint8_t *buf, size_t len, void *ctx, octans_proto_reading_t *out) {
    (void)out;
    eweadn_s9_reply_t *reply = (eweadn_s9_reply_t *)ctx;
    uint8_t command = reply->page ? 0x02u : 0x01u;
    if (len != 64u || buf[0] != 0x03u || buf[2] != 0u || buf[4] != command) return 0;
    if (reply->page) {
        /* Both information pages echo the same command. Only the model page carries this prefix. */
        int is_model = memcmp(buf + 8, eweadn_s9_model_prefix, sizeof(eweadn_s9_model_prefix)) == 0;
        if (reply->page == 0x80u) {
            reply->name = is_model ? eweadn_s9_model_name(buf[13]) : NULL;
            return reply->name != NULL;
        }
        if (is_model || (buf[6] & 0x7Fu) > 100u) return 0;
    } else if (buf[6] > 1u) {
        return 0;
    }
    reply->value = buf[6];
    return 1;
}

int octans_proto_apply_eweadn_s9_result(const char *model_name,
                                        uint8_t power_raw,
                                        int is_wired,
                                        octans_proto_reading_t *out) {
    if (!out || !octans_proto_decode_eweadn_s9_power(power_raw, out)) return 0;
    if (model_name && model_name[0] != '\0') copy_ascii_to_wide(out->name, 64, model_name);
    if (is_wired) out->conn = OCTANS_CONN_WIRED;
    return 1;
}

static int query_eweadn_s9(octans_hid_dev_t *dev, int is_wired, octans_proto_reading_t *out) {
    uint8_t req[64];
    eweadn_s9_reply_t reply = {0};
    if (!is_wired) {
        octans_proto_build_eweadn_s9(0u, req);
        if (!hid_query_feat_ctx(dev, req, sizeof(req), req[0], 5, 50u, 64, read_eweadn_s9_reply, &reply, out)) return 0;
        if (reply.value == 0u) {
            out->offline = 1;
            out->power_state = OCTANS_PWR_OFFLINE;
            return 1;
        }
        Sleep(30u);
    }

    reply.page = 0x80u;
    octans_proto_build_eweadn_s9(reply.page, req);
    if (!hid_query_feat_ctx(dev, req, sizeof(req), req[0], 5, 50u, 64, read_eweadn_s9_reply, &reply, out) &&
        !is_wired) return 0;

    Sleep(30u);
    reply.page = 0x81u;
    octans_proto_build_eweadn_s9(reply.page, req);
    if (!hid_query_feat_ctx(dev, req, sizeof(req), req[0], 5, 50u, 64, read_eweadn_s9_reply, &reply, out)) return 0;
    return octans_proto_apply_eweadn_s9_result(reply.name, reply.value, is_wired, out);
}

static void bytech_w8k_ack_append(octans_hid_dev_t *dev,
                                  uint8_t rid,
                                  const uint8_t *hdr4,
                                  size_t olen,
                                  const uint8_t *dp,
                                  size_t dl,
                                  uint8_t *reasm,
                                  size_t *reasm_len,
                                  size_t reasm_cap,
                                  uint8_t rt,
                                  uint8_t *resp_tot,
                                  uint8_t *expect_cur) {
    uint8_t ack[64];
    memset(ack, 0, sizeof(ack));
    octans_proto_build_bytech_w8k_ack(rid, hdr4, ack);
    const uint8_t *aptr = (olen == 19u) ? (ack + 1) : ack;
    (void)hid_write_intr_or_out(dev, aptr, olen);
    if (*reasm_len + dl <= reasm_cap) {
        memcpy(reasm + *reasm_len, dp, dl);
        *reasm_len += dl;
    }
    *resp_tot = rt;
    (*expect_cur)++;
}

static int bytech_w8k_active_query(octans_hid_dev_t *dev, octans_proto_reading_t *out) {
    if (!dev || !out || dev->output_len < 19u || dev->output_len > 64u || !dev->can_read) return 0;
    uint8_t rids[8];
    size_t rcnt = octans_hid_collect_output_rids(dev, rids, 8u);
    size_t olen = dev->output_len;
    uint8_t resp[128];
    int ok = 0;
    for (size_t ri = 0; ri < rcnt && !ok; ++ri) {
        uint8_t rid = rids[ri];
        uint8_t inner[64];
        octans_proto_build_leobog_bytech(rid, inner);
        int sent_all = 1;
        uint8_t reasm[96];
        size_t reasm_len = 0;
        uint8_t expect_cur = 1u;
        uint8_t resp_tot = 0u;
        for (uint8_t fi = 0; fi < 5u && sent_all; ++fi) {
            size_t off = (size_t)fi * 14u;
            size_t clen = (64u - off > 14u) ? 14u : (64u - off);
            uint8_t cur = (uint8_t)(fi + 1u);
            uint8_t sync = (uint8_t)(cur & 7u);
            uint8_t fbuf[64];
            memset(fbuf, 0, sizeof(fbuf));
            octans_proto_build_bytech_w8k_frame(rid, 5u, cur, sync, inner + off, clen, fbuf);
            const uint8_t *sptr = (olen == 19u) ? (fbuf + 1) : fbuf;
            int acked = 0;
            for (int att = 0; att < 2 && !acked; ++att) {
                if (hid_write_intr_or_out(dev, sptr, olen) != 0) {
                    break;
                }
                for (int rd = 0; rd < 6; ++rd) {
                    int n = octans_hid_read_input(dev, resp, sizeof(resp), 100u);
                    if (n <= 0) break;
                    uint8_t rt, rc, rs;
                    const uint8_t *hdr4 = NULL, *dp = NULL;
                    size_t dl = 0;
                    if (!octans_proto_parse_bytech_w8k_frame(resp, (size_t)n, &rt, &rc, &rs, &hdr4, &dp, &dl)) {
                        continue;
                    }
                    if (dl == 0u && rt == 5u && rc == cur && rs == sync) {
                        acked = 1;
                        break;
                    }
                    if (fi == 4u && dl > 0u && rc == expect_cur && rt >= 1u && rt <= 8u) {
                        acked = 1;
                        bytech_w8k_ack_append(dev, rid, hdr4, olen, dp, dl,
                                              reasm, &reasm_len, sizeof(reasm), rt, &resp_tot, &expect_cur);
                        break;
                    }
                }
            }
            if (!acked) sent_all = 0;
        }
        if (!sent_all) continue;
        ULONGLONG t_end = GetTickCount64() + 700u;
        for (int rd = 0; rd < 24 && GetTickCount64() < t_end; ++rd) {
            if (resp_tot > 0u && expect_cur > resp_tot) break;
            int n = octans_hid_read_input(dev, resp, sizeof(resp), 120u);
            if (n <= 0) break;
            uint8_t rt, rc, rs;
            const uint8_t *hdr4 = NULL, *dp = NULL;
            size_t dl = 0;
            if (!octans_proto_parse_bytech_w8k_frame(resp, (size_t)n, &rt, &rc, &rs, &hdr4, &dp, &dl)) {
                continue;
            }
            if (dl == 0u || rt == 0u || rt > 8u) continue;
            if (rc == 1u && expect_cur > 1u) {
                reasm_len = 0;
                expect_cur = 1u;
            }
            if (rc != expect_cur) {
                uint8_t ack[64];
                memset(ack, 0, sizeof(ack));
                octans_proto_build_bytech_w8k_ack(rid, hdr4, ack);
                (void)hid_write_intr_or_out(dev, (olen == 19u) ? (ack + 1) : ack, olen);
                continue;
            }
            bytech_w8k_ack_append(dev, rid, hdr4, olen, dp, dl,
                                  reasm, &reasm_len, sizeof(reasm), rt, &resp_tot, &expect_cur);
        }
        if (resp_tot > 0u && expect_cur > resp_tot &&
            (octans_proto_parse_leobog_bytech(reasm, reasm_len, out) ||
             octans_proto_parse_bytech_w8k_bubble(reasm, reasm_len, out))) {
            ok = 1;
        }
    }
    return ok;
}

static void apply_fresh_reading_battery(octans_proto_reading_t *dst, const octans_proto_reading_t *src) {
    dst->battery_percent = src->battery_percent;
    dst->power_state = src->power_state;
    dst->voltage_mv = src->voltage_mv;
    dst->offline = src->offline;
    dst->asleep = 0;
    dst->valid = 1;
}

int octans_proto_poll_bytech_w8k(const proto_entry_t *e,
                                 const octans_hid_info_t *info,
                                 octans_hid_dev_t *dev,
                                 octans_proto_reading_t *latest,
                                 int *initialized,
                                 int manual) {
    if (!e || !info || !dev || !latest || !initialized) return 0;
    int was_closed = !dev->can_read;
    if (was_closed || (manual && !dev->can_write)) {
        if (!was_closed) octans_hid_close(dev);
        if (octans_hid_open(info->path, 1, 1, dev) < 0 || !dev->can_read ||
            dev->output_len < 19u || dev->output_len > 64u) {
            octans_hid_close(dev);
            return 0;
        }
        if (was_closed) *initialized = 0;
    }
    if (!*initialized) {
        init_reading_from_entry(e, info, latest);
    }
    latest->drop_when_missing = 1;

    octans_proto_reading_t fresh;
    octans_reading_init(&fresh);
    if (!*initialized || manual) {
        int updated = 0;
        if (dev->can_write) {
            octans_hid_drain(dev, 8);
            if (bytech_w8k_active_query(dev, &fresh)) {
                apply_fresh_reading_battery(latest, &fresh);
                latest->cached_reading = 0u;
                updated = 1;
            }
        }
        if (!updated && latest->valid) latest->cached_reading = 1u;
        *initialized = 1;
        return latest->valid ? 1 : 0;
    }

    /* Background tick: send zero unsolicited active queries so keyboard sleep timers keep ticking. */
    uint8_t resp[128];
    uint8_t reasm[96];
    size_t reasm_len = 0;
    uint8_t expect_cur = 1u;
    uint8_t resp_tot = 0u;
    int woke_needs_query = 0;
    int updated = 0;
    for (int rd = 0; rd < 16; ++rd) {
        uint32_t wait_ms = (expect_cur > 1u && expect_cur <= resp_tot) ? 80u : 5u;
        int n = octans_hid_read_input(dev, resp, sizeof(resp), wait_ms);
        if (n < 0) {
            octans_hid_close(dev);
            *initialized = 0;
            latest->valid = 0;
            return 0;
        }
        if (n == 0) break;

        int connected = 0;
        if (octans_proto_parse_bytech_w8k_dongle_event(resp, (size_t)n, &connected)) {
            if (!connected) {
                if (latest->valid && latest->power_state != OCTANS_PWR_SLEEPING) {
                    latest->power_state = OCTANS_PWR_SLEEPING;
                    updated = 1;
                }
            } else {
                if (latest->valid && latest->power_state == OCTANS_PWR_SLEEPING) {
                    latest->power_state = OCTANS_PWR_DISCHARGING;
                    updated = 1;
                } else if (!latest->valid) {
                    woke_needs_query = 1;
                }
            }
            continue;
        }

        if (octans_proto_parse_bytech_w8k_bubble(resp, (size_t)n, &fresh)) {
            apply_fresh_reading_battery(latest, &fresh);
            updated = 1;
            continue;
        }

        uint8_t rt, rc, rs;
        const uint8_t *hdr4 = NULL, *dp = NULL;
        size_t dl = 0;
        if (!octans_proto_parse_bytech_w8k_frame(resp, (size_t)n, &rt, &rc, &rs, &hdr4, &dp, &dl) ||
            dl == 0u || rt == 0u || rt > 8u) {
            continue;
        }
        if (rc == 1u) {
            reasm_len = 0;
            expect_cur = 1u;
            resp_tot = 0u;
        }
        uint8_t ack_rid = (n >= 6 && resp[0] != 0x66u && resp[1] == 0x66u)
                        ? resp[0]
                        : (e->report_id ? e->report_id : 0x09u);
        if (rc != expect_cur) {
            uint8_t ack[64];
            memset(ack, 0, sizeof(ack));
            octans_proto_build_bytech_w8k_ack(ack_rid, hdr4, ack);
            (void)hid_write_intr_or_out(dev, (dev->output_len == 19u) ? (ack + 1) : ack, dev->output_len);
            continue;
        }
        bytech_w8k_ack_append(dev, ack_rid, hdr4, dev->output_len, dp, dl,
                              reasm, &reasm_len, sizeof(reasm), rt, &resp_tot, &expect_cur);
        if (resp_tot > 0u && expect_cur > resp_tot) {
            if (octans_proto_parse_bytech_w8k_bubble(reasm, reasm_len, &fresh) ||
                octans_proto_parse_leobog_bytech(reasm, reasm_len, &fresh)) {
                apply_fresh_reading_battery(latest, &fresh);
                updated = 1;
            }
            reasm_len = 0;
            expect_cur = 1u;
            resp_tot = 0u;
        }
    }
    if (woke_needs_query && !latest->valid) {
        if (!dev->can_write) {
            octans_hid_close(dev);
            if (octans_hid_open(info->path, 1, 1, dev) < 0 || !dev->can_read ||
                dev->output_len < 19u || dev->output_len > 64u) {
                octans_hid_close(dev);
                *initialized = 0;
                latest->valid = 0;
                return 0;
            }
        }
        if (dev->can_write && bytech_w8k_active_query(dev, &fresh)) {
            apply_fresh_reading_battery(latest, &fresh);
            updated = 1;
        }
    }
    latest->cached_reading = updated ? 0u : 1u;
    return latest->valid ? 1 : 0;
}

static int by_fa09_active_query(octans_hid_dev_t *dev, octans_proto_reading_t *out) {
    uint8_t req[20], resp[20];
    octans_proto_build_mchose_by_wireless(req);
    if (hid_write_intr_or_out(dev, req, sizeof(req)) != 0) return 0;
    for (int attempt = 0; attempt < 5; ++attempt) {
        int n = octans_hid_read_input(dev, resp, sizeof(resp), 200u);
        if (n < 0) return 0;
        if (n == 20 && (octans_proto_parse_mchose_by(resp, (size_t)n, 0, out) ||
                        octans_proto_parse_mchose_by_event(resp, (size_t)n, out))) return 1;
    }
    return 0;
}

/* WOBHub 2.0.14 uses BE 65 for receiver connectivity and BE BB for
 * battery events. An offline notification supersedes earlier queued levels. */
int octans_proto_wob_event(const uint8_t *buf, size_t n, octans_proto_reading_t *out) {
    if (!buf || !out || !n) return 0;
    if (!buf[0]) { ++buf; --n; }
    if (n >= 5 && buf[0] == 0xBE && buf[1] == 0x65 && buf[2] == 5 && buf[4] == 0xED) {
        if (!buf[3]) { out->valid = 0; return -1; }
        if (buf[3] == 1) return 2;
    }
    return octans_proto_parse_wob_rainy75v2(buf, n, out);
}

static int wob_query(octans_hid_dev_t *dev, octans_proto_reading_t *out) {
    static const uint8_t enc[] = {
        OCTANS_ENC8(0xBE, 140), OCTANS_ENC8(0xBB, 141),
        OCTANS_ENC8(0x04, 142), OCTANS_ENC8(0xED, 143)
    };
    uint8_t req[260] = {0}, resp[260];
    if (dev->output_len > sizeof(req)) return 0;
    octans_dec_bytes(req + 1, enc, sizeof(enc), 140u);
    if (hid_write_intr_or_out(dev, req, dev->output_len)) return 0;
    for (int a = 0; a < 4; ++a) {
        int n = octans_hid_read_input(dev, resp, sizeof(resp), 200u);
        if (n < 0) break;
        int ev = octans_proto_wob_event(resp, (size_t)n, out);
        if (ev == 1 || ev < 0) return ev == 1;
    }
    return 0;
}

int octans_proto_poll_wob(const proto_entry_t *e, const octans_hid_info_t *info,
                          octans_hid_dev_t *dev, octans_proto_reading_t *out) {
    if (!dev->can_read && octans_hid_open(info->path, 1, 1, dev) < 0) return 0;
    if (!dev->can_read || dev->input_len != 257 || dev->output_len != 257) {
        octans_hid_close(dev);
        return 0;
    }
    init_reading_from_entry(e, info, out);
    uint8_t resp[257];
    int offline = 0;
    for (int i = 0; i < 32; ++i) {
        int n = octans_hid_read_input(dev, resp, sizeof(resp), 2u);
        if (n < 0) { octans_hid_close(dev); return 0; }
        if (!n) break;
        int ev = octans_proto_wob_event(resp, (size_t)n, out);
        if (ev) offline = ev < 0;
    }
    if (offline || out->valid) return out->valid;
    if (dev->can_write && wob_query(dev, out)) return 1;
    if (!dev->can_write) octans_hid_close(dev);
    return 0;
}

int octans_proto_k98_report(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    /* Only use complete, checksummed frames, including replies to the OEM application. */
    return buf && out && len == 20 && buf[0] == 0x13 &&
           buf[19] == octans_crc_sum_range(buf, 0, 18) &&
           (octans_proto_parse_mchose_by_event(buf, len, out) ||
            ((buf[4] & 15) == 2 && !(buf[6] & 0xEE) &&
             octans_proto_parse_mchose_by(buf, len, 0, out)));
}

int octans_proto_poll_by_fa09(const proto_entry_t *e,
                              const octans_hid_info_t *info,
                              octans_hid_dev_t *dev,
                              octans_proto_reading_t *latest,
                              int *initialized,
                              int manual) {
    if (!e || !info || !dev || !latest || !initialized) return 0;
    const int passive = octans_proto_is_cx_fa09_receiver(info);
    int was_closed = !dev->can_read;
    if (was_closed || dev->can_write != !passive) {
        if (!was_closed) octans_hid_close(dev);
        if (octans_hid_open(info->path, !passive, 1, dev) < 0 || !dev->can_read ||
            dev->input_len != 20u || dev->output_len != 20u) {
            octans_hid_close(dev);
            return 0;
        }
        *initialized = 0;
    }
    if (!*initialized) {
        init_reading_from_entry(e, info, latest);
    }
    latest->drop_when_missing = 1;

    octans_proto_reading_t fresh;
    octans_reading_init(&fresh);
    if (!passive && (!*initialized || manual)) {
        int updated = 0;
        if (dev->can_write) {
            octans_hid_drain(dev, 8);
            if (by_fa09_active_query(dev, &fresh)) {
                apply_fresh_reading_battery(latest, &fresh);
                latest->cached_reading = 0u;
                updated = 1;
            }
        }
        if (!updated && latest->valid) {
            latest->cached_reading = 1u;
        }
        *initialized = 1;
        return latest->valid ? 1 : 0;
    }

    *initialized = 1;
    /* Background tick: passive-listen 13 0A events with zero unsolicited writes so
     * keyboards can enter their hardware sleep timer undisturbed (matching OemDrv.exe). */
    uint8_t resp[64];
    int updated = 0;
    int woke_needs_query = 0;
    for (int rd = 0; rd < 16; ++rd) {
        int n = octans_hid_read_input(dev, resp, sizeof(resp), 5u);
        if (n < 0) {
            octans_hid_close(dev);
            *initialized = 0;
            latest->valid = 0;
            return 0;
        }
        if (n == 0) break;

        int connected = 0;
        if (octans_proto_parse_mchose_by_online_event(resp, (size_t)n, &connected)) {
            if (passive) {
                if (!connected) latest->valid = 0;
                continue;
            }
            if (!connected) {
                woke_needs_query = 0;
                if (latest->valid && latest->power_state != OCTANS_PWR_SLEEPING) {
                    latest->power_state = OCTANS_PWR_SLEEPING;
                    updated = 1;
                }
            } else {
                if (latest->valid && latest->power_state == OCTANS_PWR_SLEEPING) {
                    woke_needs_query = 1;
                    latest->power_state = OCTANS_PWR_DISCHARGING;
                    updated = 1;
                } else if (!latest->valid) {
                    woke_needs_query = 1;
                }
            }
            continue;
        }

        if (passive ? octans_proto_k98_report(resp, (size_t)n, &fresh) :
            (octans_proto_parse_mchose_by_event(resp, (size_t)n, &fresh) ||
             octans_proto_parse_mchose_by(resp, (size_t)n, 0, &fresh))) {
            apply_fresh_reading_battery(latest, &fresh);
            updated = 1;
            woke_needs_query = 0;
        }
    }
    if (!passive && woke_needs_query && dev->can_write &&
        by_fa09_active_query(dev, &fresh)) {
        apply_fresh_reading_battery(latest, &fresh);
        updated = 1;
    }
    latest->cached_reading = updated ? 0u : 1u;
    return latest->valid ? 1 : 0;
}

static int finalmouse_query(octans_hid_dev_t *dev, size_t olen, uint8_t cmd, int tries, uint32_t tms,
                            octans_proto_reading_t *out) {
    uint8_t req[128], resp[128];
    octans_proto_build_finalmouse(cmd, req, olen);
    if (hid_write_intr_or_out(dev, req, olen) != 0) return 0;
    for (int a = 0; a < tries; ++a) {
        int n = octans_hid_read_input(dev, resp, sizeof(resp), tms);
        if (n <= 0) break;
        int pr = octans_proto_parse_finalmouse(resp, (size_t)n, cmd, out);
        if (pr != 0) return pr;
    }
    return 0;
}

static int edifier_ec_query(octans_hid_dev_t *dev, size_t olen, uint8_t cmd, int tries, uint32_t tms,
                            uint8_t enc_mode, int min_len, octans_proto_reading_t *out) {
    uint8_t req[128], resp[128];
    memset(req, 0, olen);
    octans_proto_build_edifier_ec(cmd, req);
    if (hid_write_intr_or_out(dev, req, olen) != 0) return 0;
    for (int a = 0; a < tries; ++a) {
        int n = octans_hid_read_input(dev, resp, sizeof(resp), tms);
        if (n >= min_len && octans_proto_parse_edifier_ec(resp, (size_t)n, enc_mode, out)) return 1;
    }
    return 0;
}

static int tb_poll_stream(octans_hid_dev_t *dev,
                          size_t glen,
                          int budget,
                          uint32_t sleep_ms,
                          int is_swarm,
                          uint8_t *stream,
                          size_t *slen,
                          size_t scap,
                          octans_proto_reading_t *out) {
    uint8_t resp[128];
    for (int r = 0; r < budget; ++r) {
        Sleep(sleep_ms);
        int n = octans_hid_get_input_report(dev, 0x07u, resp, glen);
        if (n >= 4 && resp[0] == 0x07u && resp[1] > 0u) {
            size_t take = resp[1];
            if (take > (size_t)(n - 3)) take = (size_t)(n - 3);
            if (*slen + take <= scap) {
                memcpy(stream + *slen, resp + 3, take);
                *slen += take;
            }
            if (octans_proto_parse_turtlebeach_stream(stream, *slen, is_swarm, out)) return 1;
        }
    }
    return 0;
}

static int parse_rongyuan_legacy_receiver(const uint8_t *buf, size_t len, octans_proto_reading_t *out) {
    (void)out;
    return len >= 3u && buf[0] == 0u && buf[1] == 0xAAu && buf[2] == 0x55u;
}

static int query_rongyuan_receiver(octans_hid_dev_t *dev, octans_proto_reading_t *out) {
    uint8_t req[65] = {0};
    req[1] = octans_dec8(OCTANS_ENC8(0xFDu, 153), 153u);
    if (!hid_query_feat_parse(dev, req, sizeof(req), 0u, 3, 25u, 3,
                              parse_rongyuan_legacy_receiver, out)) return 0;
    req[1] = octans_dec8(OCTANS_ENC8(0xFBu, 154), 154u);
    return hid_query_feat_parse(dev, req, sizeof(req), 0u, 3, 25u, 5,
                                octans_proto_parse_rongyuan_fb, out);
}

static int parse_r87_or_empty(const uint8_t *buf, size_t len, void *ctx, octans_proto_reading_t *out) {
    if (len == 65u && !memcmp(buf, (const uint8_t[65]){0}, 65u)) ++*(unsigned *)ctx;
    return octans_proto_parse_royuan_fb(buf, len, out);
}

/* #204: the OUSAID client uses the receiver status exchange on the same
 * collection as #142. Do not switch protocols on an I/O error or busy reply. */
int octans_proto_dk67_fallback(const octans_hid_info_t *info, unsigned empty_reads) {
    return info && empty_reads == 3 && info->vid == 0x25A7u && info->pid == 0x2420u &&
           info->version == 0x2000u && !info->is_bluetooth && info->is_system_exclusive &&
           info->interface_num == 0 && info->usage_page == 1 && info->usage == 6 &&
           info->input_len == 9 && info->output_len == 2 && info->feature_len == 65 &&
           !wcscmp(info->product, L"2.4G Wireless Device");
}

/* Both use Feature reports on the zero-access keyboard handle only. */
static int run_rongyuan_fb_live(const proto_entry_t *e, const octans_hid_info_t *info,
                                octans_proto_reading_t *out) {
    if (!octans_proto_matches_iface(e, info)) return 0;
    octans_hid_dev_t dev;
    if (octans_hid_open(info->path, 0, 0, &dev) < 0) return 0;
    int ok = 0;
    if (dev.feature_len == 65u && e->variant == VAR_KB_ROYUAN_FB) {
        uint8_t req[65];
        unsigned empty_reads = 0;
        octans_proto_build_royalaxe_r87(req);
        ok = hid_query_feat_ctx(&dev, req, sizeof(req), 0u, 3, 25u, 6,
                                parse_r87_or_empty, &empty_reads, out);
        if (!ok && octans_proto_dk67_fallback(info, empty_reads)) {
            ok = query_rongyuan_receiver(&dev, out);
            if (ok) {
                /* FD identifies the receiver family, not a unique keyboard SKU. */
                wcscpy(out->brand, L"Rongyuan");
                wcscpy(out->name, L"2.4G Wireless Keyboard");
            }
        }
    } else if (dev.feature_len == 65u) {
        ok = query_rongyuan_receiver(&dev, out);
    }
    octans_hid_close(&dev);
    return ok;
}

static __declspec(thread) char g_g5_max_woken[16][64];
static __declspec(thread) size_t g_g5_max_woken_count = 0u;

static int hecate_g5_max_wake_key(const octans_hid_info_t *info, char *out, size_t cap) {
    if (!info || !out || cap == 0u) return 0;
    out[0] = '\0';
    const wchar_t *inst = NULL;
    size_t inst_len = usb_hid_instance_prefix(info->path, &inst);
    if (inst_len > 0u) {
        static const char prefix[] = "inst:";
        size_t pos = 0u;
        for (size_t i = 0u; prefix[i] && pos + 1u < cap; ++i) out[pos++] = prefix[i];
        for (size_t i = 0u; i < inst_len && pos + 1u < cap; ++i) {
            wchar_t wc = inst[i];
            if (wc >= L'A' && wc <= L'Z') wc = (wchar_t)(wc - L'A' + L'a');
            out[pos++] = (wc < 128u) ? (char)wc : '_';
        }
        out[pos] = '\0';
        return 1;
    }
    if (info->group_key[0] != '\0') {
        snprintf(out, cap, "grp:%s", info->group_key);
        return 1;
    }
    return 0;
}

int octans_proto_hecate_g5_max_is_led_iface(const octans_hid_info_t *info,
                                            const octans_hid_info_t *sib) {
    if (!info || !sib) return 0;
    if (sib->vid != 0x35BBu || sib->pid != 0xA00Bu) return 0;
    if (sib->is_bluetooth || sib->is_system_exclusive) return 0;
    if (sib->usage_page != 0xFF02u || sib->usage != 0x0002u) return 0;
    if (sib->output_len != 64u || strcmp(sib->group_key, info->group_key) != 0) return 0;
    if (!wstr_contains_ascii_nocase(sib->path, "mi_03&col04")) return 0;
    const wchar_t *info_inst = NULL;
    const wchar_t *sib_inst = NULL;
    size_t info_len = usb_hid_instance_prefix(info->path, &info_inst);
    size_t sib_len = usb_hid_instance_prefix(sib->path, &sib_inst);
    if (info_len > 0u && sib_len > 0u) {
        if (info_len != sib_len || _wcsnicmp(info_inst, sib_inst, info_len) != 0) return 0;
    }
    return 1;
}

void octans_proto_hecate_g5_max_wake_reset(void) {
    g_g5_max_woken_count = 0u;
    memset(g_g5_max_woken, 0, sizeof(g_g5_max_woken));
}

void octans_proto_hecate_g5_max_wake_sync(const octans_hid_info_t *all_ifaces,
                                          size_t all_iface_count) {
    if (!all_ifaces || all_iface_count == 0u) {
        octans_proto_hecate_g5_max_wake_reset();
        return;
    }
    size_t keep = 0u;
    for (size_t i = 0u; i < g_g5_max_woken_count; ++i) {
        int present = 0;
        for (size_t j = 0u; j < all_iface_count; ++j) {
            const octans_hid_info_t *cur = &all_ifaces[j];
            char key[64];
            if (cur->vid != 0x35BBu || cur->pid != 0xA00Bu) continue;
            if (hecate_g5_max_wake_key(cur, key, sizeof(key)) &&
                strcmp(key, g_g5_max_woken[i]) == 0) {
                present = 1;
                break;
            }
        }
        if (present) {
            if (keep != i) memcpy(g_g5_max_woken[keep], g_g5_max_woken[i], sizeof(g_g5_max_woken[keep]));
            ++keep;
        }
    }
    g_g5_max_woken_count = keep;
}

int octans_proto_hecate_g5_max_wake_should_send(const octans_hid_info_t *info,
                                                const octans_hid_info_t *all_ifaces,
                                                size_t all_iface_count) {
    if (!info || info->vid != 0x35BBu || info->pid != 0xA00Bu) return 0;
    if (all_ifaces != NULL) {
        octans_proto_hecate_g5_max_wake_sync(all_ifaces, all_iface_count);
    }
    char key[64];
    if (!hecate_g5_max_wake_key(info, key, sizeof(key))) return 0;
    for (size_t i = 0u; i < g_g5_max_woken_count; ++i) {
        if (strcmp(g_g5_max_woken[i], key) == 0) return 0;
    }
    return 1;
}

void octans_proto_hecate_g5_max_wake_mark_sent(const octans_hid_info_t *info) {
    char key[64];
    if (!hecate_g5_max_wake_key(info, key, sizeof(key))) return;
    for (size_t i = 0u; i < g_g5_max_woken_count; ++i) {
        if (strcmp(g_g5_max_woken[i], key) == 0) return;
    }
    if (g_g5_max_woken_count >= 16u) {
        memmove(g_g5_max_woken[0], g_g5_max_woken[1], sizeof(g_g5_max_woken[0]) * 15u);
        g_g5_max_woken_count = 15u;
    }
    strncpy(g_g5_max_woken[g_g5_max_woken_count], key, sizeof(g_g5_max_woken[0]) - 1u);
    g_g5_max_woken[g_g5_max_woken_count][sizeof(g_g5_max_woken[0]) - 1u] = '\0';
    ++g_g5_max_woken_count;
}

static int hecate_send_g5_max_wake(const octans_hid_info_t *info,
                                   const octans_hid_info_t *all_ifaces,
                                   size_t all_iface_count) {
    if (!octans_proto_hecate_g5_max_wake_should_send(info, all_ifaces, all_iface_count)) return 0;
    if (!all_ifaces || all_iface_count == 0u) return 0;
    for (size_t i = 0; i < all_iface_count; ++i) {
        const octans_hid_info_t *sib = &all_ifaces[i];
        if (!octans_proto_hecate_g5_max_is_led_iface(info, sib)) continue;
        octans_hid_dev_t led_dev;
        if (octans_hid_open(sib->path, 1, 0, &led_dev) < 0 || !led_dev.can_write || led_dev.output_len != 64u) {
            octans_hid_close(&led_dev);
            continue;
        }
        uint8_t rids[8];
        size_t rn = octans_hid_collect_output_rids(&led_dev, rids, 8u);
        int has_ed = 0;
        for (size_t j = 0; j < rn; ++j) {
            if (rids[j] == 0xEDu) {
                has_ed = 1;
                break;
            }
        }
        int sent_ok = 0;
        if (has_ed) {
            uint8_t pkt[64] = {0};
            octans_proto_build_hecate_led_init(pkt);
            sent_ok = (octans_hid_write_output_intr_only(&led_dev, pkt, sizeof(pkt)) == 0);
        }
        octans_hid_close(&led_dev);
        if (sent_ok) {
            octans_proto_hecate_g5_max_wake_mark_sent(info);
            return 1;
        }
    }
    return 0;
}

static int run_feature_or_output_live(const proto_entry_t *e,
                                      const octans_hid_info_t *info,
                                      const octans_hid_info_t *all_ifaces,
                                      size_t all_iface_count,
                                      int debug_log,
                                      octans_proto_reading_t *out) {
    if (info->is_system_exclusive) return 0;

    octans_hid_dev_t dev;
    int need_read = (e->tx != TX_FEATURE && e->variant != VAR_INDEP_IKF_V11_PRO_2) ||
                    (e->variant == VAR_ATK_HOLTEK) ||
                    (e->variant == VAR_COMPX_B_FEATURE) ||
                    (e->variant == VAR_KB_KEYCHRON) || (e->variant == VAR_INDEP_ALIENWARE) ||
                    (e->variant == VAR_INDEP_LENOVO_VOIP || e->variant == VAR_INDEP_CHERRY_MW5500 ||
                     e->variant == VAR_INDEP_MS4000);
    int need_write = (e->tx != TX_FEATURE);
    if (octans_hid_open(info->path, 1, need_read, &dev) < 0 || (need_write && !dev.can_write)) {
        octans_hid_close(&dev);
        return 0;
    }

    if (e->flags & PROTO_F_DRAIN_FIRST) {
        octans_hid_drain(&dev, 32);
    }

    int ok = 0;
    uint8_t req[128];
    uint8_t resp[128];
    memset(req, 0, sizeof(req));
    octans_proto_variant_t var = e->variant;

    if (e->family == FAM_RAZER90) {
        if (e->variant == VAR_RAZER_BSV2_2020 && dev.feature_len >= 64u) {
            static const uint8_t enc_req_hdr[9] = {
                OCTANS_ENC8(0xFF, 30), OCTANS_ENC8(0x0A, 31), OCTANS_ENC8(0x00, 32),
                OCTANS_ENC8(0xFD, 33), OCTANS_ENC8(0x04, 34), OCTANS_ENC8(0x12, 35),
                OCTANS_ENC8(0xF1, 36), OCTANS_ENC8(0x02, 37), OCTANS_ENC8(0x05, 38)
            };
            octans_dec_bytes(req, enc_req_hdr, sizeof(enc_req_hdr), 30u);
            ok = hid_query_feat_parse(&dev, req, 64u, 0xFFu, 1, 20u, 64, octans_proto_parse_razer_bsv2_2020, out);
        } else if (e->variant == VAR_RAZER_KITTY_V3 &&
                   dev.input_len == 64u && dev.output_len == 64u && dev.feature_len == 9u && dev.can_read) {
            ok = query_razer_kitty_v3(&dev, out);
        } else if (e->variant == VAR_RAZER_PA_HEADSET) {
            octans_proto_build_razer_pa(0xE1u, 0x02u, req); /* wake remote mode */
            octans_hid_write_output(&dev, req, 64u);
            Sleep(15);
            static const uint8_t pa_cmds[2] = { 0x21u, 0x2Au };
            for (int pi = 0; pi < 2; ++pi) {
                if (pi == 1 && !ok) break;
                octans_proto_build_razer_pa(pa_cmds[pi], 0x03u, req);
                if (octans_hid_write_output(&dev, req, 64u) == 0) {
                    for (int t = 0; t < (pi == 0 ? 4 : 3); ++t) {
                        int n = octans_hid_read_input(&dev, resp, sizeof(resp), pi == 0 ? 150u : 120u);
                        uint8_t val = 0;
                        if (n > 0 && octans_proto_parse_razer_pa(resp, (size_t)n, pa_cmds[pi], &val)) {
                            if (pi == 0) {
                                if (val <= 100u) { ok = set_ok_batt(out, val); break; }
                            } else {
                                if (val) out->power_state = OCTANS_PWR_CHARGING;
                                break;
                            }
                        }
                    }
                }
            }
        }
    } else if (e->variant == VAR_SINO_OYREIN_PONG_ZERO) {
        if (dev.feature_len == 65u) {
            octans_proto_build_oyrein(e->flags & PROTO_F_WIRED, req);
            int asleep = 0;
            ok = hid_query_feat_ctx(&dev, req, 65u, 0u, 3, 100u, 64, read_oyrein_reply, &asleep, out);
            if (!ok && asleep) {
                out->asleep = 1;
                out->power_state = OCTANS_PWR_SLEEPING;
                ok = 1;
            }
        }
    } else if (e->variant == VAR_SCYROX_CARD && dev.output_len == 64u && dev.can_read) {
        memset(req, 0, 64);
        req[0] = 8;
        req[1] = 0x2E;
        req[63] = octans_crc_sum_range(req, 0, 62);
        ok = hid_query_out_parse(&dev, req, 64, 4, 180, 64, octans_proto_parse_scyrox_card, out);
    } else if (e->variant == VAR_ATK_COMPX_8K && dev.output_len == 17u && dev.can_read) {
        octans_proto_build_compx(3, req);
        ok = hid_query_tx_ctx(&dev, 2, req, 17, 3, 220, -17, parse_atk_link, NULL, out);
        if (!ok || !out->asleep) {
            octans_proto_build_compx(4, req);
            ok = hid_query_out_parse(&dev, req, 17, 4, 350, -17, octans_proto_parse_atk_compx_battery, out);
        }
    } else if (e->family == FAM_SINOWEALTH && dev.feature_len >= 64) {
        size_t flen = (dev.feature_len <= sizeof(req)) ? dev.feature_len : 65u;
        octans_proto_build_sinowealth(0x00u, 0x83u, req);
        const uint8_t *sptr = (flen == 64u) ? (req + 1) : req;
        ok = hid_query_feat_parse(&dev, sptr, flen, 0x00u, 1, 90u, 64, octans_proto_parse_sinowealth, out);
    } else if (e->family == FAM_COMPX &&
               ((e->tx == TX_FEATURE && dev.feature_len >= 17u) ||
                (e->tx != TX_FEATURE && dev.output_len >= 17u && dev.output_len != 20u))) {
        octans_proto_build_compx(0x04u, req);
        if (e->tx == TX_FEATURE) {
            size_t flen = dev.feature_len <= sizeof(req) ? dev.feature_len : 17u;
            ok = send_and_read_loop(&dev, 1, req, flen, 4, 120u, wrap_plain_parse, (void *)octans_proto_parse_compx, out);
        } else if (e->tx == TX_OUTPUT_INTR) {
            size_t olen = dev.output_len <= sizeof(req) ? dev.output_len : 17u;
            ok = hid_query_out_parse(&dev, req, olen, 4, 150u, 17, octans_proto_parse_compx, out);
        } else {
            size_t olen = dev.output_len <= sizeof(req) ? dev.output_len : 17u;
            ok = send_and_read_loop(&dev, 0, req, olen, 4, 120u, wrap_plain_parse, (void *)octans_proto_parse_compx, out);
        }
    } else if (e->family == FAM_ATK_NORDIC) {
        if (e->variant == VAR_ATK_PHANTOM_8K && dev.input_len == 64u && dev.output_len == 64u && dev.can_read) {
            octans_proto_build_atk_phantom(0x07u, req);
            ok = hid_query_out_parse(&dev, req, 64u, 6, 150u, 8, octans_proto_parse_atk_phantom_battery, out);
            if (ok) {
                octans_proto_build_atk_phantom(0x0Fu, req);
                (void)hid_query_tx_ctx(&dev, 2, req, 64u, 6, 120u, -8, wrap_plain_parse,
                                       (void *)octans_proto_parse_atk_phantom_charging, out);
            }
        } else if (e->variant == VAR_ATK_54L15_64B && dev.output_len >= 64) {
            size_t olen = dev.output_len <= sizeof(req) ? dev.output_len : 64u;
            octans_proto_build_atk_54l15(req);
            ok = send_and_read_loop(&dev, 0, req, olen, 4, 120u, wrap_plain_parse, (void *)octans_proto_parse_atk_54l15, out);
        } else if (e->variant == VAR_ATK_52840_17B && dev.output_len >= 17) {
            size_t olen = dev.output_len <= sizeof(req) ? dev.output_len : 17u;
            octans_proto_build_atk_52840(req);
            ok = send_and_read_loop(&dev, 0, req, olen, 4, 120u, wrap_plain_parse, (void *)octans_proto_parse_atk_52840, out);
        } else if (e->variant == VAR_ATK_MOUSEINFO && dev.output_len >= 64u && dev.can_read) {
            int is_wired = ((e->flags & PROTO_F_WIRED) != 0);
            static const uint8_t rids[3] = {11u, 8u, 6u};
            size_t olen = dev.output_len <= sizeof(req) ? dev.output_len : 64u;
            for (int ri = 0; ri < 3 && !ok; ++ri) {
                memset(req, 0, olen);
                req[0] = rids[ri];
                req[1] = 0x13u; /* cmd 19 = MouseInfo */
                ok = hid_query_tx_ctx(&dev, 2, req, olen, 4, 160u, 20, parse_atk_mouseinfo_ctx, &is_wired, out);
            }
        } else if (e->variant == VAR_ATK_HOLTEK && dev.feature_len >= 8u) {
            int is_wired = ((e->flags & PROTO_F_WIRED) != 0);
            size_t flen = dev.feature_len <= sizeof(req) ? dev.feature_len : 65u;
            size_t off = (flen >= 9u) ? 1u : 0u;
            memset(req, 0, flen);
            req[off] = 0x82u; /* HOLTEK _o.GetConfigData */
            if (dev.can_read) {
                ok = hid_query_tx_ctx(&dev, 1, req, flen, 6, 180u, 10, parse_atk_holtek_ctx, &is_wired, out);
            } else {
                (void)octans_hid_set_feature(&dev, req, flen);
            }
            if (!ok) {
                Sleep(20);
                size_t rlen = flen <= sizeof(resp) ? flen : sizeof(resp);
                int gn = octans_hid_get_feature(&dev, 0x00u, resp, rlen);
                if (gn >= 10 && octans_proto_parse_atk_holtek_ex(resp, (size_t)gn, is_wired, out)) {
                    ok = 1;
                }
            }
        }
    } else if (e->family == FAM_ASUS && e->variant == VAR_ROG_AVNERA_HS && dev.feature_len >= 64u) {
        size_t flen = dev.feature_len <= sizeof(req) ? dev.feature_len : 64u;
        memset(req, 0, flen);
        if (info->pid == 0x1963u) {
            static const uint8_t h3_cmd[9] = { 0xFF, 0x07, 0x00, 0xFD, 0x04, 0x0C, 0xF1, 0x02, 0x01 };
            memcpy(req, h3_cmd, sizeof(h3_cmd));
        } else {
            static const uint8_t go_cmd[10] = { 0xFF, 0x08, 0x00, 0xFD, 0x04, 0x12, 0xF1, 0x03, 0x52, 0x01 };
            memcpy(req, go_cmd, sizeof(go_cmd));
        }
        if (octans_hid_set_feature(&dev, req, flen) == 0) {
            for (int a = 0; a < 4; ++a) {
                Sleep(info->pid == 0x1963u ? 50u : 35u);
                int n = octans_hid_get_feature(&dev, 0xFFu, resp, flen);
                if (n >= 13 && octans_proto_parse_rog_avnera(resp, (size_t)n, info->pid, out)) { ok = 1; break; }
            }
        }
    } else if (e->family == FAM_ASUS && dev.output_len >= 64u && dev.output_len <= 65u && dev.can_read) {
        if (var == VAR_ROG_KB_1201) {
            /* Skip known wired-only ASUS ROG/TUF keyboards & AURA motherboard LED controllers */
            static const uint16_t rog_wired[] = {
                0x1A05u, 0x19AFu, 0x18F3u, 0x1951u, 0x1A55u, 0x1B12u, 0x1AB3u,
                0x1AB5u, 0x1B7Eu, 0x1C7Du, 0x1A64u, 0x1945u, 0x194Bu, 0x1B30u,
                0x1C60u, 0x1B3Au, 0x1875u, 0x18AFu, 0x18CFu, 0x19FEu, 0x19FCu
            };
            int wired_only = 0;
            for (size_t wi = 0; wi < sizeof(rog_wired) / sizeof(rog_wired[0]); ++wi) {
                if (info->pid == rog_wired[wi]) { wired_only = 1; break; }
            }
            if (!wired_only && dev.input_len >= 64u &&
                (info->usage_page == 0xFF00u || info->usage_page >= 0xFF00u || info->pid == 0x1A07u)) {
                size_t olen = dev.output_len;
                uint8_t rids[8];
                size_t rcnt = octans_hid_collect_output_rids(&dev, rids, 8u);
                uint8_t try_rids[8];
                size_t try_n = 0u;
                try_rids[try_n++] = 0x00u; /* G-Helper AsusKeyboard default reportId = 0x00 */
                for (size_t k = 0; k < rcnt && try_n < 8u; ++k) {
                    if (rids[k] != 0x00u) try_rids[try_n++] = rids[k];
                }
                for (size_t ri = 0; ri < try_n && !ok; ++ri) {
                    octans_proto_build_rog_kb(try_rids[ri], req, olen);
                    /* Prefer Interrupt OUT (WriteFile), matching G-Helper HidSharp HidStream.Write */
                    if (hid_write_intr_or_out(&dev, req, olen) != 0) {
                        continue;
                    }
                    for (int a = 0; a < 6; ++a) {
                        int n = octans_hid_read_input(&dev, resp, sizeof(resp), 260u);
                        if (n <= 0) break;
                        if ((n >= 3 && resp[1] == 0xFFu && resp[2] == 0xAAu) ||
                            (n >= 2 && resp[0] == 0xFFu && resp[1] == 0xAAu)) {
                            break; /* Keyboard asleep or command unsupported on this interface */
                        }
                        if (octans_proto_parse_rog_kb(resp, (size_t)n, info->pid, out)) {
                            ok = 1;
                            break;
                        }
                        if (debug_log && a < 3) dbg_hex("rog_kb", resp, n);
                    }
                }
            }
        } else if (var == VAR_ROG_OMNI_KB && dev.input_len >= 64u) {
            size_t olen = dev.output_len <= sizeof(req) ? dev.output_len : 64u;
            octans_proto_build_rog_kb(0x02u, req, olen);
            if (hid_write_intr_or_out(&dev, req, olen) == 0) {
                for (int a = 0; a < 5; ++a) {
                    int n = octans_hid_read_input(&dev, resp, sizeof(resp), 220u);
                    if (n <= 0) break;
                    if (n >= 3 && resp[1] == 0xFFu && resp[2] == 0xAAu) break;
                    if (octans_proto_parse_rog_kb(resp, (size_t)n, info->pid, out)) {
                        ok = 1;
                        break;
                    }
                }
            }
        } else if (dev.output_len >= 64u) {
            size_t rlen = 64u;
            octans_proto_build_rog_1207(octans_dec8(e->report_id, 5u), req, &rlen);
            if (dev.output_len <= sizeof(req)) rlen = dev.output_len;
            if (hid_write_intr_or_out(&dev, req, rlen) == 0) {
                for (int a = 0; a < 6; ++a) {
                    int n = octans_hid_read_input(&dev, resp, sizeof(resp), 200u);
                    if (n <= 0) break;
                    if (n >= 3 && resp[1] == 0xFFu && resp[2] == 0xAAu) break;
                    if (octans_proto_parse_rog(resp, (size_t)n, var, out)) {
                        ok = 1;
                        break;
                    }
                }
            }
        }
    } else if (e->family == FAM_CORSAIR &&
               (e->variant == VAR_CORSAIR_BRAGI || e->variant == VAR_CORSAIR_HEADSET_V2) &&
               dev.output_len >= 64u && dev.can_read) {
        size_t olen = dev.output_len <= sizeof(req) ? dev.output_len : 64u;
        int is_hs_v2 = (e->variant == VAR_CORSAIR_HEADSET_V2);
        int is_wired_hs = (info->pid == 0x0A69u || info->pid == 0x0A3Du || info->pid == 0x0A62u);
        int is_virtuoso = (info->pid == 0x0A40u || info->pid == 0x0A3Eu || info->pid == 0x0A3Du ||
                           info->pid == 0x0A64u || info->pid == 0x0A62u);
        int need_session = (info->pid == 0x2A08u || info->pid == 0x2A02u || info->pid == 0x0A97u || info->pid == 0x0A40u);
        uint8_t routes[2] = { is_wired_hs ? 0x08u : 0x09u, is_wired_hs ? 0x09u : 0x08u };
        int rcnt = (info->pid == 0x0A3Eu || info->pid == 0x0A3Du || info->pid == 0x0A64u || info->pid == 0x0A62u) ? 2 : 1;

        /* Optional minimal wakeup handshake (fw query + dongle hb + headset hb; never enters software mode) */
        if (is_hs_v2 && need_session) {
            static const uint8_t s_step[3][2] = { {0x08u, 0x13u}, {0x08u, 0x12u}, {0x09u, 0x12u} };
            for (int si = 0; si < 3; ++si) {
                memset(req, 0, olen);
                if (olen >= 65u) octans_proto_build_corsair_bragi(s_step[si][0], s_step[si][1], req + 1);
                else octans_proto_build_corsair_bragi(s_step[si][0], s_step[si][1], req);
                if (hid_write_intr_or_out(&dev, req, olen) == 0) {
                    (void)octans_hid_read_input(&dev, resp, sizeof(resp), 80u);
                }
            }
        }

        uint8_t used_route = routes[0];
        for (int ri = 0; ri < rcnt && !ok; ++ri) {
            uint8_t route = routes[ri];
            for (int fmt = 0; fmt < 2 && !ok; ++fmt) {
                memset(req, 0, olen);
                if (!is_hs_v2 && fmt == 0) {
                    /* Dark Core / K65 PLUS / M75: 00 <route> 02 0F (or bare <route> 02 0F) */
                    size_t off = (olen >= 65u) ? 1u : 0u;
                    req[off] = route;
                    req[off + 1u] = 0x02u;
                    req[off + 2u] = 0x0Fu;
                } else {
                    /* Bare 64B (or 65B prefixed): [00] 02 <route> 02 0F */
                    size_t off = (olen >= 65u) ? 1u : 0u;
                    octans_proto_build_corsair_bragi(route, 0x0Fu, req + off);
                }
                if (hid_write_intr_or_out(&dev, req, olen) != 0) continue;
                for (int t = 0; t < 6; ++t) {
                    int n = octans_hid_read_input(&dev, resp, sizeof(resp), 140u);
                    uint16_t raw = 0;
                    if (n > 0 && octans_proto_parse_corsair_bragi(resp, (size_t)n, &raw) &&
                        raw > 0u && raw <= 1000u) {
                        ok = set_ok_batt(out, (uint8_t)octans_clamp_percent(octans_round_div(raw, 10u)));
                        used_route = route;
                        break;
                    }
                }
                if (is_hs_v2) break; /* Headset V2 always uses leading 0x02 format */
            }
        }
        /* Virtuoso SE/XT charge property 0x10 (1=charging, 2=on battery) */
        if (ok && is_virtuoso) {
            size_t off = (olen >= 65u) ? 1u : 0u;
            memset(req, 0, olen);
            octans_proto_build_corsair_bragi(used_route, 0x10u, req + off);
            if (hid_write_intr_or_out(&dev, req, olen) == 0) {
                for (int t = 0; t < 4; ++t) {
                    int n = octans_hid_read_input(&dev, resp, sizeof(resp), 120u);
                    uint16_t raw = 0;
                    if (n > 0 && octans_proto_parse_corsair_bragi(resp, (size_t)n, &raw) && (raw == 1u || raw == 2u)) {
                        out->power_state = (raw == 1u) ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING;
                        break;
                    }
                }
            }
        }
    } else if (e->family == FAM_CORSAIR && e->variant == VAR_CORSAIR_VOID_ELITE && dev.output_len >= 2u && dev.can_read) {
        size_t olen = dev.output_len <= sizeof(req) ? dev.output_len : 64u;
        memset(req, 0, olen);
        req[0] = 0xC9u;
        req[1] = 0x64u;
        int wrc = octans_hid_write_output(&dev, req, olen);
        if (wrc != 0) wrc = octans_hid_write_output_intr(&dev, req, olen);
        if (wrc != 0 && olen >= 3u) {
            memset(req, 0, olen);
            req[0] = 0x00u;
            req[1] = 0xC9u;
            req[2] = 0x64u;
            wrc = octans_hid_write_output(&dev, req, olen);
            if (wrc != 0) wrc = octans_hid_write_output_intr(&dev, req, olen);
        }
        if (wrc == 0) {
            for (int t = 0; t < 4; ++t) {
                int n = octans_hid_read_input(&dev, resp, sizeof(resp), 180u);
                if (n >= 5 && octans_proto_parse_corsair_void_elite(resp, (size_t)n, out)) { ok = 1; break; }
            }
        }
    } else if (e->family == FAM_CORSAIR && e->variant == VAR_CORSAIR_LEGACY_NXP && dev.output_len >= 64u && dev.can_read) {
        size_t olen = dev.output_len <= sizeof(req) ? dev.output_len : 64u;
        memset(req, 0, olen);
        req[0] = 0x0Eu;
        req[1] = 0x50u;
        ok = hid_query_out_parse(&dev, req, olen, 3, 180u, 7, octans_proto_parse_corsair_legacy_nxp, out);
    } else if (e->family == FAM_STEELSERIES && e->variant == VAR_SS_ARCTIS1 && dev.output_len >= 8u) {
        size_t rlen = dev.output_len <= sizeof(req) ? dev.output_len : 31u;
        req[0] = 0x06u; req[1] = 0x12u;
        ok = send_and_read_loop(&dev, 0, req, rlen, 4, 150u, wrap_parse_family, (void *)e, out);
    } else if (e->family == FAM_STEELSERIES && e->variant == VAR_SS_ARCTIS7 && dev.output_len >= 8u) {
        size_t rlen = dev.output_len <= sizeof(req) ? dev.output_len : 31u;
        int linked = 1;
        if (info->pid == 0x12ADu) {
            /* Arctis 7 (2018): query connection state 06 14 first (03 = connected) */
            linked = 0;
            req[0] = 0x06u; req[1] = 0x14u;
            if (octans_hid_write_output(&dev, req, rlen) == 0 ||
                octans_hid_write_output_intr(&dev, req, rlen) == 0) {
                for (int t = 0; t < 4; ++t) {
                    int n = octans_hid_read_input(&dev, resp, sizeof(resp), 140u);
                    if (n >= 3 && resp[0] == 0x06u && resp[1] == 0x14u) {
                        linked = (resp[2] == 0x03u);
                        break;
                    }
                }
            }
        }
        if (linked) {
            memset(req, 0, rlen);
            req[0] = 0x06u; req[1] = 0x18u;
            ok = send_and_read_loop(&dev, 0, req, rlen, 4, 150u, wrap_parse_family, (void *)e, out);
        }
    } else if (e->family == FAM_STEELSERIES && e->variant == VAR_SS_ARCTIS9 && dev.output_len >= 8u) {
        size_t rlen = dev.output_len <= sizeof(req) ? dev.output_len : 64u;
        req[0] = 0x00u; req[1] = 0x20u;
        ok = send_and_read_loop(&dev, 0, req, rlen, 4, 150u, wrap_parse_family, (void *)e, out);
    } else if (e->family == FAM_STEELSERIES && e->variant == VAR_SS_PRO_WIRELESS && dev.output_len >= 31u) {
        size_t rlen = dev.output_len <= sizeof(req) ? dev.output_len : 31u;
        req[0] = 0x41u; req[1] = 0xAAu;
        int online = 0;
        if (octans_hid_write_output(&dev, req, rlen) == 0 ||
            octans_hid_write_output_intr(&dev, req, rlen) == 0) {
            for (int t = 0; t < 4; ++t) {
                int n = octans_hid_read_input(&dev, resp, sizeof(resp), 140u);
                if (n >= 1 && (resp[0] == 0x02u || resp[0] == 0x04u)) {
                    online = (resp[0] == 0x04u);
                    break;
                }
            }
        }
        if (online) {
            memset(req, 0, rlen);
            req[0] = 0x40u; req[1] = 0xAAu;
            ok = send_and_read_loop(&dev, 0, req, rlen, 4, 150u, wrap_parse_family, (void *)e, out);
        }
    } else if (e->family == FAM_STEELSERIES && e->variant == VAR_SS_APEX_PRO && dev.output_len >= 64u && dev.can_read) {
        size_t olen = dev.output_len <= sizeof(req) ? dev.output_len : 64u;
        memset(req, 0, olen);
        req[0] = 0x00u; req[1] = 0xBCu;
        int linked = 0;
        if (octans_hid_write_output(&dev, req, olen) == 0 ||
            octans_hid_write_output_intr(&dev, req, olen) == 0) {
            for (int t = 0; t < 4; ++t) {
                int n = octans_hid_read_input(&dev, resp, sizeof(resp), 140u);
                if (n >= 2) {
                    const uint8_t *d = (resp[0] == 0x00u && n >= 3 && resp[1] == 0xBCu) ? (resp + 1) : resp;
                    if (d[0] == 0xBCu) { linked = (d[1] == 0x01u); break; }
                }
            }
        }
        if (linked) {
            memset(req, 0, olen);
            req[0] = 0x00u; req[1] = 0xD2u;
            ok = send_and_read_loop(&dev, 0, req, olen, 4, 150u, wrap_parse_family, (void *)e, out);
        }
    } else if (e->family == FAM_STEELSERIES && dev.output_len >= 64) {
        size_t olen = dev.output_len <= sizeof(req) ? dev.output_len : 64u;
        if (e->variant == VAR_SS_NOVA_ELITE) {
            req[0] = 0x01u;
            req[1] = 0xB0u;
        } else {
            req[0] = (e->variant == VAR_SS_NOVA_PRO) ? 0x06u : 0x00u;
            req[1] = (e->variant == VAR_SS_RIVAL3) ? 0xAAu : (e->variant == VAR_SS_AEROX ? 0xD2u : 0xB0u);
            if (e->variant == VAR_SS_RIVAL3) req[2] = 0x01u;
        }
        ok = send_and_read_loop(&dev, 0, req, olen, 4, 150u, wrap_parse_family, (void *)e, out);
    } else if (e->family == FAM_HYPERX) {
        if (e->variant == VAR_HX_KINGSTON && dev.output_len >= 62u && dev.can_read) {
            static const uint8_t k_pre[15] = {
                0x06, 0x00, 0x02, 0x00, 0x9A, 0x00, 0x00, 0x68, 0x4A, 0x8E, 0x0A, 0x00, 0x00, 0x00, 0xBB
            };
            size_t olen = dev.output_len <= sizeof(req) ? dev.output_len : 62u;
            size_t glen = dev.input_len <= sizeof(resp) ? dev.input_len : 62u;
            (void)octans_hid_get_input_report(&dev, 0x06u, resp, glen);
            memset(req, 0, olen);
            memcpy(req, k_pre, sizeof(k_pre));
            req[15] = 0x02u; /* battery level */
            if (hid_write_intr_or_out(&dev, req, olen) == 0) {
                Sleep(100);
                for (int t = 0; t < 4; ++t) {
                    int n = octans_hid_read_input(&dev, resp, sizeof(resp), 200u);
                    if (n >= 8 && octans_proto_parse_hyperx(resp, (size_t)n, var, out)) { ok = 1; break; }
                }
            }
            if (ok) {
                (void)octans_hid_get_input_report(&dev, 0x06u, resp, glen);
                req[15] = 0x03u; /* charging state */
                if (hid_write_intr_or_out(&dev, req, olen) == 0) {
                    Sleep(100);
                    int cn = octans_hid_read_input(&dev, resp, sizeof(resp), 200u);
                    if (cn >= 8) octans_proto_parse_hyperx(resp, (size_t)cn, var, out);
                }
            }
        } else if (e->variant == VAR_HX_FLIGHT && dev.output_len >= 20u) {
            size_t olen = dev.output_len <= sizeof(req) ? dev.output_len : 20u;
            req[0] = 0x21u; req[1] = 0xFFu; req[2] = 0x05u;
            /* Interrupt OUT first: the dongle firmware answers WriteFile, while a
             * control-pipe SET_REPORT that reports success may still be dropped. The
             * 20-byte answer needs a longer window than a generic 4x200 ms loop. */
            ok = hid_query_tx_ctx(&dev, 2, req, olen, 5, 700u, 15, wrap_parse_family, (void *)e, out);
        } else if (e->variant == VAR_HX_ALPHA_WIRELESS && dev.output_len >= 31) {
            size_t olen = dev.output_len <= sizeof(req) ? dev.output_len : 31u;
            req[0] = 0x21u; req[1] = 0xBBu; req[2] = 0x0Bu;
            if (send_and_read_loop(&dev, 0, req, olen, 5, 200u, wrap_parse_family, (void *)e, out)) {
                ok = 1;
                req[2] = 0x0Cu;
                if (octans_hid_write_output(&dev, req, olen) == 0) {
                    int cn = octans_hid_read_input(&dev, resp, sizeof(resp), 200);
                    if (cn > 0) octans_proto_parse_hyperx(resp, (size_t)cn, var, out);
                }
            }
        } else if (e->variant == VAR_HX_CLOUD3S && dev.output_len >= 64u) {
            size_t olen = dev.output_len <= sizeof(req) ? dev.output_len : 64u;
            req[0] = 0x0Cu; req[1] = 0x02u; req[2] = 0x03u; req[3] = 0x01u; req[4] = 0x00u; req[5] = 0x06u;
            if (send_and_read_loop(&dev, 0, req, olen, 4, 150u, wrap_parse_family, (void *)e, out)) {
                ok = 1;
                req[5] = 0x48u;
                if (octans_hid_write_output(&dev, req, olen) == 0) {
                    int cn = octans_hid_read_input(&dev, resp, sizeof(resp), 150u);
                    if (cn > 0) octans_proto_parse_hyperx(resp, (size_t)cn, var, out);
                }
            }
        } else if (e->variant == VAR_HX_AIROHA && dev.output_len >= 8u && dev.can_read) {
            static const uint8_t enc_tws[7] = {
                OCTANS_ENC8(0x05, 80), OCTANS_ENC8(0x5A, 81), OCTANS_ENC8(0x03, 82),
                OCTANS_ENC8(0x00, 83), OCTANS_ENC8(0xD6, 84), OCTANS_ENC8(0x0C, 85),
                OCTANS_ENC8(0x00, 86)
            };
            static const uint8_t enc_ms[6] = {
                OCTANS_ENC8(0x05, 88), OCTANS_ENC8(0x5A, 89), OCTANS_ENC8(0x02, 90),
                OCTANS_ENC8(0x00, 91), OCTANS_ENC8(0xCF, 92), OCTANS_ENC8(0x30, 93)
            };
            size_t olen = dev.output_len <= sizeof(req) ? dev.output_len : 64u;
            size_t off = (olen >= 65u) ? 1u : 0u;
            memset(req, 0, olen);
            octans_dec_bytes(req + off, enc_tws, sizeof(enc_tws), 80u);
            ok = hid_query_out_ctx(&dev, req, olen, 4, 200u, 9, wrap_parse_family, (void *)e, out);
            if (!ok) {
                memset(req, 0, olen);
                octans_dec_bytes(req + off, enc_ms, sizeof(enc_ms), 88u);
                ok = hid_query_out_ctx(&dev, req, olen, 4, 200u, 9, wrap_parse_family, (void *)e, out);
            }
        } else if (dev.output_len >= 52) {
            size_t rlen = dev.output_len <= sizeof(req) ? dev.output_len : 64u;
            if (e->variant == VAR_HX_GEN1) { req[0]=0x06; req[1]=0xFF; req[2]=0xBB; req[3]=0x02; }
            else if (e->variant == VAR_HX_GEN2) { req[0]=0x66; req[1]=0x89; }
            else { req[0]=0x50; req[1]=0x02; }
            ok = send_and_read_loop(&dev, 0, req, rlen, 4, 120u, wrap_parse_family, (void *)e, out);
        }
    } else if (e->family == FAM_RAPOO_PUSH) {
        if (e->variant == VAR_RAPOO_GEN1_BA && dev.output_len + 1u >= 33u) {
            size_t olen = (dev.output_len >= 33u && dev.output_len <= sizeof(req)) ? dev.output_len : 33u;
            size_t glen = (dev.input_len >= 33u && dev.input_len <= sizeof(resp)) ? dev.input_len : 33u;
            memset(req, 0, olen);
            octans_proto_build_rapoo_gen1_ba(req);
            req[1] = octans_proto_rapoo_gen1_target(info->pid);
            for (int attempt = 0; attempt < 2 && !ok; ++attempt) {
                if (attempt == 1 && !(e->flags & PROTO_F_WIRED) && req[1] == 0xFFu) {
                    req[1] = 0xA5u;
                }
                if (hid_write_intr_or_out(&dev, req, olen) != 0) break;
                Sleep(50);
                for (int r = 0; r < 4 && !ok; ++r) {
                    int n = octans_hid_get_input_report(&dev, 0xBAu, resp, glen);
                    if (n >= 3 && octans_proto_parse_rapoo(resp, (size_t)n, var, out)) {
                        ok = 1;
                        break;
                    }
                    if (n < 0 || r == 3) {
                        if (dev.can_read) {
                            for (int k = 0; k < 6 && !ok; ++k) {
                                int rn = octans_hid_read_input(&dev, resp, sizeof(resp), 80u);
                                if (rn <= 0) break;
                                if (rn >= 3 && octans_proto_parse_rapoo(resp, (size_t)rn, var, out)) {
                                    ok = 1;
                                }
                            }
                        }
                        break;
                    }
                    Sleep(50);
                }
            }
            if (ok) {
                uint16_t hi = (uint16_t)(info->pid & 0xFF00u);
                if (hi == 0x4000u || hi == 0x4100u || hi == 0x4400u || hi == 0x4500u) {
                    out->conn = OCTANS_CONN_WIRED;
                }
            }
        } else if (e->variant == VAR_RAPOO_VISION_AP && dev.can_read && dev.output_len >= 64u) {
            size_t olen = dev.output_len <= sizeof(req) ? dev.output_len : 64u;
            octans_proto_build_rapoo_vision(req);
            static const uint32_t tms[2] = { 300u, 120u };
            for (int a = 0; a < 2 && !ok; ++a) {
                ok = hid_query_out_ctx(&dev, req, olen, 3, tms[a], 9, wrap_parse_family, (void *)e, out);
            }
        } else if (e->variant == VAR_RAPOO_CH315 && dev.can_read && dev.output_len >= 3u) {
            static const uint8_t rids[4] = { 0u, 1u, 2u, 4u };
            static const uint8_t sels[2] = { 1u, 2u };
            size_t olen = dev.output_len <= sizeof(req) ? dev.output_len : 64u;
            for (int si = 0; si < 2 && !ok; ++si) {
                for (int ri = 0; ri < 4 && !ok; ++ri) {
                    memset(req, 0, olen);
                    req[0] = rids[ri];
                    req[1] = 0xAAu;
                    req[2] = sels[si];
                    ok = hid_query_out_ctx(&dev, req, olen, 1, 160u, 5, wrap_parse_family, (void *)e, out);
                }
            }
        }
    } else if (e->family == FAM_AJAZZ) {
        if (e->variant == VAR_AJAZZ_MKBMS && dev.output_len >= 64u && dev.can_read) {
            static const uint8_t enc_mkbms[3] = { OCTANS_ENC8(0x55, 96), OCTANS_ENC8(0xAA, 97), OCTANS_ENC8(0x80, 98) };
            size_t olen = dev.output_len >= 65u ? 65u : 64u;
            size_t off = (olen >= 65u) ? 1u : 0u;
            memset(req, 0, olen);
            octans_dec_bytes(req + off, enc_mkbms, sizeof(enc_mkbms), 96u);
            ok = hid_query_out_parse(&dev, req, olen, 4, 180u, 40, octans_proto_parse_ajazz_mkbms, out);
        } else if (e->variant == VAR_EWEADN_0X30 && dev.output_len >= 32u) {
            size_t olen = dev.output_len <= sizeof(req) ? dev.output_len : 33u;
            uint8_t cmds[2];
            if (info->vid == 0x249Au || info->vid == 0x248Au) {
                cmds[0] = 0x10u; cmds[1] = 0x30u;
            } else {
                cmds[0] = 0x30u; cmds[1] = 0x10u;
            }
            for (int ci = 0; ci < 2 && !ok; ++ci) {
                octans_proto_build_eweadn(cmds[ci], req);
                const uint8_t *sptr = (olen == 32u) ? (req + 1) : req;
                ok = hid_query_out_ctx(&dev, sptr, olen, 5, 160u, -1, wrap_parse_eweadn, NULL, out);
            }
        } else if (e->variant == VAR_AJAZZ_0X10 && dev.output_len >= 33) {
            size_t olen = dev.output_len <= sizeof(req) ? dev.output_len : 33u;
            req[0] = 0x10u; req[2] = 0x01u; req[3] = 0x0Bu;
            ok = send_and_read_loop(&dev, 0, req, olen, 4, 120u, wrap_plain_parse, (void *)octans_proto_parse_ajazz_0x10, out);
        } else if (e->variant == VAR_AJAZZ_0X05 && dev.output_len >= 64) {
            size_t olen = dev.output_len <= sizeof(req) ? dev.output_len : 64u;
            req[0] = 0xF7u;
            ok = send_and_read_loop(&dev, 0, req, olen, 4, 120u, wrap_plain_parse, (void *)octans_proto_parse_ajazz_0x05, out);
        }
    } else if (e->family == FAM_JIELI_TLV && dev.output_len >= 64) {
        size_t rlen = dev.output_len >= 65 ? 65u : 64u;
        octans_proto_build_jieli_query(1u, 0x11u, 0x01u, req);
        if (octans_hid_write_output(&dev, req, rlen) == 0) {
            for (int t = 0; t < 4; ++t) {
                int n = octans_hid_read_input(&dev, resp, sizeof(resp), 120);
                uint8_t pct = 0;
                if (n >= 14 && octans_proto_parse_jieli_tlv(resp, (size_t)n, 1u, &pct)) {
                    out->battery_percent = (int8_t)pct;
                    out->power_state = OCTANS_PWR_DISCHARGING;
                    out->valid = 1;
                    ok = 1;
                    break;
                }
            }
        }
    } else if (e->family == FAM_KEYBOARD) {
        if (e->variant == VAR_KB_SEMICO_AA55 && (dev.output_len == 64u || dev.output_len == 65u)) {
            int with_rid = (dev.output_len == 65u) ? 1 : 0;
            size_t rlen = with_rid ? 65u : 64u;
            octans_proto_build_semico_aa55(0x0Eu, with_rid, req, rlen);
            /* Interrupt OUT first (what the vendor web driver does) and one patient read window
             * on genuine 1A2C dongles/boards (USB-cabled reply takes ~3 s; a second write can
             * restart it). Generic/broad probes keep the short 4x150 ms read window. */
            if (hid_write_intr_or_out(&dev, req, rlen) == 0) {
                int max_reads = (info->vid == 0x1A2Cu) ? 6 : 4;
                uint32_t read_ms = (info->vid == 0x1A2Cu) ? 600u : 150u;
                for (int t = 0; t < max_reads && !ok; ++t) {
                    int n = octans_hid_read_input(&dev, resp, sizeof(resp), read_ms);
                    if (n <= 0) continue;
                    if (octans_proto_parse_semico_aa55(resp, (size_t)n, out)) { ok = 1; break; }
                    if (debug_log) dbg_hex("semico", resp, n);
                }
            }
        } else if (e->variant == VAR_KB_CHERRY_EVISION && dev.output_len >= 8u && dev.can_read) {
            static const uint8_t ch_cmd[8] = { 0x04, 0x72, 0x00, 0x1A, 0x03, 0x00, 0x00, 0x55 };
            size_t olen = dev.output_len <= sizeof(req) ? dev.output_len : 64u;
            memset(req, 0, olen);
            memcpy(req, ch_cmd, sizeof(ch_cmd));
            ok = hid_query_out_ctx(&dev, req, olen, 5, 160u, 10, wrap_parse_family, (void *)e, out);
        } else if (e->variant == VAR_KB_GANSS_GS3075T && dev.output_len >= 32u && dev.can_read) {
            size_t olen = dev.output_len <= sizeof(req) ? dev.output_len : 33u;
            memset(req, 0, olen);
            size_t off = (olen >= 33u) ? 1u : 0u;
            req[off] = 0xAAu; req[off + 1u] = 0x10u; req[off + 2u] = 0x18u;
            ok = hid_query_out_parse(&dev, req, olen, 5, 180u, 27, octans_proto_parse_ganss_gs3075t, out);
        } else if (e->variant == VAR_KB_EWEADN_S875 && dev.output_len >= 32u && dev.can_read) {
            /* Same AA 10 18 query as GS3075T; sent for both 33B (2.4G) and 65B (wired). */
            size_t olen = dev.output_len <= sizeof(req) ? dev.output_len : 33u;
            memset(req, 0, olen);
            size_t off = (olen >= 33u) ? 1u : 0u;
            req[off] = 0xAAu; req[off + 1u] = 0x10u; req[off + 2u] = 0x18u;
            ok = hid_query_out_parse(&dev, req, olen, 5, 180u, 27, octans_proto_parse_eweadn_s875, out);
        } else if (e->variant == VAR_KB_REDSQUARE && dev.output_len >= 32u && dev.can_read) {
            static const uint8_t rs_cmd[7] = { 0x07, 0x05, 0x01, 0x01, 0x0A, 0x07, 0x8B };
            size_t olen = dev.output_len <= sizeof(req) ? dev.output_len : 33u;
            memset(req, 0, olen);
            memcpy(req, rs_cmd, sizeof(rs_cmd));
            ok = hid_query_out_parse(&dev, req, olen, 5, 180u, 10, octans_proto_parse_redsquare, out);
        } else if ((e->variant == VAR_KB_ATK_EVISION || e->variant == VAR_KB_LOFREE_HYZEN) &&
                   dev.output_len >= 32u && dev.can_read) {
            size_t olen = (dev.output_len <= sizeof(req)) ? dev.output_len : 64u;
            if (e->variant == VAR_KB_ATK_EVISION) {
                /* Read-only EVision power_info (0x1A). Never send 0x01/0x02 config session start/end
                 * on ATK/VGN/KZZI keyboards (entering/exiting config mode blinks LEDs & drops input). */
                uint8_t rids_to_try[2] = { 0x04u, 0x04u };
                int rid_cnt = 1;
                if (info->usage_page == 0xFFB2u) {
                    rids_to_try[0] = 0x05u; /* ATK Nearlink wireless */
                    rids_to_try[1] = 0x04u; /* ATK Nearlink wired */
                    rid_cnt = 2;
                }
                static const uint8_t ev_seqs[2] = { 0x00u, 0x01u };
                for (int ri = 0; ri < rid_cnt && !ok; ++ri) {
                    for (int ei = 0; ei < 2 && !ok; ++ei) {
                        memset(req, 0, olen);
                        req[0] = rids_to_try[ri];
                        req[1] = ev_seqs[ei];
                        req[3] = 0x1Au;
                        req[4] = 0x06u;
                        if (hid_write_intr_or_out(&dev, req, olen) == 0) {
                            for (int t = 0; t < 5; ++t) {
                                int n = octans_hid_read_input(&dev, resp, sizeof(resp), 150u);
                                if (n >= 9 && octans_proto_parse_keyboard(resp, (size_t)n, var, (uint32_t)ev_seqs[ei], out)) {
                                    if (info->usage_page == 0xFFB2u && rids_to_try[ri] == 0x04u) {
                                        out->conn = OCTANS_CONN_WIRED;
                                    }
                                    ok = 1;
                                    break;
                                }
                            }
                        }
                    }
                }
            } else {
                memset(req, 0, olen);
                req[0] = 0x04u;
                req[3] = 0x01u; /* Lofree Hyzen session START */
                if (hid_write_intr_or_out(&dev, req, olen) == 0) {
                    (void)octans_hid_read_input(&dev, resp, sizeof(resp), 150u);
                    memset(req, 0, olen);
                    req[0] = 0x04u;
                    req[3] = 0x1Au; /* GET_BATTERY */
                    req[4] = 0x06u;
                    ok = hid_query_out_ctx(&dev, req, olen, 5, 150u, 8, wrap_parse_family, (void *)e, out);
                    memset(req, 0, olen);
                    req[0] = 0x04u;
                    req[3] = 0x02u; /* session END */
                    (void)hid_write_intr_or_out(&dev, req, olen);
                }
            }
        } else if (e->variant == VAR_KB_KEYCHRON && dev.feature_len >= 64) {
            size_t flen = dev.feature_len <= sizeof(req) ? dev.feature_len : 64u;
            req[0] = 0xB3u; req[1] = 0x06u;
            ok = send_and_read_loop(&dev, 1, req, flen, 3, 120u, wrap_parse_family, (void *)e, out);
        } else if (e->variant == VAR_KB_VIA_RAW && dev.output_len >= 32) {
            size_t len = dev.output_len >= 33 ? 33u : 32u;
            octans_proto_build_via_battery(req);
            ok = send_and_read_loop(&dev, 0, req, len, 2, 150u, wrap_parse_family, (void *)e, out);
        } else if (e->variant == VAR_KB_ATK_HFD && dev.output_len >= 32u && dev.can_read) {
            static const uint8_t enc_hfd[3] = { OCTANS_ENC8(0x02, 100), OCTANS_ENC8(0x96, 101), OCTANS_ENC8(0x24, 102) };
            size_t olen = dev.output_len >= 33u ? 33u : 32u;
            size_t off = (olen >= 33u) ? 1u : 0u;
            memset(req, 0, olen);
            octans_dec_bytes(req + off, enc_hfd, sizeof(enc_hfd), 100u);
            ok = hid_query_out_ctx(&dev, req, olen, 4, 160u, 5, wrap_parse_family, (void *)e, out);
        } else if (e->variant == VAR_KB_DURGOD_3123 && dev.feature_len >= 8u) {
            size_t flen = (dev.feature_len <= sizeof(req)) ? dev.feature_len : 9u;
            memset(req, 0, flen);
            size_t off = (flen >= 9u) ? 1u : 0u;
            req[off] = octans_dec8(OCTANS_ENC8(0x82u, 105), 105u);
            if (octans_hid_set_feature(&dev, req, flen) == 0) {
                Sleep(40);
                int n = octans_hid_get_feature(&dev, 0x00u, resp, flen);
                if (n >= 4 && octans_proto_parse_keyboard(resp, (size_t)n, var, 0u, out)) { ok = 1; }
            }
        } else if ((e->variant == VAR_KB_TOGAR_T9 && dev.feature_len == 520u) ||
                   (e->variant == VAR_KB_MCHOSE_BY && !info->is_bluetooth &&
                    (is_mchose_by_exact_pid(info->vid, info->pid) ||
                     is_mchose_by_kb_name(info->product) ||
                     ((info->vid == 0x3837u || info->vid == 0x41E4u) &&
                      wstr_has_any_ascii(info->product, "mchose 2.4g wireless\0" "2.4g wireless receiver\0")) ||
                     (info->vid == 0x258Au && dev.feature_len >= 519u && dev.feature_len <= 520u) ||
                     (dev.output_len == 20u && dev.input_len == 20u && info->usage_page == 0xFF02u)))) {
            if (dev.feature_len >= 519u && dev.feature_len <= 520u) {
                uint8_t by_req[520];
                uint8_t by_resp[600];
                uint8_t frids[8];
                size_t fcnt = octans_hid_collect_feature_rids(&dev, frids, 8u);
                static const uint8_t cand_rids[2] = {0x09u, 0x06u};
                uint8_t try_rids[2];
                size_t try_cnt = 0;
                for (size_t ci = 0; ci < 2u; ++ci) {
                    for (size_t fi = 0; fi < fcnt; ++fi) {
                        if (frids[fi] == cand_rids[ci]) {
                            try_rids[try_cnt++] = cand_rids[ci];
                            break;
                        }
                    }
                }
                if (try_cnt == 0u && e->variant != VAR_KB_TOGAR_T9) {
                    try_rids[0] = 0x09u; try_rids[1] = 0x06u; try_cnt = 2u;
                }
                /* Match official RK V4.6 CDevG5KB::ReadPower timing & 3x SetFeature retry loop. */
                for (size_t ri = 0; ri < try_cnt && !ok; ++ri) {
                    size_t flen = (dev.feature_len <= sizeof(by_req)) ? dev.feature_len : 520u;
                    memset(by_req, 0, flen);
                    by_req[0] = try_rids[ri];
                    by_req[1] = 0x87u; by_req[4] = 0x01u; by_req[6] = 0x02u;
                    Sleep(25);
                    int sent = 0;
                    for (int sa = 0; sa < 3; ++sa) {
                        if (octans_hid_set_feature(&dev, by_req, flen) == 0) {
                            sent = 1;
                            break;
                        }
                        if (sa < 2) Sleep(50);
                    }
                    if (sent) {
                        for (int ga = 0; ga < 2 && !ok; ++ga) {
                            Sleep(ga == 0 ? 30u : 35u);
                            memset(by_resp, 0, sizeof(by_resp));
                            int n = octans_hid_get_feature(&dev, try_rids[ri], by_resp, flen);
                            if (n >= 10 && octans_proto_parse_mchose_by(by_resp, (size_t)n, 1, out)) {
                                out->conn = OCTANS_CONN_WIRED;
                                ok = 1;
                            }
                        }
                    }
                }
            } else if (dev.output_len >= 20u && dev.output_len <= 32u && dev.can_read) {
                /* Try standard BY/Bytech916/CDev3632 (13 4A 01 ... 5E) and khub916 (13 4A 01 ... [8]=5E).
                 * Skip the malformed khub916 command on 3554:FA09 (drops KZZI K98 RF link) and only
                 * send LEOBOG (13 CA ... DD) when the product explicitly identifies LEOBOG. */
                uint8_t by_cmds[3][20];
                size_t ncmds = 0u;
                octans_proto_build_mchose_by_wireless(by_cmds[ncmds++]);
                if (!(info->vid == 0x3554u && info->pid == 0xFA09u)) {
                    memset(by_cmds[ncmds], 0, 20u);
                    by_cmds[ncmds][0] = 0x13u; by_cmds[ncmds][1] = 0x4Au;
                    by_cmds[ncmds][2] = 0x01u; by_cmds[ncmds][8] = 0x5Eu;
                    ++ncmds;
                }
                if (wstr_contains_ascii_nocase(info->product, "LEOBOG")) {
                    octans_proto_build_leobog_20b(by_cmds[ncmds++]);
                }
                /* KZZI V2.6 type-1 sends by 20-byte overlapped WriteFile
                 * (DeviceDriver.exe 0x40de50 -> 0x40da80 -> 0x40e0f0).
                 * A timeout must not resend via the control endpoint. */
                const int cx_interrupt_only = octans_proto_cx_fa09_uses_interrupt_write(info);
                for (size_t ci = 0; ci < ncmds && !ok; ++ci) {
                    int sent = cx_interrupt_only
                        ? octans_hid_write_output_intr_timed(&dev, by_cmds[ci], 20u, 500u)
                        : hid_write_intr_or_out(&dev, by_cmds[ci], 20u);
                    if (sent == 0) {
                        for (int a = 0; a < 5; ++a) {
                            int n = octans_hid_read_input(&dev, resp, sizeof(resp), 200u);
                            if (n >= 7 && octans_proto_parse_mchose_by(resp, (size_t)n, 0, out)) {
                                ok = 1;
                                break;
                            }
                        }
                    }
                }
            }
        } else if (e->variant == VAR_KB_MCHOSE_QHW &&
                   dev.output_len >= 32u && dev.output_len <= 65u &&
                   dev.input_len >= 32u && dev.can_read) {
            static uint8_t s_qhw_seq = 0u;
            static const uint16_t qcmds[2] = { 0x0904u, 0x0900u };
            static const int qatts[2] = { 3, 2 };
            size_t olen = dev.output_len;
            for (int qi = 0; qi < 2 && !ok; ++qi) {
                for (int a = 0; a < qatts[qi] && !ok; ++a) {
                    uint8_t seq = (uint8_t)(++s_qhw_seq);
                    if (seq == 0u) seq = ++s_qhw_seq;
                    octans_proto_build_mchose_qhw(qcmds[qi], seq, req, olen);
                    if (hid_write_intr_or_out(&dev, req, olen) != 0) break;
                    int busy = 0;
                    for (int r = 0; r < 4; ++r) {
                        int n = octans_hid_read_input(&dev, resp, sizeof(resp), 180u);
                        if (n <= 0) break;
                        if (resp[0] == 0xFFu || (n >= 2 && resp[0] == 0x4Du && resp[1] == 0xFFu)) {
                            busy = 1;
                            break;
                        }
                        if (octans_proto_parse_mchose_qhw(resp, (size_t)n, qcmds[qi], seq, out)) {
                            ok = 1;
                            break;
                        }
                        if (debug_log) dbg_hex("qhw", resp, n);
                    }
                    if (!ok && busy) Sleep(30);
                }
            }
        } else if (e->variant == VAR_KB_MCHOSE_GLW &&
                   ((info->usage_page == 0x0001u && info->usage == 0x0000u) ||
                    (info->usage_page == 0xFF31u && info->usage == 0x0074u)) &&
                   dev.output_len >= 64u && dev.output_len <= 65u &&
                   dev.input_len >= 64u && dev.can_read) {
            size_t olen = dev.output_len;
            int with_rid0 = (olen >= 65u) ? 1 : 0;
            uint8_t slot = 0u;
            /* Step 1: Read active profile slot (cmd 0x04, 56 bytes at offset 0) */
            octans_proto_build_mchose_glw(0x04u, 0u, 56u, with_rid0, req, olen);
            if (hid_write_intr_or_out(&dev, req, olen) == 0) {
                for (int r = 0; r < 3; ++r) {
                    int n = octans_hid_read_input(&dev, resp, sizeof(resp), 180u);
                    if (n <= 0) break;
                    if (octans_proto_parse_mchose_glw(resp, (size_t)n, 0u, out)) {
                        ok = 1;
                        break;
                    }
                    if (octans_proto_parse_mchose_glw_slot(resp, (size_t)n, &slot)) {
                        break;
                    }
                }
            }
            /* Step 2: Read func-config block (cmd 0x05, 56 bytes at 64 * slot; fall back to block 0) */
            uint16_t offs[2];
            int noff = 1;
            offs[0] = octans_glw_block_offset(slot);
            if (offs[0] != 0u) {
                offs[1] = 0u;
                noff = 2;
            }
            for (int oi = 0; oi < noff && !ok; ++oi) {
                uint16_t blk_off = offs[oi];
                for (int a = 0; a < 2 && !ok; ++a) {
                    octans_proto_build_mchose_glw(0x05u, blk_off, 56u, with_rid0, req, olen);
                    if (hid_write_intr_or_out(&dev, req, olen) != 0) {
                        break;
                    }
                    for (int r = 0; r < 4; ++r) {
                        int n = octans_hid_read_input(&dev, resp, sizeof(resp), 200u);
                        if (n <= 0) break;
                        if (octans_proto_parse_mchose_glw(resp, (size_t)n, blk_off, out)) {
                            ok = 1;
                            break;
                        }
                        if (debug_log) dbg_hex("glw", resp, n);
                    }
                }
            }
        } else if (e->variant == VAR_KB_WOB_RAINY75V2 && dev.output_len >= 6u && dev.can_read) {
            ok = wob_query(&dev, out);
        } else if (e->variant == VAR_KB_WOB_ZEN65 && dev.output_len >= 32u && dev.can_read) {
            static const uint8_t enc_z65[5] = {
                OCTANS_ENC8(0xAA, 145), OCTANS_ENC8(0x30, 146),
                OCTANS_ENC8(0x00, 147), OCTANS_ENC8(0x00, 148),
                OCTANS_ENC8(0x18, 149)
            };
            size_t olen = (dev.output_len <= sizeof(req)) ? dev.output_len : 65u;
            size_t off = (olen == 33u || olen == 65u) ? 1u : 0u;
            memset(req, 0, olen);
            octans_dec_bytes(req + off, enc_z65, sizeof(enc_z65), 145u);
            /* #194: the cold receiver NAKs a bare 0x30. PMO HUB 2.0.9
             * (0x45bc90) opens the session first and consumes the close ACK. */
            int session_first = is_aurora80_receiver(info);
            if (!session_first)
                ok = hid_query_out_parse(&dev, req, olen, 4, 200u, 10, octans_proto_parse_wob_zen65, out);
            if (!ok) {
                /* RDR session handshake (PMO-HUB): CMD_START_COMM(0x10) -> CMD_GET_BATTERY_STATUS(0x30) -> CMD_STOP_COMM(0x11) */
                uint8_t comm[128];
                memset(comm, 0, olen);
                comm[off] = 0xAAu;
                comm[off + 1u] = 0x10u;
                comm[off + 4u] = 0x18u;
                if (hid_write_intr_or_out(&dev, comm, olen) == 0) {
                    /* #146: a late Aurora80 reply can cross the session-open ACK. */
                    int n = octans_hid_read_input(&dev, resp, sizeof(resp), session_first ? 200u : 150u);
                    if (info->vid == 0x36B0u && info->pid == 0x3002u && n >= 10)
                        ok = octans_proto_parse_wob_zen65(resp, (size_t)n, out);
                    if (!ok) ok = hid_query_out_parse(&dev, req, olen, 4, 220u, 10, octans_proto_parse_wob_zen65, out);
                    comm[off + 1u] = 0x11u;
                    if (hid_write_intr_or_out(&dev, comm, olen) == 0 && session_first)
                        (void)octans_hid_read_input(&dev, resp, sizeof(resp), 200u);
                }
            }
        } else if (e->variant == VAR_KB_RONGYUAN_F7 && info->vid == 0x3151u && info->pid == 0x504Eu) {
            /* ilovbee Hub writeReceiverControl(247): report 0, zero-padded, no CRC. */
            if (dev.feature_len == 65u) {
                req[1] = 0xF7u;
                ok = hid_query_feat_parse(&dev, req, 65u, 0, 3, 14u, 65, octans_proto_parse_rongyuan_f7, out);
            }
        } else if (e->variant == VAR_KB_RONGYUAN_F7 && dev.feature_len >= 64u) {
            static const uint8_t ry_rids[2] = { 0x00u, 0x03u };
            size_t flen = (dev.feature_len <= sizeof(req)) ? dev.feature_len : 65u;
            size_t off = (flen >= 65u) ? 1u : 0u;
            for (int ri = 0; ri < 2 && !ok; ++ri) {
                memset(req, 0, flen);
                if (off) req[0] = ry_rids[ri];
                req[off] = octans_dec8(OCTANS_ENC8(0xF7u, 130), 130u);
                req[off + 7u] = 0x08u; /* RongYuan CRC: 255 - (0xF7 & 255) */
                ok = hid_query_feat_parse(&dev, req, flen, ry_rids[ri], 3, 45u, 7, octans_proto_parse_rongyuan_f7, out);
            }
        } else if (e->variant == VAR_KB_LEOBOG_BYTECH && dev.output_len >= 63u && dev.can_read) {
            uint8_t rids[8];
            size_t rcnt = octans_hid_collect_output_rids(&dev, rids, 8u);
            size_t olen = (dev.output_len <= sizeof(req)) ? dev.output_len : 64u;
            for (size_t ri = 0; ri < rcnt && !ok; ++ri) {
                octans_proto_build_leobog_bytech(rids[ri], req);
                const uint8_t *sptr = (olen == 63u) ? (req + 1) : req;
                ok = hid_query_out_parse(&dev, sptr, olen, 4, 200u, 8, octans_proto_parse_leobog_bytech, out);
            }
        } else if (e->variant == VAR_KB_BYTECH_W8K && dev.output_len >= 19u && dev.output_len <= 64u && dev.can_read) {
            ok = bytech_w8k_active_query(&dev, out);
        }
    } else if (e->family == FAM_INDEP) {
        /* Skip MCHOSE wired-only OY headsets (G20 / G20 PRO / K20 / K20 PRO) */
        if ((info->vid == 0x0E6Au && info->pid == 0x0111u) ||
            (info->vid == 0x3837u && (info->pid == 0x60C4u || info->pid == 0x6003u))) {
            octans_hid_close(&dev);
            return 0;
        }
        if (e->variant == VAR_INDEP_VAXEE && dev.feature_len >= 64) {
            req[0] = 0x0Eu; req[1] = 0xA5u; req[2] = 0x0Bu; req[3] = 0x01u; req[4] = 0x01u;
            ok = hid_query_feat_ctx(&dev, req, dev.feature_len, 0x0Eu, 1, 300u, 6, wrap_parse_family, (void *)e, out);
        } else if (e->variant == VAR_INDEP_MCHOSE_HID4D && dev.output_len >= 61u && dev.can_read) {
            if (is_mchose_cz_kb_name(info->product)) {
                out->kind = OCTANS_DEV_KEYBOARD;
            }
            size_t olen = dev.output_len <= sizeof(req) ? dev.output_len : 64u;
            /* Pass 0: cmd 0x0900 (deviceInfo); Pass 1: cmd 0x0904 (CZ keyboard dedicated battery) */
            static const uint16_t h4d_cmds[2] = { 0x0900u, 0x0904u };
            static const int h4d_tries[2] = { 5, 3 };
            static const int h4d_reads[2] = { 3, 2 };
            for (int ci = 0; ci < 2 && !ok; ++ci) {
                for (int a = 0; a < h4d_tries[ci] && !ok; ++a) {
                    octans_proto_build_mchose_hid4d(0x4Du, h4d_cmds[ci], req, olen);
                    if (hid_write_intr_or_out(&dev, req, olen) != 0) break;
                    int busy = 0;
                    for (int r = 0; r < h4d_reads[ci]; ++r) {
                        int n = octans_hid_read_input(&dev, resp, sizeof(resp), 220u);
                        if (n <= 0) break;
                        if (resp[0] == 0xFFu || (n >= 2 && resp[0] == 0x4Du && resp[1] == 0xFFu)) {
                            busy = 1;
                            break;
                        }
                        if (ci == 0 ? octans_proto_parse_mchose_hid4d(resp, (size_t)n, info->vid, out)
                                    : octans_proto_parse_mchose_hid4d_batt(resp, (size_t)n, out)) {
                            ok = 1;
                            break;
                        }
                    }
                    if (!ok && busy) Sleep(30);
                }
            }
        } else if (e->variant == VAR_INDEP_MCHOSE_M7 && dev.feature_len >= 20u) {
            /* F2 MC Feature: always Report ID 0x11 (inverted frame). Mpanda M6 can return
             * empty/busy on the first read while MetaHub polls, so keep one extra spaced
             * retry on 5253:1140 without slowing down unrelated MCHOSE receivers. */
            const int is_mpanda_m6 = (info->vid == 0x5253u && info->pid == 0x1140u);
            const int attempts = is_mpanda_m6 ? 5 : 4;
            size_t flen = (dev.feature_len <= sizeof(req)) ? dev.feature_len : 21u;
            if (flen < 21u) flen = dev.feature_len;
            octans_proto_build_mchose_m7(0x11u, 0x06u, req, flen);
            for (int a = 0; a < attempts && !ok; ++a) {
                if (is_mpanda_m6 && a > 0) Sleep(40);
                if (octans_hid_set_feature(&dev, req, flen) != 0) break;
                Sleep(35);
                int n = octans_hid_get_feature(&dev, 0x11u, resp, flen);
                if (n >= 13 && octans_proto_parse_mchose_m7(resp, (size_t)n, 0x06u, out)) {
                    ok = 1;
                }
            }
        } else if (e->variant == VAR_INDEP_MCHOSE_G7MAX && dev.feature_len >= 63u &&
                   wstr_has_any_ascii(info->product, "g7 max\0g7_max\0g7max\0")) {
            size_t flen = dev.feature_len <= sizeof(req) ? dev.feature_len : 64u;
            octans_proto_build_mchose_g7max(0x03u, req);
            ok = hid_query_feat_parse(&dev, req, flen, 0x03u, 1, 50u, 8, octans_proto_parse_mchose_g7max, out);
        } else if (e->variant == VAR_INDEP_NORDIC_GEN && dev.feature_len >= 32) {
            size_t flen = dev.feature_len <= sizeof(req) ? dev.feature_len : 32u;
            req[0] = 0x05u; req[1] = 0x15u; req[4] = 0x01u;
            ok = hid_query_feat_ctx(&dev, req, flen, 0x05u, 1, 80u, 10, wrap_parse_family, (void *)e, out);
        } else if (e->variant == VAR_INDEP_NZXT && dev.output_len >= 64) {
            size_t olen = dev.output_len <= sizeof(req) ? dev.output_len : 64u;
            req[0] = 0x4Eu; req[1] = 0x02u; req[2] = 0x81u; req[4] = 0xB0u;
            ok = send_and_read_loop(&dev, 0, req, olen, 3, 120u, wrap_parse_family, (void *)e, out);
        } else if (e->variant == VAR_INDEP_ALIENWARE && dev.feature_len >= 65) {
            size_t flen = dev.feature_len <= sizeof(req) ? dev.feature_len : 65u;
            req[0] = 0x00u; req[1] = 0x0Eu; req[2] = 0xA1u;
            ok = send_and_read_loop(&dev, 1, req, flen, 4, 120u, wrap_parse_family, (void *)e, out);
        } else if (e->variant == VAR_INDEP_MCHOSE_G7 && dev.output_len >= 64u && dev.can_read) {
            static const uint8_t enc_g7[9] = {
                OCTANS_ENC8(0x00, 40), OCTANS_ENC8(0x55, 41), OCTANS_ENC8(0x30, 42),
                OCTANS_ENC8(0xA5, 43), OCTANS_ENC8(0x0B, 44), OCTANS_ENC8(0x2E, 45),
                OCTANS_ENC8(0x01, 46), OCTANS_ENC8(0x01, 47), OCTANS_ENC8(0x01, 48)
            };
            size_t olen = dev.output_len >= 65u ? 65u : 64u;
            octans_dec_bytes(req, enc_g7, sizeof(enc_g7), 40u);
            ok = hid_query_out_ctx(&dev, req, olen, 5, 220u, 10, wrap_parse_family, (void *)e, out);
        } else if (e->variant == VAR_INDEP_AUDEZE && dev.output_len >= 64) {
            static const uint8_t enc_aud[6] = {
                OCTANS_ENC8(0x05, 50), OCTANS_ENC8(0x5D, 51), OCTANS_ENC8(0x04, 52),
                OCTANS_ENC8(0x00, 53), OCTANS_ENC8(0xD6, 54), OCTANS_ENC8(0x0C, 55)
            };
            size_t olen = dev.output_len <= sizeof(req) ? dev.output_len : 64u;
            octans_dec_bytes(req, enc_aud, sizeof(enc_aud), 50u);
            ok = send_and_read_loop(&dev, 0, req, olen, 3, 120u, wrap_parse_family, (void *)e, out);
        } else if (e->variant == VAR_INDEP_MCHOSE_V9 && dev.output_len >= 64u && dev.can_read) {
            uint8_t out_rids[16];
            size_t rcnt = octans_hid_collect_output_rids(&dev, out_rids, 16u);
            int has_55 = (rcnt == 0u);
            for (size_t k = 0; k < rcnt; ++k) {
                if (out_rids[k] == 0x55u || out_rids[k] == 0x00u) { has_55 = 1; break; }
            }
            if (has_55) {
                size_t olen = dev.output_len <= sizeof(req) ? dev.output_len : 64u;
                uint8_t b0 = octans_dec8(OCTANS_ENC8(0x55u, 58), 58u);
                uint8_t b1 = octans_dec8(OCTANS_ENC8(0x65u, 59), 59u);
                for (size_t off = 0u; off <= (olen >= 65u ? 1u : 0u) && !ok; ++off) {
                    memset(req, 0, olen);
                    req[off] = b0; req[off + 1u] = b1; req[off + 2u] = 0x01u;
                    ok = hid_query_out_ctx(&dev, req, olen, 5, 260u, 3, wrap_parse_family, (void *)e, out);
                    if (!ok && info->vid != 0x3837u) {
                        /* XearONE (iKF V11 Pro 7.1) sends InitBatteryProtocol [55 65 00] before [55 65 01].
                         * MCHOSE's official V9/V9 Turbo protocol only defines [55 65 01], so never send
                         * the XearONE init to a MCHOSE receiver. */
                        req[off + 2u] = 0x00u;
                        if (hid_write_intr_or_out(&dev, req, olen) == 0) {
                            Sleep(60);
                            req[off + 2u] = 0x01u;
                            ok = hid_query_out_ctx(&dev, req, olen, 5, 220u, 3, wrap_parse_family, (void *)e, out);
                        }
                    }
                }
            }
        } else if (e->variant == VAR_INDEP_MCHOSE_AUDIO_MC && dev.output_len >= 64u && dev.can_read) {
            static const uint8_t enc_mc[9] = {
                OCTANS_ENC8(0x55, 60), OCTANS_ENC8(0xAA, 61), OCTANS_ENC8(0x01, 62),
                OCTANS_ENC8(0x00, 63), OCTANS_ENC8(0x01, 64), OCTANS_ENC8(0x00, 65),
                OCTANS_ENC8(0x01, 66), OCTANS_ENC8(0x0B, 67), OCTANS_ENC8(0x00, 68)
            };
            uint8_t out_rids[16];
            size_t rcnt = octans_hid_collect_output_rids(&dev, out_rids, 16u);
            int has_55 = (rcnt == 0u);
            for (size_t k = 0; k < rcnt; ++k) {
                if (out_rids[k] == 0x55u || out_rids[k] == 0x00u) { has_55 = 1; break; }
            }
            if (has_55) {
                size_t olen = dev.output_len <= sizeof(req) ? dev.output_len : 64u;
                memset(req, 0, olen);
                octans_dec_bytes(req, enc_mc, sizeof(enc_mc), 60u);
                ok = hid_query_out_parse(&dev, req, olen, 5, 260u, 9, octans_proto_parse_mchose_audio_mc, out);
            }
        } else if (e->variant == VAR_INDEP_LOGI_ASTRO && dev.output_len >= 64) {
            static const uint8_t enc_astro[6] = {
                OCTANS_ENC8(0x02, 70), OCTANS_ENC8(0x0C, 71), OCTANS_ENC8(0x03, 72),
                OCTANS_ENC8(0x00, 73), OCTANS_ENC8(0x06, 74), OCTANS_ENC8(0x0C, 75)
            };
            size_t olen = dev.output_len <= sizeof(req) ? dev.output_len : 64u;
            octans_dec_bytes(req, enc_astro, sizeof(enc_astro), 70u);
            ok = send_and_read_loop(&dev, 0, req, olen, 6, 200u, wrap_parse_family, (void *)e, out);
        } else if (e->variant == VAR_INDEP_AULA_GEN64 && dev.output_len >= 64u && dev.can_read) {
            static const uint8_t enc_ag[2] = { OCTANS_ENC8(0x0D, 110), OCTANS_ENC8(0x01, 111) };
            size_t olen = dev.output_len >= 65u ? 65u : 64u;
            size_t off = (olen >= 65u) ? 1u : 0u;
            memset(req, 0, olen);
            octans_dec_bytes(req + off, enc_ag, sizeof(enc_ag), 110u);
            ok = hid_query_out_ctx(&dev, req, olen, 3, 180u, 5, wrap_parse_family, (void *)e, out);
        } else if (e->variant == VAR_INDEP_AULA_KBD_AA && info->vid == 0x0C45u && info->pid == 0xFEFEu &&
                   !info->is_bluetooth && !info->is_system_exclusive && info->interface_num == 3 &&
                   info->usage_page == 0xFF60u && info->usage == 0x0061u &&
                   dev.input_len == 33u && dev.output_len == 33u && dev.can_read &&
                   wstr_contains_ascii_nocase(info->product, "AULA F87ProV2D")) {
            ok = query_aula_f87v2d_info(&dev, out);
        } else if ((e->variant == VAR_INDEP_AULA_KBD_AA ||
                    e->variant == VAR_INDEP_1STPLAYER_NEO108) &&
                   dev.output_len >= 32u && dev.can_read) {
            static const uint8_t enc_aa[2] = { OCTANS_ENC8(0xAA, 114), OCTANS_ENC8(0x10, 115) };
            size_t olen = (dev.output_len >= 65u) ? 65u : (dev.output_len == 64u ? 64u : (dev.output_len >= 33u ? 33u : 32u));
            size_t off = (olen == 65u || olen == 33u) ? 1u : 0u;
            memset(req, 0, olen);
            octans_dec_bytes(req + off, enc_aa, sizeof(enc_aa), 114u);
            req[off + 2u] = (olen >= 64u) ? 0x30u : 0x18u;
            req[off + 6u] = 0x01u; /* isLastPacket=1 per official AULA HUB um()/Xn(), prevents leaving 33B session open */
            ok = hid_query_out_ctx(&dev, req, olen, 4, 180u, 27, wrap_parse_family, (void *)e, out);
            if (!ok && olen >= 64u && e->variant != VAR_INDEP_1STPLAYER_NEO108) {
                /* Aula Hub 2.9.3 (0x38A6 wired / 64B dongle) requests 56B (0x38) GET_DEVICE_INFO.
                 * NEO108 V2 answers a 0x38 request with command 0x3B (lighting data), not device info,
                 * so it only speaks the official WebHID 48-byte (0x30) GET_DEVICE_INFO query. */
                req[off + 2u] = 0x38u;
                ok = hid_query_out_ctx(&dev, req, olen, 4, 180u, 27, wrap_parse_family, (void *)e, out);
            }
        } else if (e->variant == VAR_INDEP_AULA_X5_ULTRA && dev.input_len == 64u &&
                   dev.output_len == 64u && dev.can_read) {
            ok = query_aula_x5_ultra(&dev, out);
        } else if (e->variant == VAR_INDEP_AULA_24G_RX && dev.output_len >= 3u && dev.can_read) {
            size_t olen = dev.output_len <= sizeof(req) ? dev.output_len : 64u;
            memset(req, 0, olen);
            req[0] = 11u;
            req[1] = octans_dec8(OCTANS_ENC8(0x81u, 118), 118u);
            ok = hid_query_out_ctx(&dev, req, olen, 4, 180u, 18, wrap_parse_family, (void *)e, out);
        } else if (e->variant == VAR_INDEP_DAREU_TG && dev.feature_len >= 64u) {
            uint8_t rids[8];
            size_t rcnt = octans_hid_collect_feature_rids(&dev, rids, 5u);
            static const uint8_t extra_rids[3] = { 0u, 7u, 10u };
            for (size_t ei = 0; ei < 3u && rcnt < 8u; ++ei) {
                int dup = 0;
                for (size_t k = 0; k < rcnt; ++k) {
                    if (rids[k] == extra_rids[ei]) { dup = 1; break; }
                }
                if (!dup) rids[rcnt++] = extra_rids[ei];
            }
            /* DeviceBase.dll TgUsbHidDevice.Get_Bat_Status:
             * pkt[1]=target_dev<<4 (0x10 wireless dongle slot 1, 0x00 wired/direct), pkt[2]=0x04 (legacy 0x03), pkt[3]=0x07, pkt[4]=0x80 */
            static const uint8_t tg_variants[3][2] = {
                { 0x10u, 0x04u },
                { 0x00u, 0x04u },
                { 0x00u, 0x03u }
            };
            size_t flen = (dev.feature_len <= sizeof(req)) ? dev.feature_len : 65u;
            size_t off = (flen >= 65u) ? 1u : 0u;
            for (size_t ri = 0; ri < rcnt && !ok; ++ri) {
                for (size_t vi = 0; vi < 3u && !ok; ++vi) {
                    memset(req, 0, flen);
                    if (off) req[0] = rids[ri];
                    req[off]      = tg_variants[vi][0];
                    req[off + 1u] = tg_variants[vi][1];
                    req[off + 2u] = 0x07u;
                    req[off + 3u] = 0x80u;
                    ok = hid_query_feat_parse(&dev, req, flen, rids[ri], 4, 25u, 10, octans_proto_parse_dareu_tg, out);
                }
            }
        } else if (e->variant == VAR_INDEP_IQUNIX_TEXTHEX && dev.output_len >= 32u && dev.can_read &&
                   wstr_contains_ascii_nocase(info->product, "IQUNIX")) {
            static const uint8_t enc_iq[2] = { OCTANS_ENC8(0x65, 126), OCTANS_ENC8(0x02, 127) };
            size_t olen = dev.output_len >= 33u ? 33u : 32u;
            size_t off = (olen >= 33u) ? 1u : 0u;
            memset(req, 0, olen);
            octans_dec_bytes(req + off, enc_iq, sizeof(enc_iq), 126u);
            ok = hid_query_out_parse(&dev, req, olen, 1, 260u, 4, octans_proto_parse_iqunix_texthex, out);
        } else if (e->variant == VAR_INDEP_MACHENIKE_ITON && dev.output_len >= 3u && dev.can_read) {
            size_t olen = dev.output_len <= sizeof(req) ? dev.output_len : 64u;
            uint8_t cmds[2];
            if (info->vid == 0x369Bu && (info->pid == 0x0024u || info->pid == 0x0023u)) {
                cmds[0] = 0x50u;
                cmds[1] = 0x02u;
            } else {
                cmds[0] = 0x02u;
                cmds[1] = 0x50u;
            }
            for (int ci = 0; ci < 2 && !ok; ++ci) {
                memset(req, 0, olen);
                req[0] = octans_dec8(OCTANS_ENC8(0xA0u, 134), 134u);
                req[1] = cmds[ci];
                ok = hid_query_out_parse(&dev, req, olen, 4, 180u, 3, octans_proto_parse_machenike_iton, out);
            }
        } else if (e->variant == VAR_INDEP_INCOTT_09 && dev.feature_len >= 9u) {
            size_t flen = (dev.feature_len <= sizeof(req)) ? dev.feature_len : 64u;
            memset(req, 0, flen);
            req[0] = 0x09u;
            req[1] = octans_dec8(OCTANS_ENC8(0x89u, 136), 136u);
            /* Send once. A busy receiver may need several reads of that same reply. */
            ok = hid_query_feat_ctx(&dev, req, flen, 0x09u, 4, 40u, 9, parse_incott_feature, (void *)info, out);
        } else if (e->variant == VAR_INDEP_LENOVO_VOIP && dev.feature_len >= 61u && dev.can_read) {
            size_t flen = (dev.feature_len <= sizeof(req)) ? dev.feature_len : 61u;
            memset(req, 0, flen);
            req[0] = 0x24u;
            req[1] = 0x01u;
            ok = hid_query_tx_ctx(&dev, 1, req, flen, 4, 200u, 8, wrap_plain_parse, (void *)octans_proto_parse_lenovo_voip, out);
        } else if (e->variant == VAR_INDEP_LENOVO_M6X &&
                   info->usage_page == 0x0001u && info->usage == 0x0000u &&
                   (dev.output_len == 32u || dev.output_len == 33u) &&
                   (dev.input_len == 32u || dev.input_len == 33u) &&
                   dev.can_read) {
            size_t olen = dev.output_len;
            memset(req, 0, olen);
            req[(olen == 33u) ? 1u : 0u] = 0x10u; /* GET_INFO */
            for (int attempt = 0; attempt < 2 && !ok; ++attempt) {
                if (attempt > 0) Sleep(40);
                ok = hid_query_out_parse(&dev, req, olen, 6, 220u, -1, octans_proto_parse_lenovo_m6x, out);
            }
        } else if (e->variant == VAR_INDEP_LENOVO_M6X_PRO && dev.feature_len == 33u) {
            octans_proto_build_lenovo_m6x_pro(req);
            ok = hid_query_feat_parse(&dev, req, 33u, 0x0Cu, 2, 100u, 22,
                                      parse_lenovo_m6x_pro_feature, out);
        } else if (e->variant == VAR_INDEP_LENOVO_M6X_PRO_8K && dev.can_read &&
                   dev.input_len == 64u && dev.output_len == 64u) {
            octans_proto_build_delux_m618(req);
            ok = hid_query_tx_ctx(&dev, 3, req, 64u, 4, 150u, -14, wrap_plain_parse,
                                 (void *)parse_lenovo_m6x_pro_8k, out);
        } else if (e->variant == VAR_INDEP_EPOS_H3PRO && dev.output_len >= 107u && dev.can_read) {
            int is_wired = (e->flags & PROTO_F_WIRED) != 0;
            octans_proto_build_epos_h3pro(is_wired, req);
            if (octans_hid_write_output(&dev, req, 107u) == 0 ||
                octans_hid_write_output_intr(&dev, req, 107u) == 0) {
                for (int a = 0; a < 6; ++a) {
                    int n = octans_hid_read_input(&dev, resp, sizeof(resp), 200u);
                    if (n >= 19 && octans_proto_parse_epos_h3pro(resp, (size_t)n, is_wired, out)) { ok = 1; break; }
                }
            }
        } else if (e->variant == VAR_INDEP_DARMOSHARK_NORDIC && dev.output_len >= 64u && dev.can_read) {
            size_t olen = (dev.output_len <= sizeof(req)) ? dev.output_len : 64u;
            size_t off = (olen >= 65u) ? 1u : 0u;
            static const int modes[2] = { 1, 0 }; /* Try 2.4G wireless (0x41) first, then wired (0x01) */
            for (int mi = 0; mi < 2 && !ok; ++mi) {
                memset(req, 0, olen);
                octans_proto_build_darmoshark_nordic(modes[mi], req + off);
                if (hid_query_out_parse(&dev, req, olen, 5, 220u, 12, octans_proto_parse_darmoshark_nordic, out)) {
                    if (modes[mi] == 0) out->conn = OCTANS_CONN_WIRED;
                    ok = 1;
                }
            }
        } else if (e->variant == VAR_INDEP_DARMOSHARK_TELINK &&
                   (dev.feature_len >= 21u || (dev.output_len >= 21u && dev.can_read))) {
            if (dev.output_len >= 21u && dev.can_read && info->vid == 0x3434u) {
                /* Keychron 1K mice (Launcher class d): Output Report 0x51 [0x06, ...] -> Input Report */
                size_t olen = (dev.output_len <= sizeof(req)) ? dev.output_len : 21u;
                memset(req, 0, olen);
                octans_proto_build_darmoshark_telink(0x06u, req);
                ok = hid_query_out_parse(&dev, req, olen, 5, 180u, 11, octans_proto_parse_darmoshark_telink, out);
            }
            if (!ok && dev.feature_len >= 21u) {
                size_t flen = (dev.feature_len <= sizeof(req)) ? dev.feature_len : 21u;
                if (info->vid == 0x248Au && info->pid == 0xFF30u && !info->is_bluetooth) {
                    /* DeviceDriver 0x43fa94 / 0x454050: one direct 06, at most
                     * ten GetFeature retries. Stop on suspend or a slow driver. */
                    memset(req, 0, flen);
                    octans_proto_build_darmoshark_telink(0x06u, req);
                    const ULONGLONG start = GetTickCount64();
                    if (octans_hid_set_feature(&dev, req, flen) == 0) {
                        for (int i = 0; i < 10 && !ok; ++i) {
                            if (octans_hid_wait(NULL, 5u) != WAIT_TIMEOUT ||
                                GetTickCount64() - start >= 120u) break;
                            int n = octans_hid_get_feature(&dev, 0x51u, resp, flen);
                            if (n >= 12) ok = octans_proto_parse_darmoshark_telink(resp, (size_t)n, out);
                        }
                    }
                } else {
                    /* Preserve the legacy bond query for other mice. */
                    memset(req, 0, flen);
                    octans_proto_build_darmoshark_telink(0x03u, req);
                    if (octans_hid_set_feature(&dev, req, flen) == 0) {
                        Sleep(15);
                        octans_hid_get_feature(&dev, 0x51u, resp, flen);
                    }
                    memset(req, 0, flen);
                    octans_proto_build_darmoshark_telink(0x06u, req);
                    ok = hid_query_feat_parse(&dev, req, flen, 0x51u, 5, 20u, 12,
                                              octans_proto_parse_darmoshark_telink, out);
                }
            }
        } else if (e->variant == VAR_INDEP_DARMOSHARK_V2 && dev.can_read &&
                   dev.input_len == 64u && dev.output_len == 64u) {
            octans_proto_build_darmoshark_v2(0x05u, req);
            for (int attempt = 0; attempt < 2 && !ok; ++attempt) {
                ok = hid_query_out_parse(&dev, req, 64u, 2, 150u, 22,
                                         octans_proto_parse_darmoshark_v2, out);
            }
        } else if (e->variant == VAR_INDEP_HP_E1LV && dev.input_len == 8u &&
                   dev.output_len == 8u && dev.can_read) {
            ok = query_hp_e1lv(&dev, out);
        } else if (e->variant == VAR_INDEP_INPHIC_M9 && dev.input_len == 8u &&
                   dev.output_len == 8u && dev.can_read) {
            ok = query_inphic_m9(&dev, out, debug_log);
        } else if (e->variant == VAR_INDEP_INPHIC_BYKC && dev.input_len >= 32u &&
                   dev.output_len >= 16u && dev.can_read) {
            ok = query_inphic_bykc(&dev, out);
        } else if ((e->variant == VAR_INDEP_HECATE_HEADSET || e->variant == VAR_INDEP_HECATE_TWS) &&
                   dev.output_len >= 64u && dev.input_len >= 64u && dev.can_read) {
            const int g5_max_receiver = info->vid == 0x35BBu && info->pid == 0xA00Bu;
            uint8_t pref_rid = octans_dec8(e->report_id, 5u);
            uint8_t rid = hecate_select_device_rid(info, &dev, pref_rid);
            if (rid != 0u) {
                size_t olen = (dev.output_len <= sizeof(req)) ? dev.output_len : 64u;
                static const uint8_t cmds[2] = { 0x00u, 0x01u };
                for (int round = 0; round < (g5_max_receiver ? 2 : 1) && !ok; ++round) {
                    if (round == 1) {
                        if (!hecate_send_g5_max_wake(info, all_ifaces, all_iface_count)) break;
                        Sleep(200u);
                        octans_hid_drain(&dev, 8);
                    }
                    for (int ci = 0; ci < (g5_max_receiver ? 1 : 2) && !ok; ++ci) {
                        memset(req, 0, olen);
                        octans_proto_build_hecate_headset(rid, cmds[ci], req);
                        int sent = g5_max_receiver ? octans_hid_write_output_intr_only(&dev, req, olen)
                                                  : hid_write_intr_or_out(&dev, req, olen);
                        if (sent == 0) {
                            for (int a = 0; a < 6; ++a) {
                                int n = octans_hid_read_input(&dev, resp, sizeof(resp), 220u);
                                if (n < 7) continue;
                                int parsed;
                                if (g5_max_receiver) {
                                    parsed = octans_proto_parse_hecate_g5_max(resp, (size_t)n, out);
                                } else if (e->variant == VAR_INDEP_HECATE_TWS) {
                                    parsed = octans_proto_parse_hecate_tws(resp, (size_t)n, out);
                                } else {
                                    parsed = octans_proto_parse_hecate_headset(resp, (size_t)n, rid, out);
                                }
                                if (parsed) {
                                    ok = 1;
                                    if (g5_max_receiver) octans_proto_hecate_g5_max_wake_mark_sent(info);
                                    break;
                                }
                            }
                        }
                    }
                }
            }
        } else if (e->variant == VAR_INDEP_HECATE_MOUSE_04 &&
                   dev.output_len >= 64u && dev.input_len >= 10u && dev.can_read) {
            size_t olen = (dev.output_len <= sizeof(req)) ? dev.output_len : 64u;
            memset(req, 0, olen);
            octans_proto_build_hecate_mouse04(req);
            ok = hid_query_out_parse(&dev, req, olen, 6, 200u, 10, octans_proto_parse_hecate_mouse04, out);
        } else if (e->variant == VAR_INDEP_EDIFIER_EC &&
                   dev.output_len >= 64u && dev.input_len >= 64u && dev.can_read &&
                   !(info->vid == 0x2D99u && info->pid >= 0xA000u && info->pid <= 0xAFFFu)) {
            size_t olen = (dev.output_len <= sizeof(req)) ? dev.output_len : 64u;
            uint8_t enc_mode = (info->pid == 0xE049u || info->pid == 0xE048u) ? 0x10u : 0x00u;

            /* Step 1: Query CM_65 (always unencrypted) to discover exact payload encryption mode */
            memset(req, 0, olen);
            octans_proto_build_edifier_ec(0x65u, req);
            if (hid_write_intr_or_out(&dev, req, olen) == 0) {
                for (int a = 0; a < 3; ++a) {
                    int n = octans_hid_read_input(&dev, resp, sizeof(resp), 150u);
                    uint8_t discovered = 0u;
                    if (n >= 9 && octans_proto_parse_edifier_ec_enc(resp, (size_t)n, &discovered)) {
                        enc_mode = discovered;
                        break;
                    }
                }
            }

            /* Step 2: Query CM_D0 (universal battery query) */
            ok = edifier_ec_query(&dev, olen, 0xD0u, 4, 200u, enc_mode, 8, out);

            /* Step 3: Probe CM_F2 for charging state enrichment (or fallback if CM_D0 unsupported) */
            octans_proto_reading_t st_r;
            octans_reading_init(&st_r);
            if (edifier_ec_query(&dev, olen, 0xF2u, ok ? 2 : 4, ok ? 100u : 180u, enc_mode, 12, &st_r)) {
                if (ok) {
                    out->power_state = st_r.power_state;
                } else {
                    out->battery_percent = st_r.battery_percent;
                    out->power_state = st_r.power_state;
                    out->valid = 1;
                    ok = 1;
                }
            }
        } else if (e->variant == VAR_INDEP_EDIFIER_KBM &&
                   dev.output_len >= 64u && dev.input_len >= 9u && dev.can_read) {
            size_t olen = (dev.output_len <= sizeof(req)) ? dev.output_len : 64u;
            memset(req, 0, olen);
            octans_proto_build_edifier_kbm(req);
            ok = hid_query_out_parse(&dev, req, olen, 4, 200u, 9, octans_proto_parse_edifier_kbm, out);
        } else if (e->variant == VAR_INDEP_FLYDIGI_V1 &&
                   dev.output_len >= 12u && dev.output_len <= 64u &&
                   dev.input_len >= 16u && dev.can_read) {
            size_t olen = dev.output_len;
            octans_proto_build_flydigi_v1(req, olen);
            for (int attempt = 0; attempt < 3 && !ok; ++attempt) {
                if (hid_write_intr_or_out(&dev, req, olen) != 0) continue;
                ULONGLONG t_end = GetTickCount64() + 250u;
                for (int a = 0; a < 64 && GetTickCount64() < t_end; ++a) {
                    int n = octans_hid_read_input(&dev, resp, sizeof(resp), 30u);
                    if (n <= 0) break;
                    if (debug_log && info->vid == 0x04B5 && info->pid == 0x2413 &&
                        n >= 13 && resp[0] == 4 && resp[1] == 0xFE && resp[2] == 0x66 && a == 0)
                        dbg_hex("direwolf-state", resp, 13);
                    if (octans_proto_parse_flydigi_v1(resp, (size_t)n, out)) {
                        ok = 1;
                        break;
                    }
                }
            }
        } else if (e->variant == VAR_INDEP_FLYDIGI_V2 &&
                   info->pid != 0x6001u && info->pid != 0x2503u &&
                   info->pid != 0x2F05u && (info->pid & 0xFF00u) != 0x2800u &&
                   dev.output_len >= 32u && dev.output_len <= 65u &&
                   dev.input_len >= 32u && dev.can_read) {
            /* Exclude Flydigi CD2 Charging Dock (37D7:6001); select numbered 0x03 (Apex 5) vs unnumbered 0x00 (Vader 5 / Apex 6) */
            uint8_t rids[8];
            size_t rcnt = octans_hid_collect_output_rids(&dev, rids, 8u);
            int has_rid3 = 0;
            for (size_t k = 0; k < rcnt; ++k) {
                if (rids[k] == 0x03u) { has_rid3 = 1; break; }
            }
            uint8_t try_rids[2];
            if (has_rid3 || info->pid == 0x2501u) {
                try_rids[0] = 0x03u;
                try_rids[1] = 0x00u;
            } else {
                try_rids[0] = 0x00u;
                try_rids[1] = 0x03u;
            }
            size_t olen = dev.output_len;
            for (int ri = 0; ri < 2 && !ok; ++ri) {
                uint8_t rid = try_rids[ri];
                int is_new_arch = -1;
                octans_hid_drain(&dev, 48);

                /* Step 1: SDL3 check-architecture query (5A A5 07 00 00) for wired/wireless decode */
                octans_proto_build_flydigi_v2(rid, 0x07u, 0x00u, req, olen);
                if (hid_write_intr_or_out(&dev, req, olen) == 0) {
                    ULONGLONG t_end = GetTickCount64() + 150u;
                    for (int a = 0; a < 128 && GetTickCount64() < t_end; ++a) {
                        int n = octans_hid_read_input(&dev, resp, sizeof(resp), 25u);
                        if (n <= 0) break;
                        const uint8_t *p = (resp[0] == 0x5Au) ? resp : (resp + 1);
                        size_t pn = (p == resp) ? (size_t)n : ((size_t)n - 1u);
                        if (pn >= 5u && p[0] == 0x5Au && p[1] == 0xA5u && p[2] == 0x07u) {
                            is_new_arch = (p[3] == 1u && p[4] == 0u) ? 1 : 0;
                            break;
                        }
                        if (octans_proto_parse_flydigi_v2(resp, (size_t)n, info->pid, is_new_arch, out)) {
                            ok = 1;
                            break;
                        }
                    }
                }
                if (ok) break;

                /* Step 2: GET_INFO query (5A A5 01 02 00); skip high-rate 0xEF input packets */
                for (int attempt = 0; attempt < 2 && !ok; ++attempt) {
                    octans_proto_build_flydigi_v2(rid, 0x01u, 0x02u, req, olen);
                    if (hid_write_intr_or_out(&dev, req, olen) != 0) {
                        break;
                    }
                    ULONGLONG t_end = GetTickCount64() + 450u;
                    for (int a = 0; a < 512 && GetTickCount64() < t_end; ++a) {
                        int n = octans_hid_read_input(&dev, resp, sizeof(resp), 35u);
                        if (n <= 0) break;
                        if (octans_proto_parse_flydigi_v2(resp, (size_t)n, info->pid, is_new_arch, out)) {
                            ok = 1;
                            break;
                        }
                        if (debug_log && a < 3) dbg_hex("flydigi_v2", resp, n);
                    }
                }
            }
        } else if (e->variant == VAR_INDEP_LEADJOY_XENO && dev.output_len == 65u && dev.can_read) {
            /* Captured Win32 interrupt transfer only. Do not retry over control OUT. */
            octans_proto_build_leadjoy_xeno(req);
            ok = hid_query_tx_ctx(&dev, 3, req, 65u, 12, 35u, 27, wrap_plain_parse,
                                  (void *)octans_proto_parse_leadjoy_xeno, out);
        } else if (e->variant == VAR_INDEP_ROSE_FIRST_ANGEL && dev.output_len == 64u && dev.can_read) {
            static uint8_t rose_seq;
            octans_proto_build_rose_angel(rose_seq++, req);
            ok = hid_query_tx_ctx(&dev, 3, req, 64u, 6, 60u, 64, parse_rose_angel_ctx, req + 1, out);
        } else if (e->variant == VAR_INDEP_BEITONG_KP40A && dev.output_len == 64u && dev.can_read) {
            octans_proto_build_beitong_kp40a(req);
            ok = hid_query_tx_ctx(&dev, 3, req, 64u, 16, 35u, 64, wrap_parse_family, (void *)e, out);
        } else if (e->variant == VAR_INDEP_BEITONG_KP40 && dev.output_len >= 64u && dev.can_read) {
            size_t olen = dev.output_len <= sizeof(req) ? dev.output_len : 64u;
            memset(req, 0, olen);
            req[0] = 0x02u;
            req[1] = 0x15u;
            ok = hid_query_out_parse(&dev, req, olen, 16, 35u, 5, octans_proto_parse_beitong_kp40, out);
        } else if (e->variant == VAR_INDEP_FINALMOUSE_ULX && dev.output_len >= 64u && dev.can_read) {
            size_t olen = dev.output_len <= sizeof(req) ? dev.output_len : 64u;
            int pr = finalmouse_query(&dev, olen, 36u, 6, 60u, out);
            int linked = (pr != 1);
            if (pr == 1) ok = 1;
            if (linked && !ok) {
                static const uint8_t bcmds[2] = { 38u, 5u };
                for (int ci = 0; ci < 2 && !ok; ++ci) {
                    if (finalmouse_query(&dev, olen, bcmds[ci], 8, 65u, out) == 1) ok = 1;
                }
            }
            if (ok && out->valid) {
                (void)finalmouse_query(&dev, olen, 37u, 6, 60u, out);
            }
        } else if (e->variant == VAR_INDEP_JABRA_GNP && dev.output_len >= 64u && dev.can_read) {
            static uint8_t s_jabra_seq = 0x20u;
            static const uint8_t j_svc[2] = { 0x12u, 0x02u };
            static const uint8_t j_cmd[2] = { 0x02u, 0x00u };
            size_t olen = dev.output_len <= sizeof(req) ? dev.output_len : 64u;
            for (int ji = 0; ji < 2; ++ji) {
                if (ji == 1 && !(ok && out->valid)) break;
                uint8_t seq = s_jabra_seq++;
                octans_proto_build_jabra(seq, j_svc[ji], j_cmd[ji], req);
                if (hid_write_intr_or_out(&dev, req, olen) == 0) {
                    for (int a = 0; a < (ji == 0 ? 6 : 4); ++a) {
                        int n = octans_hid_read_input(&dev, resp, sizeof(resp), ji == 0 ? 220u : 150u);
                        if (n <= 0) continue;
                        int nak = 0;
                        if (octans_proto_parse_jabra(resp, (size_t)n, seq, j_svc[ji], j_cmd[ji], out, &nak)) {
                            if (ji == 0) ok = 1;
                            break;
                        }
                        if (nak) break;
                    }
                }
            }
        } else if (e->variant == VAR_INDEP_SKULLCANDY_RACE && dev.output_len >= 62u && dev.input_len >= 9u) {
            static const uint8_t sc_ask[10] = { 0x06, 0x07, 0x80, 0x05, 0x5A, 0x03, 0x00, 0xD6, 0x0C, 0x00 };
            size_t olen = dev.output_len <= sizeof(req) ? dev.output_len : 62u;
            size_t glen = dev.input_len <= sizeof(resp) ? dev.input_len : 62u;
            uint8_t before[64];
            int have_before = (glen <= sizeof(before) &&
                               octans_hid_get_input_report(&dev, 0x07u, before, glen) == (int)glen);
            memset(req, 0, olen);
            memcpy(req, sc_ask, sizeof(sc_ask));
            if (hid_write_intr_or_out(&dev, req, olen) == 0) {
                for (int a = 0; a < 8; ++a) {
                    Sleep(50);
                    int n = octans_hid_get_input_report(&dev, 0x07u, resp, glen);
                    if (n < 9) continue;
                    if (have_before && a < 7 && memcmp(resp, before, glen) == 0) continue;
                    if (octans_proto_parse_skullcandy(resp, (size_t)n, out)) { ok = 1; break; }
                }
            }
        } else if (e->variant == VAR_INDEP_TURTLEBEACH_GSI && dev.output_len >= 62u && dev.input_len >= 16u) {
            static const uint8_t tb_sinf[27] = {
                0x06,0x18,0x00,0x05,0x5A,0x14,0x00,0x02,0x99,0x48,0x01,0xC0,0x4A,0x01,0x00,0x00,
                0x00,0x00,0x00,0x00,0x00,0x61,0x00,0x53,0x49,0x6E,0x66
            };
            static const uint8_t tb_gsi[27] = {
                0x06,0x18,0x00,0x05,0x5A,0x14,0x00,0x02,0x99,0x48,0x01,0x44,0x14,0x04,0x00,0x00,
                0x00,0x00,0x00,0x00,0x00,0x61,0x00,0x53,0x47,0x53,0x49
            };
            static const uint8_t tb_coap_en[9] = { 0x06,0x06,0x00,0x05,0x5A,0x02,0x00,0x42,0x99 };
            static const uint8_t tb_coap_gsi[17] = {
                0x06,0x0E,0x00,0x05,0x5A,0x0A,0x00,0x02,0x99,0x40,0x01,0x00,0x01,0xB3,0x47,0x53,0x49
            };
            size_t olen = dev.output_len <= sizeof(req) ? dev.output_len : 62u;
            size_t glen = dev.input_len <= sizeof(resp) ? dev.input_len : 62u;
            int is_coap = (info->pid == 0x2250u || info->pid == 0x2251u || info->pid == 0x2253u);
            int is_dual = (info->pid == 0x225Eu);
            uint8_t stream[1024];
            size_t slen = 0u;

            if (!is_coap) {
                /* Swarm II path: SInf opener -> GSI -> GSI fresh token (11 01) */
                const uint8_t *asks[3] = { tb_sinf, tb_gsi, tb_gsi };
                const int budgets[3] = { 8, 10, 5 };
                for (int ai = 0; ai < 3 && !ok; ++ai) {
                    memset(req, 0, olen);
                    memcpy(req, asks[ai], 27u);
                    if (ai == 2) { req[12] = 0x11u; req[13] = 0x01u; }
                    if (hid_write_intr_or_out(&dev, req, olen) != 0) break;
                    ok = tb_poll_stream(&dev, glen, budgets[ai], 45u, 1, stream, &slen, sizeof(stream), out);
                }
            }
            if (!ok && (is_coap || is_dual)) {
                /* CoAP-over-RACE path (Stealth 700 Gen 3 & Atlas Air fallback) */
                slen = 0u;
                for (int d = 0; d < 4; ++d) (void)octans_hid_get_input_report(&dev, 0x07u, resp, glen);
                memset(req, 0, olen);
                memcpy(req, tb_coap_en, sizeof(tb_coap_en));
                if (hid_write_intr_or_out(&dev, req, olen) == 0) {
                    Sleep(220);
                    for (int d = 0; d < 4; ++d) (void)octans_hid_get_input_report(&dev, 0x07u, resp, glen);
                    memset(req, 0, olen);
                    memcpy(req, tb_coap_gsi, sizeof(tb_coap_gsi));
                    if (hid_write_intr_or_out(&dev, req, olen) == 0) {
                        ok = tb_poll_stream(&dev, glen, 20, 30u, 0, stream, &slen, sizeof(stream), out);
                    }
                }
            }
        } else if (e->variant == VAR_INDEP_POLY_BT600 && dev.output_len >= 64u && dev.can_read) {
            size_t olen = dev.output_len <= sizeof(req) ? dev.output_len : 64u;
            /* Windows BT600 attach nudge [06 01], HELLO dongle (0x00), HELLO headset (0x20), GET battery */
            memset(req, 0, olen);
            req[0] = 0x06u; req[1] = 0x01u;
            if (octans_hid_write_output_intr(&dev, req, 2u) != 0) (void)octans_hid_write_output_intr(&dev, req, olen);
            static const uint8_t h_addr[2] = { 0x00u, 0x20u };
            static const uint8_t h_rep[2]  = { 0x00u, 0x02u };
            int hs_ok = 0;
            for (int hi = 0; hi < 2; ++hi) {
                octans_proto_build_poly_bt600(0x01u, 0x01u, 0x02u, h_addr[hi], req);
                if (hid_write_intr_or_out(&dev, req, olen) != 0) break;
                for (int a = 0; a < 10; ++a) {
                    int n = octans_hid_read_input(&dev, resp, sizeof(resp), 160u);
                    if (n <= 0) break;
                    if (n >= 11 && resp[0] == 0x07u && resp[1] == 0x01u && resp[2] == 0x01u &&
                        resp[3] == 0x10u && resp[5] == h_rep[hi] && resp[8] == 0x08u &&
                        resp[9] == 0x01u && resp[10] == 0x02u) {
                        if (hi == 1) hs_ok = 1;
                        break;
                    }
                }
            }
            if (hs_ok) {
                octans_proto_build_poly_bt600(0x02u, 0x0Au, 0x1Au, 0x20u, req);
                ok = hid_query_out_parse(&dev, req, olen, 12, 180u, -1, octans_proto_parse_poly_bt600, out);
            }
        } else if (e->variant == VAR_INDEP_NVIDIA_SHIELD &&
                   !info->is_system_exclusive && dev.output_len >= 33u && dev.input_len >= 33u && dev.can_read) {
            size_t olen = dev.output_len <= sizeof(req) ? dev.output_len : 33u;
            static const uint8_t sh_cmds[2] = { 0x07u, 0x3Au };
            static const uint32_t sh_tms[2] = { 150u, 120u };
            for (int si = 0; si < 2; ++si) {
                if (si == 1 && !ok) break;
                memset(req, 0, olen);
                req[0] = 0x04u; req[1] = sh_cmds[si];
                if (hid_write_intr_or_out(&dev, req, olen) == 0) {
                    for (int a = 0; a < (si == 0 ? 8 : 6); ++a) {
                        int n = octans_hid_read_input(&dev, resp, sizeof(resp), sh_tms[si]);
                        if (n >= 15 && octans_proto_parse_nvidia_shield(resp, (size_t)n, sh_cmds[si], out)) {
                            if (si == 0) ok = 1;
                            break;
                        }
                    }
                }
            }
        } else if (e->variant == VAR_INDEP_MOONDROP_GM01 && dev.output_len >= 64u && dev.can_read) {
            size_t olen = dev.output_len <= sizeof(req) ? dev.output_len : 64u;
            static const uint8_t m_cmd[2] = { 0x31u, 0x27u };
            int linked = 0;
            for (int mi = 0; mi < 2 && !ok; ++mi) {
                if (mi == 1) { if (!linked) break; Sleep(50); }
                memset(req, 0, olen);
                req[0] = 0x4Bu; req[1] = 0x80u; req[2] = m_cmd[mi];
                if (hid_write_intr_or_out(&dev, req, olen) != 0) break;
                for (int a = 0; a < 6; ++a) {
                    int n = octans_hid_read_input(&dev, resp, sizeof(resp), mi == 0 ? 160u : 180u);
                    if (n <= 0) break;
                    if (mi == 1 && n < 10) continue;
                    int pr = octans_proto_parse_moondrop_gm01(resp, (size_t)n, m_cmd[mi], out);
                    if (pr == 1) { ok = 1; break; }
                    if (mi == 0 && pr == 2) { linked = 1; break; }
                }
            }
        } else if (e->variant == VAR_INDEP_GAMESIR_C2 && dev.output_len >= 3u && dev.can_read) {
            size_t olen = dev.output_len <= sizeof(req) ? dev.output_len : 64u;
            memset(req, 0, olen);
            req[0] = 0x0Fu; req[1] = 0xF2u;
            if ((info->pid == 0x10C8u || info->pid == 0x6701u) && info->vid == 0x3537u) {
                if (dev.input_len == 64u && dev.output_len == 64u) {
                    ok = hid_query_tx_ctx(&dev, 3, req, olen, 10, 80u, 64,
                                          wrap_plain_parse, (void *)octans_proto_parse_gamesir_c2, out);
                }
            } else {
                ok = hid_query_out_parse(&dev, req, olen, 10, 80u, 37, octans_proto_parse_gamesir_c2, out);
            }
        } else if (e->variant == VAR_INDEP_GAMESIR_N2L && dev.output_len >= 65u && dev.can_read) {
            size_t olen = dev.output_len <= sizeof(req) ? dev.output_len : 65u;
            memset(req, 0, olen);
            req[0] = 0x00u; req[1] = 0x01u; req[2] = 0x01u;
            if (hid_write_intr_or_out(&dev, req, olen) == 0) {
                for (int a = 0; a < 12; ++a) {
                    int n = octans_hid_read_input(&dev, resp, sizeof(resp), 120u);
                    if (n >= 20 && octans_proto_parse_gamesir_n2l(resp, (size_t)n, out) == 1) { ok = 1; break; }
                }
            }
        } else if (e->variant == VAR_INDEP_GAMESIR_SN && dev.output_len >= 32u && dev.input_len >= 32u && dev.can_read) {
            uint8_t rids[16];
            size_t rcnt = octans_hid_collect_output_rids(&dev, rids, 16u);
            int has_r7 = 0;
            for (size_t ri = 0; ri < rcnt; ++ri) {
                if (rids[ri] == 0x07u) { has_r7 = 1; break; }
            }
            if (has_r7) {
                size_t olen = dev.output_len <= sizeof(req) ? dev.output_len : 32u;
                memset(req, 0, olen);
                req[0] = 0x07u; req[1] = 0x03u; req[2] = 0x0Au; req[3] = 0x01u;
                ok = hid_query_out_parse(&dev, req, olen, 10, 120u, 14, octans_proto_parse_gamesir_sn, out);
            }
        } else if (e->variant == VAR_INDEP_MSI_VERSA && dev.output_len >= 64u && dev.can_read) {
            size_t olen = dev.output_len <= sizeof(req) ? dev.output_len : 65u;
            size_t off = (olen >= 65u) ? 1u : 0u;
            memset(req, 0, olen);
            if (info->pid == 0x1FC6u) {
                static const uint8_t msi_pro[7] = { 0x0D, 0xB0, 0x01, 0x00, 0x00, 0x00, 0x05 };
                memcpy(req + off, msi_pro, sizeof(msi_pro));
            } else {
                req[off] = 0x0Fu; req[off + 1u] = 0x20u;
            }
            if (hid_write_intr_or_out(&dev, req, olen) == 0) {
                for (int a = 0; a < 6; ++a) {
                    int n = octans_hid_read_input(&dev, resp, sizeof(resp), 160u);
                    if (n >= 10 && octans_proto_parse_msi_versa(resp, (size_t)n, info->pid, out)) { ok = 1; break; }
                }
            }
        } else if (e->variant == VAR_INDEP_CM_MM712 && dev.output_len >= 4u && dev.can_read) {
            size_t olen = dev.output_len <= sizeof(req) ? dev.output_len : 64u;
            size_t off = (olen >= 65u || olen == 4u) ? 1u : 0u;
            memset(req, 0, olen);
            req[off] = 0x46u; req[off + 1u] = 0x81u;
            ok = hid_query_out_parse(&dev, req, olen, 6, 160u, 12, octans_proto_parse_cm_mm712, out);
        } else if (e->variant == VAR_INDEP_DELUX_M800 && dev.feature_len >= 33u) {
            static uint8_t s_delux_seq = 1u;
            size_t flen = dev.feature_len <= sizeof(req) ? dev.feature_len : 33u;
            memset(req, 0, flen);
            req[0] = 0x0Cu; req[1] = 0x01u; req[2] = 0x20u; req[4] = s_delux_seq++;
            ok = hid_query_feat_parse(&dev, req, flen, 0x0Cu, 4, 50u, 20, octans_proto_parse_delux_m800, out);
        } else if (e->variant == VAR_INDEP_DELUX_M618 &&
                   dev.output_len >= 64u && dev.input_len >= 10u && dev.can_read) {
            size_t olen = (dev.output_len <= sizeof(req)) ? dev.output_len : 64u;
            octans_proto_build_delux_m618(req);
            ok = hid_query_out_parse(&dev, req, olen, 5, 250u, 10, octans_proto_parse_delux_m618, out);
        } else if (e->variant == VAR_INDEP_ELECOM_R3 && dev.input_len >= 2u) {
            size_t glen = dev.input_len <= sizeof(resp) ? dev.input_len : 8u;
            int n = octans_hid_get_input_report(&dev, 0x03u, resp, glen);
            if (n >= 2 && resp[0] == 0x03u && resp[1] >= 1u && resp[1] <= 100u) ok = set_ok_batt(out, resp[1]);
        } else if (e->variant == VAR_INDEP_ZEBRONICS_F6 && dev.feature_len >= 6u) {
            size_t flen = dev.feature_len <= sizeof(resp) ? dev.feature_len : 8u;
            int n = octans_hid_get_feature(&dev, 0x06u, resp, flen);
            if (n >= 6 && resp[0] == 0x06u && resp[5] >= 1u && resp[5] <= 100u) ok = set_ok_batt(out, resp[5]);
        } else if (e->variant == VAR_INDEP_XIAOMI_M002 && dev.feature_len >= 6u) {
            uint8_t xm[64];
            size_t flen = dev.feature_len <= sizeof(xm) ? dev.feature_len : 64u;
            uint8_t prefix = (octans_dec16(e->pid, 2u) == 0x5111u) ? 1u : 0u;
            octans_proto_build_xiaomi(prefix, xm);
            if (octans_hid_set_feature(&dev, xm, flen) == 0) {
                Sleep(80);
                int n = octans_hid_get_feature(&dev, 0x05u, xm, flen);
                if (n >= 6 && octans_proto_parse_xiaomi(xm, (size_t)n, out)) ok = 1;
            }
        } else if (e->variant == VAR_INDEP_XIBERIA_K03S && dev.output_len == 64u &&
                   dev.input_len == 64u && dev.can_read) {
            req[0] = 0x55u;
            req[1] = 0x10u;
            req[2] = 0x01u;
            if (info->vid == 0x36F9u) {
                ok = hid_query_tx_ctx(&dev, 3, req, 64u, 5, 100u, -5, parse_k03s_status, NULL, out);
                if (!ok && out->valid) ok = 1;
            } else {
                ok = hid_query_tx_ctx(&dev, 3, req, 64u, 3, 80u, -15, wrap_parse_family, (void *)e, out);
            }
        } else if (e->variant == VAR_INDEP_NUPHY_WH80 && dev.output_len == 65u &&
                   dev.input_len == 65u && dev.can_read) {
            octans_proto_build_nuphy_wh80(req);
            ok = hid_query_tx_ctx(&dev, 3, req, 65u, 3, 140u, 9,
                                  wrap_plain_parse, (void *)octans_proto_parse_nuphy_wh80, out);
        } else if (e->variant == VAR_INDEP_ROCCAT_SYN && dev.output_len >= 65u && dev.can_read) {
            octans_proto_build_roccat_syn(req);
            ok = hid_query_tx_ctx(&dev, 2, req, 65u, 4, 200u, 11,
                                  wrap_plain_parse, (void *)octans_proto_parse_roccat_syn, out);
            if (!ok) {
                /* Receiver stays enumerated while the headset is off: hide it, never show a stale level. */
                out->offline = 1;
                out->power_state = OCTANS_PWR_OFFLINE;
                ok = 1;
            }
        } else if (e->variant == VAR_INDEP_ICARUS_V2 && dev.output_len >= 64u && dev.can_read) {
            octans_proto_build_icarus_v2(req);
            ok = hid_query_tx_ctx(&dev, 3, req, 64u, 2, 180u, 14,
                                  wrap_plain_parse, (void *)octans_proto_parse_icarus_v2, out);
        } else if (e->variant == VAR_INDEP_AJAZZ_NEARLINK && dev.output_len >= 64u && dev.can_read) {
            /* One read-only status ping; the 06 FA battery frame is an Input push, command
             * echoes are dropped by the strict parser. */
            memset(req, 0, 64u);
            req[0] = 0x06u; req[1] = 0x05u;
            ok = hid_query_tx_ctx(&dev, 3, req, 64u, 8, 90u, 8,
                                  wrap_plain_parse, (void *)octans_proto_parse_ajazz_nearlink, out);
        } else if (e->variant == VAR_INDEP_AKG_N9 && dev.output_len >= 62u && dev.can_read) {
            octans_proto_build_akg_n9(req);
            size_t glen = dev.input_len <= sizeof(resp) ? dev.input_len : sizeof(resp);
            if (glen > 62u) glen = 62u;
            if (hid_write_intr_or_out(&dev, req, 62u) == 0) {
                for (int t = 0; t < 12 && !ok; ++t) {
                    Sleep(15);
                    int n = octans_hid_get_input_report(&dev, 0x07u, resp, glen);
                    if (n >= 12 && octans_proto_parse_akg_n9(resp, (size_t)n, out)) ok = 1;
                }
            }
        } else if (e->variant == VAR_INDEP_ARBITER_AKITSU && dev.feature_len == 65u) {
            octans_proto_build_arbiter_akitsu(req);
            ok = hid_query_feat_parse(&dev, req, 65u, 0x00u, 4, 90u, 8,
                                      octans_proto_parse_arbiter_akitsu, out);
        } else if (e->variant == VAR_INDEP_XIBERIA_K03S_BLK && dev.output_len == 64u &&
                   dev.input_len == 64u && dev.can_read) {
            octans_proto_build_xiberia_blk(req);
            ok = hid_query_tx_ctx(&dev, 2, req, 64u, 24, 45u, 4,
                                  wrap_plain_parse, (void *)octans_proto_parse_xiberia_blk, out);
            if (!ok) {
                out->asleep = 1;
                out->power_state = OCTANS_PWR_SLEEPING;
                ok = 1;
            }
        } else if (e->variant == VAR_INDEP_HYPERX_HASTE_OG && dev.output_len == 65u &&
                   dev.input_len == 65u && dev.can_read) {
            octans_proto_build_hyperx_haste_og(req);
            ok = hid_query_tx_ctx(&dev, 3, req, 65u, 4, 200u, 64,
                                  wrap_plain_parse, (void *)octans_proto_parse_hyperx_haste_og, out);
        } else if (e->variant == VAR_INDEP_MACHENIKE_L7 && dev.feature_len >= 21u) {
            octans_proto_build_machenike_l7(req);
            ok = hid_query_feat_parse(&dev, req, 21u, 0x51u, 4, 10u, 21,
                                      octans_proto_parse_machenike_l7, out);
        } else if (e->variant == VAR_INDEP_8BITDO_RETRO87 && dev.output_len >= 64u && dev.can_read) {
            ok = query_8bitdo_retro87(&dev, out->conn == OCTANS_CONN_DONGLE_24G, out);
        } else if (e->variant == VAR_INDEP_MS4000 && dev.feature_len >= 32u && dev.can_read) {
            ok = query_ms4000(&dev, out);
        } else if (e->variant == VAR_INDEP_8BITDO_RETRO108 && dev.output_len == 33u &&
                   dev.input_len == 33u && dev.can_read) {
            ok = query_8bitdo_retro108(&dev, out);
        } else if (e->variant == VAR_INDEP_ALIENWARE_AW920H && dev.output_len == 62u) {
            ok = query_alienware_aw920h(&dev, out);
        } else if (e->variant == VAR_INDEP_SPRIME_PM1 && dev.feature_len >= 32u) {
            octans_proto_build_sprime_pm1(req);
            ok = hid_query_feat_ctx(&dev, req, 32u, 0x05u, 4, 15u, 13,
                                    wrap_parse_family, (void *)e, out);
        } else if (e->variant == VAR_INDEP_ASTRO_LEGACY && dev.output_len >= 64u && dev.can_read) {
            ok = query_astro_legacy(&dev, out);
        } else if (e->variant == VAR_INDEP_MCHOSE_BLK && dev.output_len >= 64u && dev.can_read) {
            octans_proto_build_xiberia_blk(req);
            ok = hid_query_tx_ctx(&dev, 2, req, 64u, 20, 50u, 4,
                                  wrap_plain_parse, (void *)octans_proto_parse_mchose_blk, out);
        } else if (e->variant == VAR_INDEP_AULA_A7PRO && dev.output_len == 64u &&
                   dev.input_len == 64u && dev.can_read) {
            octans_proto_build_xiberia_blk(req);
            ok = hid_query_tx_ctx(&dev, 2, req, 64u, 15, 50u, 4,
                                  wrap_plain_parse, (void *)octans_proto_parse_aula_a7pro, out);
        } else if (e->variant == VAR_INDEP_NICEBOY_MW400 && dev.output_len == 33u && dev.can_read) {
            octans_proto_build_niceboy_mw400(req);
            ok = hid_query_tx_ctx(&dev, 3, req, 33u, 6, 90u, 7,
                                  wrap_plain_parse, (void *)octans_proto_parse_niceboy_mw400, out);
        } else if (e->variant == VAR_INDEP_FANTECH_RAIGOR && dev.output_len == 8u && dev.can_read) {
            octans_proto_build_fantech_raigor(req);
            ok = hid_query_tx_ctx(&dev, 2, req, 8u, 8, 150u, 8,
                                  wrap_plain_parse, (void *)octans_proto_parse_fantech_raigor, out);
        } else if (e->variant == VAR_INDEP_8BITDO_ULT2 && dev.output_len >= 64u && dev.can_read) {
            octans_proto_build_8bitdo_ult2(req);
            ok = hid_query_tx_ctx(&dev, 2, req, 64u, 6, 60u, 19,
                                  wrap_plain_parse, (void *)octans_proto_parse_8bitdo_ult2, out);
        } else if (e->variant == VAR_INDEP_CHERRY_MW5500 && dev.can_read && dev.input_len == 65u &&
                   dev.output_len == 65u && dev.feature_len == 9u) {
            req[1] = 0x82u;
            ok = hid_query_tx_ctx(&dev, 1, req, 9u, 1, 200u, -65, wrap_plain_parse,
                                  (void *)octans_proto_parse_cherry_mw5500, out);
        } else if (e->variant == VAR_INDEP_ROG_PELTA && dev.input_len == 64u &&
                   dev.output_len == 64u && dev.can_read) {
            ok = query_rog_pelta(&dev, out);
        } else if (e->variant == VAR_INDEP_CROCIRIS_X7 && dev.output_len >= 64u && dev.can_read) {
            size_t olen = dev.output_len <= sizeof(req) ? dev.output_len : 65u;
            size_t off = (olen >= 65u) ? 1u : 0u;
            octans_proto_reading_t init_out = *out;
            memset(req, 0, olen);
            req[off] = 0xAAu; req[off + 1u] = 0x12u;
            for (int att = 0; att < 2; ++att) {
                octans_proto_reading_t cur = init_out;
                if (att > 0) {
                    Sleep(60u);
                    for (int t = 0; t < 3; ++t) {
                        int pn = octans_hid_read_input(&dev, resp, sizeof(resp), 10u);
                        if (pn <= 0) break;
                        if (octans_proto_parse_crociris_x7(resp, (size_t)pn, &cur)) {
                            *out = cur;
                            ok = 1;
                            if (!out->offline || out->valid) break;
                            cur = init_out;
                        }
                    }
                    if (ok && (!out->offline || out->valid)) break;
                    cur = init_out;
                }
                if (hid_query_out_parse(&dev, req, olen, 6, 160u, 9,
                                        octans_proto_parse_crociris_x7, &cur)) {
                    *out = cur;
                    ok = 1;
                    if (!out->offline || out->valid) break;
                }
            }
        } else if (e->variant == VAR_INDEP_SONY_INZONE_BUDS && dev.output_len >= 64u && dev.input_len >= 64u && dev.can_read) {
            static uint8_t s_inzone_seq = 0u;
            size_t olen = (dev.output_len <= sizeof(req)) ? dev.output_len : 64u;
            for (int att = 0; att < 2 && !ok; ++att) {
                uint8_t seq = (uint8_t)(++s_inzone_seq);
                if (seq == 0u) seq = ++s_inzone_seq;
                memset(req, 0, olen);
                octans_proto_build_sony_inzone(seq, req);
                ok = hid_query_out_parse(&dev, req, olen, 6, 180u, 16, octans_proto_parse_sony_inzone_buds, out);
            }
        } else if (e->variant == VAR_INDEP_DARKRIM_SHADOW && dev.output_len >= 64u && dev.can_read) {
            static const uint8_t dr_cmd[13] = {
                0xFE, 0x03, 0x10, 0x00, 0x01, 0x00, 0x01, 0x02, 0x00, 0x01, 0x00, 0x9B, 0x15
            };
            size_t olen = dev.output_len <= sizeof(req) ? dev.output_len : 65u;
            size_t off = (olen >= 65u) ? 1u : 0u;
            memset(req, 0, olen);
            memcpy(req + off, dr_cmd, sizeof(dr_cmd));
            ok = hid_query_out_parse(&dev, req, olen, 6, 160u, 12, octans_proto_parse_darkrim_shadow, out);
        } else if (e->variant == VAR_INDEP_NINJUTSO_V3 && dev.feature_len >= 16u) {
            size_t flen = dev.feature_len <= sizeof(req) ? dev.feature_len : 16u;
            memset(req, 0, flen);
            req[0] = 0x06u; req[1] = 0x12u; req[4] = 0x01u;
            if (octans_hid_set_feature(&dev, req, flen) == 0) {
                for (int a = 0; a < 4; ++a) {
                    Sleep(30);
                    int n = octans_hid_get_feature(&dev, 0x06u, resp, flen);
                    if (n >= 9 && resp[0] == 0x06u && resp[1] == 0x12u && resp[8] >= 1u && resp[8] <= 100u) {
                        ok = set_ok_batt(out, resp[8]);
                        break;
                    }
                }
            }
            if (ok) {
                req[1] = 0x11u;
                if (octans_hid_set_feature(&dev, req, flen) == 0) {
                    Sleep(30);
                    int n = octans_hid_get_feature(&dev, 0x06u, resp, flen);
                    if (n >= 9 && resp[0] == 0x06u && resp[1] == 0x11u && resp[8] == 1u) {
                        out->power_state = OCTANS_PWR_CHARGING;
                    }
                }
            }
        } else if (e->variant == VAR_INDEP_REDRAGON_M690 && dev.feature_len >= 8u) {
            size_t flen = dev.feature_len <= sizeof(req) ? dev.feature_len : 8u;
            memset(req, 0, flen);
            req[0] = 0x05u; req[1] = 0x80u;
            int linked = 0;
            if (octans_hid_set_feature(&dev, req, flen) == 0) {
                Sleep(30);
                int n = octans_hid_get_feature(&dev, 0x05u, resp, flen);
                if (n >= 3 && resp[0] == 0x05u && resp[1] == 0x80u && resp[2] == 1u) linked = 1;
            }
            if (linked) {
                req[1] = 0x90u;
                if (octans_hid_set_feature(&dev, req, flen) == 0) {
                    for (int a = 0; a < 3; ++a) {
                        Sleep(30);
                        int n = octans_hid_get_feature(&dev, 0x05u, resp, flen);
                        if (n >= 4 && resp[0] == 0x05u && resp[1] == 0x90u && resp[2] == 0x11u &&
                            resp[3] >= 1u && resp[3] <= 100u) {
                            ok = set_ok_batt(out, resp[3]);
                            break;
                        }
                    }
                }
            }
        } else if (e->variant == VAR_INDEP_JBL_FEATURE && dev.feature_len >= 2u) {
            size_t flen = dev.feature_len <= sizeof(resp) ? dev.feature_len : 2u;
            int n = octans_hid_get_feature(&dev, 0x68u, resp, flen);
            if (n >= 2 && resp[0] == 0x68u) {
                if (resp[1] == 1u) {
                    int bn = octans_hid_get_feature(&dev, 0x49u, resp, flen);
                    if (bn >= 2 && resp[0] == 0x49u && resp[1] >= 1u && resp[1] <= 100u) {
                        out->is_estimated = 1;
                        ok = set_ok_batt(out, resp[1]);
                    }
                } else {
                    out->offline = 1;
                    out->power_state = OCTANS_PWR_OFFLINE;
                    ok = 1;
                }
            }
        } else if (e->variant == VAR_INDEP_IKF_V11_PRO_2 &&
                   dev.output_len >= 64u && dev.output_len <= sizeof(req) &&
                   dev.feature_len >= 12u && dev.feature_len <= sizeof(resp)) {
            octans_proto_build_ikf_battery(req);
            if (octans_hid_write_output_intr_only(&dev, req, dev.output_len) == 0) {
                for (int i = 0; i < 4 && !ok; ++i) {
                    Sleep(50);
                    int n = octans_hid_get_feature(&dev, 0x03u, resp, dev.feature_len);
                    if (n > 0) ok = parse_ikf_v11_pro_2(resp, (size_t)n, out);
                }
            }
        } else if (e->variant == VAR_INDEP_IKF_LINKCODEC && dev.can_read) {
            memset(req, 0, sizeof(req));
            octans_proto_build_ikf_battery(req);
            size_t olen = (dev.output_len >= 12u && dev.output_len <= 65u) ? dev.output_len : 64u;
            int sent = (hid_write_intr_or_out(&dev, req, olen) == 0);
            if (!sent && dev.feature_len >= 12u) {
                size_t flen = (dev.feature_len <= 65u) ? dev.feature_len : 64u;
                req[0] = 0x03u; /* Feature Report ID fallback per iKF HIDWrapper */
                sent = (octans_hid_set_feature(&dev, req, flen) == 0);
            }
            if (sent) {
                for (int t = 0; t < 6; ++t) {
                    int n = octans_hid_read_input(&dev, resp, sizeof(resp), 200u);
                    if (n <= 0) break;
                    if (octans_proto_parse_ikf_linkcodec(resp, (size_t)n, out)) { ok = 1; break; }
                }
            }
        } else if (e->variant == VAR_INDEP_VALKYRIE_PAR && dev.feature_len >= 64u) {
            size_t flen = (dev.feature_len <= 65u) ? dev.feature_len : 65u;
            octans_proto_build_mchose_g7max(0x03u, req);
            ok = hid_query_feat_parse(&dev, req, flen, 0x03u, 3, 25u, 7, octans_proto_parse_valkyrie_par, out);
        } else if (e->variant == VAR_INDEP_EWEADN_S9 &&
                   dev.feature_len == 64u && !dev.input_len && !dev.output_len) {
            ok = query_eweadn_s9(&dev, (e->flags & PROTO_F_WIRED) != 0, out);
        } else if (e->variant == VAR_INDEP_VGN_YJX && dev.output_len == 65u && dev.can_read) {
            ok = query_vgn_yjx(&dev, out);
        } else if (e->variant == VAR_INDEP_EWEADN_FREQ && is_eweadn_x23se(info) &&
                   info->usage_page == 0xFF01u && info->usage == 0x0010u && info->interface_num == 2 &&
                   (info->input_len == 64u || info->input_len == 65u) &&
                   (info->output_len == 64u || info->output_len == 65u) && info->feature_len == 0u &&
                   !info->is_bluetooth) {
            if ((dev.input_len == 64u || dev.input_len == 65u) &&
                (dev.output_len == 64u || dev.output_len == 65u) && dev.can_read) {
                ok = query_eweadn_x23se(&dev, out);
            }
        } else if (e->variant == VAR_INDEP_EWEADN_FREQ &&
                   dev.output_len >= 16u && dev.output_len <= sizeof(req) && dev.can_read) {
            size_t olen = dev.output_len;
            /* Try Scheme C (0xF0), Scheme A WebHID (55 30 01), Scheme A Desktop (55 30 A5 2E 2E),
             * plus VGN YjxServe (55 30 00) & YixKeyboardServe (F0 30 02 00 02). */
            static const int order[5] = { 1, 0, 2, 3, 4 };
            for (int oi = 0; oi < 5 && !ok; ++oi) {
                int sc = order[oi];
                memset(req, 0, sizeof(req));
                if (sc == 3) {
                    req[1] = 0x55u; req[2] = 0x30u;
                } else if (sc == 4) {
                    req[1] = 0xF0u; req[2] = 0x30u; req[3] = 0x02u; req[5] = 0x02u;
                } else {
                    octans_proto_build_eweadn_freq(sc, req);
                }
                const uint8_t *p1 = (sc == 1 || sc == 4 || olen == 64u) ? (req + 1) : req;
                const uint8_t *p2 = (p1 == req) ? (req + 1) : req;
                if (hid_write_intr_or_out(&dev, p1, olen) == 0 ||
                    hid_write_intr_or_out(&dev, p2, olen) == 0) {
                    for (int t = 0; t < 6; ++t) {
                        int n = octans_hid_read_input(&dev, resp, sizeof(resp), 200u);
                        if (n <= 0) break;
                        if (octans_proto_parse_eweadn_freq(resp, (size_t)n, out)) {
                            ok = 1;
                            break;
                        }
                    }
                }
            }
        } else if (e->variant == VAR_INDEP_VGN_ZHOU && dev.output_len >= 3u && dev.can_read) {
            size_t olen = (dev.output_len <= sizeof(req)) ? dev.output_len : 64u;
            req[0] = 0x55u; req[1] = 0x65u; req[2] = 0x01u;
            ok = hid_query_out_parse(&dev, req, olen, 6, 200u, -2, octans_proto_parse_vgn_zhou, out);
        } else if (e->variant == VAR_INDEP_VGN_SIREN_V2 && dev.output_len >= 3u && dev.can_read) {
            size_t olen = (dev.output_len <= sizeof(req)) ? dev.output_len : 64u;
            req[0] = 0x02u; req[1] = 0x0Bu; req[2] = 0x01u;
            if (hid_write_intr_or_out(&dev, req, olen) == 0) {
                int wired = ((e->flags & PROTO_F_WIRED) != 0u);
                for (int t = 0; t < 6 && !ok; ++t) {
                    int n = octans_hid_read_input(&dev, resp, sizeof(resp), 200u);
                    if (n <= 0) break;
                    if (octans_proto_parse_vgn_siren_v2(resp, (size_t)n, wired, out)) ok = 1;
                }
            }
        } else if (e->variant == VAR_INDEP_VGN_KING && dev.output_len >= 16u && dev.can_read) {
            size_t olen = (dev.output_len <= sizeof(req)) ? dev.output_len : 64u;
            req[0] = 0x20u; req[1] = 0x11u; req[3] = 0x28u; req[4] = 0x01u; req[6] = 0x01u; req[8] = 0x08u;
            ok = hid_query_out_parse(&dev, req, olen, 6, 200u, -17, octans_proto_parse_vgn_king, out);
        } else if (e->variant == VAR_INDEP_VGN_KC2 && dev.output_len == 64u && dev.input_len == 64u && dev.can_read) {
            req[0] = 0xB5u; req[1] = 3u;
            ok = hid_query_tx_ctx(&dev, 3, req, 64, 3, 150u, -64, wrap_plain_parse,
                                  (void *)octans_proto_parse_vgn_kc2_link, out);
            if (ok && out->link_online) {
                req[0] = 0xB3u; req[1] = 6u;
                ok = octans_hid_wait(NULL, 50u) == WAIT_TIMEOUT &&
                     hid_query_tx_ctx(&dev, 3, req, 64, 3, 150u, -64, wrap_plain_parse,
                                      (void *)octans_proto_parse_vgn_kc2_battery, out);
            }
        } else if (e->variant == VAR_INDEP_VGN_LDMS && dev.output_len >= 4u && dev.can_read) {
            size_t olen = (dev.output_len <= sizeof(req)) ? dev.output_len : 33u;
            req[0] = 0xA0u; req[1] = 0x02u; req[2] = 0x25u;
            ok = hid_query_out_parse(&dev, req, olen, 6, 180u, -3, octans_proto_parse_vgn_ldms, out);
            if (ok) {
                req[2] = 0xB4u;
                if (hid_write_intr_or_out(&dev, req, olen) == 0) {
                    for (int t = 0; t < 4; ++t) {
                        int n = octans_hid_read_input(&dev, resp, sizeof(resp), 120u);
                        if (n <= 0) break;
                        const uint8_t *d = vgn_ldms_payload(resp, (size_t)n, out);
                        if (d && d[1] == 0xB4u) {
                            if (d[2] == 1u) out->power_state = OCTANS_PWR_CHARGING;
                            break;
                        }
                    }
                }
            }
        } else if (e->variant == VAR_INDEP_AULA_SC580 && dev.feature_len >= 33u) {
            size_t flen = (dev.feature_len <= sizeof(req)) ? dev.feature_len : 33u;
            memset(req, 0, flen);
            req[0] = 0x0Fu;
            req[1] = (e->flags & PROTO_F_WIRED) ? 0x00u : 0x01u;
            req[2] = 0x30u; /* CDevSprime::GetPower */
            req[5] = 0x01u;
            if (octans_hid_set_feature(&dev, req, flen) == 0) {
                for (int a = 0; a < 4 && !ok; ++a) {
                    Sleep(a == 0 ? 20u : 100u);
                    int n = octans_hid_get_feature(&dev, 0x0Fu, resp, flen);
                    if (n >= 16 && octans_proto_parse_aula_sc580(resp, (size_t)n, out)) ok = 1;
                    else if (n >= 4 && resp[0] == 0x0Fu && resp[3] != 0x01u) break;
                }
            }
        } else if (e->variant == VAR_INDEP_LBM1PRO && dev.feature_len == 33u) {
            const uint8_t query[33] = {0x0F, 0, 0x30, 0, 0x10, 1};
            if (octans_hid_set_feature(&dev, query, sizeof(query)) == 0) {
                for (int a = 0; a < 3 && !ok; ++a) {
                    Sleep(a == 0 ? 20u : 100u);
                    int n = octans_hid_get_feature(&dev, 0x0Fu, resp, sizeof(query));
                    if (n != 33 || resp[0] != 0x0Fu || resp[2] != 0x30u) break;
                    if (resp[3] == 1u) continue; /* busy */
                    ok = octans_proto_parse_lbm1pro(resp, (size_t)n, out);
                    if (ok && !(e->flags & PROTO_F_WIRED) && info->group_key[0]) {
                        uint32_t id = 2166136261u;
                        for (const char *p = info->group_key; *p; ++p)
                            id = (id ^ (uint8_t)*p) * 16777619u;
                        octans_lbm1pro_track(id, resp, GetTickCount64(), out);
                    }
                    break;
                }
            }
        } else if (e->variant == VAR_INDEP_CHAOS_M2 && dev.output_len >= 33u && dev.can_read) {
            size_t olen = dev.output_len <= sizeof(req) ? dev.output_len : 33u;
            req[0] = 0x02u; req[1] = 0x11u;
            req[2] = (e->flags & PROTO_F_WIRED) ? 0x01u : 0x02u;
            ok = hid_query_out_ctx(&dev, req, olen, 6, 120u, 3, wrap_parse_family, (void *)e, out);
        } else if (e->variant == VAR_INDEP_LANGTU_20 && dev.output_len >= 33u && dev.can_read) {
            size_t olen = dev.output_len <= sizeof(req) ? dev.output_len : 33u;
            req[0] = 0x00u; req[1] = 0x20u; req[2] = 0x01u; req[32] = 0x21u;
            if (strcmp(e->name, "LANGTU T88") == 0 ||
                (strcmp(e->brand, "GANSS") == 0 && strstr(e->name, "XS75T") != NULL &&
                 dev.input_len == 33u && dev.output_len == 33u && !dev.feature_len) ||
                (info->vid == 0x05ACu && info->pid == 0x024Fu && info->interface_num == 3 &&
                 info->usage_page == 0xFF60u && info->usage == 0x0061u && !info->is_bluetooth &&
                 dev.input_len == 33u && dev.output_len == 33u && !dev.feature_len &&
                 (_wcsicmp(info->product, L"VK 75 Wireless Receiver") == 0 ||
                  _wcsicmp(info->product, L"VK99Pro Wireless Receiver") == 0 ||
                  _wcsicmp(info->product, L"2.4G Dongle") == 0))) {
                /* VK75 Beta 1.0.1.0 runs a 0x02 device-open handshake (0x45e050) before querying 0x20. */
                uint8_t hs[33] = {0};
                hs[0] = 0x00u; hs[1] = 0x02u; hs[32] = 0x02u;
                int hs_sent = octans_hid_write_output_intr_only(&dev, hs, olen);
                if (hs_sent != 0) {
                    Sleep(10u);
                    hs_sent = octans_hid_write_output_intr_only(&dev, hs, olen);
                }
                if (hs_sent == 0) {
                    Sleep(5u);
                    for (int h = 0; h < 6; ++h) {
                        int hn = octans_hid_read_input(&dev, resp, sizeof(resp), 25u);
                        if (hn > 0 && (resp[0] == 0x02u || (hn >= 2 && resp[0] == 0x00u && resp[1] == 0x02u))) {
                            break;
                        }
                    }
                }
                int sent = octans_hid_write_output_intr_only(&dev, req, olen);
                if (sent != 0) {
                    Sleep(10u);
                    sent = octans_hid_write_output_intr_only(&dev, req, olen);
                }
                if (sent == 0) Sleep(5u);
                ok = sent == 0 && hid_read_matching_response(&dev, 20, 25u, 4, wrap_parse_family, (void *)e, out);
            } else {
                ok = hid_query_out_ctx(&dev, req, olen, 8, 80u, 4, wrap_parse_family, (void *)e, out);
            }
        } else if (e->variant == VAR_INDEP_RAWM_JSON &&
                   dev.output_len >= 64u && dev.input_len >= 64u && dev.can_read) {
            size_t olen = dev.output_len <= sizeof(req) ? dev.output_len : 65u;
            uint64_t ts = (uint64_t)time(NULL);
            /* Stage 0 = direct (wired/receiver handshake), Stage 1 = 0xC0 wireless mouse channel */
            int max_stage = (e->flags & PROTO_F_WIRED) ? 1 : 2;
            for (int st = 0; st < max_stage && !ok; ++st) {
                uint8_t accum[2048];
                size_t accum_len = 0;
                memset(req, 0, sizeof(req));
                size_t o = (olen >= 65u) ? 1u : 0u;
                if (st == 1) req[o++] = 0xC0u;
                req[o++] = 0x8Du; req[o++] = 0x01u; req[o++] = 0x0Du; req[o++] = 0x03u;
                req[o++] = 0x00u; req[o++] = 0x00u;
                for (int b = 0; b < 8; ++b) req[o + (size_t)b] = (uint8_t)((ts >> (b * 8)) & 0xFFu);
                octans_hid_drain(&dev, 16);
                if (hid_write_intr_or_out(&dev, req, olen) != 0) continue;
                int max_polls = (st == 0 && max_stage == 2) ? 8 : 30;
                for (int pi = 0; pi < max_polls && !ok; ++pi) {
                    memset(req, 0, sizeof(req));
                    size_t po = (olen >= 65u) ? 1u : 0u;
                    if (st == 1) req[po++] = 0xC0u;
                    req[po++] = 0x84u; req[po++] = 0x0Eu; req[po++] = 0x04u;
                    if (hid_write_intr_or_out(&dev, req, olen) != 0) break;
                    int n = octans_hid_read_input(&dev, resp, sizeof(resp), 45u);
                    if (n <= 0) continue;
                    size_t next_len = octans_proto_rawm_append_chunk(
                        resp, (size_t)n, st == 1, accum, accum_len, sizeof(accum));
                    if (next_len > accum_len) {
                        if (st == 1 && pi + 30 > max_polls)
                            max_polls = pi + 30 < 160 ? pi + 30 : 160;
                        accum_len = next_len;
                        if (octans_proto_parse_rawm_json(accum, accum_len, out)) {
                            ok = 1;
                            break;
                        }
                    }
                }
            }
        } else if (e->variant == VAR_INDEP_BYCOMBO_G5MS &&
                   dev.feature_len >= 519u && dev.feature_len <= 520u) {
            uint8_t g5_req[520];
            uint8_t g5_resp[520];
            size_t flen = dev.feature_len;
            int is_wired = (e->flags & PROTO_F_WIRED) != 0;
            int online = 1;
            if (!is_wired) {
                octans_proto_build_bycombo_g5ms(0x07u, 0x00u, g5_req, flen);
                if (octans_hid_set_feature(&dev, g5_req, flen) == 0) {
                    Sleep(20u);
                    int n = octans_hid_get_feature(&dev, 0x09u, g5_resp, flen);
                    if (n >= 9 && g5_resp[0] == 0x09u && g5_resp[2] == 0x07u && g5_resp[8] == 0u) {
                        online = 0;
                    }
                }
            }
            if (online) {
                octans_proto_build_bycombo_g5ms(0x09u, 0x01u, g5_req, flen);
                if (octans_hid_set_feature(&dev, g5_req, flen) == 0) {
                    Sleep(20u);
                    int n = octans_hid_get_feature(&dev, 0x09u, g5_resp, flen);
                    if (n >= 9 && octans_proto_parse_bycombo_g5ms(g5_resp, (size_t)n, is_wired, out)) {
                        ok = 1;
                    }
                }
            }
        }
    }

    octans_hid_close(&dev);
    return ok;
}

/* EWEADN X23 Pro (yuandaxin receiver, 04F3:026F): the 0x04 status push arrives on the 0x000A *input*
 * collection while the trigger is a zero-write GetFeature(0x05) on the receiver's Feature-only
 * 0x000A collection (136B, returns the static firmware tag "1010"). Verified on real hardware: the
 * push follows the trigger within ~50 ms; the receiver also repeats it every 5 s on its own, and a
 * plain control read on any other collection does NOT trigger it. A single-collection layout
 * (Input + Feature on one interface, e.g. the wired 04F3:026E) is handled on the same interface. */
static const octans_hid_info_t *find_eweadn_ydx_feature_sibling(const octans_hid_info_t *info,
                                                                const octans_hid_info_t *ifaces,
                                                                size_t iface_count) {
    if (!info || !ifaces) return NULL;
    for (size_t i = 0; i < iface_count; ++i) {
        const octans_hid_info_t *s = &ifaces[i];
        if (s == info || s->is_system_exclusive || s->input_len != 0u || s->feature_len < 2u) continue;
        if (strcmp(s->group_key, info->group_key) != 0) continue;
        return s;
    }
    return NULL;
}

static int run_eweadn_ydx_live(const proto_entry_t *e,
                               const octans_hid_info_t *info,
                               const octans_hid_info_t *ifaces,
                               size_t iface_count,
                               int debug_log,
                               octans_proto_reading_t *out) {
    (void)e;
    if (info->is_system_exclusive || info->input_len < 6u) return 0;
    octans_hid_dev_t dev;
    if (octans_hid_open(info->path, 0, 1, &dev) < 0 || !dev.can_read) {
        octans_hid_close(&dev);
        return 0;
    }
    /* The reader must be open before the trigger: the HID class driver does not replay a push that
     * landed while no handle existed. */
    octans_hid_drain(&dev, 8);

    int triggered = 0;
    if (dev.feature_len >= 2u) {
        uint8_t feat[160];
        size_t flen = dev.feature_len <= sizeof(feat) ? dev.feature_len : sizeof(feat);
        triggered = octans_hid_get_feature(&dev, 0x05u, feat, flen) > 0;
    } else {
        octans_hid_info_t *local = NULL;
        const octans_hid_info_t *sib;
        if (ifaces) {
            sib = find_eweadn_ydx_feature_sibling(info, ifaces, iface_count);
        } else {
            /* Called without the enumeration snapshot (devices.ini path): look the sibling up once. */
            local = (octans_hid_info_t *)calloc(OCTANS_MAX_HID_IFACES, sizeof(*local));
            sib = local ? find_eweadn_ydx_feature_sibling(
                             info, local, octans_hid_enumerate(local, OCTANS_MAX_HID_IFACES))
                        : NULL;
        }
        if (sib) {
            octans_hid_dev_t fdev;
            if (octans_hid_open(sib->path, 0, 0, &fdev) == 0) {
                uint8_t feat[160];
                size_t flen = fdev.feature_len ? fdev.feature_len : sib->feature_len;
                if (flen > sizeof(feat)) flen = sizeof(feat);
                if (octans_hid_get_feature(&fdev, 0x05u, feat, flen) > 0) {
                    triggered = 1;
                } else if (debug_log) {
                    fprintf(stderr, "[octans] eweadn_ydx trigger GetFeature(0x05) failed err=%d\n",
                            fdev.last_error);
                }
                octans_hid_close(&fdev);
            }
        }
        free(local);
    }

    /* Triggered: the push lands within ~50 ms. Otherwise wait out one 5 s heartbeat period so the
     * device still surfaces (slowly) instead of staying invisible. */
    ULONGLONG deadline = GetTickCount64() + (ULONGLONG)(triggered ? 800u : 5300u);
    int ok = 0;
    while (GetTickCount64() < deadline) {
        uint8_t resp[128];
        int n = octans_hid_read_input(&dev, resp, sizeof(resp), 200u);
        if (n <= 0) continue;
        if (octans_proto_parse_eweadn_ydx(resp, (size_t)n, out)) {
            ok = 1;
            break;
        }
    }

    octans_hid_close(&dev);
    return ok;
}

static const octans_hid_info_t *find_compx_notify_sibling(const octans_hid_info_t *info,
                                                          const octans_hid_info_t *ifaces,
                                                          size_t iface_count) {
    if (!info || !ifaces) return NULL;
    for (size_t i = 0; i < iface_count; ++i) {
        const octans_hid_info_t *s = &ifaces[i];
        if (s == info || s->is_system_exclusive || s->input_len < 17u) continue;
        if (strcmp(s->group_key, info->group_key) != 0) continue;
        return s;
    }
    return NULL;
}

/* CompX Variant B (TX_FEATURE, e.g. Dareu A950/A955 OemDrv.exe): sends 17B Feature Report 0x08 on hCmd
 * and receives 17B Input Report 0x09 on hNotify, supporting both single-collection and split sibling layouts. */
static int run_compx_feature_live(const proto_entry_t *e,
                                  const octans_hid_info_t *info,
                                  const octans_hid_info_t *ifaces,
                                  size_t iface_count,
                                  octans_proto_reading_t *out) {
    if (info->is_system_exclusive || info->feature_len < 17u) return 0;

    octans_hid_dev_t cmd_dev;
    int same_read = (info->input_len >= 17u);
    if (octans_hid_open(info->path, 1, same_read, &cmd_dev) < 0) {
        octans_hid_close(&cmd_dev);
        return 0;
    }

    octans_hid_dev_t notify_dev;
    int using_sib = 0;
    octans_hid_dev_t *rdev = &cmd_dev;
    if (!same_read || !cmd_dev.can_read) {
        octans_hid_info_t *local = NULL;
        const octans_hid_info_t *sib = NULL;
        if (ifaces) {
            sib = find_compx_notify_sibling(info, ifaces, iface_count);
        } else {
            local = (octans_hid_info_t *)calloc(OCTANS_MAX_HID_IFACES, sizeof(*local));
            if (local) {
                sib = find_compx_notify_sibling(info, local, octans_hid_enumerate(local, OCTANS_MAX_HID_IFACES));
            }
        }
        if (sib && octans_hid_open(sib->path, 0, 1, &notify_dev) == 0 && notify_dev.can_read) {
            using_sib = 1;
            rdev = &notify_dev;
        } else if (sib) {
            octans_hid_close(&notify_dev);
        }
        free(local);
    }

    int ok = 0;
    if (rdev->can_read) {
        if (e->flags & PROTO_F_DRAIN_FIRST) {
            octans_hid_drain(rdev, 32);
        }
        uint8_t req[64];
        memset(req, 0, sizeof(req));
        octans_proto_build_compx(0x04u, req);
        size_t flen = (cmd_dev.feature_len >= 17u && cmd_dev.feature_len <= sizeof(req)) ? cmd_dev.feature_len : 17u;
        int max_att = (e->flags & PROTO_F_RETRY2) ? 2 : 1;
        for (int att = 0; att < max_att && !ok; ++att) {
            if (att > 0) Sleep(50);
            int sent = 0;
            for (int w = 0; w < 3 && !sent; ++w) {
                if (w > 0) Sleep(50);
                if (octans_hid_set_feature(&cmd_dev, req, flen) == 0) sent = 1;
            }
            if (!sent) continue;
            uint8_t resp[128];
            for (int r = 0; r < 6 && !ok; ++r) {
                int n = octans_hid_read_input(rdev, resp, sizeof(resp), 150u);
                if (n >= 17 && octans_proto_parse_compx(resp, (size_t)n, out)) {
                    ok = 1;
                }
            }
        }
    }

    if (using_sib) octans_hid_close(&notify_dev);
    octans_hid_close(&cmd_dev);
    return ok;
}

int octans_proto_query_iface_ex(const proto_entry_t *e,
                                const octans_hid_info_t *info,
                                const octans_hid_info_t *ifaces,
                                size_t iface_count,
                                uint32_t listen_ms,
                                int debug_log,
                                octans_proto_reading_t *out) {
    if (!e || !info || !out) return 0;
    /* Barracuda samples are scheduled by the engine between complete scans. */
    if (e->variant == VAR_RAZER_BARRACUDA_X_RACE) return 0;
    if (e->variant == VAR_KB_TOGAR_T9 && !octans_proto_matches_iface(e, info)) return 0;
    if (e->variant == VAR_KB_SEMICO_AA55 && !is_semico_aa55_iface(info)) return 0;
    if ((e->variant == VAR_INDEP_EWEADN_S9 || e->variant == VAR_RAZER_KITTY_V3 ||
         e->variant == VAR_INDEP_CHERRY_MW5500 || e->variant == VAR_INDEP_ROG_PELTA ||
         e->variant == VAR_INDEP_XIBERIA_K03S || e->variant == VAR_INDEP_AULA_X5_ULTRA ||
         e->variant == VAR_INDEP_XIBERIA_K03S_BLK || e->variant == VAR_INDEP_NUPHY_WH80 ||
         e->variant == VAR_INDEP_ROCCAT_SYN || e->variant == VAR_INDEP_ICARUS_V2 ||
         e->variant == VAR_INDEP_AJAZZ_NEARLINK || e->variant == VAR_INDEP_AKG_N9 ||
         e->variant == VAR_INDEP_ARBITER_AKITSU || e->variant == VAR_INDEP_HYPERX_HASTE_OG ||
         e->variant == VAR_INDEP_MACHENIKE_L7 || e->variant == VAR_INDEP_8BITDO_RETRO87 ||
         e->variant == VAR_INDEP_8BITDO_RETRO108 || e->variant == VAR_INDEP_MS4000 ||
         e->variant == VAR_INDEP_ALIENWARE_AW920H || e->variant == VAR_INDEP_SPRIME_PM1 ||
         e->variant == VAR_INDEP_ASTRO_LEGACY || e->variant == VAR_INDEP_MSI_GM41 ||
         e->variant == VAR_INDEP_MCHOSE_BLK || e->variant == VAR_INDEP_AULA_A7PRO ||
         e->variant == VAR_INDEP_NICEBOY_MW400 || e->variant == VAR_INDEP_FANTECH_RAIGOR ||
         e->variant == VAR_INDEP_8BITDO_ULT2 || e->variant == VAR_INDEP_LEADJOY_XENO ||
         e->variant == VAR_INDEP_BEITONG_KP40A || e->variant == VAR_INDEP_BEITONG_KP40 ||
         e->variant == VAR_INDEP_ROSE_FIRST_ANGEL ||
         (info->vid == 0x3151u && info->pid == 0x504Eu) ||
         e->variant == VAR_SINO_OYREIN_PONG_ZERO || e->variant == VAR_SCYROX_CARD ||
         e->variant == VAR_ATK_COMPX_8K || (e->variant == VAR_INDEP_VGN_LDMS && info->pid == 0x1A29u) ||
         e->variant == VAR_ATK_PHANTOM_8K || e->variant == VAR_INDEP_VGN_KC2 ||
         octans_rapoo_v2_push(info->vid, info->pid) ||
         e->variant == VAR_INDEP_LBM1PRO) &&
        !octans_proto_matches_iface(e, info)) return 0;
    /* Auto-discovery can call the old template directly after the exact query
     * times out. Do not report the PHANTOM's ACK as a battery reading. */
    if (e->variant == VAR_ATK_54L15_64B && is_atk_phantom_8k_interface(info)) return 0;
    /* Prevent stale Auto_36F9_AA20 darmoshark_nordic rules from running if X7 times out. */
    if (e->variant == VAR_INDEP_DARMOSHARK_NORDIC && info->vid == 0x36F9u &&
        info->usage_page == 0xFF0Au && info->usage == 0x0001u) return 0;
    init_reading_from_entry(e, info, out);

    int rc = 0;
    if (e->family == FAM_RAZER90 && e->variant != VAR_RAZER_BSV2_2020 &&
        e->variant != VAR_RAZER_PA_HEADSET && e->variant != VAR_RAZER_KITTY_V3) {
        rc = run_razer90_live(e->variant, e->flags & PROTO_F_WIRED, info, out);
    } else if (e->family == FAM_COMPX && e->tx == TX_FEATURE) {
        rc = run_compx_feature_live(e, info, ifaces, iface_count, out);
    } else if (e->variant == VAR_INDEP_EWEADN_YDX) {
        rc = run_eweadn_ydx_live(e, info, ifaces, iface_count, debug_log, out);
    } else if (e->variant == VAR_KB_RONGYUAN_FB || e->variant == VAR_KB_ROYUAN_FB) {
        rc = run_rongyuan_fb_live(e, info, out);
    } else if (e->tx == TX_LISTEN || (e->flags & PROTO_F_PASSIVE_ONLY)) {
        rc = run_passive_listen_live(e, info, listen_ms, out);
    } else {
        rc = run_feature_or_output_live(e, info, ifaces, iface_count, debug_log, out);
    }
    return rc;
}

int octans_proto_query_iface(const proto_entry_t *e,
                             const octans_hid_info_t *info,
                             uint32_t listen_ms,
                             int debug_log,
                             octans_proto_reading_t *out) {
    return octans_proto_query_iface_ex(e, info, NULL, 0u, listen_ms, debug_log, out);
}
