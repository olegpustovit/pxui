#import <Foundation/Foundation.h>
#import <Metal/Metal.h>
#import <QuartzCore/CAMetalLayer.h>
#import <objc/runtime.h>
#include <TargetConditionals.h>
#include "frames.h"
#include <new>
#include <string.h>
#include <pthread.h>
#include <time.h>
#if TARGET_OS_IOS
#import <UIKit/UIKit.h>
#endif

namespace {
struct PXUIFramePipelines {
    id<MTLRenderPipelineState> fill;
    id<MTLRenderPipelineState> copy;
};

struct PXUIFrameWarmup {
    dispatch_group_t ready;
    id<MTLDevice> device;
};

static PXUIFramePipelines compileFramePipelines(id<MTLDevice> device) {
    // A fullscreen triangle for scissored clears and for copying the retained canvas.
    static NSString *const source = @"#include <metal_stdlib>\nusing namespace metal;\n"
        "struct V { float4 p [[position]]; };\n"
        "vertex V pxui_full(uint id [[vertex_id]]) { float2 q = float2((id << 1) & 2, id & 2); V v; v.p = float4(q * 2.0 - 1.0, 0.0, 1.0); return v; }\n"
        "fragment float4 pxui_fill(constant float4 &c [[buffer(0)]]) { return c; }\n"
        "fragment float4 pxui_copy(V v [[stage_in]], texture2d<float> t [[texture(0)]]) { return t.read(uint2(v.p.xy)); }\n";
    id<MTLLibrary> library = [device newLibraryWithSource:source options:nil error:nil];
    if (!library) return {};
    MTLRenderPipelineDescriptor *pipeline = [MTLRenderPipelineDescriptor new];
    pipeline.vertexFunction = [library newFunctionWithName:@"pxui_full"];
    pipeline.colorAttachments[0].pixelFormat = MTLPixelFormatBGRA8Unorm;
    pipeline.fragmentFunction = [library newFunctionWithName:@"pxui_fill"];
    id<MTLRenderPipelineState> fill = [device newRenderPipelineStateWithDescriptor:pipeline error:nil];
    pipeline.fragmentFunction = [library newFunctionWithName:@"pxui_copy"];
    id<MTLRenderPipelineState> copy = [device newRenderPipelineStateWithDescriptor:pipeline error:nil];
    return {fill, copy};
}

static pthread_mutex_t framePipelineLock = PTHREAD_MUTEX_INITIALIZER;
static uint64_t cachedPipelineDeviceID = 0;
static PXUIFramePipelines cachedPipelines = {};
static uint64_t pendingPipelineDeviceID = 0;
static dispatch_group_t pendingPipelineGroup = nil;

static bool loadCachedFramePipelines(id<MTLDevice> device, PXUIFramePipelines *out) {
    if (!device) return false;
    const uint64_t reg = device.registryID;
    pthread_mutex_lock(&framePipelineLock);
    bool hit = (cachedPipelineDeviceID == reg && cachedPipelines.fill && cachedPipelines.copy);
    if (hit && out) *out = cachedPipelines;
    pthread_mutex_unlock(&framePipelineLock);
    return hit;
}

static void startFramePipelinesCompile(id<MTLDevice> device) {
    if (!device) return;
    const uint64_t reg = device.registryID;
    pthread_mutex_lock(&framePipelineLock);
    if ((cachedPipelineDeviceID == reg && cachedPipelines.fill && cachedPipelines.copy) ||
        (pendingPipelineGroup != nil && pendingPipelineDeviceID == reg)) {
        pthread_mutex_unlock(&framePipelineLock);
        return;
    }
    dispatch_group_t group = dispatch_group_create();
    pendingPipelineDeviceID = reg;
    pendingPipelineGroup = group;
    pthread_mutex_unlock(&framePipelineLock);
    dispatch_group_async(group, dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), ^{
        @autoreleasepool {
            PXUIFramePipelines compiled = compileFramePipelines(device);
            pthread_mutex_lock(&framePipelineLock);
            if (compiled.fill && compiled.copy) {
                cachedPipelineDeviceID = reg;
                cachedPipelines = compiled;
            }
            if (pendingPipelineGroup == group) {
                pendingPipelineGroup = nil;
                pendingPipelineDeviceID = 0;
            }
            pthread_mutex_unlock(&framePipelineLock);
        }
    });
}

static PXUIFramePipelines resolveFramePipelines(id<MTLDevice> device) {
    if (!device) return {};
    const uint64_t reg = device.registryID;
    PXUIFramePipelines out = {};
    dispatch_group_t waitGroup = nil;
    pthread_mutex_lock(&framePipelineLock);
    if (cachedPipelineDeviceID == reg && cachedPipelines.fill && cachedPipelines.copy) {
        out = cachedPipelines;
        pthread_mutex_unlock(&framePipelineLock);
        return out;
    }
    if (pendingPipelineGroup != nil && pendingPipelineDeviceID == reg) {
        waitGroup = pendingPipelineGroup;
    }
    pthread_mutex_unlock(&framePipelineLock);
    if (waitGroup != nil) {
        dispatch_group_wait(waitGroup, DISPATCH_TIME_FOREVER);
        if (loadCachedFramePipelines(device, &out)) return out;
    }
    out = compileFramePipelines(device);
    if (out.fill && out.copy) {
        pthread_mutex_lock(&framePipelineLock);
        cachedPipelineDeviceID = reg;
        cachedPipelines = out;
        pthread_mutex_unlock(&framePipelineLock);
    }
    return out;
}

struct PXUIMetalFrames {
    CAMetalLayer *layer;
    id<MTLDevice> device;
    id<MTLCommandQueue> queue;
    MTLRenderPassDescriptor *pass;
    id<MTLCommandBuffer> pending[3];
    uint64_t serials[3];
    uint64_t serial;
    uint64_t completed;
    id<CAMetalDrawable> drawable;
    id<MTLCommandBuffer> commands;
    id<MTLRenderCommandEncoder> encoder;
    bool direct;
    // One-shot readback (`rays_metal_frames_capture`): the next submit also copies its drawable here.
    bool capture;
    id<MTLBuffer> captureBuffer;
    id<MTLCommandBuffer> captured;
    uint32_t captureWidth;
    uint32_t captureHeight;
    // Damage-limited frames draw into `canvas`, which keeps the last frame; `copy` puts it on the fresh drawable.
    id<MTLTexture> canvas;
    bool canvasValid;
    id<MTLTexture> checkedCanvas;
    id<MTLTexture> referenceCanvas;
    uint32_t width;
    uint32_t height;
    id<MTLRenderPipelineState> fill;
    id<MTLRenderPipelineState> copy;
    MTLRenderPassDescriptor *present;
    __weak id<MTLTexture> presentTextures[4];
    size_t nextPresentTexture;
    id presentColorSpace;
#if TARGET_OS_IOS
    id pauseObserver;
    id resumeObserver;
    bool suspended;
    bool failed;
#endif
};
}

#if TARGET_OS_OSX
void *rays_metal_frames_warmup(void) {
    auto *warmup = new (std::nothrow) PXUIFrameWarmup{};
    if (!warmup) return NULL;
    warmup->ready = dispatch_group_create();
    dispatch_group_async(warmup->ready, dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), ^{
        @autoreleasepool {
            warmup->device = MTLCreateSystemDefaultDevice();
            if (warmup->device) {
                startFramePipelinesCompile(warmup->device);
            }
        }
    });
    return warmup;
}
#endif

void rays_metal_frames_wait_warmup(void *raw) {
    auto *warmup = static_cast<PXUIFrameWarmup *>(raw);
    dispatch_group_wait(warmup->ready, DISPATCH_TIME_FOREVER);
}

void rays_metal_frames_end_warmup(void *raw) {
    rays_metal_frames_wait_warmup(raw);
    delete static_cast<PXUIFrameWarmup *>(raw);
}

int rays_metal_frames_can_draw(void *raw) {
    if (!NSThread.isMainThread || !raw) return 0;
#if TARGET_OS_IOS
    PXUIMetalFrames *frames = static_cast<PXUIMetalFrames *>(raw);
    return !frames->suspended && UIApplication.sharedApplication.applicationState == UIApplicationStateActive;
#else
    return 1;
#endif
}

void *rays_metal_frames_create(void *layerPointer, void *devicePointer, void *queuePointer, bool direct) {
    @autoreleasepool {
        if (![NSThread isMainThread] || !layerPointer || !devicePointer || !queuePointer) return NULL;
        PXUIMetalFrames *frames = new (std::nothrow) PXUIMetalFrames{};
        if (!frames) return NULL;
        frames->layer = (__bridge CAMetalLayer *)layerPointer;
        frames->device = (__bridge id<MTLDevice>)devicePointer;
        frames->queue = (__bridge id<MTLCommandQueue>)queuePointer;
        frames->layer.device = frames->device;
        frames->layer.pixelFormat = MTLPixelFormatBGRA8Unorm;
        frames->layer.framebufferOnly = YES;
        frames->direct = direct;
        frames->layer.maximumDrawableCount = direct ? 2 : 3;
#if TARGET_OS_OSX
        frames->layer.displaySyncEnabled = YES;
#endif
        frames->pass = [MTLRenderPassDescriptor new];
        frames->present = [MTLRenderPassDescriptor new];
        frames->present.colorAttachments[0].loadAction = MTLLoadActionDontCare;
        frames->present.colorAttachments[0].storeAction = MTLStoreActionStore;
        if (!direct) {
            PXUIFramePipelines pipelines = {};
            if (loadCachedFramePipelines(frames->device, &pipelines)) {
                frames->fill = pipelines.fill;
                frames->copy = pipelines.copy;
            } else {
                // Overlap Metal shader compilation with Renderer::new and first UI frame build.
                startFramePipelinesCompile(frames->device);
            }
        }
#if TARGET_OS_IOS
        frames->suspended = UIApplication.sharedApplication.applicationState != UIApplicationStateActive;
        frames->pauseObserver = [NSNotificationCenter.defaultCenter addObserverForName:UIApplicationWillResignActiveNotification object:nil queue:nil usingBlock:^(NSNotification *) {
            frames->suspended = true;
            rays_metal_frames_cancel(frames);
            if (!rays_metal_frames_wait(frames)) frames->failed = true;
            // An acquired but unsubmitted serial has no remaining GPU work after this drain.
            frames->completed = frames->serial;
        }];
        frames->resumeObserver = [NSNotificationCenter.defaultCenter addObserverForName:UIApplicationDidBecomeActiveNotification object:nil queue:nil usingBlock:^(NSNotification *) {
            frames->suspended = false;
        }];
#endif
        return frames;
    }
}

int rays_metal_frames_begin(void *raw, uint32_t width, uint32_t height) {
    @autoreleasepool {
        PXUIMetalFrames *frames = static_cast<PXUIMetalFrames *>(raw);
        if (![NSThread isMainThread] || frames->commands || !width || !height) return -1;
#if TARGET_OS_IOS
        if (frames->failed) return -1;
        if (!rays_metal_frames_can_draw(frames)) return 0;
#endif
        const NSUInteger slot = frames->serial % 3;
        [frames->pending[slot] waitUntilCompleted];
        for (NSUInteger i = 0; i < 3; ++i) {
            id<MTLCommandBuffer> previous = frames->pending[i];
            if (previous.status < MTLCommandBufferStatusCompleted) continue;
            if (i != slot && previous.status != MTLCommandBufferStatusError) continue;
            if (i != slot) [previous waitUntilCompleted];
            frames->completed = MAX(frames->completed, frames->serials[i]);
            frames->pending[i] = nil;
            if (previous.status == MTLCommandBufferStatusError) {
                frames->canvasValid = false;
                return -1;
            }
        }
        const CGSize size = CGSizeMake(width, height);
        if (!CGSizeEqualToSize(frames->layer.drawableSize, size) ||
            frames->width != width || frames->height != height) {
            frames->layer.drawableSize = size;
        }
        // This host's renderer and copy pipelines both target BGRA8Unorm.
        if (frames->layer.pixelFormat != MTLPixelFormatBGRA8Unorm) {
            frames->layer.pixelFormat = MTLPixelFormatBGRA8Unorm;
        }
        frames->commands = [frames->queue commandBuffer];
        if (!frames->commands) return -1;
        frames->width = width;
        frames->height = height;
        frames->serial++;
        return 1;
    }
}

uint64_t rays_metal_frames_serial(void *raw) { return (static_cast<PXUIMetalFrames *>(raw))->serial; }
uint64_t rays_metal_frames_completed(void *raw) { return (static_cast<PXUIMetalFrames *>(raw))->completed; }
void *rays_metal_frames_commands(void *raw) { return (__bridge void *)(static_cast<PXUIMetalFrames *>(raw))->commands; }

void *rays_metal_frames_pass(void *raw, double red, double green, double blue, const uint32_t (*rects)[4], uint32_t count, uint32_t *partial) {
    @autoreleasepool {
        PXUIMetalFrames *frames = static_cast<PXUIMetalFrames *>(raw);
        if (![NSThread isMainThread] || !frames->commands || frames->encoder) return NULL;
        const NSUInteger w = frames->width, h = frames->height;
        if (frames->direct) {
            if (!frames->drawable || count) return NULL;
            auto *color = frames->pass.colorAttachments[0];
            color.texture = frames->drawable.texture;
            color.loadAction = MTLLoadActionClear;
            color.storeAction = MTLStoreActionStore;
            color.clearColor = MTLClearColorMake(red, green, blue, 1);
            frames->encoder = [frames->commands renderCommandEncoderWithDescriptor:frames->pass];
            color.texture = nil;
            *partial = 0;
            return (__bridge void *)frames->encoder;
        }
        if (!frames->canvas || frames->canvas.width != w || frames->canvas.height != h) {
            MTLTextureDescriptor *d = [MTLTextureDescriptor texture2DDescriptorWithPixelFormat:frames->layer.pixelFormat
                width:w height:h mipmapped:NO];
            d.usage = MTLTextureUsageRenderTarget | MTLTextureUsageShaderRead;
            d.storageMode = MTLStorageModePrivate;
            frames->canvas = [frames->device newTextureWithDescriptor:d];
            frames->canvasValid = false;
            if (!frames->canvas) return NULL;
        }
        *partial = frames->canvasValid && count <= 8 ? count : 0;
        for (uint32_t i = 0; i < *partial; ++i) {
            const auto &r = rects[i];
            if (!r[2] || !r[3] || (uint64_t)r[0] + r[2] > w || (uint64_t)r[1] + r[3] > h
                || (r[2] == w && r[3] == h)) {
                *partial = 0;
            }
        }
        MTLRenderPassColorAttachmentDescriptor *color = frames->pass.colorAttachments[0];
        color.texture = frames->canvas;
        color.loadAction = *partial ? MTLLoadActionLoad : MTLLoadActionClear;
        color.storeAction = MTLStoreActionStore;
        color.clearColor = MTLClearColorMake(red, green, blue, 1);
        frames->encoder = [frames->commands renderCommandEncoderWithDescriptor:frames->pass];
        if (frames->encoder && *partial) rays_metal_frames_scissor(raw, rects[0]);
        frames->canvasValid = frames->encoder != nil;
        return (__bridge void *)frames->encoder;
    }
}

void *rays_metal_frames_end_pass(void *raw) {
    PXUIMetalFrames *frames = static_cast<PXUIMetalFrames *>(raw);
    if (![NSThread isMainThread] || !frames->encoder) return NULL;
    [frames->encoder endEncoding];
    frames->encoder = nil;
    return (__bridge void *)frames->canvas;
}

void *rays_metal_frames_resume_pass(void *raw) {
    @autoreleasepool {
        PXUIMetalFrames *frames = static_cast<PXUIMetalFrames *>(raw);
        if (![NSThread isMainThread] || !frames->commands || !frames->canvas || frames->encoder) return NULL;
        frames->pass.colorAttachments[0].loadAction = MTLLoadActionLoad;
        frames->encoder = [frames->commands renderCommandEncoderWithDescriptor:frames->pass];
        return (__bridge void *)frames->encoder;
    }
}

void rays_metal_frames_scissor(void *raw, const uint32_t rect[4]) {
    PXUIMetalFrames *frames = static_cast<PXUIMetalFrames *>(raw);
    if (!frames->encoder || !rect[2] || !rect[3] ||
        (uint64_t)rect[0] + rect[2] > frames->canvas.width || (uint64_t)rect[1] + rect[3] > frames->canvas.height) return;
    const MTLClearColor color = frames->pass.colorAttachments[0].clearColor;
    const float panel[4] = {(float)color.red, (float)color.green, (float)color.blue, 1};
    if (!frames->fill) {
        auto pipelines = resolveFramePipelines(frames->device);
        frames->fill = pipelines.fill;
        frames->copy = pipelines.copy;
        if (!frames->fill) return;
    }
    [frames->encoder setScissorRect:(MTLScissorRect){rect[0], rect[1], rect[2], rect[3]}];
    [frames->encoder setRenderPipelineState:frames->fill];
    [frames->encoder setFragmentBytes:panel length:sizeof panel atIndex:0];
    [frames->encoder drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:3];
}

void rays_metal_frames_cancel(void *raw) {
    PXUIMetalFrames *frames = static_cast<PXUIMetalFrames *>(raw);
    [frames->encoder endEncoding];
    frames->encoder = nil;
    frames->commands = nil;
    frames->drawable = nil;
    frames->pass.colorAttachments[0].texture = nil;
    if (frames->checkedCanvas) {
        frames->referenceCanvas = frames->canvas;
        frames->canvas = frames->checkedCanvas;
        frames->checkedCanvas = nil;
    }
    frames->canvasValid = false;
}

static bool displayLinkOwns(CAMetalLayer *layer) {
    return objc_getAssociatedObject(layer, sel_registerName("pxuiDisplayLinkOwner")) != nil;
}

int rays_metal_frames_acquire(void *raw, uint64_t *wait_ns) {
    @autoreleasepool {
        PXUIMetalFrames *frames = static_cast<PXUIMetalFrames *>(raw);
        if (![NSThread isMainThread]) return -1;
#if TARGET_OS_IOS
        if (frames->failed) return -1;
        if (!rays_metal_frames_can_draw(frames)) return 0;
#endif
        if (!frames->commands || (!frames->direct && !frames->canvasValid)) return -1;
        [frames->encoder endEncoding];
        frames->encoder = nil;
        const uint64_t started = clock_gettime_nsec_np(CLOCK_UPTIME_RAW);
        const bool linkOwned = displayLinkOwns(frames->layer);
        // A linked capture reads the canvas and leaves the loan available for normal drawing.
        if (linkOwned && frames->capture) {
            *wait_ns = 0;
            return 0;
        }
        const void *key = (const void *)sel_registerName("pxuiDisplayLinkDrawable");
        id<CAMetalDrawable> drawable = objc_getAssociatedObject(frames->layer, key);
        if (drawable) objc_setAssociatedObject(frames->layer, key, nil, OBJC_ASSOCIATION_RETAIN_NONATOMIC);
        if (!drawable && !linkOwned) drawable = [frames->layer nextDrawable];
        *wait_ns = clock_gettime_nsec_np(CLOCK_UPTIME_RAW) - started;
        id<MTLTexture> texture = drawable.texture;
        if (!frames->commands || texture.width != frames->width || texture.height != frames->height ||
            texture.pixelFormat != frames->layer.pixelFormat || texture.framebufferOnly != frames->layer.framebufferOnly) {
            return 0;
        }
        frames->drawable = drawable;
        return 1;
    }
}

uint32_t rays_metal_frames_present_slot(void *raw) {
    auto *frames = static_cast<PXUIMetalFrames *>(raw);
    id<MTLTexture> texture = frames->drawable.texture;
    if (!texture) return UINT32_MAX;
    id colorSpace = (__bridge id)frames->layer.colorspace;
    bool reset = frames->presentColorSpace != colorSpace;
    frames->presentColorSpace = colorSpace;
    uint32_t slot = 0;
    while (slot < 4 && frames->presentTextures[slot] != texture) ++slot;
    if (slot == 4) {
        slot = frames->nextPresentTexture++ % 4;
        frames->presentTextures[slot] = texture;
        reset = true;
    }
    return slot | (reset ? 4 : 0);
}

// Begin with the retained canvas. The portable renderer can append the promoted runs in this
// same encoder before submit, so no intermediate full-size composite target is necessary.
void *rays_metal_frames_present(void *raw, bool compositeOnly, const uint32_t (*rects)[4], size_t count) {
    @autoreleasepool {
        auto *frames = static_cast<PXUIMetalFrames *>(raw);
        if (!NSThread.isMainThread || !frames->commands || !frames->drawable || frames->encoder) return NULL;
        auto *color = frames->present.colorAttachments[0];
        color.loadAction = count ? MTLLoadActionLoad : MTLLoadActionDontCare;
        color.texture = frames->drawable.texture;
        frames->encoder = [frames->commands renderCommandEncoderWithDescriptor:frames->present];
        color.texture = nil;
        if (!frames->copy) {
            auto pipelines = resolveFramePipelines(frames->device);
            frames->fill = pipelines.fill;
            frames->copy = pipelines.copy;
            if (!frames->copy) {
                [frames->encoder endEncoding];
                frames->encoder = nil;
                return NULL;
            }
        }
        frames->encoder.label = compositeOnly ? @"Render Command 1 pxui composite only" : @"Render Command 1 pxui present full";
        [frames->encoder setRenderPipelineState:frames->copy];
        [frames->encoder setFragmentTexture:frames->canvas atIndex:0];
        if (count) {
            for (size_t i = 0; i < count; ++i) {
                const auto &r = rects[i];
                [frames->encoder setScissorRect:(MTLScissorRect){r[0], r[1], r[2], r[3]}];
                [frames->encoder drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:3];
            }
        } else {
            [frames->encoder drawPrimitives:MTLPrimitiveTypeTriangle vertexStart:0 vertexCount:3];
        }
        return (__bridge void *)frames->encoder;
    }
}

static bool captureTexture(PXUIMetalFrames *frames, id<MTLTexture> texture) {
    const NSUInteger width = texture.width, height = texture.height, bytes = width * height * 4;
    if (frames->captureBuffer.length < bytes)
        frames->captureBuffer = [frames->device newBufferWithLength:bytes options:MTLResourceStorageModeShared];
    if (!frames->captureBuffer) return false;
    id<MTLBlitCommandEncoder> blit = [frames->commands blitCommandEncoder];
    if (!blit) return false;
    [blit copyFromTexture:texture sourceSlice:0 sourceLevel:0 sourceOrigin:MTLOriginMake(0, 0, 0)
               sourceSize:MTLSizeMake(width, height, 1) toBuffer:frames->captureBuffer
        destinationOffset:0 destinationBytesPerRow:width * 4 destinationBytesPerImage:0];
    [blit endEncoding];
    frames->captured = frames->commands;
    frames->captureWidth = (uint32_t)texture.width;
    frames->captureHeight = (uint32_t)texture.height;
    return true;
}

int rays_metal_frames_submit(void *raw, bool inTransaction) {
    @autoreleasepool {
        PXUIMetalFrames *frames = static_cast<PXUIMetalFrames *>(raw);
        if (![NSThread isMainThread]) return -1;
#if TARGET_OS_IOS
        if (frames->failed) return -1;
        if (!rays_metal_frames_can_draw(frames)) return 0;
#endif
        const bool displayed = frames->drawable != nil;
        if (!frames->commands || (frames->direct ? !displayed : !frames->canvasValid)) return -1;
        const NSUInteger slot = (frames->serial - 1) % 3;
        if (displayed) {
            if (!frames->encoder) return -1;
            [frames->encoder endEncoding];
            frames->encoder = nil;
            if (frames->capture && !captureTexture(frames, frames->drawable.texture)) return -1;
            if (!inTransaction) [frames->commands presentDrawable:frames->drawable];
        } else if (frames->capture && displayLinkOwns(frames->layer) && !captureTexture(frames, frames->canvas)) {
            return -1;
        }
        [frames->commands commit];
        if (displayed && inTransaction) {
            [frames->commands waitUntilScheduled];
            [frames->drawable present];
        }
        frames->pending[slot] = frames->commands;
        frames->serials[slot] = frames->serial;
        frames->commands = nil;
        frames->drawable = nil;
        frames->pass.colorAttachments[0].texture = nil;
        return displayed ? 1 : 0;
    }
}

int rays_metal_frames_capture(void *raw, int on) {
    PXUIMetalFrames *frames = static_cast<PXUIMetalFrames *>(raw);
    if (![NSThread isMainThread] || frames->commands) return -1;
    frames->capture = on != 0;
    if (frames->capture) frames->captured = nil;
    if (!displayLinkOwns(frames->layer)) frames->layer.framebufferOnly = !frames->capture;
    return 1;
}

int rays_metal_frames_read(void *raw, uint8_t *out, size_t length, uint32_t *width, uint32_t *height) {
    @autoreleasepool {
        PXUIMetalFrames *frames = static_cast<PXUIMetalFrames *>(raw);
        if (![NSThread isMainThread]) return -1;
        if (!frames->captured) return 0;
        *width = frames->captureWidth;
        *height = frames->captureHeight;
        const size_t bytes = (size_t)frames->captureWidth * frames->captureHeight * 4;
        if (!out) return 1;
        if (length != bytes) return -1;
        [frames->captured waitUntilCompleted];
        const bool failed = frames->captured.status == MTLCommandBufferStatusError;
        frames->captured = nil;
        if (failed) return -1;
        memcpy(out, frames->captureBuffer.contents, bytes);
        return 1;
    }
}

int rays_metal_frames_begin_canvas_check(void *raw) {
    PXUIMetalFrames *frames = static_cast<PXUIMetalFrames *>(raw);
    if (![NSThread isMainThread] || !frames->canvasValid || frames->checkedCanvas || frames->captured) return 0;
    if (rays_metal_frames_begin(raw, frames->width, frames->height) != 1) return 0;
    frames->checkedCanvas = frames->canvas;
    frames->canvas = frames->referenceCanvas;
    frames->referenceCanvas = nil;
    frames->canvasValid = false;
    return 1;
}

int rays_metal_frames_end_canvas_check(void *raw) {
    @autoreleasepool {
        PXUIMetalFrames *frames = static_cast<PXUIMetalFrames *>(raw);
        if (![NSThread isMainThread] || !frames->checkedCanvas || !frames->canvasValid ||
            !rays_metal_frames_end_pass(raw)) return -1;
        const NSUInteger width = frames->width, height = frames->height;
        const NSUInteger bytes = width * height * 4;
        if (frames->captureBuffer.length < bytes * 2)
            frames->captureBuffer = [frames->device newBufferWithLength:bytes * 2 options:MTLResourceStorageModeShared];
        if (!frames->captureBuffer) return -1;
        id<MTLCommandBuffer> commands = frames->commands;
        id<MTLBlitCommandEncoder> blit = [commands blitCommandEncoder];
        if (!blit) return -1;
        id<MTLTexture> sources[] = {frames->checkedCanvas, frames->canvas};
        for (NSUInteger i = 0; i < 2; ++i) {
            [blit copyFromTexture:sources[i] sourceSlice:0 sourceLevel:0 sourceOrigin:MTLOriginMake(0, 0, 0)
                       sourceSize:MTLSizeMake(width, height, 1) toBuffer:frames->captureBuffer
                destinationOffset:i * bytes destinationBytesPerRow:width * 4 destinationBytesPerImage:0];
        }
        [blit endEncoding];
        // No drawable was acquired. Submit on the same queue to order readback after the damage pass.
        if (rays_metal_frames_submit(raw, false) != 0) return -1;
        [commands waitUntilCompleted];
        frames->referenceCanvas = frames->canvas;
        frames->canvas = frames->checkedCanvas;
        frames->checkedCanvas = nil;
        if (commands.status != MTLCommandBufferStatusCompleted) return -1;
        const auto *pixels = static_cast<const uint8_t *>(frames->captureBuffer.contents);
        return memcmp(pixels, pixels + bytes, bytes) == 0 ? 1 : 0;
    }
}

int rays_metal_frames_wait(void *raw) {
    @autoreleasepool {
        PXUIMetalFrames *frames = static_cast<PXUIMetalFrames *>(raw);
        BOOL success = YES;
#if TARGET_OS_IOS
        if (frames->failed) success = NO;
#endif
        for (NSUInteger i = 0; i < 3; i++) {
            [frames->pending[i] waitUntilCompleted];
            if (frames->pending[i].status == MTLCommandBufferStatusError) {
                success = NO;
                frames->canvasValid = false;
            }
            frames->completed = MAX(frames->completed, frames->serials[i]);
            frames->pending[i] = nil;
        }
        return success ? 1 : 0;
    }
}

void rays_metal_frames_destroy(void *raw) {
    @autoreleasepool {
        PXUIMetalFrames *frames = static_cast<PXUIMetalFrames *>(raw);
#if TARGET_OS_IOS
        [NSNotificationCenter.defaultCenter removeObserver:frames->pauseObserver];
        [NSNotificationCenter.defaultCenter removeObserver:frames->resumeObserver];
#endif
        [frames->encoder endEncoding];
        frames->encoder = nil;
        rays_metal_frames_wait(frames);
        delete frames;
    }
}

bool rays_metal_frames_purge_surface(void *raw) {
    @autoreleasepool {
        auto *frames = static_cast<PXUIMetalFrames *>(raw);
        if (!NSThread.isMainThread || frames->commands || !rays_metal_frames_wait(raw)) return false;
        frames->canvas = nil;
        frames->canvasValid = false;
        frames->referenceCanvas = nil;
        frames->captureBuffer = nil;
        frames->captured = nil;
        for (auto &texture : frames->presentTextures) texture = nil;
        return true;
    }
}

#ifdef PXUI_METAL_TEST_UTIL
extern "C" bool rays_metal_frames_test_link_state(void *raw, bool *loan) {
    const auto *frames = static_cast<PXUIMetalFrames *>(raw);
    *loan = objc_getAssociatedObject(frames->layer, sel_registerName("pxuiDisplayLinkDrawable")) != nil;
    return displayLinkOwns(frames->layer);
}
#endif
