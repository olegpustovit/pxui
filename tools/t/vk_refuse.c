/* A Vulkan layer for tests that stands in for a card without memory: it refuses calls instead of making them.
 * $VK_REFUSE_DIR/refuse holds "NAME AFTER COUNT": of the calls of NAME (vkQueueSubmit2, vkAllocateMemory...) from the
 * time the file says something new, AFTER go through and the next COUNT are refused. $VK_REFUSE_DIR/calls gets a line for
 * every call of a hooked name, "NAME ok" or "NAME refused", and "vkFreeMemory ok" for each block given back.
 *
 * It also keeps what the app may know of its submits: a timeline value counts as reached once a wait or a look has said so.
 * With $VK_REFUSE_DIR/busy there, a look says no more than was known, as of a GPU that is still at it. A pipeline destroyed
 * while a submit is not known to be done adds "early ok" to the calls: the card could be reading it.
 * Nothing of the card's is used up. Built and pointed at by the test that uses it; needs only vulkan_core.h's types. */
#include <fcntl.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
#include <pthread.h>
#include <vulkan/vulkan_core.h>

/* The loader's layer interface (vk_layer.h), as far as this uses it. */
typedef struct Link { struct Link *pNext; PFN_vkGetInstanceProcAddr instance; PFN_vkGetDeviceProcAddr device; } Link;
typedef struct Chain { VkStructureType sType; const void *pNext; int function; union { Link *pLayerInfo; void *other[2]; } u; } Chain;
typedef struct Negotiate { int sType; void *pNext; uint32_t version; PFN_vkGetInstanceProcAddr instance; PFN_vkGetDeviceProcAddr device; void *physical; } Negotiate;

static PFN_vkGetInstanceProcAddr next_instance;
static PFN_vkGetDeviceProcAddr next_device;
static pthread_mutex_t lock = PTHREAD_MUTEX_INITIALIZER;
static char said[128];
static unsigned long seen;

static void note(const char *name, const char *what) {
    const char *dir = getenv("VK_REFUSE_DIR");
    if (!dir) return;
    char path[512], line[128];
    snprintf(path, sizeof path, "%s/calls", dir);
    int fd = open(path, O_WRONLY | O_CREAT | O_APPEND | O_CLOEXEC, 0600);
    if (fd < 0) return;
    int n = snprintf(line, sizeof line, "%s %s\n", name, what);
    if (write(fd, line, n) != n) perror("vk_refuse");
    close(fd);
}
/* Whether this call of `name` is one to refuse; it is noted either way. */
static int refused(const char *name) {
    const char *dir = getenv("VK_REFUSE_DIR");
    int no = 0;
    pthread_mutex_lock(&lock);
    if (dir) {
        char path[512], now[128] = {0}, which[64];
        unsigned long after, count;
        snprintf(path, sizeof path, "%s/refuse", dir);
        int fd = open(path, O_RDONLY | O_CLOEXEC);
        if (fd >= 0) { if (read(fd, now, sizeof now - 1) < 0) now[0] = 0; close(fd); }
        if (strcmp(now, said)) { memcpy(said, now, sizeof said); seen = 0; }
        if (sscanf(now, "%63s %lu %lu", which, &after, &count) == 3 && !strcmp(which, name)) {
            no = seen >= after && seen - after < count;
            seen++;
        }
    }
    note(name, no ? "refused" : "ok");
    pthread_mutex_unlock(&lock);
    return no;
}

#define HOOKS(X) \
    X(vkQueueSubmit2, (VkQueue a, uint32_t b, const VkSubmitInfo2 *c, VkFence d), (a, b, c, d), VK_ERROR_OUT_OF_DEVICE_MEMORY) \
    X(vkAllocateMemory, (VkDevice a, const VkMemoryAllocateInfo *b, const VkAllocationCallbacks *c, VkDeviceMemory *d), (a, b, c, d), VK_ERROR_OUT_OF_DEVICE_MEMORY) \
    X(vkMapMemory, (VkDevice a, VkDeviceMemory b, VkDeviceSize c, VkDeviceSize d, VkMemoryMapFlags e, void **f), (a, b, c, d, e, f), VK_ERROR_MEMORY_MAP_FAILED) \
    X(vkCreateImage, (VkDevice a, const VkImageCreateInfo *b, const VkAllocationCallbacks *c, VkImage *d), (a, b, c, d), VK_ERROR_OUT_OF_DEVICE_MEMORY) \
    X(vkCreateImageView, (VkDevice a, const VkImageViewCreateInfo *b, const VkAllocationCallbacks *c, VkImageView *d), (a, b, c, d), VK_ERROR_OUT_OF_HOST_MEMORY) \
    X(vkBindImageMemory, (VkDevice a, VkImage b, VkDeviceMemory c, VkDeviceSize d), (a, b, c, d), VK_ERROR_OUT_OF_DEVICE_MEMORY) \
    X(vkBindImageMemory2, (VkDevice a, uint32_t b, const VkBindImageMemoryInfo *c), (a, b, c), VK_ERROR_OUT_OF_DEVICE_MEMORY) \
    X(vkCreateBuffer, (VkDevice a, const VkBufferCreateInfo *b, const VkAllocationCallbacks *c, VkBuffer *d), (a, b, c, d), VK_ERROR_OUT_OF_DEVICE_MEMORY) \
    X(vkBindBufferMemory, (VkDevice a, VkBuffer b, VkDeviceMemory c, VkDeviceSize d), (a, b, c, d), VK_ERROR_OUT_OF_DEVICE_MEMORY) \
    X(vkAllocateCommandBuffers, (VkDevice a, const VkCommandBufferAllocateInfo *b, VkCommandBuffer *c), (a, b, c), VK_ERROR_OUT_OF_HOST_MEMORY) \
    X(vkBeginCommandBuffer, (VkCommandBuffer a, const VkCommandBufferBeginInfo *b), (a, b), VK_ERROR_OUT_OF_HOST_MEMORY) \
    X(vkCreateSemaphore, (VkDevice a, const VkSemaphoreCreateInfo *b, const VkAllocationCallbacks *c, VkSemaphore *d), (a, b, c, d), VK_ERROR_OUT_OF_HOST_MEMORY) \
    X(vkGetSemaphoreFdKHR, (VkDevice a, const VkSemaphoreGetFdInfoKHR *b, int *c), (a, b, c), VK_ERROR_TOO_MANY_OBJECTS) \
    X(vkEndCommandBuffer, (VkCommandBuffer a), (a), VK_ERROR_OUT_OF_HOST_MEMORY) \
    X(vkWaitSemaphores, (VkDevice a, const VkSemaphoreWaitInfo *b, uint64_t c), (a, b, c), VK_ERROR_OUT_OF_HOST_MEMORY) \
    X(vkCreateSampler, (VkDevice a, const VkSamplerCreateInfo *b, const VkAllocationCallbacks *c, VkSampler *d), (a, b, c, d), VK_ERROR_OUT_OF_DEVICE_MEMORY) \
    X(vkImportSemaphoreFdKHR, (VkDevice a, const VkImportSemaphoreFdInfoKHR *b), (a, b), VK_ERROR_OUT_OF_HOST_MEMORY) \
    X(vkGetMemoryFdPropertiesKHR, (VkDevice a, VkExternalMemoryHandleTypeFlagBits b, int c, VkMemoryFdPropertiesKHR *d), (a, b, c, d), VK_ERROR_OUT_OF_HOST_MEMORY) \
    X(vkCreateGraphicsPipelines, (VkDevice a, VkPipelineCache b, uint32_t c, const VkGraphicsPipelineCreateInfo *d, const VkAllocationCallbacks *e, VkPipeline *f), (a, b, c, d, e, f), VK_ERROR_OUT_OF_DEVICE_MEMORY)

/* The timeline semaphores seen, and the value the app knows each has reached. */
static struct { VkSemaphore semaphore; uint64_t known; } clocks[16];
/* The last signals submitted, and which submit each was of. A queue runs its submits in order: the app knows of all up to the
 * latest one that any of its semaphores has told of. */
static struct { VkSemaphore semaphore; uint64_t value, submit; } signals[256];
static unsigned signalled;
static uint64_t submitted, done;
static int clock_of(VkSemaphore semaphore) {
    for (int i = 0; i < 16; i++) {
        if (clocks[i].semaphore == semaphore) return i;
        if (!clocks[i].semaphore) { clocks[i].semaphore = semaphore; return i; }
    }
    abort();
}
static void reached(VkSemaphore semaphore, uint64_t value) {
    pthread_mutex_lock(&lock);
    int at = clock_of(semaphore);
    if (value > clocks[at].known) clocks[at].known = value;
    for (int i = 0; i < 256; i++)
        if (signals[i].semaphore == semaphore && signals[i].value <= value && signals[i].submit > done) done = signals[i].submit;
    pthread_mutex_unlock(&lock);
}
static PFN_vkQueueSubmit2 next_submit;
static VKAPI_ATTR VkResult VKAPI_CALL counted_submit(VkQueue queue, uint32_t count, const VkSubmitInfo2 *submits, VkFence fence) {
    VkResult result = next_submit(queue, count, submits, fence);
    pthread_mutex_lock(&lock);
    for (uint32_t i = 0; result == VK_SUCCESS && i < count; i++) {
        int counted = 0;
        for (uint32_t j = 0; j < submits[i].signalSemaphoreInfoCount; j++) {
            const VkSemaphoreSubmitInfo *s = &submits[i].pSignalSemaphoreInfos[j];
            if (!s->value) continue; /* a binary one has no value */
            if (!counted++) submitted++;
            signals[signalled % 256].semaphore = s->semaphore;
            signals[signalled % 256].value = s->value;
            signals[signalled++ % 256].submit = submitted;
        }
    }
    pthread_mutex_unlock(&lock);
    return result;
}
static PFN_vkWaitSemaphores next_wait;
static VKAPI_ATTR VkResult VKAPI_CALL counted_wait(VkDevice device, const VkSemaphoreWaitInfo *info, uint64_t timeout) {
    VkResult result = next_wait(device, info, timeout);
    for (uint32_t i = 0; result == VK_SUCCESS && i < info->semaphoreCount; i++) reached(info->pSemaphores[i], info->pValues[i]);
    return result;
}
static PFN_vkGetSemaphoreCounterValue real_vkGetSemaphoreCounterValue;
static VKAPI_ATTR VkResult VKAPI_CALL my_vkGetSemaphoreCounterValue(VkDevice device, VkSemaphore semaphore, uint64_t *value) {
    const char *dir = getenv("VK_REFUSE_DIR");
    char path[512];
    snprintf(path, sizeof path, "%s/busy", dir ? dir : "");
    if (dir && !access(path, F_OK)) {
        pthread_mutex_lock(&lock);
        *value = clocks[clock_of(semaphore)].known;
        pthread_mutex_unlock(&lock);
        return VK_SUCCESS;
    }
    VkResult result = real_vkGetSemaphoreCounterValue(device, semaphore, value);
    if (result == VK_SUCCESS) reached(semaphore, *value);
    return result;
}
static PFN_vkDestroyPipeline real_vkDestroyPipeline;
static VKAPI_ATTR void VKAPI_CALL my_vkDestroyPipeline(VkDevice device, VkPipeline pipeline, const VkAllocationCallbacks *a) {
    pthread_mutex_lock(&lock);
    if (pipeline && done < submitted) note("early", "ok");
    pthread_mutex_unlock(&lock);
    real_vkDestroyPipeline(device, pipeline, a);
}

/* One device a process is all the tests have: its entries are the next layer's for every one. */
#define DEFINE(name, params, args, error) \
    static PFN_##name real_##name; \
    static VKAPI_ATTR VkResult VKAPI_CALL my_##name params { return refused(#name) ? error : real_##name args; }
HOOKS(DEFINE)
static PFN_vkFreeMemory real_vkFreeMemory;
static VKAPI_ATTR void VKAPI_CALL my_vkFreeMemory(VkDevice d, VkDeviceMemory m, const VkAllocationCallbacks *a) {
    if (m) { pthread_mutex_lock(&lock); note("vkFreeMemory", "ok"); pthread_mutex_unlock(&lock); }
    real_vkFreeMemory(d, m, a);
}

static PFN_vkVoidFunction hooked(const char *name, PFN_vkVoidFunction next) {
    if (!next) return next;
    /* These two are refused like the others, and counted when they go through. */
    if (!strcmp(name, "vkQueueSubmit2")) { next_submit = (PFN_vkQueueSubmit2)next; real_vkQueueSubmit2 = counted_submit; return (PFN_vkVoidFunction)my_vkQueueSubmit2; }
    if (!strcmp(name, "vkWaitSemaphores")) { next_wait = (PFN_vkWaitSemaphores)next; real_vkWaitSemaphores = counted_wait; return (PFN_vkVoidFunction)my_vkWaitSemaphores; }
#define FIND(n, params, args, error) if (!strcmp(name, #n)) { real_##n = (PFN_##n)next; return (PFN_vkVoidFunction)my_##n; }
    HOOKS(FIND)
    if (!strcmp(name, "vkFreeMemory")) { real_vkFreeMemory = (PFN_vkFreeMemory)next; return (PFN_vkVoidFunction)my_vkFreeMemory; }
    if (!strcmp(name, "vkGetSemaphoreCounterValue")) { real_vkGetSemaphoreCounterValue = (PFN_vkGetSemaphoreCounterValue)next; return (PFN_vkVoidFunction)my_vkGetSemaphoreCounterValue; }
    if (!strcmp(name, "vkDestroyPipeline")) { real_vkDestroyPipeline = (PFN_vkDestroyPipeline)next; return (PFN_vkVoidFunction)my_vkDestroyPipeline; }
    return next;
}
static VKAPI_ATTR PFN_vkVoidFunction VKAPI_CALL device_proc(VkDevice d, const char *name) {
    if (!strcmp(name, "vkGetDeviceProcAddr")) return (PFN_vkVoidFunction)device_proc;
    return hooked(name, next_device(d, name));
}
static VKAPI_ATTR VkResult VKAPI_CALL create_instance(const VkInstanceCreateInfo *info, const VkAllocationCallbacks *a, VkInstance *out) {
    Chain *chain = (Chain *)info->pNext;
    while (chain && !(chain->sType == VK_STRUCTURE_TYPE_LOADER_INSTANCE_CREATE_INFO && !chain->function)) chain = (Chain *)chain->pNext;
    if (!chain) return VK_ERROR_INITIALIZATION_FAILED;
    next_instance = chain->u.pLayerInfo->instance;
    chain->u.pLayerInfo = chain->u.pLayerInfo->pNext;
    return ((PFN_vkCreateInstance)next_instance(0, "vkCreateInstance"))(info, a, out);
}
static VKAPI_ATTR VkResult VKAPI_CALL create_device(VkPhysicalDevice physical, const VkDeviceCreateInfo *info, const VkAllocationCallbacks *a, VkDevice *out) {
    Chain *chain = (Chain *)info->pNext;
    while (chain && !(chain->sType == VK_STRUCTURE_TYPE_LOADER_DEVICE_CREATE_INFO && !chain->function)) chain = (Chain *)chain->pNext;
    if (!chain) return VK_ERROR_INITIALIZATION_FAILED;
    PFN_vkGetInstanceProcAddr instance = chain->u.pLayerInfo->instance;
    next_device = chain->u.pLayerInfo->device;
    chain->u.pLayerInfo = chain->u.pLayerInfo->pNext;
    return ((PFN_vkCreateDevice)instance(0, "vkCreateDevice"))(physical, info, a, out);
}
static VKAPI_ATTR PFN_vkVoidFunction VKAPI_CALL instance_proc(VkInstance i, const char *name) {
    if (!strcmp(name, "vkGetInstanceProcAddr")) return (PFN_vkVoidFunction)instance_proc;
    if (!strcmp(name, "vkGetDeviceProcAddr")) return (PFN_vkVoidFunction)device_proc;
    if (!strcmp(name, "vkCreateInstance")) return (PFN_vkVoidFunction)create_instance;
    if (!strcmp(name, "vkCreateDevice")) return (PFN_vkVoidFunction)create_device;
    return next_instance ? hooked(name, next_instance(i, name)) : 0;
}
__attribute__((visibility("default"))) VKAPI_ATTR VkResult VKAPI_CALL vkNegotiateLoaderLayerInterfaceVersion(Negotiate *v) {
    v->version = 2;
    v->instance = instance_proc;
    v->device = device_proc;
    v->physical = 0;
    return VK_SUCCESS;
}
