#ifndef PXUI_SDL3_SYS_APP_CHROME_H
#define PXUI_SDL3_SYS_APP_CHROME_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

enum {
  PXUI_APP_EVENT_NONE = 0,
  PXUI_APP_EVENT_OPEN_URL = 1,
  PXUI_APP_EVENT_MENU_ACTION = 2,
  PXUI_APP_EVENT_NOTIFICATION_PERMISSION = 3,
  PXUI_APP_EVENT_REMOTE_TOKEN = 4,
  PXUI_APP_EVENT_REMOTE_ERROR = 5
};

typedef struct {
  int32_t kind;
  int64_t value;
  char *text;
  size_t text_len;
} pxui_sdl3_app_event;

typedef struct {
  const char *title;
  const char *shortcut;
  int64_t id;
  uint8_t enabled;
  uint8_t checked;
  uint8_t separator;
  uint32_t submenu_start;
  uint32_t submenu_len;
} PxuiSDL3MenuItem;

typedef struct {
  const char *title;
  uint32_t item_start;
  uint32_t item_len;
} PxuiSDL3MenuBarMenu;

void pxui_sdl3_app_event_push_url(const char *url);
void pxui_sdl3_app_event_push_menu(int64_t id);
void pxui_sdl3_app_event_push_notification_permission(bool granted);
void pxui_sdl3_app_event_push_remote_token(const uint8_t *bytes, size_t len);
void pxui_sdl3_app_event_push_remote_error(const char *message);
bool pxui_sdl3_app_event_take(pxui_sdl3_app_event *out);
void pxui_sdl3_app_hooks_install(void);

bool pxui_sdl3_open_url(const char *url);
bool pxui_sdl3_post_notification(const char *id, const char *title, const char *body, const char *url);
bool pxui_sdl3_request_notification_permission(void);
bool pxui_sdl3_register_remote_notifications(void);
bool pxui_sdl3_set_menu_bar(const PxuiSDL3MenuBarMenu *menus, size_t menu_count,
    const PxuiSDL3MenuItem *items, size_t item_count);

#ifdef PXUI_SDL3_TEST_UTIL
void pxui_sdl3_test_clear_app_events(void);
bool pxui_sdl3_test_deliver_url(const char *url);
bool pxui_sdl3_test_deliver_notification_tap(const char *url);
bool pxui_sdl3_test_deliver_notification_permission(bool granted);
bool pxui_sdl3_test_deliver_remote_token(const uint8_t *bytes, size_t len);
bool pxui_sdl3_test_deliver_remote_error(const char *message);
bool pxui_sdl3_test_notification_delegate_active(void);
uint32_t pxui_sdl3_test_foreground_banners(void);
bool pxui_sdl3_test_tap_last_presented_notification(void);
bool pxui_sdl3_test_trigger_menu_action(int64_t id);
bool pxui_sdl3_test_menu_item_state(int64_t id, int *enabled, int *checked,
    char *title_buf, size_t title_cap, char *key_buf, size_t key_cap, uint64_t *mods);
#endif

#endif
