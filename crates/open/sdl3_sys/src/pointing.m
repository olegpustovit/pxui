#import <AppKit/AppKit.h>
#include "metal_link.h"
#include <stdbool.h>
#include <stdint.h>
#include <stdlib.h>

// AppKit pointer and gesture samples. Keep in sync with pointing.rs.
typedef struct {
    uint8_t kind;
    uint8_t precise;
    uint8_t phase;     // NSEventPhase
    uint8_t momentum;  // NSEventPhase of momentumPhase
    uint32_t modifiers;// NSEventModifierFlags >> 16
    double x, y;       // window content points from the top left
    // scroll: -scrollingDeltaX, scrollingDeltaY; magnify: magnification in dx; rotate: degrees in dx,
    // counterclockwise positive; swipe: deltaX, deltaY (each -1, 0 or 1); pressure: 0..1 in dx
    double dx, dy;
    uint32_t clicks;   // presses: click count 1..3; pressure: stage 0..2
} pointer_sample;

enum { WHEEL, MAGNIFY, MOVE, LEFT_DOWN, LEFT_UP, RIGHT_DOWN, SMART_MAGNIFY, ROTATE, SWIPE, PRESSURE };
enum { QUEUE = 512 };
typedef struct {
    pointer_sample samples[QUEUE];
    unsigned head, count;
    void *monitor;
} pointing;

extern bool pxui_sdl3_wake(void);

static void push(pointing *input, const pointer_sample *item) {
    if (item->kind == MOVE && input->count != 0) {
        unsigned tail = (input->head + input->count - 1) % QUEUE;
        if (input->samples[tail].kind == MOVE) {
            input->samples[tail] = *item;
            return;
        }
    }
    if (input->count == QUEUE) {
        input->head = (input->head + 1) % QUEUE;
        input->count--;
    }
    input->samples[(input->head + input->count) % QUEUE] = *item;
    input->count++;
    // SDL can stay asleep when a native gesture generates no SDL event, such as a zero-delta end.
    if (input->count == 1) pxui_sdl3_wake();
}

static bool gesture(NSEventType type) {
    return type == NSEventTypeScrollWheel || type == NSEventTypeMagnify || type == NSEventTypeSmartMagnify
        || type == NSEventTypeRotate || type == NSEventTypeSwipe;
}

// Queues one event at a content point (from the top left).
static bool sample(pointing *input, NSEvent *event, double x, double y) {
    NSEventType type = event.type;
    pointer_sample item = {0};
    item.x = x;
    item.y = y;
    item.modifiers = (uint32_t)((event.modifierFlags & NSEventModifierFlagDeviceIndependentFlagsMask) >> 16);
    if (type == NSEventTypeScrollWheel) {
        item.kind = WHEEL;
        item.precise = event.hasPreciseScrollingDeltas ? 1 : 0;
        item.phase = (uint8_t)event.phase;
        item.momentum = (uint8_t)event.momentumPhase;
        item.dx = -event.scrollingDeltaX;
        item.dy = event.scrollingDeltaY;
    } else if (type == NSEventTypeMagnify) {
        item.kind = MAGNIFY;
        item.phase = (uint8_t)event.phase;
        item.dx = event.magnification;
    } else if (type == NSEventTypeSmartMagnify) {
        item.kind = SMART_MAGNIFY;
    } else if (type == NSEventTypeRotate) {
        item.kind = ROTATE;
        item.phase = (uint8_t)event.phase;
        item.dx = event.rotation;
    } else if (type == NSEventTypeSwipe) {
        item.kind = SWIPE;
        item.dx = event.deltaX;
        item.dy = event.deltaY;
    } else if (type == NSEventTypePressure) {
        item.kind = PRESSURE;
        item.dx = event.pressure;
        item.clicks = (uint32_t)MAX(0, MIN(2, event.stage));
    } else if (type == NSEventTypeLeftMouseDown) {
        item.kind = LEFT_DOWN;
        item.clicks = (uint32_t)MAX(1, MIN(3, event.clickCount));
    } else if (type == NSEventTypeLeftMouseUp) {
        item.kind = LEFT_UP;
    } else if (type == NSEventTypeRightMouseDown) {
        item.kind = RIGHT_DOWN;
    } else if (type == NSEventTypeMouseMoved || type == NSEventTypeLeftMouseDragged) {
        item.kind = MOVE;
    } else {
        return false;
    }
    push(input, &item);
    return true;
}

// Queues an event of the attached window. Other windows' events are left alone.
static bool record(pointing *input, NSWindow *window, NSEvent *event) {
    if (window == nil) return false;
    NSEventType type = event.type;
    NSPoint location = event.locationInWindow;
    if (event.window != window) {
        // A windowless gesture reports screen coordinates. Route it only if the host window
        // is the frontmost window at that point.
        if (event.window != nil || !gesture(type)
            || [NSWindow windowNumberAtPoint:location belowWindowWithWindowNumber:0] != window.windowNumber) {
            return false;
        }
        location = [window convertPointFromScreen:location];
    }
    NSView *view = window.contentView;
    if (view == nil) return false;
    NSPoint point = [view convertPoint:location fromView:nil];
    NSRect bounds = view.bounds;
    // Mouse events over the native title bar and traffic lights belong to AppKit. Releases
    // and drags may be outside the content because the desktop already owns the press.
    if ((type == NSEventTypeLeftMouseDown || type == NSEventTypeRightMouseDown)
        && !NSPointInRect(point, bounds)) return false;
    return sample(input, event, point.x - NSMinX(bounds),
                  view.isFlipped ? point.y - NSMinY(bounds) : NSMaxY(bounds) - point.y);
}

// Observe the host window without changing normal AppKit or SDL dispatch.
void *pxui_sdl3_pointing_open(void *layer) {
    if (![NSThread isMainThread] || layer == NULL) return NULL;
    id delegate = pxui_metal_surface_delegate(layer);
    if (![delegate isKindOfClass:[NSView class]]) return NULL;
    __weak NSWindow *window = ((NSView *)delegate).window;
    if (window == nil) return NULL;
    pointing *input = calloc(1, sizeof(*input));
    if (input == NULL) return NULL;
    NSEventMask mask = NSEventMaskScrollWheel | NSEventMaskMagnify | NSEventMaskSmartMagnify | NSEventMaskRotate
        | NSEventMaskSwipe | NSEventMaskPressure | NSEventMaskMouseMoved
        | NSEventMaskLeftMouseDown | NSEventMaskLeftMouseUp | NSEventMaskLeftMouseDragged
        | NSEventMaskRightMouseDown;
    id monitor = [NSEvent addLocalMonitorForEventsMatchingMask:mask handler:^NSEvent *(NSEvent *event) {
        record(input, window, event);
        return event;
    }];
    if (monitor == nil) {
        free(input);
        return NULL;
    }
    input->monitor = (__bridge_retained void *)monitor;
    return input;
}

void pxui_sdl3_pointing_close(void *raw) {
    pointing *input = raw;
    id monitor = (__bridge_transfer id)input->monitor;
    [NSEvent removeMonitor:monitor];
    free(input);
}

bool pxui_sdl3_pointing_take(void *raw, pointer_sample *out) {
    pointing *input = raw;
    if (input->count == 0) return false;
    *out = input->samples[input->head];
    input->head = (input->head + 1) % QUEUE;
    input->count--;
    return true;
}

#ifdef PXUI_SDL3_TEST_UTIL
// Decodes one AppKit gesture event built the way the window server builds them (a gesture CGEvent with a
// subtype: 8 magnify, 5 rotate, 16 swipe, 22 smart magnify) as if it arrived at a content point. The
// window routing in record() needs a visible frontmost window, so it is not part of this path.
bool pxui_sdl3_pointing_test_gesture(void *raw, int subtype, double value, int phase, double x, double y) {
    CGEventRef native = CGEventCreate(NULL);
    if (native == NULL) return false;
    CGEventSetType(native, (CGEventType)29);
    CGEventSetIntegerValueField(native, (CGEventField)110, subtype);
    CGEventSetDoubleValueField(native, (CGEventField)113, value);
    CGEventSetIntegerValueField(native, (CGEventField)132, phase);
    NSEvent *event = [NSEvent eventWithCGEvent:native];
    CFRelease(native);
    return event != nil && sample(raw, event, x, y);
}
#endif
