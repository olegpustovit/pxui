#include <stdint.h>
#include <stddef.h>

typedef void (*pressure_callback)(int);
static pressure_callback store_pressure;

#if defined(__APPLE__)
#include <TargetConditionals.h>
#include <dispatch/dispatch.h>
#if TARGET_OS_OSX
#include <libproc.h>
#else
#include <mach/mach.h>
#endif
#include <malloc/malloc.h>
#include <sys/resource.h>
#include <sys/sysctl.h>
#include <unistd.h>

static dispatch_source_t pressure_source;

#if TARGET_OS_OSX
static int read_rusage(struct rusage_info_v4 *info) {
  return proc_pid_rusage(getpid(), RUSAGE_INFO_V4, (rusage_info_t *)info) == 0;
}

int mem_sys_resident_size(int64_t *out) {
  struct rusage_info_v4 info;
  if (!read_rusage(&info) || info.ri_resident_size > INT64_MAX) return 0;
  *out = (int64_t)info.ri_resident_size;
  return 1;
}
#else
static int read_vm(task_vm_info_data_t *info, mach_msg_type_number_t required) {
  mach_msg_type_number_t count = TASK_VM_INFO_COUNT;
  return task_info(mach_task_self(), TASK_VM_INFO, (task_info_t)info, &count) == KERN_SUCCESS && count >= required;
}
#endif

static void on_pressure(void *context) {
  (void)context;
  unsigned long flags = dispatch_source_get_data(pressure_source);
  if (store_pressure != NULL)
    store_pressure((flags & DISPATCH_MEMORYPRESSURE_CRITICAL)
                       ? 2
                       : ((flags & DISPATCH_MEMORYPRESSURE_WARN) ? 1 : 0));
}

int mem_sys_pressure_start(pressure_callback callback) {
  store_pressure = callback;
  if (pressure_source == NULL) {
    pressure_source = dispatch_source_create(
        DISPATCH_SOURCE_TYPE_MEMORYPRESSURE, 0,
        DISPATCH_MEMORYPRESSURE_NORMAL | DISPATCH_MEMORYPRESSURE_WARN |
            DISPATCH_MEMORYPRESSURE_CRITICAL,
        dispatch_get_global_queue(QOS_CLASS_UTILITY, 0));
    if (pressure_source == NULL) return 0;
    dispatch_source_set_event_handler_f(pressure_source, on_pressure);
    dispatch_activate(pressure_source);
  }
  return 1;
}

int mem_sys_phys_footprint(int64_t *out) {
#if TARGET_OS_OSX
  struct rusage_info_v4 info;
  if (!read_rusage(&info) || info.ri_phys_footprint > INT64_MAX) return 0;
  *out = (int64_t)info.ri_phys_footprint;
#else
  task_vm_info_data_t info;
  if (!read_vm(&info, TASK_VM_INFO_REV1_COUNT) || info.phys_footprint > INT64_MAX) return 0;
  *out = (int64_t)info.phys_footprint;
#endif
  return 1;
}

int mem_sys_peak_footprint(int64_t *out) {
#if TARGET_OS_OSX
  struct rusage_info_v4 info;
  if (!read_rusage(&info) || info.ri_lifetime_max_phys_footprint > INT64_MAX) return 0;
  *out = (int64_t)info.ri_lifetime_max_phys_footprint;
#else
  task_vm_info_data_t info;
  if (!read_vm(&info, TASK_VM_INFO_REV3_COUNT) || info.ledger_phys_footprint_peak < 0) return 0;
  *out = info.ledger_phys_footprint_peak;
#endif
  return 1;
}

int mem_sys_instructions(int64_t *out) {
#if TARGET_OS_OSX
  struct rusage_info_v4 info;
  if (!read_rusage(&info)) return 0;
  *out = (int64_t)info.ri_instructions;
  return 1;
#else
  (void)out;
  return 0;
#endif
}

int64_t mem_sys_physical_ram(void) {
  uint64_t bytes = 0;
  size_t size = sizeof bytes;
  if (sysctlbyname("hw.memsize", &bytes, &size, NULL, 0) != 0 || bytes > INT64_MAX) return 0;
  return (int64_t)bytes;
}

int mem_sys_pressure_poll(void) { return -1; }
void mem_sys_pressure_relief(void) { malloc_zone_pressure_relief(NULL, 0); }

#elif defined(_WIN32)
#include <malloc.h>
#include <windows.h>
#include <psapi.h>

static HANDLE low_memory;
static int low_memory_seen;

static int read_counters(PROCESS_MEMORY_COUNTERS_EX *counters) {
  counters->cb = (DWORD)sizeof *counters;
  return GetProcessMemoryInfo(GetCurrentProcess(), (PROCESS_MEMORY_COUNTERS *)counters,
                              (DWORD)sizeof *counters);
}

int mem_sys_pressure_start(pressure_callback callback) {
  store_pressure = callback;
  if (low_memory == NULL)
    low_memory = CreateMemoryResourceNotification(LowMemoryResourceNotification);
  return low_memory != NULL;
}

int mem_sys_pressure_poll(void) {
  BOOL low = FALSE;
  if (low_memory == NULL || !QueryMemoryResourceNotification(low_memory, &low)) return -1;
  int level = low ? 1 : 0;
  if (level != low_memory_seen) {
    low_memory_seen = level;
    if (store_pressure != NULL) store_pressure(level);
  }
  return -1;
}

int mem_sys_phys_footprint(int64_t *out) {
  PROCESS_MEMORY_COUNTERS_EX counters;
  if (!read_counters(&counters) || counters.PrivateUsage > INT64_MAX) return 0;
  *out = (int64_t)counters.PrivateUsage;
  return 1;
}

int mem_sys_peak_footprint(int64_t *out) {
  PROCESS_MEMORY_COUNTERS_EX counters;
  if (!read_counters(&counters) || counters.PeakPagefileUsage > INT64_MAX) return 0;
  *out = (int64_t)counters.PeakPagefileUsage;
  return 1;
}

int mem_sys_instructions(int64_t *out) { (void)out; return 0; }

int64_t mem_sys_physical_ram(void) {
  MEMORYSTATUSEX status;
  status.dwLength = (DWORD)sizeof status;
  if (!GlobalMemoryStatusEx(&status) || status.ullTotalPhys > INT64_MAX) return 0;
  return (int64_t)status.ullTotalPhys;
}

void mem_sys_pressure_relief(void) { _heapmin(); }

#elif defined(__linux__)
#include <linux/perf_event.h>
#include <malloc.h>
#include <stdio.h>
#include <string.h>
#include <linux/perf_event.h>
#include <sys/syscall.h>
#include <unistd.h>

#include <time.h>

/* A /proc line in kB ("RssAnon:", "VmHWM:", "MemAvailable:"), as bytes. The footprint is the anonymous resident
 * set: the process's own dirty memory, as macOS's phys_footprint and Windows' private usage count it. */
static int proc_bytes(const char *path, const char *key, int64_t *out) {
  FILE *file = fopen(path, "r");
  if (file == NULL) return 0;
  char line[256];
  long long kib = -1;
  size_t length = strlen(key);
  while (fgets(line, sizeof line, file) != NULL)
    if (strncmp(line, key, length) == 0 && sscanf(line + length, "%lld", &kib) == 1) break;
  fclose(file);
  if (kib < 0 || kib > INT64_MAX / 1024) return 0;
  *out = (int64_t)kib * 1024;
  return 1;
}

static int pressure_seen;
static int64_t pressure_checked_ns = -1;

int mem_sys_pressure_start(pressure_callback callback) {
  int64_t available;
  store_pressure = callback;
  return proc_bytes("/proc/meminfo", "MemAvailable:", &available);
}

/* Like Windows' low-memory notification, polled: warning below 10% of RAM available, critical below 5%.
 * /proc/meminfo is read at most every 250 ms. */
int mem_sys_pressure_poll(void) {
  struct timespec now;
  int64_t available, total;
  clock_gettime(CLOCK_MONOTONIC, &now);
  int64_t ns = (int64_t)now.tv_sec * 1000000000 + now.tv_nsec;
  if (store_pressure == NULL || (pressure_checked_ns >= 0 && ns - pressure_checked_ns < 250000000)) return -1;
  pressure_checked_ns = ns;
  if (!proc_bytes("/proc/meminfo", "MemAvailable:", &available) || !proc_bytes("/proc/meminfo", "MemTotal:", &total) || total <= 0)
    return -1;
  int level = available * 20 < total ? 2 : (available * 10 < total ? 1 : 0);
  if (level != pressure_seen) {
    pressure_seen = level;
    store_pressure(level);
  }
  return -1;
}
int mem_sys_phys_footprint(int64_t *out) { return proc_bytes("/proc/self/status", "RssAnon:", out); }
int mem_sys_peak_footprint(int64_t *out) { return proc_bytes("/proc/self/status", "VmHWM:", out); }

static int open_instructions(uint64_t pmu) {
  struct perf_event_attr attr = {0};
  attr.type = PERF_TYPE_HARDWARE;
  attr.size = sizeof attr;
  attr.config = pmu << 32 | PERF_COUNT_HW_INSTRUCTIONS;
  attr.exclude_kernel = 1;
  attr.exclude_hv = 1;
  return (int)syscall(SYS_perf_event_open, &attr, 0, -1, -1, PERF_FLAG_FD_CLOEXEC);
}
/* The calling thread's user-mode instructions since its first call. A CPU with two kinds of core has a counter for each,
 * and a thread that moves between them adds to both. The counters stay open for the thread's next call. */
int mem_sys_instructions(int64_t *out) {
  static _Thread_local int opened, count, counters[2];
  if (!opened) {
    static const char *const kinds[] = {"/sys/bus/event_source/devices/cpu_core/type", "/sys/bus/event_source/devices/cpu_atom/type"};
    int hybrid = 0;
    opened = 1;
    for (int i = 0; i < 2; i++) {
      unsigned pmu = 0;
      FILE *file = fopen(kinds[i], "re");
      if (file == NULL) continue;
      int known = fscanf(file, "%u", &pmu) == 1;
      fclose(file);
      hybrid++;
      if (known && (counters[count] = open_instructions(pmu)) >= 0) count++;
    }
    if (hybrid == 0 && (counters[0] = open_instructions(0)) >= 0) count = 1;
    if (count < hybrid) {
      /* half a count would read as work that vanished */
      while (count > 0) close(counters[--count]);
    }
  }
  int64_t total = 0;
  for (int i = 0; i < count; i++) {
    int64_t value;
    if (read(counters[i], &value, sizeof value) != (ssize_t)sizeof value) return 0;
    total += value;
  }
  *out = total;
  return total > 0;
}
int64_t mem_sys_physical_ram(void) {
  long pages = sysconf(_SC_PHYS_PAGES), size = sysconf(_SC_PAGE_SIZE);
  return pages > 0 && size > 0 ? (int64_t)pages * size : 0;
}
void mem_sys_pressure_relief(void) { malloc_trim(0); }

#else
int mem_sys_pressure_start(pressure_callback callback) { (void)callback; return 0; }
int mem_sys_pressure_poll(void) { return -1; }
int mem_sys_phys_footprint(int64_t *out) { (void)out; return 0; }
int mem_sys_peak_footprint(int64_t *out) { (void)out; return 0; }
int mem_sys_instructions(int64_t *out) { (void)out; return 0; }
int64_t mem_sys_physical_ram(void) { return 0; }
void mem_sys_pressure_relief(void) {}
#endif
