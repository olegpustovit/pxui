#include "app_chrome.h"
#include "bridge.h"

#include <stdatomic.h>
#include <stdlib.h>
#include <string.h>

#ifdef _WIN32
#include <windows.h>
static SRWLOCK app_lock = SRWLOCK_INIT;
static void lock_queue(void) { AcquireSRWLockExclusive(&app_lock); }
static void unlock_queue(void) { ReleaseSRWLockExclusive(&app_lock); }
#else
#include <pthread.h>
static pthread_mutex_t app_lock = PTHREAD_MUTEX_INITIALIZER;
static void lock_queue(void) { pthread_mutex_lock(&app_lock); }
static void unlock_queue(void) { pthread_mutex_unlock(&app_lock); }
#endif

#define APP_EVENT_CAP 64
#define APP_EVENT_MAX_BYTES 65536

static pxui_sdl3_app_event app_queue[APP_EVENT_CAP];
static size_t app_head;
static size_t app_count;
static _Atomic size_t app_pending;

static char *dup_bounded(const char *src, size_t *out_len)
{
  size_t len;
  char *copy;
  if (src == NULL) return NULL;
  len = strlen(src);
  if (len > APP_EVENT_MAX_BYTES) return NULL;
  copy = (char *)malloc(len + 1);
  if (copy == NULL) return NULL;
  memcpy(copy, src, len + 1);
  *out_len = len;
  return copy;
}

static void push_event(pxui_sdl3_app_event item)
{
  lock_queue();
  if (app_count == APP_EVENT_CAP) {
    free(app_queue[app_head].text);
    app_head = (app_head + 1) % APP_EVENT_CAP;
    app_count--;
  }
  app_queue[(app_head + app_count) % APP_EVENT_CAP] = item;
  app_count++;
  atomic_store_explicit(&app_pending, app_count, memory_order_release);
  unlock_queue();
  pxui_sdl3_wake();
}

void pxui_sdl3_app_event_push_url(const char *url)
{
  pxui_sdl3_app_event item;
  memset(&item, 0, sizeof(item));
  if (url == NULL || url[0] == '\0') return;
  item.kind = PXUI_APP_EVENT_OPEN_URL;
  item.text = dup_bounded(url, &item.text_len);
  if (item.text == NULL) return;
  push_event(item);
}

void pxui_sdl3_app_event_push_menu(int64_t id)
{
  pxui_sdl3_app_event item;
  memset(&item, 0, sizeof(item));
  item.kind = PXUI_APP_EVENT_MENU_ACTION;
  item.value = id;
  push_event(item);
}

void pxui_sdl3_app_event_push_notification_permission(bool granted)
{
  pxui_sdl3_app_event item;
  memset(&item, 0, sizeof(item));
  item.kind = PXUI_APP_EVENT_NOTIFICATION_PERMISSION;
  item.value = granted ? 1 : 0;
  push_event(item);
}

void pxui_sdl3_app_event_push_remote_token(const uint8_t *bytes, size_t len)
{
  pxui_sdl3_app_event item;
  memset(&item, 0, sizeof(item));
  if (len > 2048 || (len > 0 && bytes == NULL)) return;
  item.kind = PXUI_APP_EVENT_REMOTE_TOKEN;
  if (len > 0) {
    item.text = (char *)malloc(len);
    if (item.text == NULL) return;
    memcpy(item.text, bytes, len);
    item.text_len = len;
  }
  push_event(item);
}

void pxui_sdl3_app_event_push_remote_error(const char *message)
{
  pxui_sdl3_app_event item;
  memset(&item, 0, sizeof(item));
  item.kind = PXUI_APP_EVENT_REMOTE_ERROR;
  if (message == NULL) message = "remote notification registration failed";
  item.text = dup_bounded(message, &item.text_len);
  if (item.text == NULL) return;
  push_event(item);
}

bool pxui_sdl3_app_event_take(pxui_sdl3_app_event *out)
{
  if (out == NULL) return false;
  if (atomic_load_explicit(&app_pending, memory_order_acquire) == 0) return false;
  lock_queue();
  if (app_count == 0) {
    atomic_store_explicit(&app_pending, 0, memory_order_release);
    unlock_queue();
    return false;
  }
  *out = app_queue[app_head];
  memset(&app_queue[app_head], 0, sizeof(app_queue[app_head]));
  app_head = (app_head + 1) % APP_EVENT_CAP;
  app_count--;
  atomic_store_explicit(&app_pending, app_count, memory_order_release);
  unlock_queue();
  return true;
}

#ifdef PXUI_SDL3_TEST_UTIL
void pxui_sdl3_test_clear_app_events(void)
{
  lock_queue();
  while (app_count > 0) {
    free(app_queue[app_head].text);
    memset(&app_queue[app_head], 0, sizeof(app_queue[app_head]));
    app_head = (app_head + 1) % APP_EVENT_CAP;
    app_count--;
  }
  atomic_store_explicit(&app_pending, 0, memory_order_release);
  unlock_queue();
}
#endif

#if !defined(PXUI_SDL3_MACOS) && !defined(PXUI_SDL3_IOS)
void pxui_sdl3_app_hooks_install(void) {}

bool pxui_sdl3_open_url(const char *url)
{
  if (url == NULL || url[0] == '\0') {
    SDL_SetError("URL must not be empty");
    return false;
  }
  return SDL_OpenURL(url);
}

bool pxui_sdl3_post_notification(const char *id, const char *title, const char *body, const char *url)
{
  (void)id; (void)title; (void)body; (void)url;
  SDL_SetError("local notifications are not supported on this platform");
  return false;
}

bool pxui_sdl3_request_notification_permission(void)
{
  SDL_SetError("notifications are not supported on this platform");
  return false;
}

bool pxui_sdl3_register_remote_notifications(void)
{
  SDL_SetError("remote notifications are only supported on iOS");
  return false;
}

bool pxui_sdl3_set_menu_bar(const PxuiSDL3MenuBarMenu *menus, size_t menu_count,
    const PxuiSDL3MenuItem *items, size_t item_count)
{
  (void)menus; (void)menu_count; (void)items; (void)item_count;
  return true;
}

#ifdef PXUI_SDL3_TEST_UTIL
bool pxui_sdl3_test_deliver_url(const char *url)
{
  if (url == NULL || url[0] == '\0') return false;
  pxui_sdl3_app_event_push_url(url);
  return true;
}
bool pxui_sdl3_test_deliver_notification_tap(const char *url)
{
  return pxui_sdl3_test_deliver_url(url);
}
bool pxui_sdl3_test_deliver_notification_permission(bool granted)
{
  pxui_sdl3_app_event_push_notification_permission(granted);
  return true;
}
bool pxui_sdl3_test_deliver_remote_token(const uint8_t *bytes, size_t len)
{
  pxui_sdl3_app_event_push_remote_token(bytes, len);
  return true;
}
bool pxui_sdl3_test_deliver_remote_error(const char *message)
{
  pxui_sdl3_app_event_push_remote_error(message);
  return true;
}
bool pxui_sdl3_test_notification_delegate_active(void) { return false; }
uint32_t pxui_sdl3_test_foreground_banners(void) { return 0; }
bool pxui_sdl3_test_tap_last_presented_notification(void) { return false; }
bool pxui_sdl3_test_trigger_menu_action(int64_t id)
{
  pxui_sdl3_app_event_push_menu(id);
  return true;
}
bool pxui_sdl3_test_menu_item_state(int64_t id, int *enabled, int *checked,
    char *title_buf, size_t title_cap, char *key_buf, size_t key_cap, uint64_t *mods)
{
  (void)id; (void)enabled; (void)checked; (void)title_buf; (void)title_cap;
  (void)key_buf; (void)key_cap; (void)mods;
  return false;
}
#endif
#endif
