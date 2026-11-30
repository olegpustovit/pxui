#import <AppKit/AppKit.h>
#import <Metal/Metal.h>
#include "metal_link.h"
#include "bridge.h"

@interface PXUISDLWindowPacing : NSObject
@property(nonatomic, readonly) uint64_t presentation;
- (instancetype)initWithLayer:(CAMetalLayer *)layer;
- (BOOL)tick:(unsigned)hz lead:(double *)lead;
- (void)releaseDrawable;
- (void)refreshVisibility;
- (void)pause;
@end

@implementation PXUISDLWindowPacing {
    __weak NSWindow *window;
    CAMetalLayer *layer;
    id link;
    uint64_t linkFailedAt;
    uint64_t generation;
    BOOL visible;
    BOOL waiting;
    double frameLead;
    BOOL liveResize;
    BOOL resizeWithLink;
    NSTimer *resizeTimer;
    void (*resizeFrame)(void *, double);
    void *resizeContext;
}

- (instancetype)initWithLayer:(CAMetalLayer *)target {
    if (!(self = [super init])) return nil;
    NSView *view = (NSView *)target.delegate;
    if (![view isKindOfClass:NSView.class] || !view.window) return nil;
    window = view.window;
    layer = target;
    generation = 1;
    visible = [self isVisible];
    NSNotificationCenter *center = NSNotificationCenter.defaultCenter;
    [center addObserver:self selector:@selector(visibility:) name:NSWindowDidChangeOcclusionStateNotification object:window];
    [center addObserver:self selector:@selector(visibility:) name:NSWindowDidMiniaturizeNotification object:window];
    [center addObserver:self selector:@selector(visibility:) name:NSWindowDidDeminiaturizeNotification object:window];
    [center addObserver:self selector:@selector(display:) name:NSWindowDidChangeScreenNotification object:window];
    [center addObserver:self selector:@selector(display:) name:NSWindowDidChangeBackingPropertiesNotification object:window];
    [center addObserver:self selector:@selector(beginResize:) name:NSWindowWillStartLiveResizeNotification object:window];
    [center addObserver:self selector:@selector(endResize:) name:NSWindowDidEndLiveResizeNotification object:window];
    return self;
}

- (void)dealloc {
    [NSNotificationCenter.defaultCenter removeObserver:self];
    [resizeTimer invalidate];
    if (@available(macOS 14.0, *)) [(PXUISDLMetalLink *)link invalidate];
}

- (BOOL)isVisible {
    return window.visible && !window.miniaturized && (window.occlusionState & NSWindowOcclusionStateVisible);
}

- (void)visibility:(NSNotification *)notification {
    (void)notification;
    [self refreshVisibility];
}

- (void)refreshVisibility {
    BOOL next = [self isVisible];
    if (next == visible) return;
    visible = next;
    if (!visible) [self pause];
    ++generation;
    pxui_sdl3_wake();
}

- (void)display:(NSNotification *)notification {
    (void)notification;
    ++generation;
    pxui_sdl3_wake();
}

- (uint64_t)presentation {
    return visible ? generation : 0;
}

- (void)pause {
    if (@available(macOS 14.0, *)) [(PXUISDLMetalLink *)link setPaused:YES];
}

- (BOOL)frame:(double)lead {
    if (liveResize) {
        if (self.presentation) resizeFrame(resizeContext, lead);
        return NO;
    }
    if (!waiting || !self.presentation) return NO;
    frameLead = lead;
    waiting = NO;
    return YES;
}

- (void)releaseDrawable {
    if (@available(macOS 14.0, *)) [(PXUISDLMetalLink *)link releaseDrawable];
}

- (BOOL)openLink API_AVAILABLE(macos(14.0)) {
    if (link) return YES;
    if (generation == linkFailedAt || !layer.device) return NO;
    __weak PXUISDLWindowPacing *weak = self;
    link = [[PXUISDLMetalLink alloc] initWithLayer:layer frame:^BOOL(double lead) { return [weak frame:lead]; }];
    if (!link) linkFailedAt = generation;
    return link != nil;
}

- (void)beginResize:(NSNotification *)notification {
    (void)notification;
    if (!resizeFrame || liveResize || !self.presentation) return;
    liveResize = YES;
    if (@available(macOS 14.0, *)) {
        if (resizeWithLink && [self openLink]) {
            [self releaseDrawable];
            [(PXUISDLMetalLink *)link setRate:0 maximum:window.screen.maximumFramesPerSecond];
            [(PXUISDLMetalLink *)link setPaused:NO];
            return;
        }
    }
    resizeTimer = [NSTimer timerWithTimeInterval:1.0 / 60.0 target:self
        selector:@selector(resizeTick:) userInfo:nil repeats:YES];
    [NSRunLoop.mainRunLoop addTimer:resizeTimer forMode:NSEventTrackingRunLoopMode];
}

- (void)resizeTick:(NSTimer *)timer {
    (void)timer;
    [self frame:0.0];
}

- (void)endResize:(NSNotification *)notification {
    (void)notification;
    if (!liveResize) return;
    liveResize = NO;
    [resizeTimer invalidate];
    resizeTimer = nil;
    [self pause];
    pxui_sdl3_wake();
}

- (void)setResizeFrame:(void (*)(void *, double))callback context:(void *)context linked:(BOOL)linked {
    if (!callback) [self endResize:nil];
    // Keep the last drawable at its original scale until the resized frame reaches the layer.
    if (callback) layer.contentsGravity = kCAGravityTopLeft;
    resizeFrame = callback;
    resizeContext = context;
    resizeWithLink = linked;
}

- (BOOL)tick:(unsigned)hz lead:(double *)lead {
    if (@available(macOS 14.0, *)) {
        if (!self.presentation || waiting || liveResize || ![self openLink]) return NO;
        waiting = YES;
        frameLead = -1.0;
        [(PXUISDLMetalLink *)link setRate:hz maximum:window.screen.maximumFramesPerSecond];
        [(PXUISDLMetalLink *)link setPaused:NO];
        // A display can disappear or stop delivering updates during a screen transition.
        CFTimeInterval end = CACurrentMediaTime() + 0.1;
        while (waiting && self.presentation) {
            CFTimeInterval remaining = end - CACurrentMediaTime();
            if (remaining <= 0 || CFRunLoopRunInMode(kCFRunLoopDefaultMode, remaining, true) == kCFRunLoopRunFinished) break;
        }
        BOOL served = frameLead >= 0.0;
        if (!served) {
            [self pause];
            if (self.presentation) {
                [(PXUISDLMetalLink *)link invalidate];
                link = nil;
                linkFailedAt = generation;
            }
        }
        waiting = NO;
        *lead = frameLead;
        return served;
    }
    return NO;
}
@end

void *pxui_sdl3_window_pacing_open(void *layer) {
    @autoreleasepool {
        if (!NSThread.isMainThread || !layer) return NULL;
        return (__bridge_retained void *)[[PXUISDLWindowPacing alloc] initWithLayer:(__bridge CAMetalLayer *)layer];
    }
}

void pxui_sdl3_window_pause_link(void *pacing) {
    [(__bridge PXUISDLWindowPacing *)pacing pause];
}

void pxui_sdl3_window_resize_frame(void *pacing, void (*callback)(void *, double), void *context, bool linked) {
    [(__bridge PXUISDLWindowPacing *)pacing setResizeFrame:callback context:context linked:linked];
}

void pxui_sdl3_window_refresh_visibility(void *pacing) {
    [(__bridge PXUISDLWindowPacing *)pacing refreshVisibility];
}

uint64_t pxui_sdl3_window_presentation(void *pacing) {
    return ((__bridge PXUISDLWindowPacing *)pacing).presentation;
}

bool pxui_sdl3_window_tick(void *pacing, unsigned hz, double *lead) {
    @autoreleasepool {
        return [(__bridge PXUISDLWindowPacing *)pacing tick:hz lead:lead];
    }
}

void pxui_sdl3_window_release_drawable(void *pacing) {
    [(__bridge PXUISDLWindowPacing *)pacing releaseDrawable];
}

void pxui_sdl3_window_pacing_close(void *pacing) {
    CFRelease(pacing);
}

#ifdef PXUI_SDL3_TEST_UTIL
void pxui_sdl3_test_schedule_live_resize(void *raw) {
    @autoreleasepool {
        CAMetalLayer *layer = (__bridge CAMetalLayer *)raw;
        NSWindow *window = ((NSView *)layer.delegate).window;
        layer.device = MTLCreateSystemDefaultDevice();
        [NSRunLoop.mainRunLoop performInModes:@[NSDefaultRunLoopMode] block:^{
            NSNotificationCenter *center = NSNotificationCenter.defaultCenter;
            [center postNotificationName:NSWindowWillStartLiveResizeNotification object:window];
            for (CGFloat width = 280; width >= 216; width -= 64) {
                [window setContentSize:NSMakeSize(width, 240)];
                CFTimeInterval end = CACurrentMediaTime() + 0.15;
                CFTimeInterval remaining;
                while ((remaining = end - CACurrentMediaTime()) > 0) {
                    CFRunLoopRunInMode((__bridge CFStringRef)NSEventTrackingRunLoopMode, remaining, true);
                }
            }
            [center postNotificationName:NSWindowDidEndLiveResizeNotification object:window];
        }];
        pxui_sdl3_wake();
    }
}

uint32_t pxui_sdl3_test_resize_drawable_width(void *raw, uint32_t width, uint32_t height) {
    @autoreleasepool {
        CAMetalLayer *layer = (__bridge CAMetalLayer *)raw;
        id<CAMetalDrawable> drawable = objc_getAssociatedObject(layer, pxui_metal_drawable_key());
        if (!drawable && !objc_getAssociatedObject(layer, sel_registerName("pxuiDisplayLinkOwner"))) {
            layer.drawableSize = CGSizeMake(width, height);
            drawable = [layer nextDrawable];
        }
        return (uint32_t)drawable.texture.width;
    }
}

void pxui_sdl3_test_order_front(void *layer, bool cover) {
    @autoreleasepool {
        NSView *view = (NSView *)((__bridge CAMetalLayer *)layer).delegate;
        NSWindow *window = view.window;
        window.level = NSFloatingWindowLevel + (cover ? 1 : 0);
        [window orderFrontRegardless];
    }
}
#endif
