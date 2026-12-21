#import <UIKit/UIKit.h>
#import <UserNotifications/UserNotifications.h>
#import <objc/runtime.h>
#include <stdatomic.h>
#include "app_chrome.h"
#include "bridge.h"

#ifdef PXUI_SDL3_TEST_UTIL
static _Atomic uint32_t iosForegroundBanners;
static UNNotification *iosLastPresentedNotification;
#endif

@interface PXUIIOSNotificationDelegate : NSObject <UNUserNotificationCenterDelegate>
@property(nonatomic, weak) id<UNUserNotificationCenterDelegate> previous;
@end

@implementation PXUIIOSNotificationDelegate
- (void)userNotificationCenter:(UNUserNotificationCenter *)center
       willPresentNotification:(UNNotification *)notification
         withCompletionHandler:(void (^)(UNNotificationPresentationOptions options))completionHandler {
    (void)center;
#ifdef PXUI_SDL3_TEST_UTIL
    iosLastPresentedNotification = notification;
    atomic_fetch_add(&iosForegroundBanners, 1);
#else
    (void)notification;
#endif
    completionHandler(UNNotificationPresentationOptionBanner
        | UNNotificationPresentationOptionList
        | UNNotificationPresentationOptionSound);
}

- (void)userNotificationCenter:(UNUserNotificationCenter *)center
didReceiveNotificationResponse:(UNNotificationResponse *)response
         withCompletionHandler:(void (^)(void))completionHandler {
    (void)center;
    id url = response.notification.request.content.userInfo[@"url"];
    if ([url isKindOfClass:NSString.class] && [(NSString *)url length] > 0) {
        pxui_sdl3_app_event_push_url([(NSString *)url UTF8String]);
    }
    id<UNUserNotificationCenterDelegate> prev = self.previous;
    if (prev && [prev respondsToSelector:@selector(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:)]) {
        [prev userNotificationCenter:center didReceiveNotificationResponse:response withCompletionHandler:completionHandler];
        return;
    }
    completionHandler();
}

- (void)userNotificationCenter:(UNUserNotificationCenter *)center
   openSettingsForNotification:(UNNotification *)notification {
    id<UNUserNotificationCenterDelegate> prev = self.previous;
    if (prev && [prev respondsToSelector:@selector(userNotificationCenter:openSettingsForNotification:)]) {
        [prev userNotificationCenter:center openSettingsForNotification:notification];
    }
}
@end

static PXUIIOSNotificationDelegate *iosNotifDelegate;
static id<UIApplicationDelegate> retainedIOSDelegate;
static Class hookedIOSDelegateClass;
static BOOL (*origIOSOpenURL)(id, SEL, UIApplication *, NSURL *, NSDictionary<UIApplicationOpenURLOptionsKey, id> *);
static void (*origIOSHandleURL)(id, SEL, NSURL *);
static void (*origIOSDidRegister)(id, SEL, UIApplication *, NSData *);
static void (*origIOSDidFail)(id, SEL, UIApplication *, NSError *);

static BOOL pxui_ios_open_url(id self, SEL _cmd, UIApplication *app, NSURL *url,
    NSDictionary<UIApplicationOpenURLOptionsKey, id> *options) {
    if (url != nil && !url.isFileURL && url.absoluteString.length > 0) {
        pxui_sdl3_app_event_push_url(url.absoluteString.UTF8String);
        return YES;
    }
    if (origIOSOpenURL != NULL) {
        return origIOSOpenURL(self, _cmd, app, url, options);
    }
    return NO;
}

static void pxui_ios_handle_url(id self, SEL _cmd, NSURL *url) {
    if (url != nil && !url.isFileURL && url.absoluteString.length > 0) {
        pxui_sdl3_app_event_push_url(url.absoluteString.UTF8String);
        return;
    }
    if (origIOSHandleURL != NULL) {
        origIOSHandleURL(self, _cmd, url);
    }
}

static void pxui_ios_did_register_remote(id self, SEL _cmd, UIApplication *app, NSData *deviceToken) {
    if (deviceToken != nil) {
        pxui_sdl3_app_event_push_remote_token((const uint8_t *)deviceToken.bytes, (size_t)deviceToken.length);
    }
    if (origIOSDidRegister != NULL) {
        origIOSDidRegister(self, _cmd, app, deviceToken);
    }
}

static void pxui_ios_did_fail_remote(id self, SEL _cmd, UIApplication *app, NSError *error) {
    const char *msg = error.localizedDescription ? error.localizedDescription.UTF8String : "remote notification registration failed";
    pxui_sdl3_app_event_push_remote_error(msg);
    if (origIOSDidFail != NULL) {
        origIOSDidFail(self, _cmd, app, error);
    }
}

static BOOL hookSelector(Class cls, SEL sel, IMP replacement, const char *types, IMP *outOrig) {
    Method existing = class_getInstanceMethod(cls, sel);
    if (existing != NULL) {
        IMP prev = method_getImplementation(existing);
        if (prev != replacement) {
            *outOrig = prev;
            if (!class_addMethod(cls, sel, replacement, method_getTypeEncoding(existing))) {
                method_setImplementation(existing, replacement);
            }
        }
        return NO;
    }
    *outOrig = NULL;
    class_addMethod(cls, sel, replacement, types);
    return YES;
}

void pxui_sdl3_app_hooks_install(void) {
    if (!NSThread.isMainThread) return;
    @autoreleasepool {
        UIApplication *app = [UIApplication sharedApplication];
        id<UIApplicationDelegate> delegate = app.delegate;
        if (delegate != nil) {
            Class cls = object_getClass(delegate);
            if (cls != hookedIOSDelegateClass) {
                BOOL added = NO;
                added |= hookSelector(cls, @selector(application:openURL:options:),
                    (IMP)pxui_ios_open_url, "B@:@@@", (IMP *)&origIOSOpenURL);
                if (class_getInstanceMethod(cls, @selector(handleURL:)) != NULL) {
                    hookSelector(cls, @selector(handleURL:),
                        (IMP)pxui_ios_handle_url, "v@:@", (IMP *)&origIOSHandleURL);
                }
                added |= hookSelector(cls, @selector(application:didRegisterForRemoteNotificationsWithDeviceToken:),
                    (IMP)pxui_ios_did_register_remote, "v@:@@", (IMP *)&origIOSDidRegister);
                added |= hookSelector(cls, @selector(application:didFailToRegisterForRemoteNotificationsWithError:),
                    (IMP)pxui_ios_did_fail_remote, "v@:@@", (IMP *)&origIOSDidFail);
                if (added) {
                    // UIApplication.delegate is non-owning (assign); hold a strong reference across re-assignment
                    // so UIKit refreshes its cached delegate selector table without freeing SDL's delegate.
                    retainedIOSDelegate = delegate;
                    app.delegate = nil;
                    app.delegate = delegate;
                }
                hookedIOSDelegateClass = cls;
            }
        }
        if (iosNotifDelegate == nil) {
            UNUserNotificationCenter *center = [UNUserNotificationCenter currentNotificationCenter];
            PXUIIOSNotificationDelegate *del = [PXUIIOSNotificationDelegate new];
            del.previous = center.delegate;
            center.delegate = del;
            iosNotifDelegate = del;
        }
    }
}

bool pxui_sdl3_set_menu_bar(const PxuiSDL3MenuBarMenu *menus, size_t menu_count,
    const PxuiSDL3MenuItem *items, size_t item_count) {
    (void)menus; (void)menu_count; (void)items; (void)item_count;
    return true;
}

bool pxui_sdl3_open_url(const char *url) {
    if (!NSThread.isMainThread) {
        SDL_SetError("open_url requires the main thread");
        return false;
    }
    if (url == NULL || url[0] == '\0') {
        SDL_SetError("URL must not be empty");
        return false;
    }
    @autoreleasepool {
        NSString *str = [NSString stringWithUTF8String:url];
        NSURL *nsurl = str ? [NSURL URLWithString:str] : nil;
        if (!nsurl || nsurl.scheme.length == 0) {
            SDL_SetError("invalid URL");
            return false;
        }
        [[UIApplication sharedApplication] openURL:nsurl options:@{} completionHandler:nil];
        return true;
    }
}

bool pxui_sdl3_request_notification_permission(void) {
    if (!NSThread.isMainThread) {
        SDL_SetError("request_notification_permission requires the main thread");
        return false;
    }
    @autoreleasepool {
        pxui_sdl3_app_hooks_install();
        UNAuthorizationOptions opts = UNAuthorizationOptionAlert
            | UNAuthorizationOptionSound
            | UNAuthorizationOptionBadge;
        [[UNUserNotificationCenter currentNotificationCenter]
            requestAuthorizationWithOptions:opts
                          completionHandler:^(BOOL granted, NSError *error) {
            pxui_sdl3_app_event_push_notification_permission(granted && error == nil);
        }];
        return true;
    }
}

bool pxui_sdl3_register_remote_notifications(void) {
    if (!NSThread.isMainThread) {
        SDL_SetError("register_remote_notifications requires the main thread");
        return false;
    }
    @autoreleasepool {
        pxui_sdl3_app_hooks_install();
        [[UIApplication sharedApplication] registerForRemoteNotifications];
        return true;
    }
}

bool pxui_sdl3_post_notification(const char *id, const char *title, const char *body, const char *url) {
    if (!NSThread.isMainThread) {
        SDL_SetError("post_notification requires the main thread");
        return false;
    }
    if (title == NULL || title[0] == '\0') {
        SDL_SetError("notification title must not be empty");
        return false;
    }
    @autoreleasepool {
        pxui_sdl3_app_hooks_install();
        UNMutableNotificationContent *content = [UNMutableNotificationContent new];
        NSString *nsTitle = [NSString stringWithUTF8String:title];
        if (!nsTitle) { SDL_SetError("invalid notification title"); return false; }
        content.title = nsTitle;
        if (body != NULL && body[0] != '\0') {
            NSString *nsBody = [NSString stringWithUTF8String:body];
            if (!nsBody) { SDL_SetError("invalid notification body"); return false; }
            content.body = nsBody;
        }
        content.sound = [UNNotificationSound defaultSound];
        if (url != NULL && url[0] != '\0') {
            NSString *nsUrl = [NSString stringWithUTF8String:url];
            if (!nsUrl) { SDL_SetError("invalid notification URL"); return false; }
            content.userInfo = @{ @"url": nsUrl };
        }
        NSString *ident = (id != NULL && id[0] != '\0')
            ? [NSString stringWithUTF8String:id]
            : NSUUID.UUID.UUIDString;
        if (!ident) ident = NSUUID.UUID.UUIDString;
        UNNotificationRequest *req = [UNNotificationRequest requestWithIdentifier:ident content:content trigger:nil];
        [[UNUserNotificationCenter currentNotificationCenter] addNotificationRequest:req withCompletionHandler:^(NSError *error) {
            (void)error;
        }];
        return true;
    }
}

#ifdef PXUI_SDL3_TEST_UTIL
@interface PXUITestNotificationResponse : NSObject
@property(nonatomic, strong) UNNotification *notification;
@end
@implementation PXUITestNotificationResponse
@end

bool pxui_sdl3_test_deliver_url(const char *url) {
    if (!NSThread.isMainThread || url == NULL || url[0] == '\0') return false;
    @autoreleasepool {
        pxui_sdl3_app_hooks_install();
        NSString *str = [NSString stringWithUTF8String:url];
        NSURL *nsurl = str ? [NSURL URLWithString:str] : nil;
        if (!nsurl) return false;
        UIApplication *app = [UIApplication sharedApplication];
        id<UIApplicationDelegate> delegate = app.delegate;
        if (delegate && [delegate respondsToSelector:@selector(application:openURL:options:)]) {
            return [delegate application:app openURL:nsurl options:@{}] ? true : false;
        }
        pxui_sdl3_app_event_push_url(url);
        return true;
    }
}

bool pxui_sdl3_test_deliver_notification_tap(const char *url) {
    if (!NSThread.isMainThread || url == NULL || url[0] == '\0') return false;
    @autoreleasepool {
        pxui_sdl3_app_event_push_url(url);
        return true;
    }
}

bool pxui_sdl3_test_deliver_notification_permission(bool granted) {
    if (!NSThread.isMainThread) return false;
    pxui_sdl3_app_event_push_notification_permission(granted);
    return true;
}

bool pxui_sdl3_test_deliver_remote_token(const uint8_t *bytes, size_t len) {
    if (!NSThread.isMainThread || (len > 0 && bytes == NULL)) return false;
    @autoreleasepool {
        pxui_sdl3_app_hooks_install();
        UIApplication *app = [UIApplication sharedApplication];
        id<UIApplicationDelegate> delegate = app.delegate;
        if (!delegate || ![delegate respondsToSelector:@selector(application:didRegisterForRemoteNotificationsWithDeviceToken:)]) {
            return false;
        }
        NSData *data = [NSData dataWithBytes:bytes length:len];
        [delegate application:app didRegisterForRemoteNotificationsWithDeviceToken:data];
        return true;
    }
}

bool pxui_sdl3_test_deliver_remote_error(const char *message) {
    if (!NSThread.isMainThread || message == NULL) return false;
    @autoreleasepool {
        pxui_sdl3_app_hooks_install();
        UIApplication *app = [UIApplication sharedApplication];
        id<UIApplicationDelegate> delegate = app.delegate;
        if (!delegate || ![delegate respondsToSelector:@selector(application:didFailToRegisterForRemoteNotificationsWithError:)]) {
            return false;
        }
        NSString *desc = [NSString stringWithUTF8String:message] ?: @"remote error";
        NSError *err = [NSError errorWithDomain:@"org.pxui.test" code:1 userInfo:@{ NSLocalizedDescriptionKey: desc }];
        [delegate application:app didFailToRegisterForRemoteNotificationsWithError:err];
        return true;
    }
}

bool pxui_sdl3_test_notification_delegate_active(void) {
    if (!NSThread.isMainThread) return false;
    @autoreleasepool {
        pxui_sdl3_app_hooks_install();
        UIApplication *app = [UIApplication sharedApplication];
        id<UIApplicationDelegate> delegate = app.delegate;
        id<UNUserNotificationCenterDelegate> notif = [UNUserNotificationCenter currentNotificationCenter].delegate;
        return delegate != nil
            && notif == iosNotifDelegate
            && [delegate respondsToSelector:@selector(application:openURL:options:)]
            && [delegate respondsToSelector:@selector(application:didRegisterForRemoteNotificationsWithDeviceToken:)]
            && [delegate respondsToSelector:@selector(application:didFailToRegisterForRemoteNotificationsWithError:)]
            && ([delegate respondsToSelector:@selector(application:configurationForConnectingSceneSession:options:)]
                || [delegate respondsToSelector:@selector(application:didFinishLaunchingWithOptions:)]);
    }
}

uint32_t pxui_sdl3_test_foreground_banners(void) {
    return atomic_load(&iosForegroundBanners);
}

bool pxui_sdl3_test_tap_last_presented_notification(void) {
    if (!NSThread.isMainThread || iosLastPresentedNotification == nil || iosNotifDelegate == nil) return false;
    @autoreleasepool {
        PXUITestNotificationResponse *fake = [PXUITestNotificationResponse new];
        fake.notification = iosLastPresentedNotification;
        __block BOOL completed = NO;
        [iosNotifDelegate userNotificationCenter:[UNUserNotificationCenter currentNotificationCenter]
                  didReceiveNotificationResponse:(UNNotificationResponse *)fake
                           withCompletionHandler:^{ completed = YES; }];
        return completed ? true : false;
    }
}

bool pxui_sdl3_test_trigger_menu_action(int64_t id) { (void)id; return false; }

bool pxui_sdl3_test_menu_item_state(int64_t id, int *enabled, int *checked,
    char *title_buf, size_t title_cap, char *key_buf, size_t key_cap, uint64_t *mods) {
    (void)id; (void)enabled; (void)checked; (void)title_buf; (void)title_cap;
    (void)key_buf; (void)key_cap; (void)mods;
    return false;
}
#endif
