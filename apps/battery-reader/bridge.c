/* GPL-3.0-only. One immutable HID topology for the lifetime of a single request. */
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <cfgmgr32.h>
#include <string.h>
#include "octans/engine/family_request.h"
#include "octans/core/hid_parse.h"
#include "octans/engine/hidpp.h"
#include "octans/engine/sony_h9.h"
#include "octans/engine/misiom.h"

static octans_hid_info_t devices[OCTANS_MAX_HID_IFACES];
static uint8_t policy[OCTANS_MAX_HID_IFACES];
static size_t count;

int battery_barracuda_level(uint16_t mv) {
    return octans_proto_razer_race_mv_ok(mv) ? octans_mv_to_percent(mv, CURVE_AIROHA_BARRACUDA) : -1;
}

/* No periodic schedule or persisted device history in a one-shot reader. */
int octans_merge_deferred(const octans_merge_state_t *m, const char *group, unsigned channel) {
    (void)m; (void)group; (void)channel;
    return 0;
}

size_t battery_scan(int *complete) {
    count = octans_hid_enumerate_checked(devices, OCTANS_MAX_HID_IFACES, complete);
    octans_proto_classify_fa09(devices, count, policy);
    for (size_t i = 0; i < count; ++i) {
        const octans_hid_info_t *d = devices + i;
        if (octans_proto_hi75_guard(d, devices, count) ||
            octans_proto_no_power_group(d, devices, count) ||
            octans_proto_is_aula_f87v2d_dongle(d)) {
            for (size_t j = 0; j < count; ++j)
                if (!strcmp(d->group_key, devices[j].group_key)) policy[j] = FA09_SKIP;
        }
    }
    return count;
}

typedef struct {
    uint32_t node, group;
    uint16_t vid, pid, page, usage, input, output, feature, restriction;
    wchar_t path[512], product[64], serial[64];
} descriptor_t;

void battery_descriptor(size_t i, descriptor_t *out) {
    if (i >= count) return;
    const octans_hid_info_t *d = devices + i;
    out->node = d->devinst;
    out->group = (uint32_t)i;
    for (size_t j = 0; j < i; ++j) {
        if (d->group_key[0] && !strcmp(d->group_key, devices[j].group_key)) {
            out->group = (uint32_t)j;
            break;
        }
    }
    out->vid = d->vid;
    out->pid = d->pid;
    out->page = d->usage_page;
    out->usage = d->usage;
    out->input = d->input_len;
    out->output = d->output_len;
    out->feature = d->feature_len;
    out->restriction = policy[i] == FA09_SKIP || d->open_error ? 2 :
        policy[i] == FA09_K98 || octans_proto_rainy75_guard(d, devices, count) ? 1 : 0;
    memcpy(out->path, d->path, sizeof(out->path));
    memcpy(out->product, d->product, sizeof(out->product));
    memcpy(out->serial, d->serial, sizeof(out->serial));
}

int battery_container(uint32_t node, unsigned char id[16]) {
    static const DEVPROPKEY key = {
        {0x8c7ed206,0x3f8a,0x4827,{0xb3,0xab,0xae,0x9e,0x1f,0xae,0xfc,0x6c}}, 2
    };
    ULONG bytes = 16;
    DEVPROPTYPE type = 0;
    return CM_Get_DevNode_PropertyW(node, &key, &type, id, &bytes, 0) == CR_SUCCESS &&
        type == DEVPROP_TYPE_GUID && bytes == 16;
}

typedef struct {
    wchar_t name[64];
    int32_t kind, level, estimated;
} result_t;

static int copy_reading(const octans_proto_reading_t *r, result_t *out) {
    if (!r->valid || r->offline || r->asleep || r->battery_percent < 0 ||
        r->battery_percent > 100) return 0;
    memcpy(out->name, r->name, sizeof(out->name));
    out->kind = r->kind;
    out->level = r->battery_percent;
    out->estimated = r->is_estimated;
    return 1;
}

static int listen_keyboard(const proto_entry_t *e, const octans_hid_info_t *info,
                           octans_proto_reading_t *r) {
    /* Shared FA09: never send an Output report to a passive K98 receiver. */
    octans_hid_dev_t dev;
    if (octans_hid_open(info->path, 0, 1, &dev) < 0) return 0;
    uint8_t frame[520];
    int n = octans_hid_read_input(&dev, frame, sizeof(frame), 160);
    octans_hid_close(&dev);
    octans_proto_init_reading_from_entry(e, info, r);
    return n > 0 && octans_proto_parse_mchose_by_event(frame, (size_t)n, r);
}

/* Return at most eight separate slots. The caller serializes collections of a receiver. */
size_t battery_query(size_t i, int mode, result_t out[8]) {
    octans_proto_reading_t rows[8];
    size_t used = 0;
    if (mode == 3) {
        size_t n = octans_misiom_poll_all(NULL, rows, 8);
        for (size_t k = 0; k < n; ++k) used += copy_reading(rows+k, out+used);
        return used;
    }
    if (i >= count || policy[i] == FA09_SKIP) return 0;
    const octans_hid_info_t *d = devices + i;
    if (!d->vid || d->open_error) return 0;
    if (mode == 2) {
        uint8_t query[OCTANS_MAX_HID_IFACES] = {0};
        query[i] = 1;
        size_t n = octans_hidpp_poll_all(NULL, query, devices, count, rows, 8);
        for (size_t k = 0; k < n; ++k) used += copy_reading(rows+k, out+used);
        return used;
    }
    octans_proto_reading_t r;
    octans_reading_init(&r);
    if (mode == 4) {
        /* Digitizer and battery usages on peripherals only. Never enumerate UPS or system batteries. */
        if (d->usage_page == 0x84 || d->usage_page == 0x85 || !d->feature_len ||
            !d->num_feature_value_caps || d->feature_len > 512 || policy[i] != FA09_DEFAULT) return 0;
        octans_hid_dev_t dev;
        if (octans_hid_open(d->path, 0, 0, &dev) < 0) return 0;
        int percent = -1;
        uint16_t page = 0, usage = 0;
        int rc = octans_hid_read_std_battery(&dev, &percent, NULL, &page, &usage);
        octans_hid_close(&dev);
        if (rc || percent < 0 || (page == 6 && usage == 0x29)) return 0;
        r.valid = 1;
        r.kind = page == 0x0d ? OCTANS_DEV_STYLUS : octans_infer_kind_from_group(d, devices, count);
        r.is_estimated = 1;
        r.battery_percent = (int8_t)percent;
        memcpy(r.name, d->product, sizeof(r.name));
        return copy_reading(&r, out);
    }
    if (!d->is_bluetooth && d->vid == 0x054c && d->pid == 0x0e53)
        return mode == 0 && octans_h9_poll(&r) && copy_reading(&r, out);
    int rainy = octans_proto_rainy75_guard(d, devices, count);
    if (rainy) return mode == 0 && rainy == RAINY_QUERY &&
        octans_proto_query_rainy75(d, &r) && copy_reading(&r, out);
    for (size_t p = 0; p < g_protocols_count; ++p) {
        const proto_entry_t *e = g_protocols + p;
        if ((octans_dec16(e->pid, 2u) == 0xffffu) != mode ||
            e->variant == VAR_RAZER_BARRACUDA_X_RACE ||
            !octans_proto_matches_iface(e, d)) continue;
        int ok;
        if (policy[i] == FA09_K98) {
            if (e->variant != VAR_KB_MCHOSE_BY) continue;
            ok = listen_keyboard(e, d, &r);
        } else {
            ok = octans_proto_query_iface_ex(e, d, devices, count, 140, 0, &r);
        }
        if (!ok) continue;
        if (r.kind == OCTANS_DEV_UNKNOWN)
            r.kind = octans_infer_kind_from_group(d, devices, count);
        if (e->variant == VAR_ROG_OMNI_RX || e->variant == VAR_ROG_OMNI_KB) {
            wchar_t name[64] = {0};
            if (octans_rog_omni_resolve_name(d, devices, count, r.kind, name))
                memcpy(r.name, name, sizeof(name));
        }
        used += copy_reading(&r, out+used);
        if (e->variant == VAR_RAZER90_MOUSE && octans_razer_dual_receiver(d) &&
            octans_razer_query_peer(d, &r)) used += copy_reading(&r, out+used);
        if (used || r.offline || r.asleep) break;
    }
    return used;
}
