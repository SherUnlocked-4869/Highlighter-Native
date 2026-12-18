#ifndef OCTANS_HIDPP_H
#define OCTANS_HIDPP_H

#include <stddef.h>
#include <stdint.h>

#include "frame.h"
#include "../core/hid_enum.h"

#include "merge.h"

#ifdef __cplusplus
extern "C" {
#endif

#define OCTANS_LOGITECH_VID 0x046Du

/** Check if PID/product string corresponds to a Logitech wireless receiver. */
int octans_hidpp_is_receiver_pid(uint16_t pid, const wchar_t *product);

/** Build a 20-byte HID++ 2.0 long report (Report ID 0x11). */
void octans_hidpp_build_long(uint8_t slot,
                             uint8_t feat_idx,
                             uint8_t fn,
                             uint8_t swid,
                             const uint8_t *params,
                             size_t param_len,
                             uint8_t out20[20]);

/** Build a 7-byte HID++ 1.0 short register report (Report ID 0x10). */
void octans_hidpp_build_short(uint8_t slot, uint8_t sub_id, uint8_t reg, uint8_t out7[7]);

/** Parse HID++ 1.0 (0x10 slot 0x8F) or 2.0 (0x11 slot 0xFF) error frame. Returns 1 if error frame. */
int octans_hidpp_parse_error(const uint8_t *frame, size_t len, uint8_t *out_err);

/** Pure parsers for HID++ 2.0 battery feature reply params (bytes after [0..3] header). */
int octans_hidpp_parse_unified_battery_ex(const uint8_t *params,
                                          size_t len,
                                          int soc_supported,
                                          octans_proto_reading_t *out);
int octans_hidpp_parse_unified_battery(const uint8_t *params, size_t len, octans_proto_reading_t *out);
int octans_hidpp_parse_battery_status(const uint8_t *params, size_t len, octans_proto_reading_t *out);
int octans_hidpp_parse_battery_voltage(const uint8_t *params, size_t len, octans_proto_reading_t *out);
int octans_hidpp_parse_adc_battery(const uint8_t *params, size_t len, octans_proto_reading_t *out);
int octans_hidpp_parse_centpp_soc(const uint8_t *params, size_t len, octans_proto_reading_t *out);

/** Pure parsers for HID++ 1.0 battery registers 0x0D, 0x07, and 0x0F (params after header). */
int octans_hidpp_parse_v10_reg0d(const uint8_t *params, size_t len, octans_proto_reading_t *out);
int octans_hidpp_parse_v10_reg07(const uint8_t *params, size_t len, octans_proto_reading_t *out);
int octans_hidpp_parse_v10_reg0f(const uint8_t *params, size_t len, octans_proto_reading_t *out);

/** Classify Logitech modelId prefix (MOUSE./KEYBOARD./HEADSET./GAMEPAD./WHEEL.).
 *  Returns 1 if kind matched, -1 if non-battery (GAMEPAD./WHEEL.), 0 if unrecognized. */
int octans_hidpp_classify_model_id(const char *model_id, octans_device_kind_t *out_kind);

/** Decoded DeviceInformation (0x0003) getDeviceInfo payload. */
typedef struct octans_hidpp_ident {
    char model_id[7];       /**< 6-byte modelId field, NUL-terminated (may be ASCII or binary). */
    uint16_t model_pid;     /**< Product id packed in the modelId, e.g. 0x4093. */
    uint16_t ext_model_pid; /**< Wired/alternate product id, e.g. 0xC094. */
    int valid;
} octans_hidpp_ident_t;

/**
 * Parse a 0x0003 getDeviceInfo reply payload (bytes after the 4-byte HID++ header).
 *
 * Hardware reference (PRO X SUPERLIGHT, receiver 046D:C547, slot 1):
 *   04 3C1784E6 00 0C 4093 C094 00 00 02 01 00
 *   |  unitId   |  |modelId   |  |   caps   |
 * Both 0x4093 (wireless model id) and 0xC094 (wired USB pid) match the official
 * G HUB device database entry "046d_4093" / "046d_c094" for modelId
 * "pro_x_wireless_mouse" (displayName "PRO X SUPERLIGHT").
 */
int octans_hidpp_parse_device_info(const uint8_t *params, size_t len, octans_hidpp_ident_t *out);

/**
 * Return the official product name for a model id pair, or NULL when unknown.
 * Matches either the packed product id or the extended (wired) product id so the
 * same table works for 2.4G, wired and Bluetooth transports.
 */
const wchar_t *octans_hidpp_model_name(uint16_t model_pid, uint16_t ext_model_pid);

/** Pure parser for G535/G533 long headset charge register reply (10 slot 05 reg mv_hi mv_lo state). */
int octans_hidpp_parse_headset_reg(const uint8_t *frame, size_t len, octans_proto_reading_t *out);

/** Map HID++ 0x0005 fn=2 device type byte to octans_device_kind_t. */
octans_device_kind_t octans_hidpp_map_kind(uint8_t dev_type);

/**
 * Poll all Logitech HID++ devices in `ifaces[0..iface_count-1]`.
 * Appends discovered device readings to `out[0..max_out-1]`; returns count appended.
 */
size_t octans_hidpp_poll_all(const octans_merge_state_t *schedule,
                             const uint8_t *query,
                             const octans_hid_info_t *ifaces,
                             size_t iface_count,
                             octans_proto_reading_t *out,
                             size_t max_out);

#ifdef __cplusplus
}
#endif

#endif /* OCTANS_HIDPP_H */
