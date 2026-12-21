#import <UIKit/UIKit.h>
#import <UserNotifications/UserNotifications.h>
#import <objc/runtime.h>
#include "app_chrome.h"
#include "bridge.h"

@interface PXUIIOSNotificationDelegate : NSObject <UNUserNotificationCenterDelegate>
@property(nonatomic, weak) id<UNUserNotificationCenterDelegate> previous;
@end

@implementation PXUIIOSNotificationDelegate
- (void)userNotificationCenter:(UNUserNotificationCenter *)center
       willPresentNotification:(UNNotification *)notification
         withCompletionHandler:(void (^)(UNNotificationPresentationOptions options))completionHandler {
    (void)center; (void)notification;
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
    completionHandler();
}
@end

static PXUIIOSNotificationDelegate *iosNotifDelegate;
static Class hookedIOSDelegateClass;
static BOOL (*origIOSOpenURL)(id, SEL, UIApplication *, NSURL *, NSDictionary<UIApplicationOpenURLOptionsKey, id> *);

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

void pxui_sdl3_app_hooks_install(void) {
    if (!NSThread.isMainThread) return;
    @autoreleasepool {
        UIApplication *app = [UIApplication sharedApplication];
        id<UIApplicationDelegate> delegate = app.delegate;
        if (delegate != nil) {
            Class cls = object_getClass(delegate);
            if (cls != hookedIOSDelegateClass) {
                SEL sel = @selector(application:openURL:options:);
                Method existing = class_getInstanceMethod(cls, sel);
                if (existing != NULL) {
                    IMP prev = method_getImplementation(existing);
                    if (prev != (IMP)pxui_ios_open_url) {
                        origIOSOpenURL = (BOOL (*)(id, SEL, UIApplication *, NSURL *, NSDictionary<UIApplicationOpenURLOptionsKey, id> *))prev;
                        if (!class_addMethod(cls, sel, (IMP)pxui_ios_open_url, method_getTypeEncoding(existing))) {
                            method_setImplementation(existing, (IMP)pxui_ios_open_url);
                        }
                    }
                } else {
                    origIOSOpenURL = NULL;
                    class_addMethod(cls, sel, (IMP)pxui_ios_open_url, "B@:@@@");
                    id<UIApplicationDelegate> retained = delegate;
                    app.delegate = nil;
                    app.delegate = retained;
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

bool pxui_sdl3_test_trigger_menu_action(int64_t id) {
    (void)id;
    return false;
}

bool pxui_sdl3_test_menu_item_state(int64_t id, int *enabled, int *checked,
    char *title_buf, size_t title_cap, char *key_buf, size_t key_cap, uint64_t *mods) {
    (void)id; (void)enabled; (void)checked; (void)title_buf; (void)title_cap;
    (void)key_buf; (void)key_cap; (void)mods;
    return false;
}
#endif
