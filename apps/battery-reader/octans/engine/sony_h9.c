/* First-generation INZONE H9/H7 USB receiver. Protocol reference:
 * https://github.com/janit88/InZoneH9Tray (inzone_tray.py).
 * The H9 II uses a different interface. Never send these frames to other ports. */
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <setupapi.h>
#include <devguid.h>
#include <string.h>
#include <wchar.h>
#include "sony_h9.h"
#include "../core/hid_dev.h"

/* Sony vendor events carry an 8-bit sum from the vendor ID through the payload.
 * Search across unrelated messages, including a partial frame at either end. */
static const uint8_t *find_event(const uint8_t *p, size_t n, uint8_t type,
                                 uint8_t id, uint8_t length, uint8_t transaction) {
    for (; n >= length; ++p, --n) {
        if (p[0] == 4 && p[1] == 0xff && p[2] == length - 3 && p[3] == 0 &&
            p[4] == 0x96 && p[5] == 0xc3 && p[6] == type && p[7] == id &&
            ((p[8] == 0x10 && p[10] == 0 && (p[9] == 1 || p[9] == transaction)) ||
             (id == 4 && p[8] == 0xa0)) &&
            (id == 2 || p[11] <= 1) &&
            (id != 4 || p[12] <= 100) &&
            octans_crc_sum_range(p, 4, length - 2) == p[length - 1]) return p;
    }
    return NULL;
}

int octans_h9_connected(const uint8_t *data, size_t len) {
    const uint8_t *p = data ? find_event(data, len, 0x12, 1, 13, 1) : NULL;
    return p ? p[11] : -1;
}

static int parse_battery(const uint8_t *data, size_t len, uint8_t transaction,
                         octans_proto_reading_t *out) {
    if (!data || !out) return 0;
    const uint8_t *p = find_event(data, len, 0x14, 4, 14, transaction);
    if (!p) return 0;
    octans_reading_init(out);
    out->vid = 0x054c;
    out->pid = 0x0e53;
    out->kind = OCTANS_DEV_HEADSET;
    out->conn = OCTANS_CONN_DONGLE_24G;
    out->battery_percent = (int8_t)p[12];
    out->is_estimated = 1;
    out->power_state = p[11] == 1 ? OCTANS_PWR_CHARGING : OCTANS_PWR_DISCHARGING;
    out->valid = 1;
    out->drop_when_missing = 1;
    strcpy(out->stable_id, "sony:054c:0e53");
    strcpy(out->source_tag, "sony_h9");
    wcscpy(out->brand, L"Sony");
    wcscpy(out->name, L"Sony INZONE H9 / H7");
    return 1;
}

int octans_h9_parse(const uint8_t *data, size_t len, octans_proto_reading_t *out) {
    return parse_battery(data, len, 2, out);
}

static int exchange(HANDLE port, uint8_t command, uint8_t id, uint8_t transaction,
                    octans_proto_reading_t *out) {
    uint8_t request[] = {1, 0, 0xfc, 8, 0x96, 0xc3, command, id, 1, transaction, 0, 0};
    request[11] = octans_crc_sum_range(request, 4, 10);
    DWORD sent;
    if (octans_hid_paused() || !WriteFile(port, request, sizeof(request), &sent, NULL) || sent != sizeof(request)) return -1;
    uint8_t buf[128];
    size_t used = 0;
    ULONGLONG deadline = GetTickCount64() + 600;
    do {
        if (used == sizeof(buf)) {
            /* Keep a possible partial reply (longest frame is 18 bytes). */
            memmove(buf, buf + used - 17, 17);
            used = 17;
        }
        DWORD got;
        if (!ReadFile(port, buf + used, (DWORD)(sizeof(buf) - used), &got, NULL)) return -1;
        used += got;
        if (id == 1) {
            int connected = octans_h9_connected(buf, used);
            if (connected >= 0) return connected;
        } else if (id == 4) {
            if (parse_battery(buf, used, transaction, out)) return 1;
        } else if (find_event(buf, used, 0x14, 2, 18, 1)) {
            return 1;
        }
    } while (GetTickCount64() < deadline);
    return -1;
}

static int query_port_baud(HANDLE port, DWORD baud, octans_proto_reading_t *out, int *out_responded) {
    DCB dcb = {0};
    dcb.DCBlength = sizeof(dcb);
    dcb.BaudRate = baud;
    dcb.ByteSize = 8;
    dcb.fBinary = TRUE;
    dcb.fDtrControl = DTR_CONTROL_ENABLE;
    dcb.fRtsControl = RTS_CONTROL_ENABLE;
    dcb.XonChar = 0x11;
    dcb.XoffChar = 0x13;
    COMMTIMEOUTS timeouts = {5, 0, 50, 0, 250};
    int ok = 0;
    *out_responded = 0;
    /* The receiver answers immediately even with the headset powered off.
       In that case skip the radio query and release the port without a timeout.
       Sequence follows the reference tray implementation: (0x21,1) link check, then
       (0x41,2) status init, then (0x41,4) battery. The status init must precede the
       battery query; receivers that skip it may never reply to (0x41,4) (Issue #127). */
    if (SetCommState(port, &dcb) && SetCommTimeouts(port, &timeouts) &&
        PurgeComm(port, PURGE_RXCLEAR | PURGE_TXCLEAR)) {
        Sleep(250);
        int link = exchange(port, 0x21, 1, 1, out);
        if (link >= 0) *out_responded = 1;
        if (link == 1) {
            (void)exchange(port, 0x41, 2, 1, out);
            /* INZONE Hub increments the transaction per event ID on retry.
             * A delayed first reply or a BATTERY_INFO active notification
             * can also complete this read after the port was purged. */
            ok = (exchange(port, 0x41, 4, 1, out) == 1);
            if (!ok) ok = (exchange(port, 0x41, 4, 2, out) == 1);
        }
    }
    return ok;
}

static int query_port(const wchar_t *path, octans_proto_reading_t *out) {
    HANDLE port = CreateFileW(path, GENERIC_READ | GENERIC_WRITE, 0, NULL, OPEN_EXISTING, 0, NULL);
    if (port == INVALID_HANDLE_VALUE) return 0; /* INZONE Hub may own the port. */
    /* Official INZONE Hub SerialPortWrapper.Open() configures 460800 baud, but several
     * receiver firmwares only answer at 115200. Try 115200 first (treating a wrong-baud
     * probe as harmless), then 460800 when 115200 got no valid response at all. */
    int responded = 0;
    int ok = query_port_baud(port, CBR_115200, out, &responded);
    if (!ok && !responded) ok = query_port_baud(port, 460800u, out, &responded);
    CloseHandle(port);
    return ok;
}

static int is_ascii_hex_w(wchar_t c) {
    return (c >= L'0' && c <= L'9') ||
           (c >= L'a' && c <= L'f') ||
           (c >= L'A' && c <= L'F');
}

/* Official AudioDeviceEnumerator binds VID_054C&PID_0E53 COM ports without pinning MI_06. */
int octans_h9_matches_port(const wchar_t *instance) {
    static const wchar_t prefix[] = L"USB\\VID_054C&PID_0E53";
    if (!instance || _wcsnicmp(instance, prefix, ARRAYSIZE(prefix) - 1) != 0) return 0;
    const wchar_t *p = instance + (ARRAYSIZE(prefix) - 1);
    if (p[0] == L'\\') return p[1] != L'\0';
    if (_wcsnicmp(p, L"&MI_", 4) == 0 && is_ascii_hex_w(p[4]) && is_ascii_hex_w(p[5]) &&
        p[6] == L'\\') {
        return p[7] != L'\0';
    }
    return 0;
}

int octans_h9_poll(octans_proto_reading_t *out) {
    HDEVINFO set = SetupDiGetClassDevsW(&GUID_DEVCLASS_PORTS, L"USB", NULL, DIGCF_PRESENT);
    if (set == INVALID_HANDLE_VALUE) return 0;
    SP_DEVINFO_DATA dev = {0};
    dev.cbSize = sizeof(dev);
    int ok = 0;
    for (DWORD i = 0; SetupDiEnumDeviceInfo(set, i, &dev); ++i) {
        wchar_t instance[256];
        if (!SetupDiGetDeviceInstanceIdW(set, &dev, instance, 256, NULL) ||
            !octans_h9_matches_port(instance)) continue;
        HKEY key = SetupDiOpenDevRegKey(set, &dev, DICS_FLAG_GLOBAL, 0, DIREG_DEV, KEY_QUERY_VALUE);
        if (key == INVALID_HANDLE_VALUE) continue;
        wchar_t path[32] = L"\\\\.\\";
        wchar_t *name = path + 4;
        DWORD bytes = sizeof(path) - 4 * sizeof(wchar_t);
        LONG rc = RegGetValueW(key, NULL, L"PortName", RRF_RT_REG_SZ, NULL, name, &bytes);
        RegCloseKey(key);
        if (rc != ERROR_SUCCESS || _wcsnicmp(name, L"COM", 3) || !name[3] ||
            wcsspn(name + 3, L"0123456789") != wcslen(name + 3)) continue;
        if (query_port(path, out)) { ok = 1; break; }
    }
    SetupDiDestroyDeviceInfoList(set);
    return ok;
}
