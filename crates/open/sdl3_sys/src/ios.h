#pragma once
#include <stdint.h>

enum { PXUI_IOS_INIT, PXUI_IOS_FRAME, PXUI_IOS_PAUSE, PXUI_IOS_RESUME, PXUI_IOS_MEMORY, PXUI_IOS_FINISH, PXUI_IOS_CONTROL };
enum { PXUI_IOS_NEXT, PXUI_IOS_WAIT, PXUI_IOS_EXIT, PXUI_IOS_FAIL };
typedef struct { uint32_t window; int32_t action; double delay; void *surface; uint32_t hz; } pxui_ios_step;
typedef pxui_ios_step (*pxui_ios_callback)(void *, int32_t, double);
int32_t pxui_sdl3_run_ios(pxui_ios_callback callback, void *user);
int32_t pxui_sdl3_ios_wake(void);
/* Gives an SDL metal view and its window the launch screen's UIColorName, so nothing black shows between it and the first frame. */
void pxui_sdl3_ios_launch_ground(void *view);
void pxui_sdl3_ios_set_navigation(uint32_t enabled);
uint32_t pxui_sdl3_ios_take_navigation(void);
void pxui_sdl3_ios_set_edit_menu(uint32_t window, uint32_t flags, uint32_t serial, float x, float y, float w, float h);
/* Zero when none waits; a paste (3) fills text with an SDL_free allocation. */
uint32_t pxui_sdl3_ios_take_edit_command(uint32_t window, char **text);

typedef struct {
    float safe_area[4], keyboard_frame[4], keyboard_from[4];
    double keyboard_started, keyboard_duration, timestamp;
    uint32_t keyboard_curve, keyboard_visible;
    float keyboard_current[4];
    uint32_t keyboard_flags;
} pxui_ios_environment;
int32_t pxui_sdl3_ios_environment(uint32_t window, pxui_ios_environment *out);
