// Native macOS helpers for paste/clipboard, permissions and app tracking.
// Compiled only for macOS (build.rs) and called from src/paste.rs,
// src/app_modes.rs and src/setup.rs through plain C functions.

#import <AppKit/AppKit.h>
#import <ApplicationServices/ApplicationServices.h>
#import <AVFoundation/AVFoundation.h>
#import <Carbon/Carbon.h>
#import <CoreAudio/CoreAudio.h>
#import <CoreGraphics/CoreGraphics.h>
#import <dispatch/dispatch.h>
#include <dlfcn.h>
#include <stdatomic.h>
#include <stdlib.h>
#include <string.h>

// CoreGraphics has no constant for the system-defined event type; AppKit names
// it NSEventTypeSystemDefined (14). Fn/media keys arrive as that event type,
// which is why the Fn tap masks it and treats it as a chord (#574).
#ifndef kCGEventSystemDefined
#define kCGEventSystemDefined ((CGEventType)14)
#endif

static char *vd_copy_utf8(NSString *text) {
    if (text == nil) {
        return NULL;
    }
    const char *utf8 = [text UTF8String];
    if (utf8 == NULL) {
        return NULL;
    }
    return strdup(utf8);
}

void vd_free(void *ptr) {
    free(ptr);
}

// ---- Clipboard -----------------------------------------------------------

long vd_pasteboard_change_count(void) {
    return (long)[[NSPasteboard generalPasteboard] changeCount];
}

char *vd_pasteboard_read_text(void) {
    NSPasteboard *pasteboard = [NSPasteboard generalPasteboard];
    return vd_copy_utf8([pasteboard stringForType:NSPasteboardTypeString]);
}

bool vd_pasteboard_write_text(const char *text) {
    NSPasteboard *pasteboard = [NSPasteboard generalPasteboard];
    [pasteboard clearContents];
    if (text == NULL || text[0] == '\0') {
        return true;
    }
    NSString *value = [NSString stringWithUTF8String:text];
    if (value == nil) {
        return false;
    }
    return [pasteboard setString:value forType:NSPasteboardTypeString];
}

// Snapshot every pasteboard item and representation (plain text, RTF, images)
// so a temporary dictation paste can restore the user's clipboard exactly.
static NSMutableArray *vd_copy_pasteboard_items(NSArray *items) {
    NSMutableArray *copies = [NSMutableArray arrayWithCapacity:items.count];
    for (NSPasteboardItem *item in items) {
        NSPasteboardItem *copy = [[NSPasteboardItem alloc] init];
        for (NSPasteboardType type in item.types) {
            NSData *data = [item dataForType:type];
            if (data != nil) {
                [copy setData:data forType:type];
            }
        }
        [copies addObject:copy];
    }
    return copies;
}

void *vd_pasteboard_snapshot_save(void) {
    NSPasteboard *pasteboard = [NSPasteboard generalPasteboard];
    NSArray *items = pasteboard.pasteboardItems;
    if (items == nil) {
        items = @[];
    }
    NSMutableArray *copies = vd_copy_pasteboard_items(items);
    return (void *)CFBridgingRetain(copies);
}

void vd_pasteboard_snapshot_free(void *snapshot) {
    if (snapshot != NULL) {
        CFRelease((CFTypeRef)snapshot);
    }
}

// Temporary paste text is marked transient so clipboard managers skip it.
bool vd_pasteboard_write_text_transient(const char *text) {
    NSPasteboard *pasteboard = [NSPasteboard generalPasteboard];
    [pasteboard clearContents];
    if (text == NULL || text[0] == '\0') {
        return true;
    }
    NSString *value = [NSString stringWithUTF8String:text];
    if (value == nil) {
        return false;
    }
    NSPasteboardItem *item = [[NSPasteboardItem alloc] init];
    if (![item setString:value forType:NSPasteboardTypeString]) {
        return false;
    }
    [item setData:[NSData data] forType:@"org.nspasteboard.TransientType"];
    return [pasteboard writeObjects:@[item]];
}

bool vd_pasteboard_restore_snapshot_if_matches(const char *expected, void *snapshot) {
    if (expected == NULL || snapshot == NULL) {
        return false;
    }
    NSPasteboard *pasteboard = [NSPasteboard generalPasteboard];
    NSString *want = [NSString stringWithUTF8String:expected];
    if (want == nil) {
        return false;
    }
    NSString *current = [pasteboard stringForType:NSPasteboardTypeString];
    if (current == nil || ![current isEqualToString:want]) {
        return false;
    }
    [pasteboard clearContents];
    NSArray *items = (__bridge NSArray *)snapshot;
    if (items.count == 0) {
        return true;
    }
    return [pasteboard writeObjects:vd_copy_pasteboard_items(items)];
}

bool vd_pasteboard_clear(void) {
    [[NSPasteboard generalPasteboard] clearContents];
    return true;
}

// Check and restore in one native call so no Rust-side gap separates the
// comparison from the write (#524).
bool vd_pasteboard_restore_if_matches(const char *expected, const char *previous) {
    if (expected == NULL) {
        return false;
    }
    NSPasteboard *pasteboard = [NSPasteboard generalPasteboard];
    NSString *want = [NSString stringWithUTF8String:expected];
    if (want == nil) {
        return false;
    }
    NSString *current = [pasteboard stringForType:NSPasteboardTypeString];
    if (current == nil || ![current isEqualToString:want]) {
        return false;
    }
    [pasteboard clearContents];
    if (previous == NULL || previous[0] == '\0') {
        return true;
    }
    NSString *restored = [NSString stringWithUTF8String:previous];
    if (restored == nil) {
        return false;
    }
    return [pasteboard setString:restored forType:NSPasteboardTypeString];
}

// ---- Keyboard events -----------------------------------------------------

static CGEventSourceRef vd_event_source(void) {
    return CGEventSourceCreate(kCGEventSourceStateHIDSystemState);
}

void vd_send_key(uint16_t keycode, uint32_t flags) {
    CGEventSourceRef source = vd_event_source();
    CGEventRef down = CGEventCreateKeyboardEvent(source, (CGKeyCode)keycode, true);
    if (down != NULL) {
        CGEventSetFlags(down, (CGEventFlags)flags);
        CGEventPost(kCGHIDEventTap, down);
        CFRelease(down);
    }
    usleep(12000);
    CGEventRef up = CGEventCreateKeyboardEvent(source, (CGKeyCode)keycode, false);
    if (up != NULL) {
        CGEventSetFlags(up, (CGEventFlags)flags);
        CGEventPost(kCGHIDEventTap, up);
        CFRelease(up);
    }
    if (source != NULL) {
        CFRelease(source);
    }
}

// ---- Fn dictation key (#574) ---------------------------------------------
// Fn only sends flagsChanged events (no keyDown/keyUp), so it cannot be
// registered through Carbon hotkeys or Tauri's global-shortcut plugin. A
// listen-only event tap observes kVK_Function and reports press/release.

// Callback event codes shared with macos.rs / hotkey_manager.rs.
#define VD_FN_EVENT_UP 0
#define VD_FN_EVENT_DOWN 1
#define VD_FN_EVENT_CHORD 2

typedef void (*vd_fn_callback_t)(int event);

static CFMachPortRef vd_fn_tap = NULL;
static CFRunLoopSourceRef vd_fn_source = NULL;
static vd_fn_callback_t vd_fn_callback = NULL;
static bool vd_fn_down = false;
static const CGKeyCode VD_KEY_FN = 0x3F; // kVK_Function

static void vd_fn_emit(int event) {
    if (vd_fn_callback != NULL) {
        vd_fn_callback(event);
    }
}

static CGEventRef vd_fn_tap_callback(CGEventTapProxy proxy, CGEventType type,
                                     CGEventRef event, void *context) {
    (void)proxy;
    (void)context;
    if (type == kCGEventTapDisabledByTimeout || type == kCGEventTapDisabledByUserInput) {
        if (vd_fn_tap != NULL) {
            CGEventTapEnable(vd_fn_tap, true);
        }
        if (vd_fn_down) {
            vd_fn_down = false;
            vd_fn_emit(VD_FN_EVENT_UP);
        }
        return event;
    }
    if (type == kCGEventFlagsChanged) {
        CGKeyCode code =
            (CGKeyCode)CGEventGetIntegerValueField(event, kCGKeyboardEventKeycode);
        if (code == VD_KEY_FN) {
            CGEventFlags flags = CGEventGetFlags(event);
            CGEventFlags other_modifiers = kCGEventFlagMaskShift | kCGEventFlagMaskControl |
                                           kCGEventFlagMaskAlternate | kCGEventFlagMaskCommand;
            bool down = (flags & kCGEventFlagMaskSecondaryFn) != 0 &&
                        (flags & other_modifiers) == 0;
            if (down != vd_fn_down) {
                vd_fn_down = down;
                vd_fn_emit(down ? VD_FN_EVENT_DOWN : VD_FN_EVENT_UP);
            }
        }
    } else if ((type == kCGEventKeyDown || type == kCGEventSystemDefined) && vd_fn_down) {
        // Fn+key is a media/function chord, not a dictation press. Cancel the
        // started gesture so toggle mode cannot be left recording.
        vd_fn_down = false;
        vd_fn_emit(VD_FN_EVENT_CHORD);
    }
    return event;
}

static void vd_fn_teardown(void) {
    if (vd_fn_down && vd_fn_callback != NULL) {
        vd_fn_down = false;
        vd_fn_emit(VD_FN_EVENT_UP);
    }
    if (vd_fn_source != NULL) {
        CFRunLoopRemoveSource(CFRunLoopGetMain(), vd_fn_source, kCFRunLoopCommonModes);
        CFRelease(vd_fn_source);
        vd_fn_source = NULL;
    }
    if (vd_fn_tap != NULL) {
        CGEventTapEnable(vd_fn_tap, false);
        CFRelease(vd_fn_tap);
        vd_fn_tap = NULL;
    }
    vd_fn_callback = NULL;
}

bool vd_fn_tap_start(vd_fn_callback_t callback) {
    if (callback == NULL) {
        return false;
    }
    __block bool ok = false;
    void (^start)(void) = ^{
        if (vd_fn_tap != NULL) {
            vd_fn_callback = callback;
            CGEventTapEnable(vd_fn_tap, true);
            ok = true;
            return;
        }
        if (!CGPreflightListenEventAccess()) {
            if (!CGRequestListenEventAccess() || !CGPreflightListenEventAccess()) {
                return;
            }
        }
        vd_fn_callback = callback;
        vd_fn_down = false;
        CFMachPortRef tap = CGEventTapCreate(
            kCGSessionEventTap, kCGHeadInsertEventTap, kCGEventTapOptionListenOnly,
            ((CGEventMask)1 << kCGEventFlagsChanged) | ((CGEventMask)1 << kCGEventKeyDown) |
                ((CGEventMask)1 << kCGEventSystemDefined),
            vd_fn_tap_callback, NULL);
        if (tap == NULL) {
            return;
        }
        CFRunLoopSourceRef source = CFMachPortCreateRunLoopSource(kCFAllocatorDefault, tap, 0);
        if (source == NULL) {
            CFRelease(tap);
            return;
        }
        CFRunLoopAddSource(CFRunLoopGetMain(), source, kCFRunLoopCommonModes);
        CGEventTapEnable(tap, true);
        vd_fn_tap = tap;
        vd_fn_source = source;
        ok = true;
    };
    if ([NSThread isMainThread]) {
        start();
    } else {
        dispatch_sync(dispatch_get_main_queue(), start);
    }
    return ok;
}

void vd_fn_tap_stop(void) {
    void (^stop)(void) = ^{
        vd_fn_teardown();
    };
    if ([NSThread isMainThread]) {
        stop();
    } else {
        dispatch_sync(dispatch_get_main_queue(), stop);
    }
}

// Type UTF-16 code units without changing the clipboard. Apple recommends at
// most 20 units per event; chunk so surrogate pairs are never split.
bool vd_type_unicode(const uint16_t *units, size_t length) {
    if (units == NULL || length == 0) {
        return true;
    }
    CGEventSourceRef source = vd_event_source();
    size_t offset = 0;
    while (offset < length) {
        size_t chunk = length - offset;
        if (chunk > 16) {
            chunk = 16;
        }
        // Do not cut a surrogate pair in half.
        if (offset + chunk < length) {
            uint16_t last = units[offset + chunk - 1];
            if (last >= 0xD800 && last <= 0xDBFF && chunk > 1) {
                chunk -= 1;
            }
        }
        UniChar buffer[16];
        for (size_t i = 0; i < chunk; i++) {
            buffer[i] = (UniChar)units[offset + i];
        }
        CGEventRef down = CGEventCreateKeyboardEvent(source, 0, true);
        if (down != NULL) {
            CGEventSetFlags(down, 0);
            CGEventKeyboardSetUnicodeString(down, chunk, buffer);
            CGEventPost(kCGHIDEventTap, down);
            CFRelease(down);
        }
        CGEventRef up = CGEventCreateKeyboardEvent(source, 0, false);
        if (up != NULL) {
            CGEventSetFlags(up, 0);
            CGEventKeyboardSetUnicodeString(up, chunk, buffer);
            CGEventPost(kCGHIDEventTap, up);
            CFRelease(up);
        }
        offset += chunk;
        usleep(4000);
    }
    if (source != NULL) {
        CFRelease(source);
    }
    return true;
}

// ---- Permissions ---------------------------------------------------------

bool vd_accessibility_trusted(bool prompt) {
    if (!prompt) {
        return AXIsProcessTrusted();
    }
    NSDictionary *options = @{(__bridge NSString *)kAXTrustedCheckOptionPrompt: @YES};
    return AXIsProcessTrustedWithOptions((__bridge CFDictionaryRef)options);
}

bool vd_secure_event_input(void) {
    return IsSecureEventInputEnabled();
}

int vd_microphone_status(void) {
    AVAuthorizationStatus status =
        [AVCaptureDevice authorizationStatusForMediaType:AVMediaTypeAudio];
    switch (status) {
        case AVAuthorizationStatusAuthorized:
            return 3;
        case AVAuthorizationStatusDenied:
            return 2;
        case AVAuthorizationStatusRestricted:
            return 1;
        case AVAuthorizationStatusNotDetermined:
        default:
            return 0;
    }
}

bool vd_request_microphone(void) {
    if (vd_microphone_status() == 3) {
        return true;
    }
    dispatch_semaphore_t semaphore = dispatch_semaphore_create(0);
    atomic_int *box = malloc(sizeof(*box));
    if (box == NULL) {
        return false;
    }
    atomic_init(box, 0);
    [AVCaptureDevice requestAccessForMediaType:AVMediaTypeAudio
                             completionHandler:^(BOOL allowed) {
                                 atomic_store(box, allowed ? 1 : 0);
                                 dispatch_semaphore_signal(semaphore);
                             }];
    long waited = dispatch_semaphore_wait(
        semaphore, dispatch_time(DISPATCH_TIME_NOW, (int64_t)(10 * NSEC_PER_SEC)));
    if (waited != 0) {
        return false;
    }
    bool granted = atomic_load(box) != 0;
    free(box);
    return granted;
}

void vd_open_accessibility_settings(void) {
    NSURL *url = [NSURL URLWithString:@"x-apple.systempreferences:"
                                       @"com.apple.preference.security?Privacy_Accessibility"];
    if (url != nil) {
        [[NSWorkspace sharedWorkspace] openURL:url];
    }
}

void vd_open_microphone_settings(void) {
    NSURL *url = [NSURL URLWithString:@"x-apple.systempreferences:"
                                       @"com.apple.preference.security?Privacy_Microphone"];
    if (url != nil) {
        [[NSWorkspace sharedWorkspace] openURL:url];
    }
}

bool vd_listen_event_access(bool prompt) {
    if (CGPreflightListenEventAccess()) {
        return true;
    }
    if (prompt) {
        return CGRequestListenEventAccess();
    }
    return false;
}

void vd_open_input_monitoring_settings(void) {
    NSURL *url = [NSURL URLWithString:@"x-apple.systempreferences:"
                                       @"com.apple.preference.security?Privacy_ListenEvent"];
    if (url != nil) {
        [[NSWorkspace sharedWorkspace] openURL:url];
    }
}

// ---- Focused text field (Accessibility) ----------------------------------
// Used for insert verification and passive correction learning. Returns NULL
// when Accessibility is not granted or the focused element has no text value.
char *vd_focused_text_for_pid(int pid) {
    if (!AXIsProcessTrusted() || pid <= 0) {
        return NULL;
    }
    // Query the target application itself instead of the system-wide focused
    // element: if focus moves between the PID check and the AX call, a
    // system-wide query could read another app's field. An application-scoped
    // AX tree can only return this process's own focused element.
    AXUIElementRef app = AXUIElementCreateApplication((pid_t)pid);
    if (app == NULL) {
        return NULL;
    }
    CFTypeRef focused = NULL;
    char *result = NULL;
    if (AXUIElementCopyAttributeValue(app, kAXFocusedUIElementAttribute, &focused) ==
            kAXErrorSuccess &&
        focused != NULL) {
        // A secure text field (password prompt) is never read: its subrole
        // says so even where the value would be returned (#678).
        bool secure = false;
        CFTypeRef subrole = NULL;
        if (AXUIElementCopyAttributeValue((AXUIElementRef)focused, kAXSubroleAttribute, &subrole) ==
                kAXErrorSuccess &&
            subrole != NULL) {
            if (CFGetTypeID(subrole) == CFStringGetTypeID() &&
                CFStringCompare((CFStringRef)subrole, kAXSecureTextFieldSubrole, 0) ==
                    kCFCompareEqualTo) {
                secure = true;
            }
            CFRelease(subrole);
        }
        CFTypeRef value = NULL;
        if (!secure &&
            AXUIElementCopyAttributeValue((AXUIElementRef)focused, kAXValueAttribute, &value) ==
                kAXErrorSuccess &&
            value != NULL) {
            if (CFGetTypeID(value) == CFStringGetTypeID()) {
                result = vd_copy_utf8((__bridge NSString *)value);
            }
            CFRelease(value);
        }
        CFRelease(focused);
    }
    CFRelease(app);
    return result;
}

// ---- Foreground application and window -----------------------------------

int vd_frontmost_pid(void) {
    NSRunningApplication *app = [[NSWorkspace sharedWorkspace] frontmostApplication];
    return app == nil ? 0 : (int)app.processIdentifier;
}

char *vd_frontmost_exe_path(void) {
    NSRunningApplication *app = [[NSWorkspace sharedWorkspace] frontmostApplication];
    if (app == nil) {
        return NULL;
    }
    return vd_copy_utf8([[app executableURL] path]);
}

char *vd_frontmost_bundle_id(void) {
    NSRunningApplication *app = [[NSWorkspace sharedWorkspace] frontmostApplication];
    if (app == nil) {
        return NULL;
    }
    return vd_copy_utf8([app bundleIdentifier]);
}

char *vd_frontmost_name(void) {
    NSRunningApplication *app = [[NSWorkspace sharedWorkspace] frontmostApplication];
    if (app == nil) {
        return NULL;
    }
    return vd_copy_utf8([app localizedName]);
}

char *vd_exe_path_for_pid(int pid) {
    if (pid <= 0) {
        return NULL;
    }
    NSRunningApplication *app =
        [NSRunningApplication runningApplicationWithProcessIdentifier:(pid_t)pid];
    if (app == nil) {
        return NULL;
    }
    return vd_copy_utf8([[app executableURL] path]);
}

char *vd_window_title(int pid) {
    if (pid <= 0) {
        return NULL;
    }
    CFArrayRef windows = CGWindowListCopyWindowInfo(
        kCGWindowListOptionOnScreenOnly | kCGWindowListExcludeDesktopElements, kCGNullWindowID);
    if (windows == NULL) {
        return NULL;
    }
    char *result = NULL;
    CFIndex count = CFArrayGetCount(windows);
    for (CFIndex i = 0; i < count; i++) {
        CFDictionaryRef info = (CFDictionaryRef)CFArrayGetValueAtIndex(windows, i);
        if (info == NULL) {
            continue;
        }
        CFNumberRef owner = (CFNumberRef)CFDictionaryGetValue(info, kCGWindowOwnerPID);
        int owner_pid = 0;
        if (owner == NULL || !CFNumberGetValue(owner, kCFNumberIntType, &owner_pid)) {
            continue;
        }
        if (owner_pid != pid) {
            continue;
        }
        CFNumberRef layer_ref = (CFNumberRef)CFDictionaryGetValue(info, kCGWindowLayer);
        int layer = 0;
        if (layer_ref != NULL && CFNumberGetValue(layer_ref, kCFNumberIntType, &layer) &&
            layer != 0) {
            continue;
        }
        CFStringRef name = (CFStringRef)CFDictionaryGetValue(info, kCGWindowName);
        if (name == NULL) {
            continue;
        }
        result = vd_copy_utf8((__bridge NSString *)name);
        if (result != NULL && result[0] != '\0') {
            break;
        }
        free(result);
        result = NULL;
    }
    CFRelease(windows);
    return result;
}

// ---- Sound and output volume --------------------------------------------

void vd_beep(void) {
    NSBeep();
}

static AudioDeviceID vd_default_output_device(void) {
    AudioDeviceID device = kAudioObjectUnknown;
    UInt32 size = sizeof(device);
    AudioObjectPropertyAddress address = {kAudioHardwarePropertyDefaultOutputDevice,
                                          kAudioObjectPropertyScopeGlobal,
                                          kAudioObjectPropertyElementMain};
    if (AudioObjectGetPropertyData(kAudioObjectSystemObject, &address, 0, NULL, &size, &device) !=
        noErr) {
        return kAudioObjectUnknown;
    }
    return device;
}

bool vd_output_get_mute(bool *muted) {
    AudioDeviceID device = vd_default_output_device();
    if (device == kAudioObjectUnknown || muted == NULL) {
        return false;
    }
    UInt32 value = 0;
    UInt32 size = sizeof(value);
    AudioObjectPropertyAddress address = {kAudioDevicePropertyMute,
                                          kAudioDevicePropertyScopeOutput,
                                          kAudioObjectPropertyElementMain};
    if (AudioObjectGetPropertyData(device, &address, 0, NULL, &size, &value) != noErr) {
        return false;
    }
    *muted = value != 0;
    return true;
}

bool vd_output_set_mute(bool muted) {
    AudioDeviceID device = vd_default_output_device();
    if (device == kAudioObjectUnknown) {
        return false;
    }
    UInt32 value = muted ? 1 : 0;
    AudioObjectPropertyAddress address = {kAudioDevicePropertyMute,
                                          kAudioDevicePropertyScopeOutput,
                                          kAudioObjectPropertyElementMain};
    return AudioObjectSetPropertyData(device, &address, 0, NULL, sizeof(value), &value) == noErr;
}

bool vd_output_get_volume(float *volume) {
    AudioDeviceID device = vd_default_output_device();
    if (device == kAudioObjectUnknown || volume == NULL) {
        return false;
    }
    Float32 value = 0.0f;
    UInt32 size = sizeof(value);
    AudioObjectPropertyAddress address = {kAudioDevicePropertyVolumeScalar,
                                          kAudioDevicePropertyScopeOutput,
                                          kAudioObjectPropertyElementMain};
    if (AudioObjectGetPropertyData(device, &address, 0, NULL, &size, &value) != noErr) {
        return false;
    }
    *volume = value;
    return true;
}

bool vd_output_set_volume(float volume) {
    AudioDeviceID device = vd_default_output_device();
    if (device == kAudioObjectUnknown) {
        return false;
    }
    Float32 value = volume < 0.0f ? 0.0f : (volume > 1.0f ? 1.0f : volume);
    AudioObjectPropertyAddress address = {kAudioDevicePropertyVolumeScalar,
                                          kAudioDevicePropertyScopeOutput,
                                          kAudioObjectPropertyElementMain};
    return AudioObjectSetPropertyData(device, &address, 0, NULL, sizeof(value), &value) == noErr;
}

// ---- Media pause through the private MediaRemote framework ---------------
// There is no public API for pausing arbitrary media on macOS; the Now
// Playing service is reachable through MediaRemote via dlsym. Missing or
// changed symbols simply disable the feature instead of failing dictation.

typedef void (*vd_mr_send_fn)(int command, id options);
typedef void (*vd_mr_playing_fn)(dispatch_queue_t queue, void (^handler)(Boolean playing));

static void *vd_media_remote_handle(void) {
    static dispatch_once_t once;
    static void *handle = NULL;
    dispatch_once(&once, ^{
        handle = dlopen(
            "/System/Library/PrivateFrameworks/MediaRemote.framework/MediaRemote", RTLD_LAZY);
    });
    return handle;
}

bool vd_media_remote_available(void) {
    void *handle = vd_media_remote_handle();
    return handle != NULL && dlsym(handle, "MRMediaRemoteSendCommand") != NULL;
}

bool vd_media_remote_send(int command) {
    void *handle = vd_media_remote_handle();
    if (handle == NULL) {
        return false;
    }
    vd_mr_send_fn send_command = (vd_mr_send_fn)dlsym(handle, "MRMediaRemoteSendCommand");
    if (send_command == NULL) {
        return false;
    }
    send_command(command, nil);
    return true;
}

// -1 when the Now Playing state is unknown or unavailable, 0 paused, 1 playing.
int vd_media_remote_playing(void) {
    void *handle = vd_media_remote_handle();
    if (handle == NULL) {
        return -1;
    }
    vd_mr_playing_fn get_playing =
        (vd_mr_playing_fn)dlsym(handle, "MRMediaRemoteGetNowPlayingApplicationIsPlaying");
    if (get_playing == NULL) {
        return -1;
    }
    dispatch_semaphore_t semaphore = dispatch_semaphore_create(0);
    // The callback may outlive the 500 ms wait. Keep the result in a heap
    // box instead of a stack __block variable; on timeout the box is leaked
    // (a few bytes) so a late callback never writes into freed memory.
    atomic_int *box = malloc(sizeof(*box));
    if (box == NULL) {
        return -1;
    }
    atomic_init(box, -1);
    get_playing(dispatch_get_global_queue(QOS_CLASS_DEFAULT, 0), ^(Boolean playing) {
        atomic_store(box, playing ? 1 : 0);
        dispatch_semaphore_signal(semaphore);
    });
    long waited = dispatch_semaphore_wait(
        semaphore, dispatch_time(DISPATCH_TIME_NOW, (int64_t)(500 * NSEC_PER_MSEC)));
    if (waited != 0) {
        return -1;
    }
    int result = atomic_load(box);
    free(box);
    return result;
}
