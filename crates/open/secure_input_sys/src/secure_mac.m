#import <AppKit/AppKit.h>
#import <Carbon/Carbon.h>
#include <stdbool.h>
#include <stdint.h>

// Secure Keyboard Entry keeps other programs from reading what is typed. It is one switch for the whole login, and while it is on their
// global shortcuts stop working, so it is on only while a window that asks for it is the key window of the active app. The window and the
// app say so by notification; the switch is turned as often off as on. macOS drops it by itself when the process ends.
static NSHashTable<NSWindow *> *asking;
static __weak NSWindow *keyed;
static bool active, on, installed;
static OSStatus (*turn_on)(void);
static OSStatus (*turn_off)(void);
#ifdef PXUI_SECURE_TEST_UTIL
static int turned_on, turned_off, refusals;
static OSStatus count_on(void) {
    if (refusals > 0) { --refusals; return paramErr; }
    ++turned_on;
    return noErr;
}
static OSStatus count_off(void) { ++turned_off; return noErr; }
#endif

static void apply(void) {
    NSWindow *window = keyed;
    bool wanted = active && window != nil && [asking containsObject:window];
    if (wanted == on) return;
    // A call that fails changes nothing: the next notification or field tries again.
    if ((wanted ? turn_on : turn_off)() == noErr) on = wanted;
}

static void observe(NSNotificationName name, void (^change)(id object)) {
    [NSNotificationCenter.defaultCenter addObserverForName:name object:nil queue:nil usingBlock:^(NSNotification *note) {
        change((id)note.object);
        apply();
    }];
}

static void install(void) {
    if (installed) return;
    installed = true;
    if (turn_on == NULL) { turn_on = EnableSecureEventInput; turn_off = DisableSecureEventInput; }
    asking = [NSHashTable weakObjectsHashTable];
    NSApplication *app = NSApplication.sharedApplication;
    active = app.active;
    keyed = app.keyWindow;
    observe(NSApplicationDidBecomeActiveNotification, ^(__unused id object) { active = true; });
    observe(NSApplicationDidResignActiveNotification, ^(__unused id object) { active = false; });
    observe(NSApplicationWillTerminateNotification, ^(__unused id object) { [asking removeAllObjects]; });
    observe(NSWindowDidBecomeKeyNotification, ^(id window) { keyed = window; });
    observe(NSWindowDidResignKeyNotification, ^(id window) { if (keyed == window) keyed = nil; });
    observe(NSWindowWillCloseNotification, ^(id window) { [asking removeObject:window]; });
}

// Whether this window's focused field is a secret one. Call on the main thread, with false before the window goes.
void pxui_secure_input_hold(void *raw, bool wanted) {
    if (!NSThread.isMainThread || raw == NULL) return;
    @autoreleasepool {
        NSWindow *window = (__bridge NSWindow *)raw;
        if (!wanted && !installed) return;
        install();
        if (wanted) [asking addObject:window]; else [asking removeObject:window];
        apply();
    }
}

#ifdef PXUI_SECURE_TEST_UTIL
// Counts instead of turning the login's switch. Reports whether it would be on; call before the first secret field of a test.
bool pxui_secure_input_test_state(int32_t *ons, int32_t *offs) {
    turn_on = count_on;
    turn_off = count_off;
    install();
    *ons = turned_on;
    *offs = turned_off;
    return on;
}

// The next `times` calls that would turn it on fail.
void pxui_secure_input_test_refuse(int32_t times) { refusals = times; }

void pxui_secure_input_test_app_active(bool value) {
    [NSNotificationCenter.defaultCenter postNotificationName:value ? NSApplicationDidBecomeActiveNotification : NSApplicationDidResignActiveNotification
                                                     object:NSApplication.sharedApplication];
}
#endif
