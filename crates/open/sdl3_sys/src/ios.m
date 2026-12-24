#import <UIKit/UIKit.h>
#import <QuartzCore/CADisplayLink.h>
#include <stdatomic.h>
#include <pthread.h>
#include <math.h>
#include "bridge.h"
#include "ios.h"
#include "metal_link.h"
#include "text_ios.h"
#include "app_chrome.h"

enum { PENDING_PAUSE = 1, PENDING_RESUME = 2, PENDING_MEMORY = 4, PENDING_EXIT = 8 };
enum { SCROLL_TO_TOP = 1, EDGE_BACK = 2 };
@class PXUIIOSLoop;
@class PXUIKeyboardGeometryView;
static PXUIIOSLoop *active_loop;
static pthread_mutex_t loop_lock = PTHREAD_MUTEX_INITIALIZER;
static bool ios_event_watch(void *unused, SDL_Event *event);
static void ios_source(void *context);

@interface PXUIStatusBarScrollView : UIScrollView
@end
@implementation PXUIStatusBarScrollView
- (UIView *)hitTest:(CGPoint)point withEvent:(UIEvent *)event {
    (void)point; (void)event;
    return nil;
}
@end

@interface PXUIIOSLoop : NSObject <UIScrollViewDelegate, UIGestureRecognizerDelegate> {
    pxui_ios_callback callback;
    void *user;
    CADisplayLink *fallbackLink;
    id metalLink;
    unsigned rate;
    float maximum;
    dispatch_source_t timer;
    CFRunLoopSourceRef source;
    atomic_bool finished, foreground, dirty;
    atomic_uint pending;
    BOOL busy, watching, keyboardVisible;
    __weak UIWindow *hostWindow;
    UIScreen *keyboardScreen;
    CGRect keyboardFrom, keyboardFrame;
    CFTimeInterval keyboardStarted, keyboardDuration;
    NSUInteger keyboardCurve;
    PXUIKeyboardGeometryView *keyboardGeometry;
    NSArray<NSLayoutConstraint *> *keyboardConstraints;
    PXUIStatusBarScrollView *statusBarScroll;
    UIScreenEdgePanGestureRecognizer *edgeBack;
    uint32_t navigation;
#ifdef PXUI_SDL3_TEST_UTIL
    unsigned suppressedWakes;
#endif
}
- (instancetype)initWithCallback:(pxui_ios_callback)function user:(void *)context;
- (void)begin;
- (void)wake;
- (int32_t)requestWake;
#ifdef PXUI_SDL3_TEST_UTIL
- (int32_t)testNestedWake;
#endif
- (void)observe:(SDL_Event *)event;
- (int)shutdown:(int)status;
- (void)environment:(pxui_ios_environment *)out window:(UIWindow *)window;
- (void)setNavigation:(uint32_t)enabled;
- (uint32_t)takeNavigation;
@end

@interface PXUIKeyboardGeometryView : UIView
@property(nonatomic, weak) PXUIIOSLoop *loop;
@end
@implementation PXUIKeyboardGeometryView
- (void)setFrame:(CGRect)value {
    BOOL changed = !CGRectEqualToRect(self.frame, value);
    [super setFrame:value];
    if (changed) [self.loop requestWake];
}
- (void)setBounds:(CGRect)value {
    BOOL changed = !CGRectEqualToRect(self.bounds, value);
    [super setBounds:value];
    if (changed) [self.loop requestWake];
}
- (void)setCenter:(CGPoint)value {
    BOOL changed = !CGPointEqualToPoint(self.center, value);
    [super setCenter:value];
    if (changed) [self.loop requestWake];
}
@end

@implementation PXUIIOSLoop
- (instancetype)initWithCallback:(pxui_ios_callback)function user:(void *)context {
    if ((self = [super init])) {
        callback = function; user = context;
        atomic_init(&finished, false); atomic_init(&foreground, false);
        atomic_init(&dirty, true); atomic_init(&pending, 0);
    }
    return self;
}
- (void)dealloc { if (source) CFRelease(source); }
- (void)setNavigation:(uint32_t)enabled {
    statusBarScroll.scrollsToTop = (enabled & SCROLL_TO_TOP) != 0;
    edgeBack.enabled = (enabled & EDGE_BACK) != 0;
    navigation &= enabled;
}
- (uint32_t)takeNavigation {
    uint32_t result = navigation;
    navigation = 0;
    return result;
}
- (BOOL)scrollViewShouldScrollToTop:(UIScrollView *)scrollView {
    if (scrollView == statusBarScroll && scrollView.scrollsToTop && [self canFrame]) {
        navigation |= SCROLL_TO_TOP;
        [self requestWake];
    }
    return NO;
}
- (BOOL)gestureRecognizerShouldBegin:(UIGestureRecognizer *)recognizer {
    if (recognizer != edgeBack || ![self canFrame]) return NO;
    CGPoint speed = [edgeBack velocityInView:edgeBack.view];
    return speed.x > fabs(speed.y);
}
- (void)edgeBack:(UIScreenEdgePanGestureRecognizer *)pan {
    // shortcut: commit on release, add a progress callback if a page needs an interactive preview.
    if (pan.state != UIGestureRecognizerStateEnded || ![self canFrame]) return;
    CGFloat travel = [pan translationInView:pan.view].x;
    CGFloat speed = [pan velocityInView:pan.view].x;
    if (travel >= MIN(96, pan.view.bounds.size.width / 4) || (travel >= 16 && speed >= 500)) {
        navigation |= EDGE_BACK;
        [self requestWake];
    }
}
- (pxui_ios_step)invoke:(int)signal lead:(double)lead {
    busy = YES;
    pxui_ios_step step = callback(user, signal, lead);
    busy = NO;
    return step;
}
- (void)finish:(int)status {
    exit([self shutdown:status]);
}
- (void)failure:(const char *)message {
    SDL_SetError("%s", message);
    fprintf(stderr, "PXUI iOS loop: %s\n", message);
    [self finish:1];
}
- (void)keyboard:(NSNotification *)notification {
    if (atomic_load(&finished)) return;
    id screen = notification.object;
    NSDictionary *info = notification.userInfo;
    NSValue *from = info[UIKeyboardFrameBeginUserInfoKey], *to = info[UIKeyboardFrameEndUserInfoKey];
    if (![screen isKindOfClass:UIScreen.class] || (hostWindow && ![screen isEqual:hostWindow.screen]) || !from || !to) return;
    keyboardScreen = screen;
    keyboardFrom = from.CGRectValue; keyboardFrame = to.CGRectValue;
    keyboardStarted = CACurrentMediaTime();
    keyboardDuration = [info[UIKeyboardAnimationDurationUserInfoKey] doubleValue];
    keyboardCurve = [info[UIKeyboardAnimationCurveUserInfoKey] unsignedIntegerValue];
    atomic_store(&dirty, true);
    [self post];
}
- (void)keyboardVisibility:(NSNotification *)notification {
    if (atomic_load(&finished) || ![notification.object isEqual:hostWindow.screen]) return;
    keyboardVisible = [notification.name isEqualToString:UIKeyboardDidShowNotification];
    atomic_store(&dirty, true);
    [self post];
}
- (void)environment:(pxui_ios_environment *)out window:(UIWindow *)window {
    if (atomic_load(&finished)) return;
    UIView *view = window.rootViewController.view;
    if (keyboardGeometry.superview != view) {
        [NSLayoutConstraint deactivateConstraints:keyboardConstraints];
        [keyboardGeometry removeFromSuperview];
        keyboardGeometry = [PXUIKeyboardGeometryView new];
        keyboardGeometry.loop = self;
        keyboardGeometry.translatesAutoresizingMaskIntoConstraints = NO;
        keyboardGeometry.userInteractionEnabled = NO;
        keyboardGeometry.accessibilityElementsHidden = YES;
        keyboardGeometry.opaque = NO;
        keyboardGeometry.backgroundColor = UIColor.clearColor;
        [view addSubview:keyboardGeometry];
        UIKeyboardLayoutGuide *guide = view.keyboardLayoutGuide;
        guide.followsUndockedKeyboard = YES;
        keyboardConstraints = @[
            [keyboardGeometry.leadingAnchor constraintEqualToAnchor:guide.leadingAnchor],
            [keyboardGeometry.topAnchor constraintEqualToAnchor:guide.topAnchor],
            [keyboardGeometry.widthAnchor constraintEqualToAnchor:guide.widthAnchor],
            [keyboardGeometry.heightAnchor constraintEqualToAnchor:guide.heightAnchor],
        ];
        [NSLayoutConstraint activateConstraints:keyboardConstraints];
        [view layoutIfNeeded];
    }
    CGRect current = keyboardGeometry.frame;
    float c[4] = {(float)current.origin.x,(float)current.origin.y,(float)current.size.width,(float)current.size.height};
    BOOL animating = [keyboardScreen isEqual:window.screen]
        && out->timestamp < keyboardStarted + keyboardDuration;
    BOOL valid = true;
    for (unsigned i = 0; i < 4; ++i) valid = valid && isfinite(c[i]);
    if (valid && c[2] >= 0 && c[3] >= 0) {
        memcpy(out->keyboard_current, c, sizeof(c));
        out->keyboard_flags = animating ? 3 : 1;
    }
    if (![keyboardScreen isEqual:window.screen]) return;
    CGRect from = [keyboardScreen.coordinateSpace convertRect:keyboardFrom toCoordinateSpace:view];
    CGRect to = [keyboardScreen.coordinateSpace convertRect:keyboardFrame toCoordinateSpace:view];
    float a[4] = {(float)from.origin.x,(float)from.origin.y,(float)from.size.width,(float)from.size.height};
    float b[4] = {(float)to.origin.x,(float)to.origin.y,(float)to.size.width,(float)to.size.height};
    memcpy(out->keyboard_from,a,sizeof(a)); memcpy(out->keyboard_frame,b,sizeof(b));
    out->keyboard_started = keyboardStarted; out->keyboard_duration = keyboardDuration;
    out->keyboard_curve = (uint32_t)keyboardCurve;
    out->keyboard_visible = keyboardVisible ? 1 : 0;
}
- (void)begin {
    pxui_sdl3_app_hooks_install();
    [NSNotificationCenter.defaultCenter addObserver:self selector:@selector(keyboard:) name:UIKeyboardWillChangeFrameNotification object:nil];
    [NSNotificationCenter.defaultCenter addObserver:self selector:@selector(keyboardVisibility:) name:UIKeyboardDidShowNotification object:nil];
    [NSNotificationCenter.defaultCenter addObserver:self selector:@selector(keyboardVisibility:) name:UIKeyboardDidHideNotification object:nil];
    pxui_ios_step initial = [self invoke:PXUI_IOS_INIT lead:0];
    if (initial.action == PXUI_IOS_FAIL || initial.action == PXUI_IOS_EXIT) {
        [self finish:initial.action == PXUI_IOS_FAIL]; return;
    }
    SDL_Window *window = SDL_GetWindowFromID(initial.window);
    if (!window) { [self failure:"initialization did not supply a live SDL window"]; return; }
    UIWindow *native = (__bridge UIWindow *)SDL_GetPointerProperty(SDL_GetWindowProperties(window), SDL_PROP_WINDOW_UIKIT_WINDOW_POINTER, NULL);
    if (!native) { [self failure:"SDL window has no UIKit window"]; return; }
    hostWindow = native;
    UIView *view = native.rootViewController.view;
    // UIKit dispatches the status-bar tap to a scroll view with a nonzero offset.
    statusBarScroll = [[PXUIStatusBarScrollView alloc] initWithFrame:CGRectMake(0, 0, view.bounds.size.width, 1)];
    statusBarScroll.autoresizingMask = UIViewAutoresizingFlexibleWidth;
    statusBarScroll.contentInsetAdjustmentBehavior = UIScrollViewContentInsetAdjustmentNever;
    statusBarScroll.contentSize = CGSizeMake(1, 2);
    statusBarScroll.contentOffset = CGPointMake(0, 1);
    statusBarScroll.showsVerticalScrollIndicator = NO;
    statusBarScroll.accessibilityElementsHidden = YES;
    statusBarScroll.scrollsToTop = NO;
    statusBarScroll.delegate = self;
    [view addSubview:statusBarScroll];
    edgeBack = [[UIScreenEdgePanGestureRecognizer alloc] initWithTarget:self action:@selector(edgeBack:)];
    edgeBack.edges = UIRectEdgeLeft;
    edgeBack.enabled = NO;
    edgeBack.delegate = self;
    [view addGestureRecognizer:edgeBack];
    CFRunLoopSourceContext context = {0}; context.info = (__bridge void *)self; context.perform = ios_source;
    CFRunLoopSourceRef createdSource = CFRunLoopSourceCreate(kCFAllocatorDefault, 0, &context);
    pthread_mutex_lock(&loop_lock); source = createdSource; pthread_mutex_unlock(&loop_lock);
    if (!source) { [self failure:"could not create the iOS wake source"]; return; }
    CFRunLoopAddSource(CFRunLoopGetMain(), source, kCFRunLoopCommonModes);
    timer = dispatch_source_create(DISPATCH_SOURCE_TYPE_TIMER, 0, 0, dispatch_get_main_queue());
    if (!timer) { [self failure:"could not create the iOS repaint timer"]; return; }
    __weak PXUIIOSLoop *weak = self;
    dispatch_source_set_event_handler(timer, ^{
        PXUIIOSLoop *loop = weak;
        [loop wake];
    });
    dispatch_source_set_timer(timer, DISPATCH_TIME_FOREVER, DISPATCH_TIME_FOREVER, 0);
    dispatch_activate(timer);
    if (@available(iOS 17.0, *)) {
        const char *timerPacing = getenv("PXUI_TIMER_PACING");
        if (!timerPacing || strcmp(timerPacing, "1") != 0) {
            metalLink = [[PXUISDLMetalLink alloc] initWithLayer:(__bridge CAMetalLayer *)initial.surface frame:^BOOL(double lead) { [weak tick:lead]; return NO; }];
        }
    }
    if (!metalLink) {
        fallbackLink = [CADisplayLink displayLinkWithTarget:self selector:@selector(frame:)];
        if (!fallbackLink) { [self failure:"could not create the iOS display link"]; return; }
        fallbackLink.paused = YES;
        [fallbackLink addToRunLoop:NSRunLoop.mainRunLoop forMode:NSRunLoopCommonModes];
    }
    [self setRate:0];
    [NSNotificationCenter.defaultCenter addObserver:self selector:@selector(resign:) name:UIApplicationWillResignActiveNotification object:nil];
    [NSNotificationCenter.defaultCenter addObserver:self selector:@selector(activate:) name:UIApplicationDidBecomeActiveNotification object:nil];
    if (native.windowScene) {
        [NSNotificationCenter.defaultCenter addObserver:self selector:@selector(resign:) name:UISceneWillDeactivateNotification object:native.windowScene];
        [NSNotificationCenter.defaultCenter addObserver:self selector:@selector(activate:) name:UISceneDidActivateNotification object:native.windowScene];
    }
    if (!SDL_AddEventWatch(ios_event_watch, NULL)) { [self failure:"could not register the iOS event watch"]; return; }
    watching = YES;
    SDL_SetiOSEventPump(false);
    atomic_store(&foreground, UIApplication.sharedApplication.applicationState == UIApplicationStateActive);
    [self wake];
}
- (void)setPaused:(BOOL)paused {
    if (@available(iOS 17.0, *)) [(PXUISDLMetalLink *)metalLink setPaused:paused];
    if (fallbackLink.paused != paused) fallbackLink.paused = paused;
}
- (void)setRate:(unsigned)hz {
    float max = MAX(1, (float)hostWindow.screen.maximumFramesPerSecond);
    if (rate == hz && maximum == max) return;
    rate = hz;
    maximum = max;
    if (@available(iOS 17.0, *)) [(PXUISDLMetalLink *)metalLink setRate:hz maximum:max];
    fallbackLink.preferredFrameRateRange = pxui_frame_rate(hz, max);
}
- (void)resign:(NSNotification *)notification {
    (void)notification;
    navigation = 0;
    [self setPaused:YES];
    if (atomic_exchange(&foreground, false)) atomic_fetch_or(&pending, PENDING_PAUSE);
    [self requestWake];
}
- (void)activate:(NSNotification *)notification {
    (void)notification;
    if (!atomic_exchange(&foreground, true)) atomic_fetch_or(&pending, PENDING_RESUME);
    [self requestWake];
}
- (void)post {
    pthread_mutex_lock(&loop_lock);
    CFRunLoopSourceRef retained = source;
    if (retained) CFRetain(retained);
    pthread_mutex_unlock(&loop_lock);
    if (retained) { CFRunLoopSourceSignal(retained); CFRunLoopWakeUp(CFRunLoopGetMain()); CFRelease(retained); }
}
- (int32_t)requestWake {
    if (atomic_load(&finished)) return 0;
    atomic_store(&dirty, true);
    [self post];
    return 1;
}
#ifdef PXUI_SDL3_TEST_UTIL
- (int32_t)testNestedWake {
    if (!busy || atomic_load(&foreground)) return 0;
    unsigned before = suppressedWakes;
    [self requestWake];
    for (unsigned i = 0; i < 16 && suppressedWakes == before; ++i)
        CFRunLoopRunInMode(kCFRunLoopDefaultMode, 0, true);
    return suppressedWakes != before;
}
#endif
- (void)observe:(SDL_Event *)event {
    if (atomic_load(&finished) || event->type == SDL_EVENT_POLL_SENTINEL) return;
    unsigned signals = 0;
    switch (event->type) {
    case SDL_EVENT_WILL_ENTER_BACKGROUND:
        if (atomic_exchange(&foreground, false)) signals = PENDING_PAUSE;
        break;
    case SDL_EVENT_DID_ENTER_FOREGROUND:
        if (!atomic_exchange(&foreground, true)) signals = PENDING_RESUME;
        break;
    case SDL_EVENT_DID_ENTER_BACKGROUND: case SDL_EVENT_WILL_ENTER_FOREGROUND:
        break;
    case SDL_EVENT_LOW_MEMORY: signals = PENDING_MEMORY; break;
    case SDL_EVENT_TERMINATING: case SDL_EVENT_QUIT: signals = PENDING_EXIT; break;
    default: break;
    }
    if (signals) atomic_fetch_or(&pending, signals);
    atomic_store(&dirty, true);
    // Leave SDL/UIKit notification dispatch before invoking Rust or touching the display link.
    [self post];
}
- (void)drain {
    unsigned signals = atomic_exchange(&pending, 0);
    for (unsigned bit = PENDING_PAUSE; bit <= PENDING_MEMORY; bit <<= 1) {
        if (!(signals & bit)) continue;
        int signal = bit == PENDING_PAUSE ? PXUI_IOS_PAUSE : bit == PENDING_RESUME ? PXUI_IOS_RESUME : PXUI_IOS_MEMORY;
        pxui_ios_step step = [self invoke:signal lead:0];
        if (step.action == PXUI_IOS_FAIL || step.action == PXUI_IOS_EXIT)
            [self finish:step.action == PXUI_IOS_FAIL];
    }
    if (signals & PENDING_EXIT) [self finish:0];
}
- (BOOL)canFrame {
    UIWindowScene *scene = hostWindow.windowScene;
    return atomic_load(&foreground) && (!scene || scene.activationState == UISceneActivationStateForegroundActive);
}
- (void)wake {
    if (atomic_load(&finished)) return;
    if (busy) {
#ifdef PXUI_SDL3_TEST_UTIL
        ++suppressedWakes;
#endif
        return;
    }
    [self drain];
    dispatch_source_set_timer(timer, DISPATCH_TIME_FOREVER, DISPATCH_TIME_FOREVER, 0);
    if (![self canFrame]) {
        [self setPaused:YES];
        atomic_store(&dirty, false);
        pxui_ios_step step = [self invoke:PXUI_IOS_CONTROL lead:0];
        if (step.action == PXUI_IOS_FAIL || step.action == PXUI_IOS_EXIT) {
            [self finish:step.action == PXUI_IOS_FAIL]; return;
        }
        if (step.action == PXUI_IOS_WAIT) [self wait:step.delay];
        else if (step.action != PXUI_IOS_NEXT) [self failure:"unknown iOS control schedule"];
        // A requested frame remains deferred until foreground; control deadlines use only the timer.
        if ([self canFrame]) [self setPaused:NO];
        // A nested native run loop can consume a source while the Rust callback is busy.
        if (atomic_load(&dirty)) [self post];
        return;
    }
    [self setPaused:NO];
}
- (void)frame:(CADisplayLink *)sender {
    (void)sender;
    [self tick:0];
}
- (void)tick:(double)lead {
    if (atomic_load(&finished) || busy) return;
    [self drain];
    if (![self canFrame]) { [self setPaused:YES]; return; }
    atomic_store(&dirty, false);
    pxui_ios_step step = [self invoke:PXUI_IOS_FRAME lead:lead];
    [self drain];
    if (step.action == PXUI_IOS_FAIL || step.action == PXUI_IOS_EXIT) {
        [self finish:step.action == PXUI_IOS_FAIL]; return;
    }
    if (![self canFrame]) { [self setPaused:YES]; return; }
    if (step.action != PXUI_IOS_NEXT && step.action != PXUI_IOS_WAIT) {
        [self failure:"unknown iOS frame schedule"]; return;
    }
    [self setRate:step.hz];
    if (step.action == PXUI_IOS_NEXT || atomic_load(&dirty)) return;
    if (isnan(step.delay) || step.delay < 0) { [self failure:"invalid iOS repaint deadline"]; return; }
    if (step.delay <= lead + 1.0 / (rate ? pxui_frame_rate(rate, maximum).preferred : maximum) + 0.001) return;
    [self setPaused:YES];
    [self wait:step.delay];
}
- (void)wait:(double)seconds {
    if (isnan(seconds) || seconds < 0) { [self failure:"invalid iOS control deadline"]; return; }
    uint64_t delay = isfinite(seconds) ? (uint64_t)MIN(seconds * NSEC_PER_SEC, (double)(INT64_MAX / 2)) : 0;
    dispatch_source_set_timer(timer, isfinite(seconds) ? dispatch_time(DISPATCH_TIME_NOW, (int64_t)delay) : DISPATCH_TIME_FOREVER,
        DISPATCH_TIME_FOREVER, 0);
}
- (int)shutdown:(int)status {
    if (atomic_exchange(&finished, true)) return status;
    [NSNotificationCenter.defaultCenter removeObserver:self];
    if (@available(iOS 17.0, *)) [(PXUISDLMetalLink *)metalLink invalidate];
    metalLink = nil;
    [fallbackLink invalidate]; fallbackLink = nil;
    if (timer) { dispatch_source_cancel(timer); timer = nil; }
    if (source) CFRunLoopSourceInvalidate(source);
    if (watching) { SDL_RemoveEventWatch(ios_event_watch, NULL); watching = NO; }
    keyboardGeometry.loop = nil;
    [NSLayoutConstraint deactivateConstraints:keyboardConstraints]; keyboardConstraints = nil;
    [keyboardGeometry removeFromSuperview]; keyboardGeometry = nil;
    [statusBarScroll removeFromSuperview]; statusBarScroll = nil;
    [edgeBack.view removeGestureRecognizer:edgeBack]; edgeBack = nil;
    pxui_ios_step step = [self invoke:PXUI_IOS_FINISH lead:0];
    if (step.action == PXUI_IOS_FAIL) status = 1;
    pthread_mutex_lock(&loop_lock); active_loop = nil; pthread_mutex_unlock(&loop_lock);
    return status;
}
@end

static bool ios_event_watch(void *unused, SDL_Event *event) {
    (void)unused;
    @autoreleasepool {
        pthread_mutex_lock(&loop_lock); PXUIIOSLoop *loop = active_loop; pthread_mutex_unlock(&loop_lock);
        [loop observe:event];
    }
    return true;
}
static void ios_source(void *context) { [(__bridge PXUIIOSLoop *)context wake]; }
static int ios_main_loop(void) { [active_loop begin]; return 0; }

int32_t pxui_sdl3_ios_wake(void) {
    @autoreleasepool {
        pthread_mutex_lock(&loop_lock); PXUIIOSLoop *loop = active_loop; pthread_mutex_unlock(&loop_lock);
        return loop ? [loop requestWake] : 0;
    }
}
void pxui_sdl3_ios_set_navigation(uint32_t enabled) {
    if (pthread_main_np()) [active_loop setNavigation:enabled];
}
uint32_t pxui_sdl3_ios_take_navigation(void) {
    return pthread_main_np() ? [active_loop takeNavigation] : 0;
}
#ifdef PXUI_SDL3_TEST_UTIL
int32_t pxui_sdl3_ios_test_nested_wake(void) {
    if (!pthread_main_np()) return 0;
    return [active_loop testNestedWake];
}
#endif

int32_t pxui_sdl3_run_ios(pxui_ios_callback callback, void *user) {
    if (!pthread_main_np() || !callback) return -1;
    PXUIIOSLoop *loop = [[PXUIIOSLoop alloc] initWithCallback:callback user:user];
    if (!loop) { SDL_SetError("could not allocate iOS loop"); return -1; }
    pthread_mutex_lock(&loop_lock);
    if (active_loop) { pthread_mutex_unlock(&loop_lock); return -1; }
    active_loop = loop;
    pthread_mutex_unlock(&loop_lock);
    @try {
        int status = pxui_sdl3_run_app(ios_main_loop);
        return [loop shutdown:status];
    } @catch (NSException *exception) {
        fprintf(stderr, "PXUI iOS loop: %s\n", exception.reason.UTF8String);
        return [loop shutdown:1];
    }
}

int32_t pxui_sdl3_ios_environment(uint32_t id, pxui_ios_environment *out) {
    if (!pthread_main_np() || !out) { SDL_SetError("iOS environment requires main and output"); return 0; }
    SDL_Window *window = SDL_GetWindowFromID(id);
    if (!window) return 0;
    if (!pxui_sdl3_ios_text_status(window)) return 0;
    UIWindow *native = (__bridge UIWindow *)SDL_GetPointerProperty(SDL_GetWindowProperties(window), SDL_PROP_WINDOW_UIKIT_WINDOW_POINTER, NULL);
    if (!native) { SDL_SetError("SDL window has no UIKit window"); return 0; }
    SDL_Rect safe; int width, height;
    if (!SDL_GetWindowSafeArea(window,&safe) || !SDL_GetWindowSize(window,&width,&height)) return 0;
    pxui_ios_environment value = {0};
    value.safe_area[0] = (float)MAX(0,safe.y);
    value.safe_area[1] = (float)MAX(0,width-safe.x-safe.w);
    value.safe_area[2] = (float)MAX(0,height-safe.y-safe.h);
    value.safe_area[3] = (float)MAX(0,safe.x);
    value.timestamp = CACurrentMediaTime();
    [active_loop environment:&value window:native];
    *out = value;
    return 1;
}

void pxui_sdl3_ios_launch_ground(void *raw) {
    NSDictionary *launch = [NSBundle.mainBundle objectForInfoDictionaryKey:@"UILaunchScreen"];
    NSString *name = [launch isKindOfClass:NSDictionary.class] ? launch[@"UIColorName"] : nil;
    UIColor *ground = [name isKindOfClass:NSString.class] ? [UIColor colorNamed:name] : UIColor.systemBackgroundColor;
    for (UIView *view = (__bridge UIView *)raw; view && ground; view = view.superview) view.backgroundColor = ground;
}
