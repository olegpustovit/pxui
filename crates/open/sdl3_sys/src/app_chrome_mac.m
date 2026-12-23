#import <AppKit/AppKit.h>
#import <UserNotifications/UserNotifications.h>
#import <objc/runtime.h>
#include <string.h>
#include "app_chrome.h"
#include "bridge.h"

#define MAX_MENU_BAR_MENUS 32
#define MAX_MENU_BAR_ITEMS 1024
#define MAX_MENU_DEPTH 4

@interface PXUIMacMenuTarget : NSObject
- (void)menuAction:(NSMenuItem *)sender;
@end

@implementation PXUIMacMenuTarget
- (void)menuAction:(NSMenuItem *)sender {
    pxui_sdl3_app_event_push_menu((int64_t)sender.tag);
}
@end

@interface PXUIMacNotificationDelegate : NSObject <UNUserNotificationCenterDelegate>
@property(nonatomic, weak) id<UNUserNotificationCenterDelegate> previous;
@end

@implementation PXUIMacNotificationDelegate
- (void)userNotificationCenter:(UNUserNotificationCenter *)center
       willPresentNotification:(UNNotification *)notification
         withCompletionHandler:(void (^)(UNNotificationPresentationOptions options))completionHandler {
    (void)center; (void)notification;
    if (@available(macOS 11.0, *)) {
        completionHandler(UNNotificationPresentationOptionBanner
            | UNNotificationPresentationOptionList
            | UNNotificationPresentationOptionSound);
    } else {
        completionHandler(UNNotificationPresentationOptionSound);
    }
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

@interface PXUIMacAppleEventHandler : NSObject
- (void)handleGetURL:(NSAppleEventDescriptor *)event withReply:(NSAppleEventDescriptor *)reply;
@end

@implementation PXUIMacAppleEventHandler
- (void)handleGetURL:(NSAppleEventDescriptor *)event withReply:(NSAppleEventDescriptor *)reply {
    (void)reply;
    NSString *urlString = [[event paramDescriptorForKeyword:keyDirectObject] stringValue];
    if (urlString.length > 0) {
        NSURL *url = [NSURL URLWithString:urlString];
        if (!url || !url.isFileURL) {
            pxui_sdl3_app_event_push_url(urlString.UTF8String);
        }
    }
}
@end

static PXUIMacMenuTarget *menuTarget;
static PXUIMacNotificationDelegate *notifDelegate;
static PXUIMacAppleEventHandler *aeHandler;
static id<NSApplicationDelegate> retainedMacDelegate;
static Class hookedDelegateClass;
static void (*origMacOpenURLs)(id, SEL, NSApplication *, NSArray<NSURL *> *);
static BOOL aeHandlerInstalled;

static void pxui_mac_open_urls(id self, SEL _cmd, NSApplication *application, NSArray<NSURL *> *urls) {
    NSMutableArray<NSURL *> *files = nil;
    for (NSURL *url in urls) {
        if (url.isFileURL) {
            if (!files) files = [NSMutableArray array];
            [files addObject:url];
        } else if (url.absoluteString.length > 0) {
            pxui_sdl3_app_event_push_url(url.absoluteString.UTF8String);
        }
    }
    if (files.count > 0 && origMacOpenURLs != NULL) {
        origMacOpenURLs(self, _cmd, application, files);
    }
}

static BOOL hasBundleIdentifier(void) {
    return NSBundle.mainBundle.bundleIdentifier.length > 0;
}

static void installNotificationDelegate(void) {
    if (!hasBundleIdentifier() || notifDelegate != nil) return;
    @try {
        UNUserNotificationCenter *center = [UNUserNotificationCenter currentNotificationCenter];
        PXUIMacNotificationDelegate *delegate = [PXUIMacNotificationDelegate new];
        delegate.previous = center.delegate;
        center.delegate = delegate;
        notifDelegate = delegate;
    } @catch (NSException *exception) {
        (void)exception;
    }
}

void pxui_sdl3_app_hooks_install(void) {
    if (!NSThread.isMainThread) return;
    @autoreleasepool {
        pxui_sdl3_keys_install();
        NSApplication *app = [NSApplication sharedApplication];
        id<NSApplicationDelegate> delegate = app.delegate;
        if (delegate != nil) {
            Class cls = object_getClass(delegate);
            if (cls != hookedDelegateClass) {
                SEL sel = @selector(application:openURLs:);
                Method existing = class_getInstanceMethod(cls, sel);
                if (existing != NULL) {
                    IMP prev = method_getImplementation(existing);
                    if (prev != (IMP)pxui_mac_open_urls) {
                        origMacOpenURLs = (void (*)(id, SEL, NSApplication *, NSArray<NSURL *> *))prev;
                        if (!class_addMethod(cls, sel, (IMP)pxui_mac_open_urls, method_getTypeEncoding(existing))) {
                            method_setImplementation(existing, (IMP)pxui_mac_open_urls);
                        }
                    }
                } else {
                    origMacOpenURLs = NULL;
                    class_addMethod(cls, sel, (IMP)pxui_mac_open_urls, "v@:@@");
                    retainedMacDelegate = delegate;
                    app.delegate = nil;
                    app.delegate = delegate;
                }
                hookedDelegateClass = cls;
            }
        } else if (!aeHandlerInstalled) {
            aeHandler = [PXUIMacAppleEventHandler new];
            [[NSAppleEventManager sharedAppleEventManager]
                setEventHandler:aeHandler
                    andSelector:@selector(handleGetURL:withReply:)
                  forEventClass:kInternetEventClass
                     andEventID:kAEGetURL];
            aeHandlerInstalled = YES;
        }
        installNotificationDelegate();
    }
}

static void parseShortcut(const char *raw, NSString **outKey, NSEventModifierFlags *outMods) {
    *outKey = @"";
    *outMods = 0;
    if (raw == NULL || raw[0] == '\0') return;
    NSString *src = [NSString stringWithUTF8String:raw];
    if (src.length == 0) return;

    NSEventModifierFlags mods = 0;
    NSMutableString *rest = [NSMutableString stringWithString:src];
    if ([rest containsString:@"⌘"]) { mods |= NSEventModifierFlagCommand; [rest replaceOccurrencesOfString:@"⌘" withString:@" " options:0 range:NSMakeRange(0, rest.length)]; }
    if ([rest containsString:@"⇧"]) { mods |= NSEventModifierFlagShift; [rest replaceOccurrencesOfString:@"⇧" withString:@" " options:0 range:NSMakeRange(0, rest.length)]; }
    if ([rest containsString:@"⌥"]) { mods |= NSEventModifierFlagOption; [rest replaceOccurrencesOfString:@"⌥" withString:@" " options:0 range:NSMakeRange(0, rest.length)]; }
    if ([rest containsString:@"⌃"]) { mods |= NSEventModifierFlagControl; [rest replaceOccurrencesOfString:@"⌃" withString:@" " options:0 range:NSMakeRange(0, rest.length)]; }

    NSCharacterSet *sep = [NSCharacterSet characterSetWithCharactersInString:@"+ "];
    NSArray<NSString *> *parts = [rest componentsSeparatedByCharactersInSet:sep];
    NSString *keyToken = nil;
    for (NSString *part in parts) {
        if (part.length == 0) continue;
        NSString *lower = part.lowercaseString;
        if ([lower isEqualToString:@"cmd"] || [lower isEqualToString:@"command"] || [lower isEqualToString:@"meta"] || [lower isEqualToString:@"super"]) {
            mods |= NSEventModifierFlagCommand;
        } else if ([lower isEqualToString:@"shift"]) {
            mods |= NSEventModifierFlagShift;
        } else if ([lower isEqualToString:@"alt"] || [lower isEqualToString:@"opt"] || [lower isEqualToString:@"option"]) {
            mods |= NSEventModifierFlagOption;
        } else if ([lower isEqualToString:@"ctrl"] || [lower isEqualToString:@"control"]) {
            mods |= NSEventModifierFlagControl;
        } else {
            keyToken = part;
        }
    }
    if (keyToken.length == 0) return;
    NSString *lowerKey = keyToken.lowercaseString;
    NSString *equiv = nil;
    if ([lowerKey isEqualToString:@"enter"] || [lowerKey isEqualToString:@"return"]) {
        equiv = @"\r";
    } else if ([lowerKey isEqualToString:@"escape"] || [lowerKey isEqualToString:@"esc"]) {
        equiv = @"\x1b";
    } else if ([lowerKey isEqualToString:@"tab"]) {
        equiv = @"\t";
    } else if ([lowerKey isEqualToString:@"backspace"] || [lowerKey isEqualToString:@"delete"]) {
        equiv = @"\x08";
    } else if ([lowerKey isEqualToString:@"space"]) {
        equiv = @" ";
    } else if ([lowerKey isEqualToString:@"up"]) {
        unichar ch = NSUpArrowFunctionKey;
        equiv = [NSString stringWithCharacters:&ch length:1];
    } else if ([lowerKey isEqualToString:@"down"]) {
        unichar ch = NSDownArrowFunctionKey;
        equiv = [NSString stringWithCharacters:&ch length:1];
    } else if ([lowerKey isEqualToString:@"left"]) {
        unichar ch = NSLeftArrowFunctionKey;
        equiv = [NSString stringWithCharacters:&ch length:1];
    } else if ([lowerKey isEqualToString:@"right"]) {
        unichar ch = NSRightArrowFunctionKey;
        equiv = [NSString stringWithCharacters:&ch length:1];
    } else if (lowerKey.length == 1) {
        equiv = lowerKey;
    } else {
        return;
    }
    *outKey = equiv;
    *outMods = mods;
}

static bool populateMenu(NSMenu *menu, const PxuiSDL3MenuItem *items, size_t item_count,
    uint32_t start, uint32_t len, unsigned depth) {
    if (depth > MAX_MENU_DEPTH) {
        SDL_SetError("menu nesting exceeds maximum depth");
        return false;
    }
    if ((size_t)start > item_count || (size_t)len > item_count - (size_t)start) {
        SDL_SetError("menu item span out of bounds");
        return false;
    }
    menu.autoenablesItems = NO;
    for (uint32_t i = 0; i < len; ++i) {
        const PxuiSDL3MenuItem *src = &items[start + i];
        if (src->separator != 0 || src->title == NULL || src->title[0] == '\0') {
            [menu addItem:[NSMenuItem separatorItem]];
            continue;
        }
        NSString *title = [NSString stringWithUTF8String:src->title];
        if (!title) {
            SDL_SetError("menu item title is not valid UTF-8");
            return false;
        }
        if (src->submenu_len > 0) {
            NSMenuItem *item = [[NSMenuItem alloc] initWithTitle:title action:nil keyEquivalent:@""];
            item.enabled = src->enabled != 0;
            NSMenu *sub = [[NSMenu alloc] initWithTitle:title];
            if (!populateMenu(sub, items, item_count, src->submenu_start, src->submenu_len, depth + 1)) {
                return false;
            }
            item.submenu = sub;
            [menu addItem:item];
        } else {
            NSString *key = @"";
            NSEventModifierFlags mods = 0;
            parseShortcut(src->shortcut, &key, &mods);
            NSMenuItem *item = [[NSMenuItem alloc] initWithTitle:title
                                                          action:@selector(menuAction:)
                                                   keyEquivalent:key];
            item.keyEquivalentModifierMask = mods;
            item.target = menuTarget;
            item.tag = (NSInteger)src->id;
            item.enabled = src->enabled != 0;
            item.state = src->checked != 0 ? NSControlStateValueOn : NSControlStateValueOff;
            [menu addItem:item];
        }
    }
    return true;
}

bool pxui_sdl3_set_menu_bar(const PxuiSDL3MenuBarMenu *menus, size_t menu_count,
    const PxuiSDL3MenuItem *items, size_t item_count) {
    if (!NSThread.isMainThread) {
        SDL_SetError("native menu bar requires the main thread");
        return false;
    }
    if (menu_count > MAX_MENU_BAR_MENUS || item_count > MAX_MENU_BAR_ITEMS) {
        SDL_SetError("menu bar exceeds item cap");
        return false;
    }
    if ((menu_count > 0 && menus == NULL) || (item_count > 0 && items == NULL)) {
        SDL_SetError("null menu bar descriptor");
        return false;
    }
    @autoreleasepool {
        [NSApplication sharedApplication];
        if (!menuTarget) menuTarget = [PXUIMacMenuTarget new];
        NSMenu *mainMenu = [[NSMenu alloc] initWithTitle:@""];
        mainMenu.autoenablesItems = NO;
        for (size_t i = 0; i < menu_count; ++i) {
            const PxuiSDL3MenuBarMenu *m = &menus[i];
            NSString *title = m->title ? [NSString stringWithUTF8String:m->title] : @"";
            if (!title) {
                SDL_SetError("menu title is not valid UTF-8");
                return false;
            }
            NSMenuItem *top = [[NSMenuItem alloc] initWithTitle:title action:nil keyEquivalent:@""];
            NSMenu *sub = [[NSMenu alloc] initWithTitle:title];
            if (!populateMenu(sub, items, item_count, m->item_start, m->item_len, 0)) {
                return false;
            }
            top.submenu = sub;
            [mainMenu addItem:top];
        }
        [NSApp setMainMenu:mainMenu];
        return true;
    }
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
        if (![[NSWorkspace sharedWorkspace] openURL:nsurl]) {
            SDL_SetError("NSWorkspace could not open URL");
            return false;
        }
        return true;
    }
}

bool pxui_sdl3_request_notification_permission(void) {
    if (!NSThread.isMainThread) {
        SDL_SetError("request_notification_permission requires the main thread");
        return false;
    }
    @autoreleasepool {
        if (!hasBundleIdentifier()) {
            SDL_SetError("local notifications require an application bundle");
            return false;
        }
        installNotificationDelegate();
        @try {
            UNAuthorizationOptions opts = UNAuthorizationOptionAlert
                | UNAuthorizationOptionSound
                | UNAuthorizationOptionBadge;
            [[UNUserNotificationCenter currentNotificationCenter]
                requestAuthorizationWithOptions:opts
                              completionHandler:^(BOOL granted, NSError *error) {
                pxui_sdl3_app_event_push_notification_permission(granted && error == nil);
            }];
            return true;
        } @catch (NSException *exception) {
            SDL_SetError("%s", exception.reason ? exception.reason.UTF8String : "notification center exception");
            return false;
        }
    }
}

bool pxui_sdl3_register_remote_notifications(void) {
    SDL_SetError("remote notifications are only supported on iOS");
    return false;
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
        if (!hasBundleIdentifier()) {
            SDL_SetError("local notifications require an application bundle");
            return false;
        }
        installNotificationDelegate();
        @try {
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
        } @catch (NSException *exception) {
            SDL_SetError("%s", exception.reason ? exception.reason.UTF8String : "notification center exception");
            return false;
        }
    }
}

#ifdef PXUI_SDL3_TEST_UTIL
static NSMenuItem *findItemByTag(NSMenu *menu, NSInteger tag) {
    for (NSMenuItem *item in menu.itemArray) {
        if (!item.isSeparatorItem && item.submenu == nil && item.tag == tag) return item;
        if (item.submenu != nil) {
            NSMenuItem *found = findItemByTag(item.submenu, tag);
            if (found != nil) return found;
        }
    }
    return nil;
}

bool pxui_sdl3_test_trigger_menu_action(int64_t id) {
    if (!NSThread.isMainThread) return false;
    @autoreleasepool {
        NSMenu *mainMenu = NSApp.mainMenu;
        if (!mainMenu) return false;
        NSMenuItem *item = findItemByTag(mainMenu, (NSInteger)id);
        if (!item || !item.enabled || !item.target || !item.action) return false;
        return [NSApp sendAction:item.action to:item.target from:item] ? true : false;
    }
}

bool pxui_sdl3_test_menu_item_state(int64_t id, int *enabled, int *checked,
    char *title_buf, size_t title_cap, char *key_buf, size_t key_cap, uint64_t *mods) {
    if (!NSThread.isMainThread) return false;
    @autoreleasepool {
        NSMenu *mainMenu = NSApp.mainMenu;
        if (!mainMenu) return false;
        NSMenuItem *item = findItemByTag(mainMenu, (NSInteger)id);
        if (!item) return false;
        if (enabled) *enabled = item.enabled ? 1 : 0;
        if (checked) *checked = item.state == NSControlStateValueOn ? 1 : 0;
        if (title_buf && title_cap > 0) {
            const char *t = item.title ? item.title.UTF8String : "";
            strncpy(title_buf, t, title_cap - 1);
            title_buf[title_cap - 1] = '\0';
        }
        if (key_buf && key_cap > 0) {
            const char *k = item.keyEquivalent ? item.keyEquivalent.UTF8String : "";
            strncpy(key_buf, k, key_cap - 1);
            key_buf[key_cap - 1] = '\0';
        }
        if (mods) *mods = (uint64_t)item.keyEquivalentModifierMask;
        return true;
    }
}

bool pxui_sdl3_test_deliver_url(const char *url) {
    if (!NSThread.isMainThread || url == NULL || url[0] == '\0') return false;
    @autoreleasepool {
        pxui_sdl3_app_hooks_install();
        NSString *str = [NSString stringWithUTF8String:url];
        NSURL *nsurl = str ? [NSURL URLWithString:str] : nil;
        if (!nsurl) return false;
        NSApplication *app = [NSApplication sharedApplication];
        id<NSApplicationDelegate> delegate = app.delegate;
        if (delegate && [delegate respondsToSelector:@selector(application:openURLs:)]) {
            [delegate application:app openURLs:@[nsurl]];
            return true;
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
    if (!NSThread.isMainThread) return false;
    pxui_sdl3_app_event_push_remote_token(bytes, len);
    return true;
}

bool pxui_sdl3_test_deliver_remote_error(const char *message) {
    if (!NSThread.isMainThread) return false;
    pxui_sdl3_app_event_push_remote_error(message);
    return true;
}

bool pxui_sdl3_test_notification_delegate_active(void) {
    return notifDelegate != nil;
}

uint32_t pxui_sdl3_test_foreground_banners(void) { return 0; }
bool pxui_sdl3_test_tap_last_presented_notification(void) { return false; }
#endif
