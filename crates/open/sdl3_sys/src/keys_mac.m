#import <AppKit/AppKit.h>
#import <objc/runtime.h>
#include "bridge.h"

typedef NSEvent *(*next_event_fn)(id, SEL, NSEventMask, NSDate *, NSRunLoopMode, BOOL);
static next_event_fn next_event;

// SDL pumps until AppKit has no event left, so nil ends the pump and the key stays first in line for the next one.
static NSEvent *next_event_or_none(id self, SEL sel, NSEventMask mask, NSDate *until, NSRunLoopMode mode, BOOL dequeue) {
    if (dequeue && NSThread.isMainThread && [mode isEqualToString:NSDefaultRunLoopMode] && pxui_sdl3_press_unseen()) {
        NSEvent *next = next_event(self, sel, mask, until, mode, NO);
        if (next == nil || (next.type == NSEventTypeKeyDown && !next.isARepeat && pxui_sdl3_hold_key())) return nil;
    }
    return next_event(self, sel, mask, until, mode, dequeue);
}

void pxui_sdl3_keys_install(void) {
    if (next_event != NULL) return;
    Class cls = [NSApplication.sharedApplication class];
    SEL sel = @selector(nextEventMatchingMask:untilDate:inMode:dequeue:);
    Method method = class_getInstanceMethod(cls, sel);
    if (method == NULL) return;
    next_event = (next_event_fn)method_getImplementation(method);
    if (!class_addMethod(cls, sel, (IMP)next_event_or_none, method_getTypeEncoding(method))) {
        method_setImplementation(method, (IMP)next_event_or_none);
    }
}

#ifdef PXUI_SDL3_TEST_UTIL
static NSWindow *native_window(uint32_t window) {
    SDL_PropertiesID properties = SDL_GetWindowProperties(SDL_GetWindowFromID(window));
    return (__bridge NSWindow *)SDL_GetPointerProperty(properties, SDL_PROP_WINDOW_COCOA_WINDOW_POINTER, NULL);
}

// Gives SDL's keyboard focus to a window, or takes it away, without touching the desktop's.
void pxui_sdl3_test_key_window(uint32_t window, bool key) {
    [NSNotificationCenter.defaultCenter postNotificationName:key ? NSWindowDidBecomeKeyNotification : NSWindowDidResignKeyNotification
                                                     object:native_window(window)];
}

// Queues what a hand does in a window: 0 presses the right button in its middle, 1 releases it, 2 presses a key,
// 3 repeats it, 4 releases it. AppKit finds a window by its number, which it has once it has been on the screen. It keeps the first
// press of the left button in an app in the background, as a test's, for itself.
void pxui_sdl3_test_post_input(uint32_t window, int kind, unsigned short code, const char *text) {
    @autoreleasepool {
        NSWindow *native = native_window(window);
        NSSize size = native.contentView.bounds.size;
        NSPoint middle = NSMakePoint(size.width / 2, size.height / 2);
        NSTimeInterval now = NSProcessInfo.processInfo.systemUptime;
        NSEvent *event;
        if (kind < 2) {
            event = [NSEvent mouseEventWithType:kind == 0 ? NSEventTypeRightMouseDown : NSEventTypeRightMouseUp
                location:middle modifierFlags:0 timestamp:now windowNumber:native.windowNumber context:nil eventNumber:0 clickCount:1 pressure:kind == 0];
        } else {
            NSString *characters = @(text);
            event = [NSEvent keyEventWithType:kind == 4 ? NSEventTypeKeyUp : NSEventTypeKeyDown location:NSZeroPoint modifierFlags:0
                timestamp:now windowNumber:native.windowNumber context:nil characters:characters charactersIgnoringModifiers:characters
                isARepeat:kind == 3 keyCode:code];
        }
        [NSApp postEvent:event atStart:NO];
    }
}
#endif
