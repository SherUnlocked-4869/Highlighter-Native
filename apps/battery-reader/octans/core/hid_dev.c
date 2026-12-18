#ifndef WIN32_LEAN_AND_MEAN
#define WIN32_LEAN_AND_MEAN
#endif
#include <windows.h>
#include <hidsdi.h>
#include <hidpi.h>

#include "hid_dev.h"

#include <string.h>

#ifdef OCTANS_DIAG_OBSERVER
#include "hid_enum.h"

static _Thread_local const octans_hid_info_t *observed;
static _Thread_local size_t observed_count;
static _Thread_local octans_hid_read_observer_fn observe_read;

void octans_hid_observe_reads(const octans_hid_info_t *ifaces, size_t count,
                              octans_hid_read_observer_fn emit) {
    observed = ifaces;
    observed_count = count;
    observe_read = emit;
}

void octans_hid_observe_bind(octans_hid_dev_t *dev, const wchar_t *path) {
    dev->observed_iface = 0;
    for (size_t i = 0; i < observed_count; ++i) {
        if (_wcsicmp(observed[i].path, path) == 0) {
            dev->observed_iface = (uint16_t)(i + 1);
            break;
        }
    }
}

static int read_result(const octans_hid_dev_t *dev, const char *method, int rid,
                       const uint8_t *buf, int n) {
    if (observe_read && dev && dev->observed_iface && dev->observed_iface <= observed_count) {
        DWORD error = GetLastError();
        observe_read(&observed[dev->observed_iface - 1], method, rid, buf, n, n < 0 ? dev->last_error : 0);
        SetLastError(error);
    }
    return n;
}
#else
#define read_result(dev, method, rid, buf, n) (n)
#endif

/* Installed before worker creation, removed only after it joins. */
static HANDLE stop_event;

void octans_hid_set_stop_event(void *event) { stop_event = event; }

int octans_hid_paused(void) {
    return stop_event && WaitForSingleObject(stop_event, 0) == WAIT_OBJECT_0;
}

uint32_t octans_hid_wait(void *completion, uint32_t timeout) {
    if (!completion) {
        if (stop_event) return WaitForSingleObject(stop_event, timeout);
        Sleep(timeout);
        return WAIT_TIMEOUT;
    }
    if (!stop_event) return WaitForSingleObject(completion, timeout);
    HANDLE events[] = {completion, stop_event};
    return WaitForMultipleObjects(2, events, FALSE, timeout);
}

int octans_hid_open(const wchar_t *path, int want_write, int want_read, octans_hid_dev_t *out) {
    if (!path || !out) return -1;
    memset(out, 0, sizeof(*out));
    out->h_write = INVALID_HANDLE_VALUE;
    out->h_out = INVALID_HANDLE_VALUE;
    out->h_read = INVALID_HANDLE_VALUE;
#ifdef OCTANS_DIAG_OBSERVER
    if (observe_read) octans_hid_observe_bind(out, path);
#endif

    if (octans_hid_paused()) return -1;
    DWORD access = want_write ? (GENERIC_READ | GENERIC_WRITE) : 0;
    HANDLE hw = CreateFileW(path,
                            access,
                            FILE_SHARE_READ | FILE_SHARE_WRITE,
                            NULL,
                            OPEN_EXISTING,
                            0,
                            NULL);
    if (hw != INVALID_HANDLE_VALUE) {
        out->can_write = want_write ? 1 : 0;
    } else if (want_write && !octans_hid_paused()) {
        /* Fallback to zero-access handle for Feature/caps reads on restricted nodes. */
        hw = CreateFileW(path,
                         0,
                         FILE_SHARE_READ | FILE_SHARE_WRITE,
                         NULL,
                         OPEN_EXISTING,
                         0,
                         NULL);
        out->can_write = 0;
    }

    if (hw == INVALID_HANDLE_VALUE) {
        out->last_error = (int)GetLastError();
        return read_result(out, "open", -1, NULL, -1);
    }
    out->h_write = hw;

    PHIDP_PREPARSED_DATA preparsed = NULL;
    if (HidD_GetPreparsedData(hw, &preparsed) && preparsed != NULL) {
        HIDP_CAPS caps;
        memset(&caps, 0, sizeof(caps));
        if (HidP_GetCaps(preparsed, &caps) == HIDP_STATUS_SUCCESS) {
            out->input_len = caps.InputReportByteLength;
            out->output_len = caps.OutputReportByteLength;
            out->feature_len = caps.FeatureReportByteLength;
        }
        out->preparsed = preparsed;
    }

    if (out->can_write && out->output_len > 0 && !octans_hid_paused()) {
        HANDLE ho = CreateFileW(path,
                                GENERIC_WRITE,
                                FILE_SHARE_READ | FILE_SHARE_WRITE,
                                NULL,
                                OPEN_EXISTING,
                                FILE_FLAG_OVERLAPPED,
                                NULL);
        if (ho != INVALID_HANDLE_VALUE) {
            HANDLE oev = CreateEventW(NULL, TRUE, FALSE, NULL);
            if (oev != NULL) {
                out->h_out = ho;
                out->h_out_event = oev;
            } else {
                CloseHandle(ho);
            }
        }
    }

    if (want_read && out->input_len > 0 && !octans_hid_paused()) {
        HANDLE hr = CreateFileW(path,
                                GENERIC_READ,
                                FILE_SHARE_READ | FILE_SHARE_WRITE,
                                NULL,
                                OPEN_EXISTING,
                                FILE_FLAG_OVERLAPPED,
                                NULL);
        if (hr != INVALID_HANDLE_VALUE) {
            HANDLE ev = CreateEventW(NULL, TRUE, FALSE, NULL);
            if (ev != NULL) {
                out->h_read = hr;
                out->h_event = ev;
                out->can_read = 1;
            } else {
                CloseHandle(hr);
            }
        }
    }

    return 0;
}

void octans_hid_close(octans_hid_dev_t *dev) {
    if (!dev) return;

    if (dev->h_read != NULL && dev->h_read != INVALID_HANDLE_VALUE) {
        CancelIoEx(dev->h_read, NULL);
        CloseHandle(dev->h_read);
        dev->h_read = INVALID_HANDLE_VALUE;
    }
    if (dev->h_event != NULL) {
        CloseHandle(dev->h_event);
        dev->h_event = NULL;
    }
    if (dev->h_out != NULL && dev->h_out != INVALID_HANDLE_VALUE) {
        CancelIoEx(dev->h_out, NULL);
        CloseHandle(dev->h_out);
        dev->h_out = INVALID_HANDLE_VALUE;
    }
    if (dev->h_out_event != NULL) {
        CloseHandle(dev->h_out_event);
        dev->h_out_event = NULL;
    }
    if (dev->preparsed != NULL) {
        HidD_FreePreparsedData((PHIDP_PREPARSED_DATA)dev->preparsed);
        dev->preparsed = NULL;
    }
    if (dev->h_write != NULL && dev->h_write != INVALID_HANDLE_VALUE) {
        CloseHandle(dev->h_write);
        dev->h_write = INVALID_HANDLE_VALUE;
    }
    dev->can_write = 0;
    dev->can_read = 0;
}

int octans_hid_get_feature(octans_hid_dev_t *dev, uint8_t report_id, uint8_t *buf, size_t len) {
    if (!dev || dev->h_write == INVALID_HANDLE_VALUE || !buf || len == 0) return -1;
    memset(buf, 0, len);
    buf[0] = report_id;
    if (octans_hid_paused() || !HidD_GetFeature(dev->h_write, buf, (ULONG)len)) {
        dev->last_error = (int)GetLastError();
        return read_result(dev, "GetFeature", report_id, buf, -1);
    }
    return read_result(dev, "GetFeature", report_id, buf, (int)len);
}

int octans_hid_get_input_report(octans_hid_dev_t *dev, uint8_t report_id, uint8_t *buf, size_t len) {
    if (!dev || dev->h_write == INVALID_HANDLE_VALUE || !buf || len == 0) return -1;
    memset(buf, 0, len);
    buf[0] = report_id;
    if (octans_hid_paused() || !HidD_GetInputReport(dev->h_write, buf, (ULONG)len)) {
        dev->last_error = (int)GetLastError();
        return read_result(dev, "GetInputReport", report_id, buf, -1);
    }
    return read_result(dev, "GetInputReport", report_id, buf, (int)len);
}

int octans_hid_set_feature(octans_hid_dev_t *dev, const uint8_t *buf, size_t len) {
    /* Windows permits HidD_SetFeature IOCTL on dwDesiredAccess=0 handles (needed for Razer mice). */
    if (!dev || dev->h_write == INVALID_HANDLE_VALUE || !buf || len == 0) {
        return -1;
    }
    uint8_t tmp[1024];
    if (len > sizeof(tmp)) return -1;
    memcpy(tmp, buf, len);
    if (octans_hid_paused() || !HidD_SetFeature(dev->h_write, tmp, (ULONG)len)) {
        dev->last_error = (int)GetLastError();
        return -1;
    }
    return 0;
}

static int hid_write_overlapped(octans_hid_dev_t *dev, const uint8_t *buf, size_t len, uint32_t timeout_ms) {
    if (!dev || dev->h_out == INVALID_HANDLE_VALUE || !dev->h_out_event || !buf || len == 0) {
        return -1;
    }
    if (octans_hid_paused()) return -1;
    ResetEvent(dev->h_out_event);
    OVERLAPPED ov;
    memset(&ov, 0, sizeof(ov));
    ov.hEvent = dev->h_out_event;

    DWORD written = 0;
    if (WriteFile(dev->h_out, buf, (DWORD)len, &written, &ov)) {
        return 0;
    }
    DWORD err = GetLastError();
    if (err != ERROR_IO_PENDING) {
        dev->last_error = (int)err;
        return -1;
    }
    DWORD rc = octans_hid_wait(dev->h_out_event, timeout_ms > 0 ? timeout_ms : 250u);
    if (rc == WAIT_OBJECT_0) {
        if (GetOverlappedResult(dev->h_out, &ov, &written, FALSE)) {
            return 0;
        }
        dev->last_error = (int)GetLastError();
        return -1;
    }
    CancelIoEx(dev->h_out, &ov);
    if (GetOverlappedResult(dev->h_out, &ov, &written, TRUE) && written == len) {
        return 0;
    }
    dev->last_error = ERROR_TIMEOUT;
    return -1;
}

static int hid_write_output_impl(octans_hid_dev_t *dev, const uint8_t *buf, size_t len, int intr_first) {
    if (!dev || !dev->can_write || dev->h_write == INVALID_HANDLE_VALUE || !buf || len == 0) {
        return -1;
    }
    uint8_t tmp[1024];
    if (len > sizeof(tmp)) return -1;
    memcpy(tmp, buf, len);

    if (intr_first) {
        if (hid_write_overlapped(dev, tmp, len, 250u) == 0) return 0;
        if (!octans_hid_paused() && HidD_SetOutputReport(dev->h_write, tmp, (ULONG)len)) return 0;
    } else {
        if (!octans_hid_paused() && HidD_SetOutputReport(dev->h_write, tmp, (ULONG)len)) return 0;
        if (hid_write_overlapped(dev, tmp, len, 250u) == 0) return 0;
    }
    dev->last_error = (int)GetLastError();
    return -1;
}

int octans_hid_write_output(octans_hid_dev_t *dev, const uint8_t *buf, size_t len) {
    return hid_write_output_impl(dev, buf, len, 0);
}

int octans_hid_write_output_intr(octans_hid_dev_t *dev, const uint8_t *buf, size_t len) {
    return hid_write_output_impl(dev, buf, len, 1);
}

int octans_hid_write_output_intr_timed(octans_hid_dev_t *dev, const uint8_t *buf, size_t len,
                                     uint32_t timeout_ms) {
    if (!dev || !buf || len == 0 || !dev->can_write) return -1;
    return hid_write_overlapped(dev, buf, len, timeout_ms);
}

int octans_hid_write_output_intr_only(octans_hid_dev_t *dev, const uint8_t *buf, size_t len) {
    return octans_hid_write_output_intr_timed(dev, buf, len, 250u);
}

static int hid_read_input_impl(octans_hid_dev_t *dev, uint8_t *buf, size_t cap, uint32_t timeout_ms) {
    if (!dev || !dev->can_read || dev->h_read == INVALID_HANDLE_VALUE || !dev->h_event || !buf || cap == 0) {
        return -1;
    }

    size_t read_len = dev->input_len > 0 ? dev->input_len : cap;
    if (read_len > cap) read_len = cap;

    if (octans_hid_paused()) return -1;
    ResetEvent(dev->h_event);
    OVERLAPPED ov;
    memset(&ov, 0, sizeof(ov));
    ov.hEvent = dev->h_event;

    DWORD bytes_read = 0;
    if (ReadFile(dev->h_read, buf, (DWORD)read_len, &bytes_read, &ov)) {
        return (int)bytes_read;
    }

    DWORD err = GetLastError();
    if (err != ERROR_IO_PENDING) {
        dev->last_error = (int)err;
        return -1;
    }

    DWORD wait_rc = octans_hid_wait(dev->h_event, timeout_ms > 0 ? timeout_ms : 1);
    if (wait_rc == WAIT_OBJECT_0) {
        if (GetOverlappedResult(dev->h_read, &ov, &bytes_read, FALSE)) {
            return (int)bytes_read;
        }
        dev->last_error = (int)GetLastError();
        return -1;
    }

    /* The driver may still be using the stack OVERLAPPED and caller's buffer. */
    CancelIoEx(dev->h_read, &ov);
    if (GetOverlappedResult(dev->h_read, &ov, &bytes_read, TRUE) && bytes_read > 0) {
        return (int)bytes_read;
    }
    return 0;
}

int octans_hid_read_input(octans_hid_dev_t *dev, uint8_t *buf, size_t cap, uint32_t timeout_ms) {
    int n = hid_read_input_impl(dev, buf, cap, timeout_ms);
    return read_result(dev, "ReadFile", -1, buf, n);
}

void octans_hid_drain(octans_hid_dev_t *dev, int max_packets) {
    if (!dev || !dev->can_read || dev->input_len == 0) return;
    if (max_packets <= 0 || max_packets > 64) max_packets = 64;

    uint8_t discard[1024];
    for (int i = 0; i < max_packets; ++i) {
        int n = octans_hid_read_input(dev, discard, sizeof(discard), 8);
        if (n <= 0) break;
    }
}
