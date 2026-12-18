#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#include <windows.h>
#include <setupapi.h>
#include <cfgmgr32.h>
#include <hidsdi.h>
#include <hidpi.h>

#include "hid_enum.h"
#include "hid_dev.h"

#include <ctype.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <wchar.h>

static int hex_nibble(wchar_t ch) {
    if (ch >= L'0' && ch <= L'9') return ch - L'0';
    if (ch >= L'a' && ch <= L'f') return 10 + (ch - L'a');
    if (ch >= L'A' && ch <= L'F') return 10 + (ch - L'A');
    return -1;
}

static int parse_hex4_after(const wchar_t *haystack, const wchar_t *needle, uint16_t *out_val) {
    size_t nlen = wcslen(needle);
    for (const wchar_t *p = haystack; *p; ++p) {
        if (_wcsnicmp(p, needle, nlen) == 0) {
            const wchar_t *h = p + nlen;
            int n0 = hex_nibble(h[0]);
            int n1 = n0 >= 0 ? hex_nibble(h[1]) : -1;
            int n2 = n1 >= 0 ? hex_nibble(h[2]) : -1;
            int n3 = n2 >= 0 ? hex_nibble(h[3]) : -1;
            if (n3 >= 0) {
                *out_val = (uint16_t)((n0 << 12) | (n1 << 8) | (n2 << 4) | n3);
                return 1;
            }
        }
    }
    return 0;
}

static int parse_mi_index(const wchar_t *path) {
    for (const wchar_t *p = path; *p; ++p) {
        if (_wcsnicmp(p, L"mi_", 3) == 0) {
            int n0 = hex_nibble(p[3]);
            int n1 = n0 >= 0 ? hex_nibble(p[4]) : -1;
            if (n1 >= 0) {
                return (n0 << 4) | n1;
            }
        }
    }
    return -1;
}

static int path_is_bluetooth(const wchar_t *path) {
    for (const wchar_t *p = path; *p; ++p) {
        if (_wcsnicmp(p, L"bthenum", 7) == 0 ||
            _wcsnicmp(p, L"bthledevice", 11) == 0 ||
            _wcsnicmp(p, L"vid&0002", 8) == 0 ||
            _wcsnicmp(p, L"vid&0001", 8) == 0 ||
            _wcsnicmp(p, L"{00001812", 9) == 0) {
            return 1;
        }
    }
    return 0;
}

static void trim_wide(wchar_t *s) {
    size_t len = wcslen(s);
    while (len > 0 && iswspace((wint_t)s[len - 1])) {
        s[--len] = L'\0';
    }
    size_t start = 0;
    while (s[start] && iswspace((wint_t)s[start])) {
        ++start;
    }
    if (start > 0) {
        memmove(s, s + start, (len - start + 1) * sizeof(wchar_t));
    }
}

static void query_hid_string(HANDLE h,
                             BOOLEAN (WINAPI *fn)(HANDLE, PVOID, ULONG),
                             wchar_t *out,
                             size_t out_chars) {
    wchar_t tmp[128];
    memset(tmp, 0, sizeof(tmp));
    out[0] = L'\0';
    if (fn(h, tmp, (ULONG)sizeof(tmp))) {
        tmp[127] = L'\0';
        trim_wide(tmp);
        wcsncpy(out, tmp, out_chars - 1);
        out[out_chars - 1] = L'\0';
    }
}

static void build_group_key(const wchar_t *path, char *out, size_t out_cap) {
    char utf8[512];
    octans_wide_to_utf8(path, utf8, sizeof(utf8));
    for (size_t i = 0; utf8[i]; ++i) {
        utf8[i] = (char)tolower((unsigned char)utf8[i]);
    }

    char *hash1 = strchr(utf8, '#');
    char *seg = hash1 ? (hash1 + 1) : utf8;
    char *hash2 = strchr(seg, '#');
    if (hash2) *hash2 = '\0';

    out[0] = '\0';
    size_t pos = 0;
    char *tok = seg;
    while (tok && *tok) {
        char *amp = strchr(tok, '&');
        if (amp) *amp = '\0';
        if (strncmp(tok, "col", 3) != 0 && strncmp(tok, "mi_", 3) != 0) {
            size_t tlen = strlen(tok);
            if (pos > 0 && pos + 1 < out_cap) {
                out[pos++] = '&';
            }
            size_t avail = (out_cap > pos + 1) ? (out_cap - 1 - pos) : 0;
            size_t copy_n = tlen < avail ? tlen : avail;
            if (copy_n > 0) {
                memcpy(out + pos, tok, copy_n);
                pos += copy_n;
            }
        }
        tok = amp ? (amp + 1) : NULL;
    }
    out[pos] = '\0';
}

static int wcs_contains_ci(const wchar_t *haystack, const wchar_t *needle) {
    if (!haystack || !needle || !needle[0]) return 0;
    size_t nlen = wcslen(needle);
    for (const wchar_t *p = haystack; *p; ++p) {
        if (_wcsnicmp(p, needle, nlen) == 0) return 1;
    }
    return 0;
}

static uint32_t resolve_usb_parent_hash(DEVINST dev_inst, int *unique) {
    if (dev_inst == 0) return 0u;
    DEVINST cur = dev_inst;
    wchar_t id[256];
    for (int hop = 0; hop < 6; ++hop) {
        DEVINST parent = 0;
        if (CM_Get_Parent(&parent, cur, 0) != CR_SUCCESS || parent == 0) break;
        cur = parent;
        memset(id, 0, sizeof(id));
        if (CM_Get_Device_IDW(cur, id, 256, 0) == CR_SUCCESS &&
            _wcsnicmp(id, L"USB\\VID_", 8) == 0 &&
            !wcs_contains_ci(id, L"&MI_")) {
            ULONG caps = 0, bytes = sizeof(caps);
            if (CM_Get_DevNode_Registry_PropertyW(cur, CM_DRP_CAPABILITIES, NULL, &caps, &bytes, 0)
                == CR_SUCCESS) *unique = (caps & CM_DEVCAP_UNIQUEID) != 0;
            uint32_t h = 2166136261u;
            for (size_t i = 0; id[i]; ++i) {
                wchar_t c = id[i];
                if (c >= L'A' && c <= L'Z') c = (wchar_t)(c - L'A' + L'a');
                h ^= (uint32_t)(c & 0xFFu);
                h *= 16777619u;
                h ^= (uint32_t)((c >> 8) & 0xFFu);
                h *= 16777619u;
            }
            return h ? h : 1u;
        }
    }
    return 0u;
}

static uint32_t fnv1a_bytes(const unsigned char *data, size_t len) {
    uint32_t h = 2166136261u;
    for (size_t i = 0; i < len; ++i) {
        h ^= data[i];
        h *= 16777619u;
    }
    return h ? h : 1u;
}

static uint32_t fnv1a_wide(const wchar_t *s) {
    uint32_t h = 2166136261u;
    for (const wchar_t *p = s; p && *p; ++p) {
        uint16_t c = (uint16_t)*p;
        h ^= (uint8_t)(c & 0xFFu);
        h *= 16777619u;
        h ^= (uint8_t)((c >> 8) & 0xFFu);
        h *= 16777619u;
    }
    return h ? h : 1u;
}

/* DEVPROPKEY values (avoids depending on devpkey.h symbol availability). */
static const DEVPROPKEY kPropContainerId = {
    { 0x8C7ED206u, 0x3F8Au, 0x4827u, { 0xB3, 0xAB, 0xAE, 0x9E, 0x1F, 0xAE, 0xFC, 0x6C } }, 2
};
static const DEVPROPKEY kPropDeviceParent = {
    { 0x4340A6C5u, 0x93FAu, 0x4706u, { 0x97, 0x2C, 0x7B, 0x64, 0x80, 0x08, 0xA5, 0xA7 } }, 8
};
static const DEVPROPKEY kPropHardwareIds = {
    { 0xA45C254Eu, 0xDF1Cu, 0x4EFDu, { 0x80, 0x20, 0x67, 0xD1, 0x46, 0xA8, 0x50, 0xE0 } }, 3
};

static int get_iface_prop(const wchar_t *path, const DEVPROPKEY *key, DEVPROPTYPE *type,
                          void *buf, ULONG *size) {
    if (!path || !key || !buf || !size) return -1;
    CONFIGRET cr = CM_Get_Device_Interface_PropertyW(path, key, type, (PBYTE)buf, size, 0);
    return (cr == CR_SUCCESS) ? 0 : -1;
}

int octans_hid_query_topology(const wchar_t *path, octans_hid_topology_t *out) {
    if (!out) return -1;
    memset(out, 0, sizeof(*out));
    strcpy(out->bus, "unknown");
    if (!path) return -1;
    out->is_bluetooth = path_is_bluetooth(path);
    strcpy(out->bus, out->is_bluetooth ? "Bluetooth" : "USB");

    /* Container id groups every interface of one physical peripheral. */
    GUID container = {};
    DEVPROPTYPE ptype = 0;
    ULONG psize = sizeof(container);
    if (get_iface_prop(path, &kPropContainerId, &ptype, &container, &psize) == 0 &&
        ptype == DEVPROP_TYPE_GUID) {
        out->container_hash = fnv1a_bytes((const unsigned char *)&container, sizeof(container));
    }

    /* Parent USB/BT node gives VID/PID/REV without ever printing the path. */
    wchar_t parent[512] = {};
    ptype = 0;
    psize = sizeof(parent);
    if (get_iface_prop(path, &kPropDeviceParent, &ptype, &parent, &psize) == 0 &&
        ptype == DEVPROP_TYPE_STRING && parent[0]) {
        parent[511] = L'\0';
        parse_hex4_after(parent, L"vid_", &out->parent_vid);
        if (!out->parent_vid) parse_hex4_after(parent, L"vid&", &out->parent_vid);
        parse_hex4_after(parent, L"pid_", &out->parent_pid);
        if (!out->parent_pid) parse_hex4_after(parent, L"pid&", &out->parent_pid);
        parse_hex4_after(parent, L"rev_", &out->parent_rev);
        if (!out->container_hash) out->container_hash = fnv1a_wide(parent);

        DEVINST parent_inst = 0;
        if (!out->parent_rev &&
            CM_Locate_DevNodeW(&parent_inst, parent, CM_LOCATE_DEVNODE_NORMAL) == CR_SUCCESS) {
            wchar_t hwids[1024] = {};
            DEVPROPTYPE htype = 0;
            ULONG hsize = sizeof(hwids);
            if (CM_Get_DevNode_PropertyW(parent_inst, &kPropHardwareIds, &htype,
                                         (PBYTE)hwids, &hsize, 0) == CR_SUCCESS) {
                hwids[1023] = L'\0';
                parse_hex4_after(hwids, L"rev_", &out->parent_rev);
            }
        }
    }

    if (!out->parent_vid || !out->parent_pid) {
        if (!out->parent_vid) {
            if (!parse_hex4_after(path, L"vid_", &out->parent_vid)) {
                parse_hex4_after(path, L"vid&", &out->parent_vid);
            }
        }
        if (!out->parent_pid) {
            if (!parse_hex4_after(path, L"pid_", &out->parent_pid)) {
                parse_hex4_after(path, L"pid&", &out->parent_pid);
            }
        }
    }
    if (!out->container_hash) {
        /* Last-resort stable grouping without exposing the raw path. */
        char key[512];
        octans_wide_to_utf8(path, key, sizeof(key));
        for (size_t i = 0; key[i]; ++i) {
            if (key[i] == '#' || key[i] == '&') key[i] = '|';
        }
        out->container_hash = fnv1a_bytes((const unsigned char *)key, strlen(key));
    }
    return 0;
}

static void append_group_key_tag(char *out, size_t out_cap, uint32_t usb_hash) {
    if (!out || out_cap < 10u || usb_hash == 0u) return;
    char tag[10];
    snprintf(tag, sizeof(tag), "@%08x", usb_hash);
    size_t tlen = strlen(tag);
    size_t max_prefix = out_cap - 1u - tlen;
    size_t cur_len = strlen(out);
    if (cur_len > max_prefix) cur_len = max_prefix;
    memcpy(out + cur_len, tag, tlen + 1u);
}

int octans_hid_is_exclusive_usage(uint16_t usage_page, uint16_t usage) {
    if (usage_page == 0x0001) {
        return usage == 0x0001 || usage == 0x0002 || usage == 0x0006 || usage == 0x0007;
    }
    if (usage_page == 0x000D) {
        return usage == 0x0001 || usage == 0x0002 || usage == 0x0004 || usage == 0x0005;
    }
    return 0;
}

void octans_wide_to_utf8(const wchar_t *src, char *dst, size_t dst_cap) {
    if (!dst || dst_cap == 0) return;
    dst[0] = '\0';
    if (!src || !src[0]) return;
    int n = WideCharToMultiByte(CP_UTF8, 0, src, -1, dst, (int)dst_cap, NULL, NULL);
    if (n <= 0) {
        dst[dst_cap - 1] = '\0';
    }
}

static void probe_single_interface(const wchar_t *path, DEVINST dev_inst, octans_hid_info_t *info) {
    memset(info, 0, sizeof(*info));
    wcsncpy(info->path, path, 511);
    info->path[511] = L'\0';
    info->interface_num = parse_mi_index(path);
    info->is_bluetooth = path_is_bluetooth(path);

    if (!parse_hex4_after(path, L"vid_", &info->vid)) {
        if (!parse_hex4_after(path, L"vid&0002", &info->vid)) {
            if (!parse_hex4_after(path, L"vid&0001", &info->vid)) {
                if (!parse_hex4_after(path, L"vid&02", &info->vid)) {
                    parse_hex4_after(path, L"vid&01", &info->vid);
                }
            }
        }
    }
    if (!parse_hex4_after(path, L"pid_", &info->pid)) {
        parse_hex4_after(path, L"pid&", &info->pid);
    }

    build_group_key(path, info->group_key, sizeof(info->group_key));
    if (!info->is_bluetooth) {
        uint32_t usb_hash = resolve_usb_parent_hash(dev_inst, &info->unique_usb_id);
        if (usb_hash != 0u) {
            append_group_key_tag(info->group_key, sizeof(info->group_key), usb_hash);
        }
    }

    if (octans_hid_paused()) return;
    /* Always open with dwDesiredAccess = 0 during enumeration (zero-interference). */
    HANDLE h = CreateFileW(path,
                           0,
                           FILE_SHARE_READ | FILE_SHARE_WRITE,
                           NULL,
                           OPEN_EXISTING,
                           0,
                           NULL);
    if (h == INVALID_HANDLE_VALUE) {
        info->open_error = (int)GetLastError();
        return;
    }

    HIDD_ATTRIBUTES attrs;
    memset(&attrs, 0, sizeof(attrs));
    attrs.Size = sizeof(attrs);
    if (HidD_GetAttributes(h, &attrs)) {
        if (attrs.VendorID != 0) info->vid = attrs.VendorID;
        if (attrs.ProductID != 0) info->pid = attrs.ProductID;
        info->version = attrs.VersionNumber;
    }

    if (octans_hid_paused()) { CloseHandle(h); return; }
    query_hid_string(h, HidD_GetProductString, info->product, 64);
    query_hid_string(h, HidD_GetManufacturerString, info->manufacturer, 64);
    query_hid_string(h, HidD_GetSerialNumberString, info->serial, 64);

    PHIDP_PREPARSED_DATA preparsed = NULL;
    if (HidD_GetPreparsedData(h, &preparsed) && preparsed != NULL) {
        HIDP_CAPS caps;
        memset(&caps, 0, sizeof(caps));
        if (HidP_GetCaps(preparsed, &caps) == HIDP_STATUS_SUCCESS) {
            info->usage_page = caps.UsagePage;
            info->usage = caps.Usage;
            info->input_len = caps.InputReportByteLength;
            info->output_len = caps.OutputReportByteLength;
            info->feature_len = caps.FeatureReportByteLength;
            info->num_input_value_caps = caps.NumberInputValueCaps;
            info->num_output_value_caps = caps.NumberOutputValueCaps;
            info->num_feature_value_caps = caps.NumberFeatureValueCaps;
            info->is_system_exclusive = octans_hid_is_exclusive_usage(caps.UsagePage, caps.Usage);
        }
        HidD_FreePreparsedData(preparsed);
    }

    CloseHandle(h);
}

size_t octans_hid_enumerate(octans_hid_info_t *out, size_t max_count) {
    int complete;
    return octans_hid_enumerate_checked(out, max_count, &complete);
}

size_t octans_hid_enumerate_checked(octans_hid_info_t *out, size_t max_count, int *complete) {
    *complete = 0;
    if (!out || max_count == 0) return 0;
    int failed = 0;

    GUID hid_guid;
    HidD_GetHidGuid(&hid_guid);

    HDEVINFO dev_info = SetupDiGetClassDevsW(
        &hid_guid, NULL, NULL, DIGCF_PRESENT | DIGCF_DEVICEINTERFACE);
    if (dev_info == INVALID_HANDLE_VALUE) {
        return 0;
    }

    size_t count = 0;
    DWORD index = 0;
    SP_DEVICE_INTERFACE_DATA iface_data;
    uint8_t detail_buf[2048];

    while (!octans_hid_paused()) {
        memset(&iface_data, 0, sizeof(iface_data));
        iface_data.cbSize = sizeof(SP_DEVICE_INTERFACE_DATA);
        if (!SetupDiEnumDeviceInterfaces(dev_info, NULL, &hid_guid, index, &iface_data)) {
            *complete = !failed && GetLastError() == ERROR_NO_MORE_ITEMS;
            break;
        }
        if (count == max_count) break;
        ++index;

        DWORD required = 0;
        SetupDiGetDeviceInterfaceDetailW(dev_info, &iface_data, NULL, 0, &required, NULL);
        if (required == 0 || required > sizeof(detail_buf)) {
            failed = 1;
            continue;
        }

        PSP_DEVICE_INTERFACE_DETAIL_DATA_W detail =
            (PSP_DEVICE_INTERFACE_DETAIL_DATA_W)detail_buf;
        detail->cbSize = sizeof(SP_DEVICE_INTERFACE_DETAIL_DATA_W);

        SP_DEVINFO_DATA dev_data;
        memset(&dev_data, 0, sizeof(dev_data));
        dev_data.cbSize = sizeof(SP_DEVINFO_DATA);

        if (!SetupDiGetDeviceInterfaceDetailW(
                dev_info, &iface_data, detail, required, NULL, &dev_data)) {
            failed = 1;
            continue;
        }

        probe_single_interface(detail->DevicePath, dev_data.DevInst, &out[count]);
        out[count].devinst = dev_data.DevInst;
        ++count;
    }

    SetupDiDestroyDeviceInfoList(dev_info);
    return count;
}
