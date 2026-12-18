#ifndef OCTANS_MISIOM_H
#define OCTANS_MISIOM_H

#include "frame.h"

#include "merge.h"

#ifdef __cplusplus
extern "C" {
#endif

typedef struct octans_misiom_device {
    uint16_t vid;
    uint16_t pid;
    const char *name;
} octans_misiom_device_t;

/* Match a Windows device interface path against known Misiom wireless headset VID/PIDs
 * (requiring vid_XXXX&pid_YYYY&mi_XX). Returns NULL if unmatched (e.g. wired 39A5:3D23). */
const octans_misiom_device_t *octans_misiom_match_device_path(const wchar_t *path,
                                                              int require_xmosctl_suffix,
                                                              int *out_mi);

/* Build 128-byte IOCTL 0x002214D3 request payload (request_code=0x87, is_read=1). */
void octans_misiom_build_request(uint8_t request_code, int is_read, uint8_t out128[128]);

/* shengmang-misiom.sys 2.0.0.0 writes directly to the 128-byte METHOD_NEITHER
 * buffer but completes with Information=0. Only trust the battery echo on
 * success, never an untouched zero-filled buffer or an explicit short read. */
static inline size_t octans_misiom_reply_size(const uint8_t resp[128], size_t returned) {
    if (returned > 128u) return 0u;
    return !returned && resp[0] == 0x87u ? 2u : returned;
}

/* Parse Misiom xmosctl battery reply:
 * - [0]=0x00, [1]=0x00 => offline (returns 1, out->offline=1)
 * - [0]=0x87, [1]=1..100 => valid battery (returns 1, out->valid=1)
 * - [0]=0x87, [1]=0 or invalid => returns 0 (not ready / invalid). */
int octans_misiom_parse_battery(const uint8_t *buf, size_t len, octans_proto_reading_t *out);

/* Compute instance-aware stable_id ("misiom:vid:pid:hash") so two identical headsets stay separate. */
void octans_misiom_format_stable_id(uint16_t vid, uint16_t pid, const wchar_t *path, char *out, size_t cap);

/* Poll all attached Misiom wireless headsets via CM_Get_Device_Interface_ListW + DeviceIoControl. */
size_t octans_misiom_poll_all(const octans_merge_state_t *schedule, octans_proto_reading_t *out, size_t max_out);

#ifdef __cplusplus
}
#endif

#endif /* OCTANS_MISIOM_H */
