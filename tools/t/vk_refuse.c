/* A Vulkan layer for tests that stands in for a card without memory: it refuses calls instead of making them.
 * $VK_REFUSE_DIR/refuse holds "NAME AFTER COUNT": of the calls of NAME (vkQueueSubmit2, vkAllocateMemory...) from the
 * time the file says something new, AFTER go through and the next COUNT are refused. $VK_REFUSE_DIR/calls gets a line for
 * every call of a hooked name, "NAME ok" or "NAME refused", and "vkFreeMemory ok" for each block given back.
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
#define FIND(n, params, args, error) if (!strcmp(name, #n)) { real_##n = (PFN_##n)next; return (PFN_vkVoidFunction)my_##n; }
    HOOKS(FIND)
    if (!strcmp(name, "vkFreeMemory")) { real_vkFreeMemory = (PFN_vkFreeMemory)next; return (PFN_vkVoidFunction)my_vkFreeMemory; }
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
