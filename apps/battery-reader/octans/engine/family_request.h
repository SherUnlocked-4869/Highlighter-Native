#ifndef OCTANS_FAMILY_REQUEST_H
#define OCTANS_FAMILY_REQUEST_H

#include <stddef.h>
#include <stdint.h>

#include "frame.h"
#include "prototable.h"
#include "../core/hid_dev.h"
#include "../core/hid_enum.h"

#ifdef __cplusplus
extern "C" {
#endif

/* ---- Pure frame builders & parsers (unit-testable without hardware) ---- */

void octans_proto_build_razer90(uint8_t tx_id, uint8_t cmd_id, uint8_t out91[91]);
int octans_razer_dual_receiver(const octans_hid_info_t *info);
uint16_t octans_razer_peer_pid(uint16_t receiver, const uint8_t *buf, size_t len, uint8_t tx);
int octans_razer_query_peer(const octans_hid_info_t *info, octans_proto_reading_t *peer);
int octans_proto_parse_razer90(const uint8_t *buf,
                               size_t len,
                               uint8_t expected_cmd,
                               uint8_t *out_status,
                               uint8_t *out_val);
/* Same frame, but the answer must echo `expected_tx` (all values including 0xFF checked).
 * Receivers push unsolicited frames (tx 0x1C / cmd 0x93) that must not be read as a level. */
int octans_proto_parse_razer90_tx(const uint8_t *buf,
                                  size_t len,
                                  uint8_t expected_cmd,
                                  uint8_t expected_tx,
                                  uint8_t *out_status,
                                  uint8_t *out_val);
void octans_proto_build_razer_pa(uint8_t cmd_id, uint8_t cmd_type, uint8_t out64[64]);
int octans_proto_parse_razer_pa(const uint8_t *buf, size_t len, uint8_t cmd_id, uint8_t *out_val);
void octans_proto_build_razer_kitty_v3(uint8_t cmd_id, int wireless, uint8_t out64[64]);
int octans_proto_parse_razer_kitty_v3(const uint8_t *buf, size_t len, uint8_t cmd_id, uint8_t *out_val);
int octans_proto_parse_razer_bsv2_2020(const uint8_t *buf, size_t len, octans_proto_reading_t *out);

/* Razer Barracuda X 2.4G dongle (1532:0552, Macronix bridge -> Airoha RACE, Report ID 0x01). */
void octans_proto_build_razer_race(uint8_t group, uint8_t seq, const uint8_t body[3], uint8_t out64[64]);
/** Find the "PI" answer to (group, seq); fills status and, when present, the battery millivolts. */
int octans_proto_parse_razer_race(const uint8_t *buf,
                                  size_t len,
                                  uint8_t group,
                                  uint8_t seq,
                                  uint8_t *out_status,
                                  uint16_t *out_mv);
/** Plausible cell voltage. With the headset off the dongle still answers, with ~250 mV. */
int octans_proto_razer_race_mv_ok(uint16_t mv);
/** Charging evidence from the sample spread (no flag travels over the 2.4G link):
 * 0 = on battery, 1 = weak (spread only: needs two consecutive polls), 2 = strong (top-of-charge). */
int octans_proto_razer_race_charge_evidence(const uint16_t *mv, size_t n);
/** Charging state for the next poll; *weak_seen carries the unconfirmed weak evidence over. */
int octans_proto_razer_race_charge_next(int prev_charging, int *weak_seen, int evidence);
/** Keep the last discharging level while the charge lift would read too high. */
int octans_proto_razer_race_baseline(int baseline, int level, int charging);

typedef struct octans_razer_race_capture {
    octans_hid_dev_t dev;
    uint16_t samples[7];
    uint8_t sequence;
    uint8_t phase;
    uint8_t count;
    uint8_t attempts;
    uint8_t misses;
    uint8_t restore_attempts;
    int restored;
} octans_razer_race_capture_t;

/* Drive one exchange at a time. UINT32_MAX means finished, otherwise wait that long before servicing again. */
int octans_proto_razer_race_open(octans_razer_race_capture_t *capture, const octans_hid_info_t *info);
uint32_t octans_proto_razer_race_step(octans_razer_race_capture_t *capture, unsigned sample_limit);
void octans_proto_razer_race_close(octans_razer_race_capture_t *capture);

void octans_proto_razer_race_reading(const proto_entry_t *entry, const octans_hid_info_t *info,
                                    octans_proto_reading_t *out);
int octans_proto_razer_race_finish(const octans_razer_race_capture_t *capture, int *baseline,
                                   int *charging, int *weak_seen, octans_proto_reading_t *out);

void octans_proto_build_sinowealth(uint8_t page, uint8_t cmd, uint8_t out65[65]);
int octans_proto_parse_sinowealth(const uint8_t *buf, size_t len, octans_proto_reading_t *out);

void octans_proto_build_oyrein(int wired, uint8_t out65[65]);
int octans_proto_parse_oyrein(const uint8_t *buf, size_t len, octans_proto_reading_t *out);
int octans_proto_parse_scyrox_card(const uint8_t *buf, size_t len, octans_proto_reading_t *out);
int octans_proto_parse_atk_compx_battery(const uint8_t *buf, size_t len, octans_proto_reading_t *out);

void octans_proto_build_compx(uint8_t cmd, uint8_t out17[17]);
int octans_proto_parse_compx(const uint8_t *buf, size_t len, octans_proto_reading_t *out);
int octans_proto_parse_compx_link(const uint8_t *buf, size_t len, int *out_online);

void octans_proto_build_atk_54l15(uint8_t out64[64]);
int octans_proto_parse_atk_54l15(const uint8_t *buf, size_t len, octans_proto_reading_t *out);
void octans_proto_build_atk_phantom(uint8_t cmd, uint8_t out64[64]);
int octans_proto_parse_atk_phantom_battery(const uint8_t *buf, size_t len, octans_proto_reading_t *out);
int octans_proto_parse_atk_phantom_charging(const uint8_t *buf, size_t len, octans_proto_reading_t *out);
void octans_proto_build_atk_52840(uint8_t out17[17]);
int octans_proto_parse_atk_52840(const uint8_t *buf, size_t len, octans_proto_reading_t *out);
int octans_proto_parse_atk_mouseinfo(const uint8_t *buf, size_t len, octans_proto_reading_t *out);
int octans_proto_parse_atk_mouseinfo_ex(const uint8_t *buf, size_t len, int is_wired, octans_proto_reading_t *out);
int octans_proto_parse_atk_holtek(const uint8_t *buf, size_t len, octans_proto_reading_t *out);
int octans_proto_parse_atk_holtek_ex(const uint8_t *buf, size_t len, int is_wired, octans_proto_reading_t *out);

void octans_proto_build_rog_1207(uint8_t report_id, uint8_t out_buf[65], size_t *out_len);
void octans_proto_build_rog_kb(uint8_t report_id, uint8_t *out_buf, size_t len);
int octans_proto_parse_rog(const uint8_t *buf, size_t len, octans_proto_variant_t var, octans_proto_reading_t *out);
int octans_proto_parse_rog_kb(const uint8_t *buf, size_t len, uint16_t pid, octans_proto_reading_t *out);
size_t octans_proto_parse_rog_omni_pairs(const uint8_t *buf, size_t len, uint16_t *out_pids, size_t max_pids);
const wchar_t *octans_rog_omni_device_name(uint16_t pid, octans_device_kind_t kind);
int octans_rog_omni_resolve_name(const octans_hid_info_t *info,
                                 const octans_hid_info_t *all,
                                 size_t count,
                                 octans_device_kind_t kind,
                                 wchar_t out_name[64]);
octans_device_kind_t octans_infer_kind_from_group(const octans_hid_info_t *info,
                                                  const octans_hid_info_t *all,
                                                  size_t count);

void octans_proto_build_corsair_bragi(uint8_t target, uint8_t prop, uint8_t out64[64]);
int octans_proto_parse_corsair_bragi(const uint8_t *buf, size_t len, uint16_t *out_raw);
int octans_proto_parse_corsair_void_elite(const uint8_t *buf, size_t len, octans_proto_reading_t *out);
int octans_proto_parse_corsair_legacy_nxp(const uint8_t *buf, size_t len, octans_proto_reading_t *out);

int octans_proto_parse_steelseries(const uint8_t *buf,
                                   size_t len,
                                   octans_proto_variant_t var,
                                   octans_proto_reading_t *out);

int octans_proto_parse_hyperx(const uint8_t *buf,
                              size_t len,
                              octans_proto_variant_t var,
                              octans_proto_reading_t *out);

void octans_proto_build_rapoo_vision(uint8_t out64[64]);
uint8_t octans_proto_rapoo_gen1_target(uint16_t pid);
void octans_proto_build_rapoo_gen1_ba(uint8_t out33[33]);
int octans_proto_parse_rapoo(const uint8_t *buf,
                             size_t len,
                             octans_proto_variant_t var,
                             octans_proto_reading_t *out);

void octans_proto_build_eweadn(uint8_t cmd, uint8_t out33[33]);
int octans_proto_parse_eweadn(const uint8_t *buf, size_t len, octans_proto_reading_t *out, char out_dev_id[8]);
int octans_proto_parse_ajazz_0x10(const uint8_t *buf, size_t len, octans_proto_reading_t *out);
int octans_proto_parse_ajazz_0x05(const uint8_t *buf, size_t len, octans_proto_reading_t *out);
int octans_proto_parse_ajazz_mkbms(const uint8_t *buf, size_t len, octans_proto_reading_t *out);

void octans_proto_build_jieli_query(uint8_t seq, uint8_t target, uint8_t tlv_type, uint8_t out65[65]);
int octans_proto_parse_jieli_tlv(const uint8_t *buf, size_t len, uint8_t expected_seq, uint8_t *out_pct);

void octans_proto_build_via_battery(uint8_t out33[33]);
void octans_proto_build_semico_aa55(uint8_t cmd, int with_report_id, uint8_t *out_buf, size_t len);
int octans_proto_parse_semico_aa55(const uint8_t *buf, size_t len, octans_proto_reading_t *out);
int octans_proto_parse_keychron_beacon(const uint8_t *buf,
                                       size_t len,
                                       octans_proto_variant_t var,
                                       octans_proto_reading_t *out);
int octans_proto_parse_keyboard(const uint8_t *buf,
                                size_t len,
                                octans_proto_variant_t var,
                                uint32_t expected_req_id,
                                octans_proto_reading_t *out);

void octans_proto_build_mchose_hid4d(uint8_t report_id, uint16_t cmd, uint8_t *out_buf, size_t len);
int octans_proto_parse_mchose_hid4d(const uint8_t *buf, size_t len, uint16_t expected_vid, octans_proto_reading_t *out);
int octans_proto_parse_mchose_hid4d_batt(const uint8_t *buf, size_t len, octans_proto_reading_t *out);
void octans_proto_build_mchose_qhw(uint16_t cmd, uint8_t seq, uint8_t *out_buf, size_t len);
int octans_proto_parse_mchose_qhw(const uint8_t *buf,
                                  size_t len,
                                  uint16_t expected_cmd,
                                  uint8_t expected_seq,
                                  octans_proto_reading_t *out);
void octans_proto_build_mchose_glw(uint8_t cmd, uint16_t offset, uint8_t count, int with_rid0, uint8_t *out_buf, size_t len);
uint16_t octans_glw_block_offset(uint8_t slot);
int octans_proto_parse_mchose_glw_slot(const uint8_t *buf, size_t len, uint8_t *out_slot);
int octans_proto_parse_mchose_glw(const uint8_t *buf, size_t len, uint16_t expected_offset, octans_proto_reading_t *out);
void octans_proto_build_flydigi_v1(uint8_t *out_buf, size_t len);
int octans_proto_parse_flydigi_v1(const uint8_t *buf, size_t len, octans_proto_reading_t *out);
void octans_proto_build_flydigi_v2(uint8_t report_id, uint8_t cmd, uint8_t arg, uint8_t *out_buf, size_t len);
int octans_proto_parse_flydigi_v2(const uint8_t *buf,
                                  size_t len,
                                  uint16_t pid,
                                  int is_new_arch,
                                  octans_proto_reading_t *out);
void octans_proto_build_mchose_m7(uint8_t report_id, uint8_t cmd, uint8_t *out_buf, size_t len);
int octans_proto_parse_mchose_m7(const uint8_t *buf, size_t len, uint8_t expected_cmd, octans_proto_reading_t *out);
void octans_proto_build_mchose_g7max(uint8_t report_id, uint8_t out64[64]);
int octans_proto_parse_mchose_g7max(const uint8_t *buf, size_t len, octans_proto_reading_t *out);
void octans_proto_build_mchose_by_wireless(uint8_t out20[20]);
int octans_proto_parse_mchose_by(const uint8_t *buf, size_t len, int is_wired, octans_proto_reading_t *out);
int octans_proto_parse_mchose_by_event(const uint8_t *buf, size_t len, octans_proto_reading_t *out);
int octans_proto_parse_mchose_by_online_event(const uint8_t *buf, size_t len, int *out_connected);
enum { FA09_DEFAULT, FA09_SKIP, FA09_MONKA, FA09_K98 };
int octans_proto_k98_report(const uint8_t *buf, size_t len, octans_proto_reading_t *out);
int octans_proto_fa09_policy(const octans_hid_info_t *info, const uint8_t *feature, size_t len);
int octans_proto_is_b87_feature(const uint8_t *buf, size_t len);
void octans_proto_build_leobog_20b(uint8_t out20[20]);
int octans_proto_parse_leobog_20b(const uint8_t *buf, size_t len, octans_proto_reading_t *out);
void octans_proto_build_leobog_bytech(uint8_t report_id, uint8_t out64[64]);
int octans_proto_parse_leobog_bytech(const uint8_t *buf, size_t len, octans_proto_reading_t *out);
void octans_proto_build_bytech_w8k_frame(uint8_t report_id,
                                         uint8_t total,
                                         uint8_t current,
                                         uint8_t sync_flag,
                                         const uint8_t *chunk,
                                         size_t chunk_len,
                                         uint8_t out20[20]);
void octans_proto_build_bytech_w8k_ack(uint8_t report_id, const uint8_t hdr4[4], uint8_t out20[20]);
int octans_proto_parse_bytech_w8k_frame(const uint8_t *buf,
                                        size_t len,
                                        uint8_t *out_total,
                                        uint8_t *out_current,
                                        uint8_t *out_sync,
                                        const uint8_t **out_hdr4,
                                        const uint8_t **out_data,
                                        size_t *out_dlen);
int octans_proto_parse_bytech_w8k_bubble(const uint8_t *buf, size_t len, octans_proto_reading_t *out);
int octans_proto_parse_bytech_w8k_dongle_event(const uint8_t *buf, size_t len, int *out_connected);
int octans_proto_poll_bytech_w8k(const proto_entry_t *e,
                                 const octans_hid_info_t *info,
                                 octans_hid_dev_t *dev,
                                 octans_proto_reading_t *latest,
                                 int *initialized,
                                 int manual);
int octans_proto_wob_event(const uint8_t *buf, size_t n, octans_proto_reading_t *out);
int octans_proto_poll_wob(const proto_entry_t *e, const octans_hid_info_t *info,
                          octans_hid_dev_t *dev, octans_proto_reading_t *out);
int octans_proto_poll_by_fa09(const proto_entry_t *e,
                              const octans_hid_info_t *info,
                              octans_hid_dev_t *dev,
                              octans_proto_reading_t *latest,
                              int *initialized,
                              int manual);
void octans_proto_build_darmoshark_nordic(int wireless, uint8_t out64[64]);
int octans_proto_parse_darmoshark_nordic(const uint8_t *buf, size_t len, octans_proto_reading_t *out);
void octans_proto_build_darmoshark_telink(uint8_t opcode, uint8_t out21[21]);
int octans_proto_parse_darmoshark_telink(const uint8_t *buf, size_t len, octans_proto_reading_t *out);

/* Darmoshark M3 V2 8K dongle (0BDA:FFE0, MI=4 UP=FFC1, rid 0xB5 / reply 0xB6).
 * Base-command frame: [0xB5, op, payload...] over a 64B output report.
 * Battery comes from op=5 (CMD_BASE_GET_MOUSE_INFO): reply byte at index 19
 * of the JS payload (Win32 buffer index 20) — bit7 = charging, bits6:0 = %. */
void octans_proto_build_darmoshark_v2(uint8_t opcode, uint8_t out64[64]);
int octans_proto_parse_hp_e1lv(const uint8_t *buf, size_t len, int link_offline, octans_proto_reading_t *out);
/* Inphic M9 2.4G dongle (1EA7:0064, UP=FFB5/U=0001, 8B in/out, rid 0xB5).
 * Battery comes from the op=0x20 status reply: B5 20 04 <pct> 00 00 0F 00. */
int octans_proto_parse_inphic_m9(const uint8_t *buf, size_t len, int link_offline, octans_proto_reading_t *out);
int octans_proto_parse_inphic_m9_charge(const uint8_t *buf, size_t len, int *charging);
/* INPHIC BYKC6239 dongle (32C2:0027, UP=FF0F/U=0001, rid 0x0E, 16B out / 32B in).
 * Status reply to cmd 0x20: buf[8]&0x7F battery, buf[8]&0x80 charging, buf[9]&0x80 online. */
void octans_proto_build_inphic_bykc_status(uint8_t out16[16]);
int octans_proto_parse_inphic_bykc(const uint8_t *buf, size_t len, octans_proto_reading_t *out);
int octans_proto_parse_darmoshark_v2(const uint8_t *buf, size_t len, octans_proto_reading_t *out);
int octans_proto_parse_mchose_audio_mc(const uint8_t *buf, size_t len, octans_proto_reading_t *out);
int octans_proto_parse_dareu_tg(const uint8_t *buf, size_t len, octans_proto_reading_t *out);
int octans_proto_parse_iqunix_texthex(const uint8_t *buf, size_t len, octans_proto_reading_t *out);

int octans_proto_parse_wob_rainy75v2(const uint8_t *buf, size_t len, octans_proto_reading_t *out);
int octans_proto_parse_wob_zen65(const uint8_t *buf, size_t len, octans_proto_reading_t *out);
int octans_proto_parse_rongyuan_f7(const uint8_t *buf, size_t len, octans_proto_reading_t *out);
int octans_proto_parse_rongyuan_fb(const uint8_t *buf, size_t len, octans_proto_reading_t *out);
int octans_proto_parse_royuan_fb(const uint8_t *buf, size_t len, octans_proto_reading_t *out);
void octans_proto_build_royalaxe_r87(uint8_t out65[65]);
int octans_proto_dk67_fallback(const octans_hid_info_t *info, unsigned empty_reads);
int octans_proto_parse_machenike_iton(const uint8_t *buf, size_t len, octans_proto_reading_t *out);
int octans_proto_parse_incott(const uint8_t *buf, size_t len, octans_proto_reading_t *out);
int octans_proto_parse_incott_push(const uint8_t *buf, size_t len, octans_proto_reading_t *out);
void octans_incott_g24_estimate(const octans_hid_info_t *info, octans_proto_reading_t *out);
int octans_proto_is_incott_mouse(const octans_hid_info_t *info);
int octans_proto_incott_listen_only(const octans_hid_info_t *info);
void octans_proto_build_aula_f87v2d_info(unsigned block, uint8_t out33[33]);
int octans_proto_is_aula_f87v2d_dongle(const octans_hid_info_t *info);
int octans_proto_parse_aula_x5_ultra(const uint8_t *buf, size_t len, uint8_t cmd,
                                    octans_proto_reading_t *out);
int octans_proto_parse_aula_sc900(const uint8_t *buf, size_t len, octans_proto_reading_t *out);
int octans_proto_poll_aula_sc900(const proto_entry_t *e, const octans_hid_info_t *info,
                                 octans_hid_dev_t *dev, octans_proto_reading_t *latest);
size_t octans_proto_rawm_append_chunk(const uint8_t *frame, size_t len, int wireless_ch,
                                      uint8_t *accum, size_t accum_len, size_t accum_cap);
int octans_proto_parse_rawm_json(const uint8_t *stream, size_t len, octans_proto_reading_t *out);
int octans_proto_parse_beken_push(const uint8_t *buf, size_t len, octans_proto_reading_t *out);
int octans_proto_parse_bloody_8k(const uint8_t *buf, size_t len, octans_proto_reading_t *out);
int octans_proto_parse_lenovo_voip(const uint8_t *buf, size_t len, octans_proto_reading_t *out);
int octans_proto_parse_lenovo_m6x(const uint8_t *buf, size_t len, octans_proto_reading_t *out);
void octans_proto_build_lenovo_m6x_pro(uint8_t out33[33]);
void octans_proto_build_sony_inzone(uint8_t seq, uint8_t out64[64]);
int octans_proto_parse_sony_inzone_buds(const uint8_t *buf, size_t len, octans_proto_reading_t *out);
int octans_proto_parse_sony_pulse3d(const uint8_t *buf, size_t len, octans_proto_reading_t *out);
void octans_proto_build_epos_h3pro(int is_wired, uint8_t out107[107]);
int octans_proto_parse_epos_h3pro(const uint8_t *buf, size_t len, int is_wired, octans_proto_reading_t *out);

void octans_proto_build_hecate_headset(uint8_t report_id, uint8_t cmd, uint8_t out64[64]);
void octans_proto_build_hecate_led_init(uint8_t out64[64]);
int octans_proto_hecate_g5_max_is_led_iface(const octans_hid_info_t *info,
                                            const octans_hid_info_t *sib);
void octans_proto_hecate_g5_max_wake_reset(void);
void octans_proto_hecate_g5_max_wake_sync(const octans_hid_info_t *all_ifaces,
                                          size_t all_iface_count);
int octans_proto_hecate_g5_max_wake_should_send(const octans_hid_info_t *info,
                                                const octans_hid_info_t *all_ifaces,
                                                size_t all_iface_count);
void octans_proto_hecate_g5_max_wake_mark_sent(const octans_hid_info_t *info);
int octans_proto_parse_hecate_headset(const uint8_t *buf, size_t len, uint8_t expected_rid, octans_proto_reading_t *out);
int octans_proto_parse_hecate_g5_max(const uint8_t *buf, size_t len, octans_proto_reading_t *out);
int octans_proto_parse_hecate_tws(const uint8_t *buf, size_t len, octans_proto_reading_t *out);
void octans_proto_build_hecate_mouse04(uint8_t out64[64]);
int octans_proto_parse_hecate_mouse04(const uint8_t *buf, size_t len, octans_proto_reading_t *out);
void octans_proto_build_edifier_ec(uint8_t cmd, uint8_t out64[64]);
int octans_proto_parse_edifier_ec_enc(const uint8_t *buf, size_t len, uint8_t *out_enc);
int octans_proto_parse_edifier_ec(const uint8_t *buf, size_t len, uint8_t enc_mode, octans_proto_reading_t *out);
void octans_proto_build_edifier_kbm(uint8_t out64[64]);
int octans_proto_parse_edifier_kbm(const uint8_t *buf, size_t len, octans_proto_reading_t *out);

int octans_proto_parse_beitong_kp40(const uint8_t *buf, size_t len, octans_proto_reading_t *out);
void octans_proto_build_beitong_kp40a(uint8_t out64[64]);
void octans_proto_build_rose_angel(uint8_t seq, uint8_t out64[64]);
int octans_proto_parse_rose_angel(const uint8_t *buf, size_t len, uint8_t seq, octans_proto_reading_t *out);
void octans_proto_build_xiaomi(uint8_t prefix, uint8_t out64[64]);
int octans_proto_parse_xiaomi(const uint8_t *buf, size_t len, octans_proto_reading_t *out);
void octans_proto_build_finalmouse(uint8_t cmd, uint8_t *out_buf, size_t len);
int octans_proto_parse_finalmouse(const uint8_t *buf, size_t len, uint8_t expected_cmd, octans_proto_reading_t *out);
void octans_proto_build_jabra(uint8_t seq, uint8_t cls, uint8_t op, uint8_t out64[64]);
int octans_proto_parse_jabra(const uint8_t *buf,
                             size_t len,
                             uint8_t seq,
                             uint8_t cls,
                             uint8_t op,
                             octans_proto_reading_t *out,
                             int *out_nak);
int octans_proto_parse_skullcandy(const uint8_t *buf, size_t len, octans_proto_reading_t *out);
int octans_proto_parse_turtlebeach_stream(const uint8_t *blob,
                                          size_t len,
                                          int allow_charging,
                                          octans_proto_reading_t *out);
void octans_proto_build_poly_bt600(uint8_t op, uint8_t grp, uint8_t item, uint8_t addr, uint8_t out64[64]);
int octans_proto_parse_poly_bt600(const uint8_t *buf, size_t len, octans_proto_reading_t *out);
int octans_proto_parse_nvidia_shield(const uint8_t *buf, size_t len, uint8_t cmd, octans_proto_reading_t *out);

int octans_proto_parse_rog_avnera(const uint8_t *buf, size_t len, uint16_t pid, octans_proto_reading_t *out);
int octans_proto_parse_moondrop_gm01(const uint8_t *buf, size_t len, uint8_t cmd, octans_proto_reading_t *out);
int octans_proto_parse_gamesir_c2(const uint8_t *buf, size_t len, octans_proto_reading_t *out);
int octans_proto_parse_gamesir_n2l(const uint8_t *buf, size_t len, octans_proto_reading_t *out);
int octans_proto_parse_gamesir_sn(const uint8_t *buf, size_t len, octans_proto_reading_t *out);
int octans_proto_parse_aula_g9(const uint8_t *buf, size_t len, octans_proto_reading_t *out);
int octans_proto_parse_msi_versa(const uint8_t *buf, size_t len, uint16_t pid, octans_proto_reading_t *out);
int octans_proto_parse_cm_mm712(const uint8_t *buf, size_t len, octans_proto_reading_t *out);
int octans_proto_parse_delux_m800(const uint8_t *buf, size_t len, octans_proto_reading_t *out);
void octans_proto_build_delux_m618(uint8_t out64[64]);
int octans_proto_parse_delux_m618(const uint8_t *buf, size_t len, octans_proto_reading_t *out);
void octans_proto_build_bycombo_g5ms(uint8_t cmd, uint8_t sub, uint8_t *out_buf, size_t len);
int octans_proto_parse_bycombo_g5ms(const uint8_t *buf, size_t len, int is_wired, octans_proto_reading_t *out);
int octans_proto_parse_ganss_gs3075t(const uint8_t *buf, size_t len, octans_proto_reading_t *out);
int octans_proto_parse_eweadn_s875(const uint8_t *buf, size_t len, octans_proto_reading_t *out);
int octans_proto_parse_redsquare(const uint8_t *buf, size_t len, octans_proto_reading_t *out);
int octans_proto_parse_crociris_x7(const uint8_t *buf, size_t len, octans_proto_reading_t *out);
int octans_proto_parse_rog_pelta(const uint8_t *buf, size_t len, uint8_t command, octans_proto_reading_t *out);
int octans_proto_parse_cherry_mw5500(const uint8_t *buf, size_t len, octans_proto_reading_t *out);
int octans_proto_parse_darkrim_shadow(const uint8_t *buf, size_t len, octans_proto_reading_t *out);
void octans_proto_build_ikf_battery(uint8_t out64[64]);
int octans_proto_parse_ikf_linkcodec(const uint8_t *buf, size_t len, octans_proto_reading_t *out);
int octans_proto_parse_valkyrie_par(const uint8_t *buf, size_t len, octans_proto_reading_t *out);
void octans_proto_build_eweadn_s9(uint8_t page, uint8_t out64[64]);
int octans_proto_decode_eweadn_s9_power(uint8_t raw, octans_proto_reading_t *out);
int octans_proto_apply_eweadn_s9_result(const char *model_name,
                                        uint8_t power_raw,
                                        int is_wired,
                                        octans_proto_reading_t *out);
void octans_proto_build_eweadn_freq(int scheme_c, uint8_t out65[65]);
int octans_proto_parse_eweadn_freq(const uint8_t *buf, size_t len, octans_proto_reading_t *out);
int octans_proto_parse_eweadn_x23se(const uint8_t *buf, size_t len, int scheme_c, octans_proto_reading_t *out);
void octans_proto_build_vgn_yjx(uint8_t command, uint8_t out65[65]);
int octans_proto_parse_vgn_yjx(const uint8_t *buf, size_t len, octans_proto_reading_t *out);
int octans_proto_parse_eweadn_ydx(const uint8_t *buf, size_t len, octans_proto_reading_t *out);
int octans_proto_parse_vgn_zhou(const uint8_t *buf, size_t len, octans_proto_reading_t *out);
int octans_proto_parse_vgn_siren_v2(const uint8_t *buf, size_t len, int is_wired, octans_proto_reading_t *out);
int octans_proto_parse_vgn_king(const uint8_t *buf, size_t len, octans_proto_reading_t *out);
int octans_proto_parse_vgn_kc2_link(const uint8_t *buf, size_t len, octans_proto_reading_t *out);
int octans_proto_parse_vgn_kc2_battery(const uint8_t *buf, size_t len, octans_proto_reading_t *out);
int octans_proto_parse_vgn_ldms(const uint8_t *buf, size_t len, octans_proto_reading_t *out);
int octans_proto_parse_aula_sc580(const uint8_t *buf, size_t len, octans_proto_reading_t *out);
int octans_proto_parse_lbm1pro(const uint8_t *buf, size_t len, octans_proto_reading_t *out);
void octans_lbm1pro_track(uint32_t id, const uint8_t frame[33], uint64_t now,
                          octans_proto_reading_t *out);

int octans_proto_parse_indep(const uint8_t *buf,
                             size_t len,
                             octans_proto_variant_t var,
                             octans_proto_reading_t *out);

/* ---- Exact-receiver vendor status readers (pure, hardware-independent) ---- */

/* USB-cable GET_FUNC report: unnumbered 64-byte reply with an 8-bit sum over bytes 4..63. */
void octans_proto_build_nuphy_wh80(uint8_t out65[65]);
int octans_proto_parse_nuphy_wh80(const uint8_t *buf, size_t len, octans_proto_reading_t *out);

/* 2.4G status reply carries coarse level, cell voltage and an on-dock flag. */
void octans_proto_build_roccat_syn(uint8_t out65[65]);
int octans_proto_parse_roccat_syn(const uint8_t *buf, size_t len, octans_proto_reading_t *out);
int octans_roccat_syn_mv_to_percent(uint16_t mv);

void octans_proto_build_icarus_v2(uint8_t out64[64]);
int octans_proto_parse_icarus_v2(const uint8_t *buf, size_t len, octans_proto_reading_t *out);
int octans_proto_parse_ajazz_nearlink(const uint8_t *buf, size_t len, octans_proto_reading_t *out);

/* Airoha RACE battery attribute 0x0CD6, fetched from a length-bounded input report. */
void octans_proto_build_akg_n9(uint8_t out62[62]);
int octans_proto_parse_akg_n9(const uint8_t *buf, size_t len, octans_proto_reading_t *out);

/* 65B feature status on the shared 373E vendor id; A0 = asleep, A1/A2 = answered. */
void octans_proto_build_arbiter_akitsu(uint8_t out65[65]);
int octans_proto_parse_arbiter_akitsu(const uint8_t *buf, size_t len, octans_proto_reading_t *out);

/* 64B BLK status frame: state 02 = discharge, state 00 (level > 1) = external power. */
void octans_proto_build_xiberia_blk(uint8_t out64[64]);
int octans_proto_parse_xiberia_blk(const uint8_t *buf, size_t len, octans_proto_reading_t *out);

/* Razer command status: only 02 (OK) carries a fresh battery level. */
int octans_proto_razer_status_is_level(uint8_t status);

/* ---- Read-only status queries on one exact collection per receiver / cable ---- */

/* NGENUITY2 getter 0x51: 64-byte unnumbered interrupt frames, [4] level, [5] charge state. */
void octans_proto_build_hyperx_haste_og(uint8_t out65[65]);
int octans_proto_parse_hyperx_haste_og(const uint8_t *buf, size_t len, octans_proto_reading_t *out);

/* 21-byte feature status 51 06 with a four-byte device signature. */
void octans_proto_build_machenike_l7(uint8_t out21[21]);
int octans_proto_parse_machenike_l7(const uint8_t *buf, size_t len, octans_proto_reading_t *out);

/* Keyboard status on FFA0: 81 04 0A asks, 02 04 03 0A answers; 02 04 C0 is unavailable. */
void octans_proto_build_8bitdo_retro87(uint8_t cmd, uint8_t out64[64]);
int octans_proto_parse_8bitdo_retro87(const uint8_t *buf, size_t len, octans_proto_reading_t *out);
int octans_proto_parse_8bitdo_link(const uint8_t *buf, size_t len, int *linked);

/* Retro 108 JP status on 008C:0001: output rid 52 payload 06, input rid B1 payload
 * [06 ... bat] (byte 10). Official GetBattery checks only the 06 head, no CRC. */
void octans_proto_build_8bitdo_retro108(uint8_t out33[33]);
int octans_proto_parse_8bitdo_retro108(const uint8_t *buf, size_t len, octans_proto_reading_t *out);

/* MS4000 nano receiver: feature 26 06 asks, input 21 answers with flags + percent.
 * Only this one read-only query may ever be sent; unknown 26 xx commands are unsafe. */
void octans_proto_build_ms4000(uint8_t out32[32]);
int octans_proto_parse_ms4000(const uint8_t *buf, size_t len, octans_proto_reading_t *out);

/* AW920H dongle: output 06 C0 0A, input 07 C0 0A 09, byte 13 = XOR of bytes 3..12. */
void octans_proto_build_alienware_aw920h(uint8_t out62[62]);
int octans_proto_parse_alienware_aw920h(const uint8_t *buf, size_t len, octans_proto_reading_t *out);

/* 32-byte feature status 05 15: [9] level, [10] charging, [11] full, [12] wireless link. */
void octans_proto_build_sprime_pm1(uint8_t out32[32]);
int octans_proto_parse_sprime_pm1(const uint8_t *buf, size_t len, octans_proto_reading_t *out);

/* Base-station vendor channel: status 54, battery 7C, and the Gen 3 fallback UI read 72. */
void octans_proto_build_astro_legacy(uint8_t cmd, const uint8_t *payload, size_t plen,
                                     int no_report_id, uint8_t out64[64]);
int octans_proto_parse_astro_legacy_status(const uint8_t *buf, size_t len,
                                           int *docked, int *linked);
int octans_proto_parse_astro_legacy_battery(const uint8_t *buf, size_t len, int docked,
                                            octans_proto_reading_t *out);
int octans_proto_parse_astro_legacy_ui(const uint8_t *buf, size_t len,
                                       octans_proto_reading_t *out);

/* ---- Third batch: exact-collection status readers ---- */

/* Passive A0 <raw> 07 telemetry with a linear raw-to-percent fit. */
int octans_proto_parse_msi_gm41(const uint8_t *buf, size_t len, octans_proto_reading_t *out);

/* 55 65 <level> <state> headset frames on two different receiver families. */
int octans_proto_parse_mchose_blk(const uint8_t *buf, size_t len, octans_proto_reading_t *out);
int octans_proto_parse_aula_a7pro(const uint8_t *buf, size_t len, octans_proto_reading_t *out);

/* 05 24 FA 48 status query; the reply carries a raw cell voltage and a charge flag. */
void octans_proto_build_niceboy_mw400(uint8_t out33[33]);
int octans_proto_parse_niceboy_mw400(const uint8_t *buf, size_t len, octans_proto_reading_t *out);

/* B5 05 status page; chunk 94 and the 67 heartbeat both carry a level. */
void octans_proto_build_fantech_raigor(uint8_t out8[8]);
int octans_proto_parse_fantech_raigor(const uint8_t *buf, size_t len, octans_proto_reading_t *out);

/* 81 04 21 01 00 00 06 vendor status; byte 18 of the 02 04 reply is the percent. */
void octans_proto_build_8bitdo_ult2(uint8_t out64[64]);
int octans_proto_parse_8bitdo_ult2(const uint8_t *buf, size_t len, octans_proto_reading_t *out);

/* ---- Leadjoy Xeno Pro (天剑Pro): 65B A5/CC83 TLV telemetry on 4131:830A MI_03 ---- */
/* The live path actively sends the official DLL's read-only GetBatteryLevel (0x0E)
 * request via TX_OUTPUT_INTR and strictly validates the ~10 ms TLV reply. */
void octans_proto_build_leadjoy_xeno(uint8_t out65[65]);
int octans_proto_parse_leadjoy_xeno(const uint8_t *buf, size_t len, octans_proto_reading_t *out);

/* ---- Live HID transport runner ---- */

/** Check whether a proto_entry_t matches an enumerated HID interface. */
int octans_proto_matches_iface(const proto_entry_t *e, const octans_hid_info_t *info);

static inline int octans_rapoo_v2_push(uint16_t vid, uint16_t pid) {
    return vid == 0x24AEu && (pid == 0x145Bu || pid == 0x465Bu || pid == 0x1B11u ||
                              pid == 0x1B0Fu || pid == 0x4B0Fu || pid == 0x1B13u || pid == 0x4B13u);
}

int octans_parse_rapoo_v2_push(const uint8_t *buf, size_t len, octans_proto_reading_t *out);

/** Exact USB IDs whose vendor protocol is incompatible with generic probes. */
int octans_proto_skip_generic(uint16_t vid, uint16_t pid);
void octans_proto_build_rainy75(uint8_t req[64]);
int octans_proto_parse_rainy75(const uint8_t *p, size_t len, octans_proto_reading_t *out);
int octans_proto_query_rainy75(const octans_hid_info_t *info, octans_proto_reading_t *out);
int octans_proto_no_power_group(const octans_hid_info_t *info,
                                 const octans_hid_info_t *all, size_t count);
int octans_proto_hi75_psd(const uint8_t *buf, size_t len);
int octans_proto_hi75_guard(const octans_hid_info_t *info,
                             const octans_hid_info_t *all, size_t count);
enum { RAINY_OTHER, RAINY_HOLD, RAINY_QUERY };
int octans_proto_rainy75_guard(const octans_hid_info_t *info,
                               const octans_hid_info_t *all, size_t count);
int octans_proto_skip_generic_iface(const octans_hid_info_t *info);
int octans_proto_should_mute_failed_wired_258a(const octans_hid_info_t *info,
                                               const octans_hid_info_t *ifaces,
                                               size_t iface_count);
int octans_proto_is_barracuda_dongle(const octans_hid_info_t *info);
void octans_proto_classify_fa09(const octans_hid_info_t *ifaces, size_t count, uint8_t *policy);
int octans_proto_is_cx_fa09_receiver(const octans_hid_info_t *info);
int octans_proto_cx_fa09_uses_interrupt_write(const octans_hid_info_t *info);

/**
 * Execute one protocol table entry against an enumerated HID interface.
 * Returns 1 for battery or link status, 0 if no matching reply was read.
 */
int octans_proto_query_iface(const proto_entry_t *e,
                             const octans_hid_info_t *info,
                             uint32_t listen_ms,
                             int debug_log,
                             octans_proto_reading_t *out);

/**
 * Same as octans_proto_query_iface(), but lets cross-collection protocols (e.g. the EWEADN X23 Pro
 * receiver, whose trigger and reply live on different HID collections) locate their sibling interface
 * in the current enumeration snapshot instead of re-enumerating.
 */
int octans_proto_query_iface_ex(const proto_entry_t *e,
                                const octans_hid_info_t *info,
                                const octans_hid_info_t *ifaces,
                                size_t iface_count,
                                uint32_t listen_ms,
                                int debug_log,
                                octans_proto_reading_t *out);
void octans_proto_init_reading_from_entry(const proto_entry_t *e,
                                          const octans_hid_info_t *info,
                                          octans_proto_reading_t *out);

#ifdef __cplusplus
}
#endif

#endif /* OCTANS_FAMILY_REQUEST_H */
