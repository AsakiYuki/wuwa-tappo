/*
 * Windows controller watcher: polls XInput and listens to Raw Input HID for Sony DualSense /
 * DualSense Edge controllers (matching official Wuwa Tappo 1.0.6), printing button changes on
 * stdout using the same line protocol as mac-gamepad-watcher (`GamepadN \t linux_button_code \t 0|1`).
 *
 * XInput is loaded at runtime (xinput1_4 → xinput1_3 → xinput9_1_0) and DualSense HID reports are
 * read via user32 Raw Input, so the binary builds with MinGW or MSVC with only user32 and runs on
 * every supported Windows version.
 * The process exits when stdout is closed or when the parent process given as argv[1] exits,
 * so it never outlives Wuwa Tappo even if the app crashes while no controller is connected.
 */
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <stddef.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

/* Subset of <xinput.h>, declared here so no SDK header is required. */
typedef struct {
    WORD wButtons;
    BYTE bLeftTrigger;
    BYTE bRightTrigger;
    SHORT sThumbLX;
    SHORT sThumbLY;
    SHORT sThumbRX;
    SHORT sThumbRY;
} PadState;

typedef struct {
    DWORD dwPacketNumber;
    PadState Gamepad;
} PadReading;

typedef DWORD(WINAPI* XInputGetStateFn)(DWORD, PadReading*);

#define MAX_PADS 4
#define MAX_DS_PADS 4
#define POLL_MS 8
/* XInputGetState on an empty slot is slow, so empty slots are re-checked only once a second. */
#define RESCAN_MS 1000
#define TRIGGER_THRESHOLD 30

/* Sony DualSense / DualSense Edge USB & Bluetooth HID constants (observed in official build 1.0.6). */
#define SONY_VID 0x054Cu
#define DUALSENSE_PID 0x0CE6u
#define DUALSENSE_EDGE_PID 0x0DF2u
#define DS_TRIGGER_PRESS 39u
#define DS_TRIGGER_RELEASE 25u

#ifndef RIDEV_DEVNOTIFY
#define RIDEV_DEVNOTIFY 0x00002000
#endif
#ifndef WM_INPUT_DEVICE_CHANGE
#define WM_INPUT_DEVICE_CHANGE 0x00FE
#endif
#ifndef GIDC_REMOVAL
#define GIDC_REMOVAL 2
#endif

/* Linux evdev codes understood by gamepadButtonName() in input-keymaps.ts. */
static const struct {
    WORD mask;
    int code;
} BUTTONS[] = {
    { 0x1000, 304 }, /* A / Cross → South */
    { 0x2000, 305 }, /* B / Circle → East */
    { 0x4000, 308 }, /* X / Square → West */
    { 0x8000, 307 }, /* Y / Triangle → North */
    { 0x0100, 310 }, /* LB / L1 → L1 */
    { 0x0200, 311 }, /* RB / R1 → R1 */
    { 0x0020, 314 }, /* Back / Create → Select */
    { 0x0010, 315 }, /* Start / Options → Start */
    { 0x0040, 317 }, /* Left stick → L3 */
    { 0x0080, 318 }, /* Right stick → R3 */
    { 0x0001, 544 }, /* D-pad up */
    { 0x0002, 545 }, /* D-pad down */
    { 0x0004, 546 }, /* D-pad left */
    { 0x0008, 547 }, /* D-pad right */
};
#define BTN_TL2 312
#define BTN_TR2 313

static const WORD DPAD_HAT[8] = {
    0x0001,          /* 0: Up */
    0x0001 | 0x0008, /* 1: Up-Right */
    0x0008,          /* 2: Right */
    0x0002 | 0x0008, /* 3: Down-Right */
    0x0002,          /* 4: Down */
    0x0002 | 0x0004, /* 5: Down-Left */
    0x0004,          /* 6: Left */
    0x0001 | 0x0004, /* 7: Up-Left */
};

typedef struct {
    BOOL connected;
    WORD buttons;
    BOOL leftTrigger;
    BOOL rightTrigger;
    ULONGLONG nextCheck;
} Slot;

typedef struct {
    HANDLE device;
    Slot state;
} DualSenseSlot;

static Slot g_slots[MAX_PADS];
static DualSenseSlot g_ds_slots[MAX_DS_PADS];
static BYTE* g_raw_buf = NULL;
static UINT g_raw_cap = 0;

static void emit(int pad, int code, BOOL down) {
    if (printf("Gamepad%d\t%d\t%d\n", pad + 1, code, down ? 1 : 0) < 0 || fflush(stdout) != 0) ExitProcess(0);
}

static void emit_status(const char* status, int pad) {
    if (printf("STATUS:%s:Gamepad%d\n", status, pad + 1) < 0 || fflush(stdout) != 0) ExitProcess(0);
}

static void update_buttons(int pad, Slot* slot, WORD buttons, BOOL leftTrigger, BOOL rightTrigger) {
    for (size_t i = 0; i < sizeof(BUTTONS) / sizeof(BUTTONS[0]); i++) {
        BOOL was = (slot->buttons & BUTTONS[i].mask) != 0;
        BOOL now = (buttons & BUTTONS[i].mask) != 0;
        if (was != now) emit(pad, BUTTONS[i].code, now);
    }
    if (slot->leftTrigger != leftTrigger) emit(pad, BTN_TL2, leftTrigger);
    if (slot->rightTrigger != rightTrigger) emit(pad, BTN_TR2, rightTrigger);
    slot->buttons = buttons;
    slot->leftTrigger = leftTrigger;
    slot->rightTrigger = rightTrigger;
}

static BOOL is_dualsense_device(HANDLE device) {
    RID_DEVICE_INFO info;
    UINT size = sizeof(info);
    memset(&info, 0, sizeof(info));
    info.cbSize = sizeof(info);
    if (GetRawInputDeviceInfoW(device, RIDI_DEVICEINFO, &info, &size) == (UINT)-1) return FALSE;
    if (info.dwType != RIM_TYPEHID) return FALSE;
    if (info.hid.dwVendorId != SONY_VID) return FALSE;
    return info.hid.dwProductId == DUALSENSE_PID || info.hid.dwProductId == DUALSENSE_EDGE_PID;
}

static int find_or_assign_ds_slot(HANDLE device) {
    int freeSlot = -1;
    for (int i = 0; i < MAX_DS_PADS; i++) {
        if (g_ds_slots[i].device == device) return i;
        if (freeSlot < 0 && g_ds_slots[i].device == NULL) freeSlot = i;
    }
    if (freeSlot >= 0) {
        memset(&g_ds_slots[freeSlot], 0, sizeof(DualSenseSlot));
        g_ds_slots[freeSlot].device = device;
        g_ds_slots[freeSlot].state.connected = TRUE;
        emit_status("CONNECTED", MAX_PADS + freeSlot);
    }
    return freeSlot;
}

static void remove_ds_device(HANDLE device) {
    for (int i = 0; i < MAX_DS_PADS; i++) {
        if (g_ds_slots[i].device != device) continue;
        update_buttons(MAX_PADS + i, &g_ds_slots[i].state, 0, FALSE, FALSE);
        g_ds_slots[i].state.connected = FALSE;
        g_ds_slots[i].device = NULL;
        emit_status("DISCONNECTED", MAX_PADS + i);
        break;
    }
}

static BOOL parse_dualsense_report(const BYTE* report, size_t len, Slot* slot, WORD* outButtons, BOOL* outLT, BOOL* outRT) {
    if (!report || len == 0) return FALSE;
    size_t btnOff = 0;
    size_t trigOff = 0;
    if (report[0] == 0x01) {
        if (len == 64) {
            btnOff = 8;
            trigOff = 5;
        } else if (len == 10 || len == 78) {
            btnOff = 5;
            trigOff = 8;
        } else {
            return FALSE;
        }
    } else if (report[0] == 0x31 && len == 78) {
        btnOff = 9;
        trigOff = 6;
    } else {
        return FALSE;
    }
    if (btnOff + 1 >= len || trigOff + 1 >= len) return FALSE;

    BYTE b0 = report[btnOff];
    BYTE b1 = report[btnOff + 1];
    WORD buttons = 0;
    BYTE hat = (BYTE)(b0 & 0x0F);
    if (hat < 8) buttons |= DPAD_HAT[hat];
    if (b0 & 0x10) buttons |= 0x4000; /* Square → West */
    if (b0 & 0x20) buttons |= 0x1000; /* Cross → South */
    if (b0 & 0x40) buttons |= 0x2000; /* Circle → East */
    if (b0 & 0x80) buttons |= 0x8000; /* Triangle → North */
    if (b1 & 0x01) buttons |= 0x0100; /* L1 */
    if (b1 & 0x02) buttons |= 0x0200; /* R1 */
    if (b1 & 0x10) buttons |= 0x0020; /* Create → Select */
    if (b1 & 0x20) buttons |= 0x0010; /* Options → Start */
    if (b1 & 0x40) buttons |= 0x0040; /* L3 */
    if (b1 & 0x80) buttons |= 0x0080; /* R3 */

    BYTE lt = report[trigOff];
    BYTE rt = report[trigOff + 1];
    *outButtons = buttons;
    *outLT = slot->leftTrigger ? (lt > DS_TRIGGER_RELEASE) : (lt > DS_TRIGGER_PRESS);
    *outRT = slot->rightTrigger ? (rt > DS_TRIGGER_RELEASE) : (rt > DS_TRIGGER_PRESS);
    return TRUE;
}

static void handle_raw_input(HRAWINPUT handle) {
    UINT size = 0;
    if (GetRawInputData(handle, RID_INPUT, NULL, &size, sizeof(RAWINPUTHEADER)) != 0 || size < sizeof(RAWINPUTHEADER))
        return;
    if (size > g_raw_cap) {
        BYTE* next = (BYTE*)realloc(g_raw_buf, size);
        if (!next) return;
        g_raw_buf = next;
        g_raw_cap = size;
    }
    if (GetRawInputData(handle, RID_INPUT, g_raw_buf, &size, sizeof(RAWINPUTHEADER)) != size) return;

    const RAWINPUT* raw = (const RAWINPUT*)g_raw_buf;
    if (raw->header.dwType != RIM_TYPEHID) return;

    int dsIndex = -1;
    for (int i = 0; i < MAX_DS_PADS; i++) {
        if (g_ds_slots[i].device == raw->header.hDevice) {
            dsIndex = i;
            break;
        }
    }
    if (dsIndex < 0) {
        if (!is_dualsense_device(raw->header.hDevice)) return;
        dsIndex = find_or_assign_ds_slot(raw->header.hDevice);
        if (dsIndex < 0) return;
    }

    DWORD reportSize = raw->data.hid.dwSizeHid;
    DWORD count = raw->data.hid.dwCount;
    size_t headerSize = offsetof(RAWINPUT, data.hid.bRawData);
    if (reportSize == 0 || count == 0 || size < headerSize) return;
    size_t avail = size - headerSize;
    for (DWORD i = 0; i < count; i++) {
        size_t offset = (size_t)i * (size_t)reportSize;
        if (offset > avail || (size_t)reportSize > avail - offset) break;
        WORD buttons = 0;
        BOOL lt = FALSE;
        BOOL rt = FALSE;
        if (parse_dualsense_report(raw->data.hid.bRawData + offset, reportSize, &g_ds_slots[dsIndex].state, &buttons, &lt, &rt)) {
            update_buttons(MAX_PADS + dsIndex, &g_ds_slots[dsIndex].state, buttons, lt, rt);
        }
    }
}

static LRESULT CALLBACK raw_wnd_proc(HWND hwnd, UINT msg, WPARAM wParam, LPARAM lParam) {
    if (msg == WM_INPUT) {
        handle_raw_input((HRAWINPUT)lParam);
        return 0;
    }
    if (msg == WM_INPUT_DEVICE_CHANGE && wParam == GIDC_REMOVAL) {
        remove_ds_device((HANDLE)lParam);
        return 0;
    }
    return DefWindowProcA(hwnd, msg, wParam, lParam);
}

static HWND create_dualsense_window(void) {
    HINSTANCE instance = GetModuleHandleA(NULL);
    WNDCLASSEXA wc;
    memset(&wc, 0, sizeof(wc));
    wc.cbSize = sizeof(wc);
    wc.lpfnWndProc = raw_wnd_proc;
    wc.hInstance = instance;
    wc.lpszClassName = "WuwaDualSenseWatcher";
    if (!RegisterClassExA(&wc)) return NULL;

    HWND hwnd = CreateWindowExA(0, wc.lpszClassName, "", 0, 0, 0, 0, 0, HWND_MESSAGE, NULL, instance, NULL);
    if (!hwnd) return NULL;

    RAWINPUTDEVICE rid;
    rid.usUsagePage = 0x0001; /* Generic Desktop Controls */
    rid.usUsage = 0x0005;     /* Game Pad */
    rid.dwFlags = RIDEV_INPUTSINK | RIDEV_DEVNOTIFY;
    rid.hwndTarget = hwnd;
    if (!RegisterRawInputDevices(&rid, 1, sizeof(rid))) {
        DestroyWindow(hwnd);
        return NULL;
    }
    return hwnd;
}

/* Older SDK headers lack it; available on Windows 8+ (and 7 with KB2533623). */
#ifndef LOAD_LIBRARY_SEARCH_SYSTEM32
#define LOAD_LIBRARY_SEARCH_SYSTEM32 0x00000800
#endif

/*
 * XInput comes from System32 only. A plain LoadLibrary searches the watcher's own folder first, so
 * a DLL dropped next to it (a per-user install is writable) would be loaded instead.
 */
static XInputGetStateFn load_xinput(void) {
    const char* libraries[] = { "xinput1_4.dll", "xinput1_3.dll", "xinput9_1_0.dll" };
    for (size_t i = 0; i < sizeof(libraries) / sizeof(libraries[0]); i++) {
        HMODULE module = LoadLibraryExA(libraries[i], NULL, LOAD_LIBRARY_SEARCH_SYSTEM32);
        if (!module) continue;
        XInputGetStateFn getState = (XInputGetStateFn)(void*)GetProcAddress(module, "XInputGetState");
        if (getState) return getState;
        FreeLibrary(module);
    }
    return NULL;
}

int main(int argc, char** argv) {
    XInputGetStateFn getState = load_xinput();
    HWND rawWindow = create_dualsense_window();
    if (!getState && !rawWindow) {
        fprintf(stderr, "Neither XInput nor Raw Input is available\n");
        return 1;
    }
    HANDLE parent = argc > 1 ? OpenProcess(SYNCHRONIZE, FALSE, (DWORD)strtoul(argv[1], NULL, 10)) : NULL;

    printf("STATUS:READY\n");
    fflush(stdout);

    for (;;) {
        if (rawWindow) {
            MSG msg;
            while (PeekMessageA(&msg, rawWindow, 0, 0, PM_REMOVE)) DispatchMessageA(&msg);
        }
        if (getState) {
            ULONGLONG now = GetTickCount64();
            for (int pad = 0; pad < MAX_PADS; pad++) {
                Slot* slot = &g_slots[pad];
                if (!slot->connected && now < slot->nextCheck) continue;

                PadReading reading;
                memset(&reading, 0, sizeof(reading));
                if (getState((DWORD)pad, &reading) != ERROR_SUCCESS) {
                    if (slot->connected) {
                        /* Release everything that was held when the controller went away. */
                        update_buttons(pad, slot, 0, FALSE, FALSE);
                        slot->connected = FALSE;
                        emit_status("DISCONNECTED", pad);
                    }
                    slot->nextCheck = now + RESCAN_MS;
                    continue;
                }
                if (!slot->connected) {
                    slot->connected = TRUE;
                    emit_status("CONNECTED", pad);
                }
                update_buttons(pad, slot, reading.Gamepad.wButtons, reading.Gamepad.bLeftTrigger > TRIGGER_THRESHOLD,
                               reading.Gamepad.bRightTrigger > TRIGGER_THRESHOLD);
            }
        }
        if (parent && WaitForSingleObject(parent, 0) == WAIT_OBJECT_0) break;
        Sleep(POLL_MS);
    }

    free(g_raw_buf);
    if (rawWindow) DestroyWindow(rawWindow);
    if (parent) CloseHandle(parent);
    return 0;
}
