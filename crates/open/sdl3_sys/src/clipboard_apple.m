#include <TargetConditionals.h>
#include "bridge.h"
#if TARGET_OS_OSX
#import <AppKit/AppKit.h>
#else
#import <UIKit/UIKit.h>
#endif

// Transfer the original URLs so a sandboxed file worker can use their access grants.
void *pxui_sdl3_clipboard_file_urls(void) {
    @autoreleasepool {
#if TARGET_OS_OSX
        NSArray<NSURL *> *urls = [NSPasteboard.generalPasteboard readObjectsForClasses:@[NSURL.class]
            options:@{NSPasteboardURLReadingFileURLsOnlyKey: @YES}];
#else
        NSArray<NSURL *> *urls = UIPasteboard.generalPasteboard.URLs;
#endif
        NSMutableArray<NSURL *> *files = [NSMutableArray new];
        if (urls.count > 32) return NULL;
        for (NSURL *url in urls) {
            if ([url isKindOfClass:NSURL.class] && url.isFileURL) [files addObject:url];
        }
        return files.count ? (__bridge_retained void *)files : NULL;
    }
}

uint8_t *pxui_sdl3_clipboard_image(uint32_t format, size_t limit, size_t *len) {
    @autoreleasepool {
        NSArray<NSString *> *types = @[@"public.png", @"public.jpeg", @"public.tiff"];
        if (format >= types.count) return NULL;
#if TARGET_OS_OSX
        NSData *bytes = [NSPasteboard.generalPasteboard dataForType:types[format]];
#else
        NSData *bytes = [UIPasteboard.generalPasteboard dataForPasteboardType:types[format]];
#endif
        if (!bytes.length || bytes.length > limit) return NULL;
        uint8_t *out = SDL_malloc(bytes.length);
        if (!out) return NULL;
        *len = bytes.length;
        [bytes getBytes:out length:*len];
        return out;
    }
}
