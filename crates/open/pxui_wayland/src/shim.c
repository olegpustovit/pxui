/* The Wayland client window: registry, xdg-shell toplevel, seat input, text-input-v3, clipboard and scale.
 * Listeners only record raw facts into a queue the Rust side drains; key, scroll and scale policy live in Rust.
 * Every optional protocol is NULL when the compositor does not advertise it, and each use checks first.
 * Needs libwayland-client >= 1.22 (listener structs with preferred_buffer_scale and axis_relative_direction). */
#define _GNU_SOURCE
#include <wayland-client.h>
#include <wayland-cursor.h>
#include <xkbcommon/xkbcommon.h>
#include <stdio.h>
#include <xkbcommon/xkbcommon-compose.h>
#include <xkbcommon/xkbcommon-keysyms.h>
#include <errno.h>
#include <fcntl.h>
#include <linux/input-event-codes.h>
#include <poll.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <time.h>
#include <unistd.h>
#include "../protocol/xdg-shell.h"
#include "../protocol/xdg-decoration-unstable-v1.h"
#include "../protocol/viewporter.h"
#include "../protocol/fractional-scale-v1.h"
#include "../protocol/presentation-time.h"
#include "../protocol/cursor-shape-v1.h"
#include "../protocol/text-input-unstable-v3.h"
#include "../protocol/relative-pointer-unstable-v1.h"
#include "../protocol/pointer-constraints-unstable-v1.h"
#include "../protocol/pointer-gestures-unstable-v1.h"
#include "../protocol/xdg-foreign-unstable-v2.h"
#include "../protocol/keyboard-shortcuts-inhibit-unstable-v1.h"
#include "../protocol/primary-selection-unstable-v1.h"

enum { CURSOR_PICTURE = -1, PICTURE_SIDE = 256, PICTURE_SLOTS = 4, PICTURE_BYTES = PICTURE_SIDE * PICTURE_SIDE * 4 };

/* Mirrors translate::Raw on the Rust side. */
enum { RW_KEY = 1, RW_MOTION, RW_BUTTON, RW_AXIS, RW_AXIS_DISCRETE, RW_AXIS_SOURCE, RW_AXIS_STOP, RW_FRAME,
       RW_FOCUS, RW_CLOSE, RW_PREEDIT, RW_COMMIT, RW_PASTE, RW_VISIBLE, RW_RELATIVE, RW_DRAG, RW_DRAG_END, RW_DROP,
       RW_DELETE, RW_PASTE_MEDIA, RW_MODIFIERS, RW_PINCH, RW_LEAVE };
/* Protocol bits reported by rw_protocols. */
enum { HAS_VIEWPORTER = 1, HAS_FRACTIONAL = 2, HAS_CURSOR_SHAPE = 4, HAS_DECORATION = 8, HAS_TEXT_INPUT = 16,
       HAS_DATA_DEVICE = 32, HAS_SEAT = 64, HAS_POINTER = 128, HAS_KEYBOARD = 256, SERVER_DECORATED = 512,
       HAS_CURSOR_THEME = 1024, HAS_PRESENTATION = 2048, HAS_GESTURES = 4096 };

typedef struct {
  int32_t kind, a, b, c, d, e;
  uint32_t time;
  double x, y;
  char *text; /* malloc'd, released by rw_event_free */
} rw_event;

#define MAX_OUTPUTS 16
#define MAX_WRITES 8
#define TEXT_MIMES 3
#define MAX_READS 8
#define MAX_MIMES 16384
#define MAX_FORMATS 8
#define MAX_FORMAT_BYTES (10 * 1024 * 1024)
static const char *text_mimes[TEXT_MIMES] = {"text/plain;charset=utf-8", "UTF8_STRING", "text/plain"};
#define URI_LIST (1 << TEXT_MIMES)
#define CLIPBOARD_IMAGES 3
#define MAX_TEXT_BYTES (16 * 1024 * 1024)
#define MAX_URI_BYTES (1024 * 1024)
#define MAX_IMAGE_BYTES (20 * 1024 * 1024)
static const char *media_mimes[] = {"text/uri-list", "image/png", "image/jpeg", "image/tiff"};

typedef struct { const char *mime, *bytes; size_t len; } clipboard_format;
typedef struct { char *mime, *bytes; size_t len; } owned_format;

typedef struct rw {
  struct wl_display *display;
  struct wl_registry *registry;
  struct wl_compositor *compositor;
  struct xdg_wm_base *wm;
  struct wl_seat *seat;
  struct wl_pointer *pointer;
  struct zwp_pointer_gestures_v1 *gestures;
  struct zwp_pointer_gesture_pinch_v1 *pinch;
  struct wl_keyboard *keyboard;
  struct wl_data_device_manager *data_manager;
  struct wl_data_device *data_device;
  struct zwp_primary_selection_device_manager_v1 *primary_manager;
  struct zwp_primary_selection_device_v1 *primary_device;
  struct zwp_primary_selection_offer_v1 *primary_offer, *primary_pending;
  struct zwp_primary_selection_source_v1 *primary_source;
  char *primary_text;
  size_t primary_len;
  unsigned primary_types, primary_pending_types;
  struct wp_viewporter *viewporter;
  struct wp_fractional_scale_manager_v1 *fractional_manager;
  struct wp_presentation *presentation;
  uint32_t presentation_clock;
  struct wp_cursor_shape_manager_v1 *cursor_manager;
  struct wl_shm *shm;
  struct wl_cursor_theme *cursor_theme; /* without cursor-shape-v1: the XCursor theme, at theme_scale */
  struct wl_surface *cursor_surface;
  int32_t theme_scale;
  /* CURSOR_PICTURE: a picture of the client's own, in buffers made once on the first */
  struct wl_surface *picture_surface;
  struct wp_viewport *picture_viewport;
  uint8_t *picture_memory;
  struct { struct wl_buffer *buffer; int busy; } pictures[PICTURE_SLOTS];
  int32_t picture_last, picture_hot_x, picture_hot_y;
  /* the window painted by the processor, in two buffers, until the GPU has presented and the compositor gave them back */
  struct { struct wl_buffer *buffer; int busy; } early[2];
  uint8_t *early_memory;
  int32_t early_w, early_h;
  int early_over;
  struct zxdg_decoration_manager_v1 *decoration_manager;
  struct zwp_text_input_manager_v3 *text_manager;
  struct zwp_relative_pointer_manager_v1 *relative_manager;
  struct zwp_pointer_constraints_v1 *constraints;
  struct zxdg_exporter_v2 *exporter;
  struct zwp_keyboard_shortcuts_inhibit_manager_v1 *inhibit_manager;
  uint32_t compositor_version, seat_version;

  struct wl_surface *surface;
  struct xdg_surface *xdg_surface;
  struct xdg_toplevel *toplevel;
  struct wp_viewport *viewport;
  struct wp_fractional_scale_v1 *fractional;
  struct zxdg_toplevel_decoration_v1 *decoration;
  struct wp_cursor_shape_device_v1 *cursor_device;
  struct zwp_text_input_v3 *text_input;
  struct zwp_relative_pointer_v1 *relative_pointer;
  struct zwp_locked_pointer_v1 *locked_pointer;
  struct zxdg_exported_v2 *exported;
  struct zwp_keyboard_shortcuts_inhibitor_v1 *inhibitor;
  char *exported_handle; /* the toplevel's xdg-foreign handle: a portal dialog's parent */
  int relative;

  struct { struct wl_output *output; uint32_t name; int32_t scale; int entered; } outputs[MAX_OUTPUTS];
  int output_count;

  int32_t width, height, pending_width, pending_height;
  int32_t normal_width, normal_height, min_width, min_height;
  int resizable, fullscreen, pending_fullscreen;
  int configured, suspended, pending_suspended, server_decorated;
  int32_t fractional120, preferred_scale, applied_scale120;
  int32_t buffer_scale; /* the wl_surface buffer scale last set (no viewport), 0 none */

  uint32_t serial, pointer_serial, left_press_serial;
  int32_t cursor_shape;

  struct xkb_context *xkb;
  struct xkb_keymap *keymap;
  struct xkb_state *xkb_state;
  struct xkb_compose_state *compose; /* dead keys and compose sequences, loaded at the first one */
  int compose_tried;
  int compose_preview; /* report an open sequence as a composition */
  int compose_shown;
  char compose_next[64]; /* what it shows after the key being read; compose_changed says so */
  int compose_changed;
  char *keymap_text; /* the compositor's keymap, for a client that serves keyboards of its own */
  size_t keymap_length;
  int keymap_changed;
  int32_t repeat_rate, repeat_delay;
  int keyboard_entered;

  int text_wanted, text_entered, text_enabled, text_secure;
  int32_t text_rect[4];
  char *preedit_pending, *preedit_shown, *commit_pending;
  int32_t preedit_begin, preedit_end;
  char *surrounding; /* the text around the caret the client offers the input method, or NULL */
  int32_t surround_cursor, surround_anchor;
  int delete_pending;
  uint32_t delete_before, delete_after;

  struct wl_data_offer *selection;
  struct wl_data_source *source;
  int source_forwards;    /* the source stands for another program's clipboard: its reads become requests */
  char *source_image;     /* the image type of source_text, or NULL for text */
  size_t source_len;
  char *selection_mimes; /* newline-separated types of the clipboard outside, or of what this window copied */
  int selection_changed;
  struct { char *mime; int fd; } reads[MAX_READS]; /* unanswered reads of a forwarded selection */
  int read_count;
  char *source_text;
  owned_format formats[MAX_FORMATS];
  size_t format_count;
  int paste_fd;
  int paste_media; /* 0 text, otherwise one-based media_mimes index */
  struct wl_data_offer *drag; /* the offer of a drag over the window carrying files */
  /* The offer of a drag over the window that it turned down, kept until the drag leaves: wlroots ends a drag whose offer is destroyed. */
  struct wl_data_offer *declined;
  struct wl_data_source *uri_drag; /* the link dragged out of the window */
  char *uri_drag_text;
  size_t uri_drag_len;
  int uri_drag_dropped, uri_drag_result; /* dropped: its target may still read it */
  int dropping; /* the drop is being read: the drag ends when it is */
  int drop_fd; /* the dropped data being read, or -1 */
  int image_drops, drop_media; /* zero-based media_mimes index, URI list first */
  double drop_x, drop_y;
  char *drop_buf;
  size_t drop_len, drop_cap;
  int wake_fd; /* a descriptor the host also sleeps on (the accessibility bus), or -1 */
  int watch_fd; /* one more, the app's own (a compositor's client socket), or -1 */
  int portal_fd; /* the desktop portal's bus while a file dialog is open, or -1 */
  char *paste_buf;
  size_t paste_len, paste_cap;
  struct { int fd; char *text; size_t at, len; } writes[MAX_WRITES];
  int write_count;

  /* Frame pacing: the wl_surface.frame callback the next present carries, and wp_presentation feedback. */
  struct wl_callback *frame_callback; /* in flight: no drawing until it is done */
  uint32_t frame_time;                /* the last callback's timestamp (ms) */
  uint64_t callbacks, requests;       /* callbacks done; frames requested */
  uint64_t presented, discarded;      /* presentation feedback outcomes */
  uint64_t presented_ns, refresh_ns;  /* the last presented frame's time (presentation clock) and output refresh */
  uint32_t presented_flags;

  rw_event *queue;
  int queue_head, queue_len, queue_cap;
  int failed;
} rw;

static void push(rw *w, rw_event e) {
  if (w->queue_len == w->queue_cap) {
    int cap = w->queue_cap ? w->queue_cap * 2 : 64;
    rw_event *grown = realloc(w->queue, sizeof(rw_event) * cap);
    if (!grown) { free(e.text); w->failed = 1; return; }
    w->queue = grown;
    w->queue_cap = cap;
  }
  w->queue[w->queue_len++] = e;
}
static void push_kind(rw *w, int32_t kind, int32_t a, int32_t b, uint32_t time, double x, double y) {
  push(w, (rw_event){.kind = kind, .a = a, .b = b, .time = time, .x = x, .y = y});
}
static char *copy(const char *text) { return strdup(text ? text : ""); }

/* ---- scale and geometry ---- */

static int32_t integer_scale(rw *w) {
  if (w->preferred_scale > 0) return w->preferred_scale;
  int32_t scale = 1;
  for (int i = 0; i < w->output_count; ++i)
    if (w->outputs[i].entered && w->outputs[i].scale > scale) scale = w->outputs[i].scale;
  return scale;
}
/* Logical size and scale go to the compositor with the next commit, which the Vulkan present makes. With a
 * viewport the buffer may be any size (fractional or integer scale); without one the integer buffer scale says it,
 * and it waits for rw_buffer_scale: the host sets it when it reports the new drawable size, so the commit that
 * carries it is the present of the resized swapchain (a buffer not divisible by the scale is a protocol error). */
static void apply_geometry(rw *w) {
  int32_t scale120 = w->viewporter && w->fractional120 > 0 ? w->fractional120 : 120 * integer_scale(w);
  if (w->viewport) wp_viewport_set_destination(w->viewport, w->width, w->height);
  else if (w->compositor_version < 3) scale120 = 120;
  w->applied_scale120 = scale120;
}
/* Without a viewport: the integer buffer scale of the drawable size the host announced, for the next commit (1 for a
 * window kept at its logical size). */
void rw_buffer_scale(rw *w, int32_t scale) {
  if (w->viewport || w->compositor_version < 3 || scale < 1 || scale == w->buffer_scale) return;
  wl_surface_set_buffer_scale(w->surface, scale);
  w->buffer_scale = scale;
}

/* ---- xdg-shell ---- */

static void wm_ping(void *data, struct xdg_wm_base *wm, uint32_t serial) { (void)data; xdg_wm_base_pong(wm, serial); }
static const struct xdg_wm_base_listener wm_listener = {.ping = wm_ping};

/* Fixed hints describe the windowed size, even while the output dictates fullscreen geometry. */
static void size_hints(rw *w) {
  /* Lift the old maximum before growing a fixed window. */
  xdg_toplevel_set_max_size(w->toplevel, 0, 0);
  if (w->resizable) xdg_toplevel_set_min_size(w->toplevel, w->min_width, w->min_height);
  else {
    xdg_toplevel_set_min_size(w->toplevel, w->normal_width, w->normal_height);
    xdg_toplevel_set_max_size(w->toplevel, w->normal_width, w->normal_height);
  }
}
static void windowed_size(rw *w, int32_t width, int32_t height) {
  w->normal_width = width < w->min_width ? w->min_width : width;
  w->normal_height = height < w->min_height ? w->min_height : height;
  if (!w->fullscreen) {
    w->width = w->normal_width;
    w->height = w->normal_height;
  }
}
static void xdg_surface_configure(void *data, struct xdg_surface *surface, uint32_t serial) {
  rw *w = data;
  xdg_surface_ack_configure(surface, serial);
  w->fullscreen = w->pending_fullscreen;
  if (w->fullscreen) {
    if (w->pending_width > 0) w->width = w->pending_width;
    if (w->pending_height > 0) w->height = w->pending_height;
  } else {
    windowed_size(w, w->resizable && w->pending_width > 0 ? w->pending_width : w->normal_width,
                  w->resizable && w->pending_height > 0 ? w->pending_height : w->normal_height);
  }
  w->pending_width = w->pending_height = 0;
  if (w->configured && w->pending_suspended != w->suspended) push_kind(w, RW_VISIBLE, !w->pending_suspended, 0, 0, 0, 0);
  w->suspended = w->pending_suspended;
  w->configured = 1;
  apply_geometry(w);
}
static const struct xdg_surface_listener xdg_surface_listener = {.configure = xdg_surface_configure};

static void toplevel_configure(void *data, struct xdg_toplevel *toplevel, int32_t width, int32_t height, struct wl_array *states) {
  rw *w = data;
  (void)toplevel;
  w->pending_width = width;
  w->pending_height = height;
  w->pending_suspended = 0;
  uint32_t *state;
  w->pending_fullscreen = 0;
  wl_array_for_each(state, states) {
    if (*state == XDG_TOPLEVEL_STATE_SUSPENDED) w->pending_suspended = 1;
    if (*state == XDG_TOPLEVEL_STATE_FULLSCREEN) w->pending_fullscreen = 1;
  }
}
static void toplevel_close(void *data, struct xdg_toplevel *toplevel) { (void)toplevel; push_kind(data, RW_CLOSE, 0, 0, 0, 0, 0); }
static void toplevel_bounds(void *data, struct xdg_toplevel *t, int32_t w, int32_t h) { (void)data; (void)t; (void)w; (void)h; }
static void toplevel_capabilities(void *data, struct xdg_toplevel *t, struct wl_array *c) { (void)data; (void)t; (void)c; }
static const struct xdg_toplevel_listener toplevel_listener = {
  .configure = toplevel_configure, .close = toplevel_close, .configure_bounds = toplevel_bounds, .wm_capabilities = toplevel_capabilities};

static void decoration_configure(void *data, struct zxdg_toplevel_decoration_v1 *d, uint32_t mode) {
  (void)d;
  ((rw *)data)->server_decorated = mode == ZXDG_TOPLEVEL_DECORATION_V1_MODE_SERVER_SIDE;
}
static const struct zxdg_toplevel_decoration_v1_listener decoration_listener = {.configure = decoration_configure};

/* ---- frame pacing ---- */

static void frame_done(void *data, struct wl_callback *callback, uint32_t time) {
  rw *w = data;
  wl_callback_destroy(callback);
  if (w->frame_callback == callback) w->frame_callback = NULL;
  w->frame_time = time;
  w->callbacks++;
}
static const struct wl_callback_listener frame_listener = {.done = frame_done};

static void feedback_sync_output(void *data, struct wp_presentation_feedback *f, struct wl_output *output) {
  (void)data; (void)f; (void)output;
}
static void feedback_presented(void *data, struct wp_presentation_feedback *f, uint32_t sec_hi, uint32_t sec_lo, uint32_t nsec,
                               uint32_t refresh, uint32_t seq_hi, uint32_t seq_lo, uint32_t flags) {
  rw *w = data;
  (void)seq_hi; (void)seq_lo;
  wp_presentation_feedback_destroy(f);
  w->presented++;
  w->presented_ns = (((uint64_t)sec_hi << 32) | sec_lo) * 1000000000ull + nsec;
  w->refresh_ns = refresh;
  w->presented_flags = flags;
}
static void feedback_discarded(void *data, struct wp_presentation_feedback *f) {
  rw *w = data;
  wp_presentation_feedback_destroy(f);
  w->discarded++;
}
static const struct wp_presentation_feedback_listener feedback_listener = {
  .sync_output = feedback_sync_output, .presented = feedback_presented, .discarded = feedback_discarded,
};
static void presentation_clock(void *data, struct wp_presentation *p, uint32_t clock) { (void)p; ((rw *)data)->presentation_clock = clock; }
static const struct wp_presentation_listener presentation_listener = {.clock_id = presentation_clock};

static void early_free(rw *w) {
  for (int i = 0; i < 2; ++i) {
    if (w->early[i].buffer) wl_buffer_destroy(w->early[i].buffer);
    w->early[i].buffer = NULL;
    w->early[i].busy = 0;
  }
  if (w->early_memory) munmap(w->early_memory, (size_t)w->early_w * w->early_h * 8);
  w->early_memory = NULL;
}
static void early_release(void *data, struct wl_buffer *buffer) {
  rw *w = data;
  for (int i = 0; i < 2; ++i) if (w->early[i].buffer == buffer) w->early[i].busy = 0;
  if (w->early_over && !w->early[0].busy && !w->early[1].busy) early_free(w);
}
static const struct wl_buffer_listener early_listener = {.release = early_release};
/* Rows of width * 4 bytes for a picture of the whole surface that needs no GPU, or NULL: no memory, none free now, or the GPU
 * has presented already. */
uint8_t *rw_early(rw *w, int32_t width, int32_t height, int32_t *slot) {
  if (!w->shm || w->early_over || width < 1 || height < 1 || (int64_t)width * height > INT32_MAX / 8) return NULL;
  if (w->early_memory && (w->early_w != width || w->early_h != height)) early_free(w);
  size_t bytes = (size_t)width * height * 4;
  if (!w->early_memory) {
    int fd = memfd_create("pxui-early", MFD_CLOEXEC);
    if (fd < 0) return NULL;
    void *memory = ftruncate(fd, bytes * 2) ? MAP_FAILED : mmap(NULL, bytes * 2, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0);
    if (memory == MAP_FAILED) { close(fd); return NULL; }
    w->early_memory = memory; w->early_w = width; w->early_h = height;
    struct wl_shm_pool *pool = wl_shm_create_pool(w->shm, fd, bytes * 2);
    for (int i = 0; i < 2; ++i) {
      w->early[i].buffer = wl_shm_pool_create_buffer(pool, i * bytes, width, height, width * 4, WL_SHM_FORMAT_XRGB8888);
      wl_buffer_add_listener(w->early[i].buffer, &early_listener, w);
    }
    wl_shm_pool_destroy(pool);
    close(fd);
  }
  *slot = w->early[0].busy ? 1 : 0;
  return w->early[*slot].busy ? NULL : w->early_memory + *slot * bytes;
}
/* Without wp_viewport the surface needs its integer buffer scale before a buffer of that size. */
void rw_present_early(rw *w, int32_t slot) {
  w->early[slot].busy = 1;
  wl_surface_attach(w->surface, w->early[slot].buffer, 0, 0);
  if (w->compositor_version >= 4) wl_surface_damage_buffer(w->surface, 0, 0, w->early_w, w->early_h);
  else wl_surface_damage(w->surface, 0, 0, INT32_MAX, INT32_MAX);
  wl_surface_commit(w->surface);
  wl_display_flush(w->display);
}
/* The GPU presents from now on. */
void rw_early_over(rw *w) {
  w->early_over = 1;
  if (w->early_memory && !w->early[0].busy && !w->early[1].busy) early_free(w);
}
/* Asks for a frame callback (and presentation feedback) with the surface's next commit: the Vulkan present the host
 * makes right after. No-op while one is in flight. */
void rw_request_frame(rw *w) {
  if (w->frame_callback) return;
  w->frame_callback = wl_surface_frame(w->surface);
  wl_callback_add_listener(w->frame_callback, &frame_listener, w);
  w->requests++;
  if (w->presentation) {
    struct wp_presentation_feedback *f = wp_presentation_feedback(w->presentation, w->surface);
    wp_presentation_feedback_add_listener(f, &feedback_listener, w);
  }
}
/* 1 when no frame callback is in flight: the compositor wants (or has never been asked for) a frame. */
int32_t rw_frame_ready(rw *w) { return w->frame_callback == NULL; }
/* Counters: [callbacks, requests, presented, discarded, presented_ns, refresh_ns, flags, clock_id]. */
void rw_frame_stats(rw *w, uint64_t *out) {
  out[0] = w->callbacks; out[1] = w->requests; out[2] = w->presented; out[3] = w->discarded;
  out[4] = w->presented_ns; out[5] = w->refresh_ns; out[6] = w->presented_flags; out[7] = w->presentation_clock;
}

/* ---- scale sources ---- */

static void fractional_preferred(void *data, struct wp_fractional_scale_v1 *f, uint32_t scale) {
  rw *w = data;
  (void)f;
  w->fractional120 = (int32_t)scale;
  apply_geometry(w);
}
static const struct wp_fractional_scale_v1_listener fractional_listener = {.preferred_scale = fractional_preferred};

static void surface_enter(void *data, struct wl_surface *s, struct wl_output *output) {
  rw *w = data;
  (void)s;
  for (int i = 0; i < w->output_count; ++i) if (w->outputs[i].output == output) w->outputs[i].entered = 1;
  apply_geometry(w);
}
static void surface_leave(void *data, struct wl_surface *s, struct wl_output *output) {
  rw *w = data;
  (void)s;
  for (int i = 0; i < w->output_count; ++i) if (w->outputs[i].output == output) w->outputs[i].entered = 0;
  apply_geometry(w);
}
static void surface_preferred_scale(void *data, struct wl_surface *s, int32_t scale) {
  rw *w = data;
  (void)s;
  w->preferred_scale = scale;
  apply_geometry(w);
}
static void surface_preferred_transform(void *data, struct wl_surface *s, uint32_t t) { (void)data; (void)s; (void)t; }
static const struct wl_surface_listener surface_listener = {
  .enter = surface_enter, .leave = surface_leave, .preferred_buffer_scale = surface_preferred_scale,
  .preferred_buffer_transform = surface_preferred_transform};

static void output_geometry(void *d, struct wl_output *o, int32_t x, int32_t y, int32_t pw, int32_t ph, int32_t sp,
                            const char *make, const char *model, int32_t t) {
  (void)d; (void)o; (void)x; (void)y; (void)pw; (void)ph; (void)sp; (void)make; (void)model; (void)t;
}
static void output_mode(void *d, struct wl_output *o, uint32_t f, int32_t w, int32_t h, int32_t r) { (void)d; (void)o; (void)f; (void)w; (void)h; (void)r; }
static void output_done(void *data, struct wl_output *o) { (void)o; rw *w = data; if (w->surface) apply_geometry(w); }
static void output_scale(void *data, struct wl_output *output, int32_t scale) {
  rw *w = data;
  for (int i = 0; i < w->output_count; ++i) if (w->outputs[i].output == output) w->outputs[i].scale = scale;
}
static void output_name(void *d, struct wl_output *o, const char *n) { (void)d; (void)o; (void)n; }
static const struct wl_output_listener output_listener = {
  .geometry = output_geometry, .mode = output_mode, .done = output_done, .scale = output_scale, .name = output_name,
  .description = output_name};

/* ---- pointer ---- */

/* The XCursor theme's cursor for the current shape (XCURSOR_THEME/XCURSOR_SIZE, at the outputs' integer scale), or
 * NULL: no wl_shm, no theme, or none of the shape's names in it. */
static struct wl_cursor *theme_cursor(rw *w) {
  if (!w->shm || w->cursor_shape <= 0) return NULL;
  int32_t scale = integer_scale(w);
  if (!w->cursor_theme || w->theme_scale != scale) {
    if (w->cursor_theme) wl_cursor_theme_destroy(w->cursor_theme);
    const char *size = getenv("XCURSOR_SIZE");
    int px = size && atoi(size) > 0 ? atoi(size) : 24;
    w->cursor_theme = wl_cursor_theme_load(getenv("XCURSOR_THEME"), px * scale, w->shm);
    w->theme_scale = scale;
  }
  if (!w->cursor_theme) return NULL;
  /* cursor-shape-v1 codes to the CSS names, then the X11 core names older themes use, then the arrow */
  static const char *const css[] = {NULL, "default", "context-menu", "help", "pointer", "progress", "wait", "cell", "crosshair",
    "text", "vertical-text", "alias", "copy", "move", "no-drop", "not-allowed", "grab", "grabbing", "e-resize", "n-resize",
    "ne-resize", "nw-resize", "s-resize", "se-resize", "sw-resize", "w-resize", "ew-resize", "ns-resize", "nesw-resize",
    "nwse-resize", "col-resize", "row-resize", "all-scroll", "zoom-in", "zoom-out"};
  const char *names[4] = {css[w->cursor_shape], css[w->cursor_shape], "default", "left_ptr"};
  if (w->cursor_shape == WP_CURSOR_SHAPE_DEVICE_V1_SHAPE_TEXT) names[1] = "xterm";
  else if (w->cursor_shape == WP_CURSOR_SHAPE_DEVICE_V1_SHAPE_EW_RESIZE) names[1] = "sb_h_double_arrow";
  else if (w->cursor_shape == WP_CURSOR_SHAPE_DEVICE_V1_SHAPE_NS_RESIZE) names[1] = "sb_v_double_arrow";
  else if (w->cursor_shape == WP_CURSOR_SHAPE_DEVICE_V1_SHAPE_POINTER) names[1] = "hand2";
  for (int i = 0; i < 4; ++i) {
    struct wl_cursor *c = wl_cursor_theme_get_cursor(w->cursor_theme, names[i]);
    if (c && c->image_count) return c;
  }
  return NULL;
}
static void set_cursor_now(rw *w) {
  if ((w->relative || !w->cursor_shape) && w->pointer && w->pointer_serial) { wl_pointer_set_cursor(w->pointer, w->pointer_serial, NULL, 0, 0); return; }
  if (!w->pointer || !w->pointer_serial) return;
  if (w->cursor_shape == CURSOR_PICTURE) {
    wl_pointer_set_cursor(w->pointer, w->pointer_serial, w->picture_surface, w->picture_hot_x, w->picture_hot_y);
    return;
  }
  if (w->cursor_manager) {
    if (!w->cursor_device) w->cursor_device = wp_cursor_shape_manager_v1_get_pointer(w->cursor_manager, w->pointer);
    wp_cursor_shape_device_v1_set_shape(w->cursor_device, w->pointer_serial, (uint32_t)w->cursor_shape);
    return;
  }
  /* no cursor-shape-v1: the theme's first image on a surface of our own (an animated cursor shows its first frame) */
  struct wl_cursor *c = theme_cursor(w);
  if (!c) return;
  struct wl_cursor_image *image = c->images[0];
  struct wl_buffer *buffer = wl_cursor_image_get_buffer(image);
  if (!buffer) return;
  if (!w->cursor_surface) w->cursor_surface = wl_compositor_create_surface(w->compositor);
  int32_t scale = w->theme_scale > 0 ? w->theme_scale : 1;
  if (w->compositor_version >= 3) wl_surface_set_buffer_scale(w->cursor_surface, scale);
  wl_surface_attach(w->cursor_surface, buffer, 0, 0);
  wl_surface_damage(w->cursor_surface, 0, 0, INT32_MAX, INT32_MAX);
  wl_surface_commit(w->cursor_surface);
  wl_pointer_set_cursor(w->pointer, w->pointer_serial, w->cursor_surface, (int32_t)image->hotspot_x / scale, (int32_t)image->hotspot_y / scale);
}
static void picture_release(void *data, struct wl_buffer *buffer) { (void)buffer; *(int *)data = 0; }
static const struct wl_buffer_listener picture_listener = {.release = picture_release};
static int make_pictures(rw *w) {
  if (w->picture_surface) return 1;
  if (!w->shm) return 0;
  int fd = memfd_create("pxui-cursor", MFD_CLOEXEC);
  if (fd < 0) return 0;
  void *memory = ftruncate(fd, PICTURE_BYTES * PICTURE_SLOTS) ? MAP_FAILED
    : mmap(NULL, PICTURE_BYTES * PICTURE_SLOTS, PROT_READ | PROT_WRITE, MAP_SHARED, fd, 0);
  if (memory == MAP_FAILED) { close(fd); return 0; }
  w->picture_memory = memory;
  struct wl_shm_pool *pool = wl_shm_create_pool(w->shm, fd, PICTURE_BYTES * PICTURE_SLOTS);
  for (int i = 0; i < PICTURE_SLOTS; ++i) {
    w->pictures[i].buffer = wl_shm_pool_create_buffer(pool, i * PICTURE_BYTES, PICTURE_SIDE, PICTURE_SIDE, PICTURE_SIDE * 4, WL_SHM_FORMAT_ARGB8888);
    wl_buffer_add_listener(w->pictures[i].buffer, &picture_listener, &w->pictures[i].busy);
  }
  wl_shm_pool_destroy(pool);
  close(fd);
  w->picture_surface = wl_compositor_create_surface(w->compositor);
  if (w->viewporter) w->picture_viewport = wp_viewporter_get_viewport(w->viewporter, w->picture_surface);
  return 1;
}
static void pointer_enter(void *data, struct wl_pointer *p, uint32_t serial, struct wl_surface *s, wl_fixed_t x, wl_fixed_t y) {
  rw *w = data;
  (void)p; (void)s;
  w->pointer_serial = serial;
  set_cursor_now(w); /* a pointer entering a surface has no cursor until the client sets one */
  push_kind(w, RW_MOTION, 0, 0, 0, wl_fixed_to_double(x), wl_fixed_to_double(y));
}
static void pointer_leave(void *data, struct wl_pointer *p, uint32_t serial, struct wl_surface *s) {
  (void)p; (void)serial; (void)s;
  push_kind(data, RW_LEAVE, 0, 0, 0, 0, 0);
}
static void pointer_motion(void *data, struct wl_pointer *p, uint32_t time, wl_fixed_t x, wl_fixed_t y) {
  (void)p;
  push_kind(data, RW_MOTION, 0, 0, time, wl_fixed_to_double(x), wl_fixed_to_double(y));
}
static void end_uri_drag(rw *w, struct wl_data_source *source, int result) {
  if (source != w->uri_drag) return;
  wl_data_source_destroy(source);
  w->uri_drag = NULL;
  free(w->uri_drag_text);
  w->uri_drag_text = NULL;
  w->uri_drag_dropped = 0;
  w->uri_drag_result = result;
}
static void compose_show(rw *w, const char *preview) {
  int length = (int)strlen(preview);
  w->compose_shown = length > 0;
  push(w, (rw_event){.kind = RW_PREEDIT, .a = length, .b = length, .text = copy(preview)});
}
static void compose_forget(rw *w) {
  if (w->compose) xkb_compose_state_reset(w->compose);
  if (w->compose_shown) compose_show(w, "");
}
static void pointer_button(void *data, struct wl_pointer *p, uint32_t serial, uint32_t time, uint32_t button, uint32_t state) {
  rw *w = data;
  (void)p;
  w->serial = serial;
  /* A dead key pressed before a click was meant for where the typing was then. */
  if (state == WL_POINTER_BUTTON_STATE_PRESSED) compose_forget(w);
  if (button == BTN_LEFT) {
    /* A drag takes the pointer away until it is dropped: a compositor that still tells of the button refused it, silently. */
    if (w->uri_drag && !w->uri_drag_dropped) end_uri_drag(w, w->uri_drag, -1);
    w->left_press_serial = state == WL_POINTER_BUTTON_STATE_PRESSED ? serial : 0;
  }
  push_kind(w, RW_BUTTON, (int32_t)button, state == WL_POINTER_BUTTON_STATE_PRESSED, time, 0, 0);
  if (w->seat_version < 5) push_kind(w, RW_FRAME, 0, 0, time, 0, 0);
}
static void pointer_axis(void *data, struct wl_pointer *p, uint32_t time, uint32_t axis, wl_fixed_t value) {
  rw *w = data;
  (void)p;
  push_kind(w, RW_AXIS, (int32_t)axis, 0, time, wl_fixed_to_double(value), 0);
  if (w->seat_version < 5) push_kind(w, RW_FRAME, 0, 0, time, 0, 0);
}
static void pointer_frame(void *data, struct wl_pointer *p) { (void)p; push_kind(data, RW_FRAME, 0, 0, 0, 0, 0); }
static void pointer_source(void *data, struct wl_pointer *p, uint32_t source) { (void)p; push_kind(data, RW_AXIS_SOURCE, (int32_t)source, 0, 0, 0, 0); }
static void pointer_stop(void *data, struct wl_pointer *p, uint32_t time, uint32_t axis) { (void)p; push_kind(data, RW_AXIS_STOP, (int32_t)axis, 0, time, 0, 0); }
static void pointer_discrete(void *data, struct wl_pointer *p, uint32_t axis, int32_t discrete) {
  (void)p;
  push_kind(data, RW_AXIS_DISCRETE, (int32_t)axis, discrete * 120, 0, 0, 0);
}
static void pointer_value120(void *data, struct wl_pointer *p, uint32_t axis, int32_t value120) {
  (void)p;
  push_kind(data, RW_AXIS_DISCRETE, (int32_t)axis, value120, 0, 0, 0);
}
static void pointer_direction(void *data, struct wl_pointer *p, uint32_t axis, uint32_t direction) { (void)data; (void)p; (void)axis; (void)direction; }
static const struct wl_pointer_listener pointer_listener = {
  .enter = pointer_enter, .leave = pointer_leave, .motion = pointer_motion, .button = pointer_button, .axis = pointer_axis,
  .frame = pointer_frame, .axis_source = pointer_source, .axis_stop = pointer_stop, .axis_discrete = pointer_discrete,
  .axis_value120 = pointer_value120, .axis_relative_direction = pointer_direction};

/* ---- keyboard ---- */

static void keyboard_keymap(void *data, struct wl_keyboard *k, uint32_t format, int32_t fd, uint32_t size) {
  rw *w = data;
  (void)k;
  if (format != WL_KEYBOARD_KEYMAP_FORMAT_XKB_V1) { close(fd); return; }
  char *map = mmap(NULL, size, PROT_READ, MAP_PRIVATE, fd, 0);
  close(fd);
  if (map == MAP_FAILED) return;
  struct xkb_keymap *keymap = xkb_keymap_new_from_string(w->xkb, map, XKB_KEYMAP_FORMAT_TEXT_V1, XKB_KEYMAP_COMPILE_NO_FLAGS);
  struct xkb_state *state = keymap ? xkb_state_new(keymap) : NULL;
  size_t length = strnlen(map, size);
  char *text = state ? malloc(length) : NULL;
  if (text) memcpy(text, map, length);
  munmap(map, size);
  if (!state) { xkb_keymap_unref(keymap); return; }
  if (text) {
    free(w->keymap_text);
    w->keymap_text = text;
    w->keymap_length = length;
    w->keymap_changed = 1;
  }
  xkb_state_unref(w->xkb_state);
  xkb_keymap_unref(w->keymap);
  w->keymap = keymap;
  w->xkb_state = state;
}
static void keyboard_enter(void *data, struct wl_keyboard *k, uint32_t serial, struct wl_surface *s, struct wl_array *keys) {
  rw *w = data;
  (void)k; (void)s; (void)keys;
  w->serial = serial;
  w->keyboard_entered = 1;
  push_kind(w, RW_FOCUS, 1, 0, 0, 0, 0);
}
static void keyboard_leave(void *data, struct wl_keyboard *k, uint32_t serial, struct wl_surface *s) {
  rw *w = data;
  (void)k; (void)serial; (void)s;
  w->keyboard_entered = 0;
  compose_forget(w);
  push_kind(w, RW_FOCUS, 0, 0, 0, 0, 0);
}
/* The keysym that names a key for shortcuts: its unshifted one. A layout of another script, Russian for one, borrows the
   letter from a Latin layout beside it, so that shortcuts stay on their keys. */
static xkb_keysym_t shortcut_symbol(struct xkb_keymap *map, xkb_keycode_t code, xkb_layout_index_t layout) {
  const xkb_keysym_t *syms = NULL;
  xkb_keysym_t sym = XKB_KEY_NoSymbol;
  if (layout != XKB_LAYOUT_INVALID && xkb_keymap_key_get_syms_by_level(map, code, layout, 0, &syms) > 0) sym = syms[0];
  if (xkb_keysym_to_utf32(sym) < 0x250) return sym;
  for (xkb_layout_index_t other = 0; other < xkb_keymap_num_layouts_for_key(map, code); other++)
    if (xkb_keymap_key_get_syms_by_level(map, code, other, 0, &syms) > 0 && xkb_keysym_to_utf32(syms[0]) - 0x21u < 0x5e) return syms[0];
  return sym;
}
/* Dead keys and compose sequences, as the user's locale spells them (~/.XCompose too). The input method composes them where it
   takes the keys; where it does not, a password field for one, they are composed here, or the character cannot be typed. */
static struct xkb_compose_state *composer(rw *w) {
  if (w->compose_tried) return w->compose;
  w->compose_tried = 1;
  const char *locale = getenv("LC_ALL");
  if (!locale || !*locale) locale = getenv("LC_CTYPE");
  if (!locale || !*locale) locale = getenv("LANG");
  /* The C locale composes nothing. */
  if (!locale || !*locale || !strcmp(locale, "POSIX") || (locale[0] == 'C' && (!locale[1] || locale[1] == '.'))) locale = "en_US.UTF-8";
  struct xkb_compose_table *table = xkb_compose_table_new_from_locale(w->xkb, locale, XKB_COMPOSE_COMPILE_NO_FLAGS);
  if (!table) table = xkb_compose_table_new_from_locale(w->xkb, "en_US.UTF-8", XKB_COMPOSE_COMPILE_NO_FLAGS);
  if (table) w->compose = xkb_compose_state_new(table, XKB_COMPOSE_STATE_NO_FLAGS);
  xkb_compose_table_unref(table);
  return w->compose;
}
/* What a sequence shows while open: the mark of a dead key, else what the key types. */
static const char *compose_mark(xkb_keysym_t sym, const char *typed) {
  static const char *const marks[] = {"`", "´", "^", "~", "¯", "˘", "˙", "¨", "˚", "˝", "ˇ", "¸", "˛"}; /* dead_grave .. dead_ogonek */
  if (sym >= XKB_KEY_dead_grave && sym < XKB_KEY_dead_grave + sizeof marks / sizeof *marks) return marks[sym - XKB_KEY_dead_grave];
  return *typed ? typed : "·";
}
static void compose_next(rw *w, const char *preview) {
  if (!w->compose_preview) return;
  snprintf(w->compose_next, sizeof w->compose_next, "%s", preview);
  w->compose_changed = 1;
}
/* What a pressed key types once composed: nothing while a sequence is open or when the key cancels it, its result when it closes,
   else what it typed already. Says whether the sequence took the key, which then does not repeat: 2 for a Backspace that takes
   back one that is open, and nothing before it. */
static int compose_key(rw *w, xkb_keycode_t code, char *text, size_t size) {
  xkb_keysym_t sym = xkb_state_key_get_one_sym(w->xkb_state, code);
  int starts = (sym >= XKB_KEY_dead_grave && sym <= XKB_KEY_dead_greek) || sym == XKB_KEY_Multi_key;
  if (!w->compose && !starts) return 0;
  struct xkb_compose_state *compose = composer(w);
  if (compose && sym == XKB_KEY_BackSpace && xkb_compose_state_get_status(compose) == XKB_COMPOSE_COMPOSING) {
    xkb_compose_state_reset(compose);
    text[0] = 0;
    if (w->compose_shown) compose_next(w, "");
    return 2;
  }
  if (!compose || xkb_compose_state_feed(compose, sym) != XKB_COMPOSE_FEED_ACCEPTED) return 0;
  enum xkb_compose_status status = xkb_compose_state_get_status(compose);
  if (status == XKB_COMPOSE_NOTHING) return 0;
  if (status == XKB_COMPOSE_COMPOSING) {
    compose_next(w, compose_mark(sym, text));
    text[0] = 0;
    return 1;
  }
  text[0] = 0;
  if (status == XKB_COMPOSE_COMPOSED) xkb_compose_state_get_utf8(compose, text, size);
  xkb_compose_state_reset(compose);
  /* The text ends the composition shown; with none to type, it has to be ended. */
  if (status == XKB_COMPOSE_COMPOSED && *text) w->compose_shown = 0;
  else if (w->compose_shown) compose_next(w, "");
  return status == XKB_COMPOSE_COMPOSED;
}
static void keyboard_key(void *data, struct wl_keyboard *k, uint32_t serial, uint32_t time, uint32_t key, uint32_t state) {
  rw *w = data;
  (void)k;
  w->serial = serial;
  if (!w->xkb_state) return;
  xkb_keycode_t code = key + 8;
  int down = state == WL_KEYBOARD_KEY_STATE_PRESSED;
  /* The symbol names the key (as SDL's keycode does); the shifted text is what it types. */
  xkb_keysym_t sym = shortcut_symbol(w->keymap, code, xkb_state_key_get_layout(w->xkb_state, code));
  char text[256] = "";
  if (down) xkb_state_key_get_utf8(w->xkb_state, code, text, sizeof text);
  int mods = xkb_state_mod_name_is_active(w->xkb_state, XKB_MOD_NAME_SHIFT, XKB_STATE_MODS_EFFECTIVE) > 0;
  if (xkb_state_mod_name_is_active(w->xkb_state, XKB_MOD_NAME_CTRL, XKB_STATE_MODS_EFFECTIVE) > 0) mods |= 2;
  if (xkb_state_mod_name_is_active(w->xkb_state, XKB_MOD_NAME_ALT, XKB_STATE_MODS_EFFECTIVE) > 0) mods |= 4;
  if (xkb_state_mod_name_is_active(w->xkb_state, XKB_MOD_NAME_LOGO, XKB_STATE_MODS_EFFECTIVE) > 0) mods |= 8;
  int composed = down && !(mods & (2 | 4 | 8)) ? compose_key(w, code, text, sizeof text) : 0;
  push(w, (rw_event){.kind = RW_KEY, .a = down, .b = (int32_t)key, .c = (int32_t)sym, .d = !composed && xkb_keymap_key_repeats(w->keymap, code),
                     .e = mods, .time = time, .x = (double)xkb_keysym_to_utf32(sym), .y = composed == 2, .text = down && *text ? copy(text) : NULL});
  if (w->compose_changed) compose_show(w, w->compose_next);
  w->compose_changed = 0;
}
static void keyboard_modifiers(void *data, struct wl_keyboard *k, uint32_t serial, uint32_t depressed, uint32_t latched, uint32_t locked, uint32_t group) {
  rw *w = data;
  (void)k; (void)serial;
  if (w->xkb_state) xkb_state_update_mask(w->xkb_state, depressed, latched, locked, 0, 0, group);
  push(w, (rw_event){.kind = RW_MODIFIERS, .a = (int32_t)depressed, .b = (int32_t)latched, .c = (int32_t)locked, .d = (int32_t)group});
}
static void keyboard_repeat(void *data, struct wl_keyboard *k, int32_t rate, int32_t delay) {
  rw *w = data;
  (void)k;
  w->repeat_rate = rate;
  w->repeat_delay = delay;
}
static const struct wl_keyboard_listener keyboard_listener = {
  .keymap = keyboard_keymap, .enter = keyboard_enter, .leave = keyboard_leave, .key = keyboard_key,
  .modifiers = keyboard_modifiers, .repeat_info = keyboard_repeat};

static void pinch_begin(void *data, struct zwp_pointer_gesture_pinch_v1 *p, uint32_t serial, uint32_t time,
                        struct wl_surface *surface, uint32_t fingers) {
  (void)p; (void)serial; (void)surface; (void)fingers;
  push_kind(data, RW_PINCH, 1, 0, time, 1, 0);
}
static void pinch_update(void *data, struct zwp_pointer_gesture_pinch_v1 *p, uint32_t time, wl_fixed_t dx,
                         wl_fixed_t dy, wl_fixed_t scale, wl_fixed_t rotation) {
  (void)p; (void)dx; (void)dy; (void)rotation;
  push_kind(data, RW_PINCH, 0, 0, time, wl_fixed_to_double(scale), 0);
}
static void pinch_end(void *data, struct zwp_pointer_gesture_pinch_v1 *p, uint32_t serial, uint32_t time, int32_t cancelled) {
  (void)data; (void)p; (void)serial; (void)time; (void)cancelled;
}
static const struct zwp_pointer_gesture_pinch_v1_listener pinch_listener = {
  .begin = pinch_begin, .update = pinch_update, .end = pinch_end};
static void bind_pinch(rw *w) {
  if (w->gestures && w->pointer && !w->pinch) {
    w->pinch = zwp_pointer_gestures_v1_get_pinch_gesture(w->gestures, w->pointer);
    zwp_pointer_gesture_pinch_v1_add_listener(w->pinch, &pinch_listener, w);
  }
}

static void seat_capabilities(void *data, struct wl_seat *seat, uint32_t caps) {
  rw *w = data;
  if ((caps & WL_SEAT_CAPABILITY_POINTER) && !w->pointer) {
    w->pointer = wl_seat_get_pointer(seat);
    wl_pointer_add_listener(w->pointer, &pointer_listener, w);
    bind_pinch(w);
  } else if (!(caps & WL_SEAT_CAPABILITY_POINTER) && w->pointer) {
    if (w->locked_pointer) { zwp_locked_pointer_v1_destroy(w->locked_pointer); w->locked_pointer = NULL; }
    if (w->relative_pointer) { zwp_relative_pointer_v1_destroy(w->relative_pointer); w->relative_pointer = NULL; }
    if (w->cursor_device) { wp_cursor_shape_device_v1_destroy(w->cursor_device); w->cursor_device = NULL; }
    if (w->pinch) { zwp_pointer_gesture_pinch_v1_destroy(w->pinch); w->pinch = NULL; }
    wl_pointer_destroy(w->pointer);
    w->pointer = NULL;
  }
  if ((caps & WL_SEAT_CAPABILITY_KEYBOARD) && !w->keyboard) {
    w->keyboard = wl_seat_get_keyboard(seat);
    wl_keyboard_add_listener(w->keyboard, &keyboard_listener, w);
  } else if (!(caps & WL_SEAT_CAPABILITY_KEYBOARD) && w->keyboard) {
    /* An unplugged keyboard sends no leave and no release: a key held on it must not repeat. */
    if (w->keyboard_entered) keyboard_leave(w, w->keyboard, 0, NULL);
    wl_keyboard_destroy(w->keyboard);
    w->keyboard = NULL;
  }
}
static void seat_name(void *data, struct wl_seat *seat, const char *name) { (void)data; (void)seat; (void)name; }
static const struct wl_seat_listener seat_listener = {.capabilities = seat_capabilities, .name = seat_name};

/* ---- text-input-v3 ---- */

/* Turning text input off takes the composition away without a word from the input method: say so here. */
static void preedit_gone(rw *w) {
  free(w->preedit_pending);
  w->preedit_pending = NULL;
  if (w->preedit_shown && *w->preedit_shown) push(w, (rw_event){.kind = RW_PREEDIT, .text = copy("")});
  free(w->preedit_shown);
  w->preedit_shown = NULL;
}
static void text_off(rw *w) {
  zwp_text_input_v3_disable(w->text_input);
  w->text_enabled = 0;
  preedit_gone(w);
}
static void text_sync(rw *w) {
  if (!w->text_input || !w->text_entered) return;
  if (w->text_wanted) {
    if (!w->text_enabled) zwp_text_input_v3_enable(w->text_input);
    zwp_text_input_v3_set_cursor_rectangle(w->text_input, w->text_rect[0], w->text_rect[1], w->text_rect[2], w->text_rect[3]);
    uint32_t hint = w->text_secure ? ZWP_TEXT_INPUT_V3_CONTENT_HINT_HIDDEN_TEXT | ZWP_TEXT_INPUT_V3_CONTENT_HINT_SENSITIVE_DATA : 0;
    uint32_t purpose = w->text_secure ? ZWP_TEXT_INPUT_V3_CONTENT_PURPOSE_PASSWORD : ZWP_TEXT_INPUT_V3_CONTENT_PURPOSE_NORMAL;
    zwp_text_input_v3_set_content_type(w->text_input, hint, purpose);
    if (!w->text_secure && w->surrounding) zwp_text_input_v3_set_surrounding_text(w->text_input, w->surrounding, w->surround_cursor, w->surround_anchor);
    w->text_enabled = 1;
  } else if (w->text_enabled) {
    text_off(w);
  } else {
    return;
  }
  zwp_text_input_v3_commit(w->text_input);
}
static void text_enter(void *data, struct zwp_text_input_v3 *t, struct wl_surface *s) {
  rw *w = data;
  (void)t; (void)s;
  w->text_entered = 1;
  w->text_enabled = 0;
  text_sync(w);
}
static void text_leave(void *data, struct zwp_text_input_v3 *t, struct wl_surface *s) {
  rw *w = data;
  (void)s;
  if (w->text_enabled) { text_off(w); zwp_text_input_v3_commit(t); }
  w->text_entered = w->text_enabled = 0;
}
static void text_preedit(void *data, struct zwp_text_input_v3 *t, const char *text, int32_t begin, int32_t end) {
  rw *w = data;
  (void)t;
  free(w->preedit_pending);
  w->preedit_pending = copy(text);
  w->preedit_begin = begin;
  w->preedit_end = end;
}
static void text_commit(void *data, struct zwp_text_input_v3 *t, const char *text) {
  rw *w = data;
  (void)t;
  free(w->commit_pending);
  w->commit_pending = copy(text);
}
/* Bytes around the cursor of the surrounding text to delete; applied with done, before the commit string. */
static void text_delete(void *data, struct zwp_text_input_v3 *t, uint32_t before, uint32_t after) {
  rw *w = data;
  (void)t;
  w->delete_pending = 1;
  w->delete_before = before;
  w->delete_after = after;
}
static void text_done(void *data, struct zwp_text_input_v3 *t, uint32_t serial) {
  rw *w = data;
  (void)t; (void)serial;
  if (w->delete_pending) push_kind(w, RW_DELETE, (int32_t)w->delete_before, (int32_t)w->delete_after, 0, 0, 0);
  w->delete_pending = 0;
  if (w->commit_pending && *w->commit_pending) push(w, (rw_event){.kind = RW_COMMIT, .text = w->commit_pending});
  else free(w->commit_pending);
  w->commit_pending = NULL;
  const char *preedit = w->preedit_pending ? w->preedit_pending : "";
  if (strcmp(preedit, w->preedit_shown ? w->preedit_shown : "")) {
    push(w, (rw_event){.kind = RW_PREEDIT, .a = w->preedit_begin, .b = w->preedit_end, .text = copy(preedit)});
    free(w->preedit_shown);
    w->preedit_shown = copy(preedit);
  }
  free(w->preedit_pending);
  w->preedit_pending = NULL; /* each done replaces the preedit: none sent means none shown */
  w->preedit_begin = w->preedit_end = 0;
}
static const struct zwp_text_input_v3_listener text_listener = {
  .enter = text_enter, .leave = text_leave, .preedit_string = text_preedit, .commit_string = text_commit,
  .delete_surrounding_text = text_delete, .done = text_done};

/* ---- clipboard ---- */

/* What an offer holds: the types this window reads as bits, and every type as newline-separated names. */
typedef struct { intptr_t bits; char *names; } offered;
static intptr_t offer_bits(struct wl_data_offer *offer) {
  offered *o = offer ? wl_data_offer_get_user_data(offer) : NULL;
  return o ? o->bits : 0;
}
static void offer_free(struct wl_data_offer *offer) {
  offered *o = wl_data_offer_get_user_data(offer);
  if (o) free(o->names);
  free(o);
  wl_data_offer_destroy(offer);
}
static void offer_offer(void *data, struct wl_data_offer *offer, const char *mime) {
  (void)offer;
  offered *o = data;
  if (!o) return;
  for (int i = 0; i < TEXT_MIMES; ++i) if (!strcmp(mime, text_mimes[i])) o->bits |= 1 << i;
  for (int i = 0; i <= CLIPBOARD_IMAGES; ++i) if (!strcmp(mime, media_mimes[i])) o->bits |= URI_LIST << i;
  size_t had = o->names ? strlen(o->names) : 0, more = strlen(mime);
  if (strchr(mime, '\n') || had + more >= MAX_MIMES) return;
  char *grown = realloc(o->names, had + more + 2);
  if (!grown) return;
  memcpy(grown + had, mime, more);
  memcpy(grown + had + more, "\n", 2);
  o->names = grown;
}
static void offer_actions(void *data, struct wl_data_offer *o, uint32_t a) { (void)data; (void)o; (void)a; }
static const struct wl_data_offer_listener offer_listener = {.offer = offer_offer, .source_actions = offer_actions, .action = offer_actions};

static void device_offer(void *data, struct wl_data_device *d, struct wl_data_offer *offer) {
  (void)data; (void)d;
  wl_data_offer_add_listener(offer, &offer_listener, calloc(1, sizeof(offered)));
}
/* Only the reader is nonblocking. A sender using a blocking write must be able to send more than a pipeful. */
static int transfer_pipe(int fds[2]) {
  if (pipe2(fds, O_CLOEXEC) != 0) return -1;
  if (fcntl(fds[0], F_SETFL, O_NONBLOCK) == 0) return 0;
  close(fds[0]);
  close(fds[1]);
  return -1;
}

/* Drag and drop prefers local file URIs. Clients may also opt into encoded images. */
void rw_set_image_drops(rw *w, int32_t enabled) { w->image_drops = enabled; }
static void drag_position(rw *w, uint32_t time, wl_fixed_t x, wl_fixed_t y) {
  w->drop_x = wl_fixed_to_double(x);
  w->drop_y = wl_fixed_to_double(y);
  if (!w->drop_media) push_kind(w, RW_DRAG, 0, 0, time, w->drop_x, w->drop_y);
}
static void declined_done(rw *w) {
  if (w->declined) offer_free(w->declined);
  w->declined = NULL;
}
static void drag_done(rw *w) {
  if (!w->drag) return;
  if (w->dropping && wl_data_offer_get_version(w->drag) >= 3) wl_data_offer_finish(w->drag);
  offer_free(w->drag);
  w->drag = NULL;
  w->dropping = 0;
}
static void device_enter(void *data, struct wl_data_device *d, uint32_t serial, struct wl_surface *s, wl_fixed_t x, wl_fixed_t y, struct wl_data_offer *offer) {
  rw *w = data;
  (void)d; (void)s;
  declined_done(w);
  if (w->dropping) { w->declined = offer; return; } /* the last drop is still being read */
  if (w->drag && !w->drop_media) push_kind(w, RW_DRAG_END, 0, 0, 0, 0, 0);
  drag_done(w);
  if (!offer) return;
  int last = w->image_drops ? CLIPBOARD_IMAGES : 0;
  int i = 0;
  while (i <= last && !(offer_bits(offer) & (URI_LIST << i))) ++i;
  /* A link of the window's own is no file to drop into it. */
  if (!i && w->uri_drag && !w->uri_drag_dropped && strncmp(w->uri_drag_text, "file:", 5)) i = last + 1;
  if (i > last) { wl_data_offer_accept(offer, serial, NULL); w->declined = offer; return; }
  w->drag = offer;
  w->drop_media = i;
  wl_data_offer_accept(offer, serial, media_mimes[i]);
  if (wl_data_offer_get_version(offer) >= 3)
    wl_data_offer_set_actions(offer, WL_DATA_DEVICE_MANAGER_DND_ACTION_COPY, WL_DATA_DEVICE_MANAGER_DND_ACTION_COPY);
  drag_position(w, 0, x, y);
}
static void device_leave(void *data, struct wl_data_device *d) {
  rw *w = data;
  (void)d;
  declined_done(w);
  if (!w->drag || w->dropping) return;
  drag_done(w);
  push_kind(w, RW_DRAG_END, 0, 0, 0, 0, 0);
}
static void device_motion(void *data, struct wl_data_device *d, uint32_t t, wl_fixed_t x, wl_fixed_t y) {
  rw *w = data;
  (void)d;
  if (w->drag && !w->dropping) drag_position(w, t, x, y);
}
static void device_drop(void *data, struct wl_data_device *d) {
  rw *w = data;
  (void)d;
  int fds[2];
  declined_done(w); /* over with the drop as well */
  if (!w->drag || w->dropping) return;
  if (transfer_pipe(fds) != 0) {
    push_kind(w, RW_DROP, w->drop_media + 1, -1, 0, w->drop_x, w->drop_y);
    drag_done(w);
    return;
  }
  wl_data_offer_receive(w->drag, media_mimes[w->drop_media], fds[1]);
  close(fds[1]);
  w->drop_fd = fds[0];
  w->dropping = 1;
}
static void device_selection(void *data, struct wl_data_device *d, struct wl_data_offer *offer) {
  rw *w = data;
  (void)d;
  if (w->selection) offer_free(w->selection);
  w->selection = offer;
  if (w->source) return; /* this window's own clipboard coming back */
  free(w->selection_mimes);
  offered *o = offer ? wl_data_offer_get_user_data(offer) : NULL;
  w->selection_mimes = o ? copy(o->names) : NULL;
  w->selection_changed = 1;
}
static const struct wl_data_device_listener device_listener = {
  .data_offer = device_offer, .enter = device_enter, .leave = device_leave, .motion = device_motion, .drop = device_drop,
  .selection = device_selection};

static void source_target(void *data, struct wl_data_source *s, const char *mime) { (void)data; (void)s; (void)mime; }
/* The write is queued and finished by service(): this process may be the reader too, and a blocking write would deadlock. */
static void queue_write(rw *w, const char *bytes, size_t len, int fd) {
  char *data = w->write_count < MAX_WRITES && bytes ? malloc(len + 1) : NULL;
  if (!data) { close(fd); return; }
  int flags = fcntl(fd, F_GETFL);
  if (flags < 0 || fcntl(fd, F_SETFL, flags | O_NONBLOCK) < 0) { free(data); close(fd); return; }
  memcpy(data, bytes, len);
  w->writes[w->write_count].fd = fd;
  w->writes[w->write_count].text = data;
  w->writes[w->write_count].at = 0;
  w->writes[w->write_count].len = len;
  w->write_count++;
}
static void write_source(rw *w, int fd) { queue_write(w, w->source_text, w->source_len, fd); }
static const owned_format *find_format(rw *w, const char *mime) {
  for (size_t i = 0; i < w->format_count; ++i) if (!strcmp(w->formats[i].mime, mime)) return &w->formats[i];
  return NULL;
}
static const char *own_text(rw *w) {
  if (w->source_text && !w->source_image) return w->source_text;
  for (int i = 0; i < TEXT_MIMES; ++i) {
    const owned_format *format = find_format(w, text_mimes[i]);
    if (format) return format->bytes;
  }
  return NULL;
}
static void free_formats(owned_format *formats, size_t count) {
  for (size_t i = 0; i < count; ++i) { free(formats[i].mime); free(formats[i].bytes); }
}
static void source_send(void *data, struct wl_data_source *s, const char *mime, int32_t fd) {
  rw *w = data;
  if (s != w->source) { close(fd); return; }
  if (!w->source_forwards) {
    const owned_format *format = find_format(w, mime);
    if (format) queue_write(w, format->bytes, format->len, fd); else write_source(w, fd);
    return;
  }
  char *owned = w->read_count < MAX_READS ? strdup(mime) : NULL;
  if (!owned) { close(fd); return; }
  w->reads[w->read_count].mime = owned;
  w->reads[w->read_count++].fd = fd;
}
static void drop_source_data(rw *w) {
  free(w->source_text);
  free(w->source_image);
  w->source_text = w->source_image = NULL;
  w->source_len = 0;
  w->source_forwards = 0;
  free_formats(w->formats, w->format_count);
  w->format_count = 0;
}
static void source_cancelled(void *data, struct wl_data_source *s) {
  rw *w = data;
  if (w->source == s) {
    w->source = NULL;
    drop_source_data(w);
    free(w->selection_mimes); /* the new owner's offer comes with the keyboard focus */
    w->selection_mimes = NULL;
    w->selection_changed = 1;
  }
  wl_data_source_destroy(s);
}
static void source_unused(void *data, struct wl_data_source *s) { (void)data; (void)s; }
static void source_action(void *data, struct wl_data_source *s, uint32_t a) { (void)data; (void)s; (void)a; }
static const struct wl_data_source_listener source_listener = {
  .target = source_target, .send = source_send, .cancelled = source_cancelled, .dnd_drop_performed = source_unused,
  .dnd_finished = source_unused, .action = source_action};

static void uri_drag_send(void *data, struct wl_data_source *source, const char *mime, int32_t fd) {
  rw *w = data;
  if (source != w->uri_drag) { close(fd); return; }
  if (!strcmp(mime, "text/uri-list")) queue_write(w, w->uri_drag_text, w->uri_drag_len, fd);
  else queue_write(w, w->uri_drag_text, w->uri_drag_len - 2, fd);
}
static void drop_uri_drag(void *data, struct wl_data_source *source) {
  rw *w = data;
  if (source == w->uri_drag) w->uri_drag_dropped = 1;
}
static void cancel_uri_drag(void *data, struct wl_data_source *source) { end_uri_drag(data, source, -1); }
static void finish_uri_drag(void *data, struct wl_data_source *source) { end_uri_drag(data, source, 1); }
static const struct wl_data_source_listener uri_drag_listener = {
  .target = source_target, .send = uri_drag_send, .cancelled = cancel_uri_drag, .dnd_drop_performed = drop_uri_drag,
  .dnd_finished = finish_uri_drag, .action = source_action};

static void primary_type(void *data, struct zwp_primary_selection_offer_v1 *offer, const char *mime) {
  rw *w = data;
  if (offer != w->primary_pending) return;
  for (int i = 0; i < TEXT_MIMES; ++i) if (!strcmp(mime, text_mimes[i])) w->primary_pending_types |= 1U << i;
}
static const struct zwp_primary_selection_offer_v1_listener primary_offer_listener = {.offer = primary_type};
static void primary_offer(void *data, struct zwp_primary_selection_device_v1 *device, struct zwp_primary_selection_offer_v1 *offer) {
  (void)device;
  rw *w = data;
  if (w->primary_pending) zwp_primary_selection_offer_v1_destroy(w->primary_pending);
  w->primary_pending = offer;
  w->primary_pending_types = 0;
  zwp_primary_selection_offer_v1_add_listener(offer, &primary_offer_listener, w);
}
static void primary_selection(void *data, struct zwp_primary_selection_device_v1 *device, struct zwp_primary_selection_offer_v1 *offer) {
  (void)device;
  rw *w = data;
  if (w->primary_offer) zwp_primary_selection_offer_v1_destroy(w->primary_offer);
  w->primary_offer = offer;
  w->primary_types = offer && offer == w->primary_pending ? w->primary_pending_types : 0;
  if (offer && offer == w->primary_pending) w->primary_pending = NULL;
}
static const struct zwp_primary_selection_device_v1_listener primary_device_listener = {
  .data_offer = primary_offer, .selection = primary_selection};
static void primary_send(void *data, struct zwp_primary_selection_source_v1 *source, const char *mime, int32_t fd) {
  rw *w = data;
  for (int i = 0; source == w->primary_source && i < TEXT_MIMES; ++i) {
    if (!strcmp(mime, text_mimes[i])) { queue_write(w, w->primary_text, w->primary_len, fd); return; }
  }
  close(fd);
}
static void primary_cancelled(void *data, struct zwp_primary_selection_source_v1 *source) {
  rw *w = data;
  if (w->primary_source == source) {
    w->primary_source = NULL;
    free(w->primary_text);
    w->primary_text = NULL;
    w->primary_len = 0;
  }
  zwp_primary_selection_source_v1_destroy(source);
}
static const struct zwp_primary_selection_source_v1_listener primary_source_listener = {
  .send = primary_send, .cancelled = primary_cancelled};

static void finish_paste(rw *w, int valid) {
  if (!valid) { free(w->paste_buf); w->paste_buf = NULL; w->paste_len = 0; }
  push(w, (rw_event){.kind = w->paste_media ? RW_PASTE_MEDIA : RW_PASTE,
                     .a = w->paste_media, .b = (int32_t)w->paste_len, .text = w->paste_buf});
  w->paste_buf = NULL;
  w->paste_len = w->paste_cap = 0;
  w->paste_media = 0;
  close(w->paste_fd);
  w->paste_fd = -1;
}
/* A bounded read per dispatch. EOF completes a payload; errors or oversized offers discard it. */
static int drain(int fd, char **buf, size_t *len, size_t *cap, size_t limit) {
  for (int attempt = 0; attempt < 16; ++attempt) {
    char chunk[4096];
    ssize_t n = read(fd, chunk, sizeof chunk);
    if (n == 0) return 1;
    if (n < 0) return errno == EAGAIN || errno == EINTR ? 0 : -1;
    if ((size_t)n > limit - *len) return -1;
    size_t need = *len + (size_t)n + 1;
    if (need > *cap) {
      size_t size = *cap > limit / 2 ? limit + 1 : *cap * 2;
      if (size < need) size = need;
      if (size > limit + 1) size = limit + 1;
      char *grown = realloc(*buf, size);
      if (!grown) return -1;
      *buf = grown;
      *cap = size;
    }
    memcpy(*buf + *len, chunk, (size_t)n);
    *len += (size_t)n;
    (*buf)[*len] = 0;
  }
  return 0;
}
static int64_t now_ms(void) {
  struct timespec t;
  clock_gettime(CLOCK_MONOTONIC, &t);
  return (int64_t)t.tv_sec * 1000 + t.tv_nsec / 1000000;
}
static void service(rw *w) {
  for (int i = 0; i < w->write_count;) {
    ssize_t n = 0;
    while (w->writes[i].at < w->writes[i].len) {
      n = write(w->writes[i].fd, w->writes[i].text + w->writes[i].at, w->writes[i].len - w->writes[i].at);
      if (n <= 0) break;
      w->writes[i].at += (size_t)n;
    }
    if (w->writes[i].at < w->writes[i].len && n < 0 && (errno == EAGAIN || errno == EINTR)) { ++i; continue; }
    close(w->writes[i].fd);
    free(w->writes[i].text);
    w->writes[i] = w->writes[--w->write_count];
  }
  if (w->paste_fd >= 0) {
    size_t limit = w->paste_media == 1 ? MAX_URI_BYTES : w->paste_media ? MAX_IMAGE_BYTES : MAX_TEXT_BYTES;
    int result = drain(w->paste_fd, &w->paste_buf, &w->paste_len, &w->paste_cap, limit);
    if (result) finish_paste(w, result > 0);
  }
  size_t limit = w->drop_media ? MAX_IMAGE_BYTES : MAX_URI_BYTES;
  int drop = w->drop_fd >= 0 ? drain(w->drop_fd, &w->drop_buf, &w->drop_len, &w->drop_cap, limit) : 0;
  if (drop) {
    push(w, (rw_event){.kind = RW_DROP, .a = w->drop_media + 1, .b = drop < 0 ? -1 : (int32_t)w->drop_len,
                       .x = w->drop_x, .y = w->drop_y, .text = w->drop_buf});
    w->drop_buf = NULL;
    w->drop_len = w->drop_cap = 0;
    close(w->drop_fd);
    w->drop_fd = -1;
    drag_done(w);
  }
}

/* ---- relative pointer ---- */

static void relative_motion(void *data, struct zwp_relative_pointer_v1 *p, uint32_t hi, uint32_t lo, wl_fixed_t dx, wl_fixed_t dy,
                            wl_fixed_t udx, wl_fixed_t udy) {
  (void)p; (void)hi; (void)udx; (void)udy;
  push_kind(data, RW_RELATIVE, 0, 0, lo / 1000, wl_fixed_to_double(dx), wl_fixed_to_double(dy));
}
static const struct zwp_relative_pointer_v1_listener relative_listener = {.relative_motion = relative_motion};

/* ---- registry ---- */

static uint32_t at_most(uint32_t offered, uint32_t wanted) { return offered < wanted ? offered : wanted; }
static void registry_global(void *data, struct wl_registry *r, uint32_t name, const char *interface, uint32_t version) {
  rw *w = data;
  if (!strcmp(interface, wl_compositor_interface.name)) {
    w->compositor_version = at_most(version, 6);
    w->compositor = wl_registry_bind(r, name, &wl_compositor_interface, w->compositor_version);
  } else if (!strcmp(interface, xdg_wm_base_interface.name)) {
    w->wm = wl_registry_bind(r, name, &xdg_wm_base_interface, at_most(version, 6));
    xdg_wm_base_add_listener(w->wm, &wm_listener, w);
  } else if (!strcmp(interface, wl_seat_interface.name) && !w->seat) {
    w->seat_version = at_most(version, 8);
    w->seat = wl_registry_bind(r, name, &wl_seat_interface, w->seat_version);
    wl_seat_add_listener(w->seat, &seat_listener, w);
  } else if (!strcmp(interface, zwp_pointer_gestures_v1_interface.name) && !w->gestures) {
    w->gestures = wl_registry_bind(r, name, &zwp_pointer_gestures_v1_interface, 1);
    bind_pinch(w);
  } else if (!strcmp(interface, wl_output_interface.name) && w->output_count < MAX_OUTPUTS) {
    int i = w->output_count++;
    w->outputs[i].output = wl_registry_bind(r, name, &wl_output_interface, at_most(version, 2));
    w->outputs[i].name = name;
    w->outputs[i].scale = 1;
    w->outputs[i].entered = 0;
    wl_output_add_listener(w->outputs[i].output, &output_listener, w);
  } else if (!strcmp(interface, wl_data_device_manager_interface.name)) {
    w->data_manager = wl_registry_bind(r, name, &wl_data_device_manager_interface, at_most(version, 3));
  } else if (!strcmp(interface, zwp_primary_selection_device_manager_v1_interface.name)) {
    w->primary_manager = wl_registry_bind(r, name, &zwp_primary_selection_device_manager_v1_interface, 1);
  } else if (!strcmp(interface, wp_viewporter_interface.name)) {
    w->viewporter = wl_registry_bind(r, name, &wp_viewporter_interface, 1);
  } else if (!strcmp(interface, wp_presentation_interface.name)) {
    w->presentation = wl_registry_bind(r, name, &wp_presentation_interface, 1);
    wp_presentation_add_listener(w->presentation, &presentation_listener, w);
  } else if (!strcmp(interface, wp_fractional_scale_manager_v1_interface.name)) {
    w->fractional_manager = wl_registry_bind(r, name, &wp_fractional_scale_manager_v1_interface, 1);
  } else if (!strcmp(interface, wp_cursor_shape_manager_v1_interface.name)) {
    w->cursor_manager = wl_registry_bind(r, name, &wp_cursor_shape_manager_v1_interface, 1);
  } else if (!strcmp(interface, zxdg_decoration_manager_v1_interface.name)) {
    w->decoration_manager = wl_registry_bind(r, name, &zxdg_decoration_manager_v1_interface, 1);
  } else if (!strcmp(interface, zwp_text_input_manager_v3_interface.name)) {
    w->text_manager = wl_registry_bind(r, name, &zwp_text_input_manager_v3_interface, 1);
  } else if (!strcmp(interface, zwp_relative_pointer_manager_v1_interface.name)) {
    w->relative_manager = wl_registry_bind(r, name, &zwp_relative_pointer_manager_v1_interface, 1);
  } else if (!strcmp(interface, zwp_pointer_constraints_v1_interface.name)) {
    w->constraints = wl_registry_bind(r, name, &zwp_pointer_constraints_v1_interface, 1);
  } else if (!strcmp(interface, wl_shm_interface.name)) {
    w->shm = wl_registry_bind(r, name, &wl_shm_interface, 1);
  } else if (!strcmp(interface, zxdg_exporter_v2_interface.name)) {
    w->exporter = wl_registry_bind(r, name, &zxdg_exporter_v2_interface, 1);
  } else if (!strcmp(interface, zwp_keyboard_shortcuts_inhibit_manager_v1_interface.name)) {
    w->inhibit_manager = wl_registry_bind(r, name, &zwp_keyboard_shortcuts_inhibit_manager_v1_interface, 1);
  }
}
static void registry_remove(void *data, struct wl_registry *r, uint32_t name) {
  rw *w = data;
  (void)r;
  for (int i = 0; i < w->output_count; ++i) {
    if (w->outputs[i].name != name) continue;
    wl_output_destroy(w->outputs[i].output);
    w->outputs[i] = w->outputs[--w->output_count];
    if (w->surface) apply_geometry(w);
    break;
  }
}
static void exported_handle(void *data, struct zxdg_exported_v2 *e, const char *handle) {
  rw *w = data;
  (void)e;
  free(w->exported_handle);
  w->exported_handle = copy(handle);
}
static const struct zxdg_exported_v2_listener exported_listener = {.handle = exported_handle};

static const struct wl_registry_listener registry_listener = {.global = registry_global, .global_remove = registry_remove};

/* ---- public ---- */

void rw_close(rw *w);

/* NULL with *error: 1 no compositor connection, 2 no wl_compositor/xdg_wm_base, 3 no first configure, 4 out of memory. */
rw *rw_open(const char *title, int32_t width, int32_t height, int32_t fullscreen, int32_t *error) {
  rw *w = calloc(1, sizeof *w);
  if (!w) { *error = 4; return NULL; }
  w->paste_fd = -1;
  w->drop_fd = -1;
  w->wake_fd = -1;
  w->watch_fd = -1;
  w->portal_fd = -1;
  w->resizable = 1;
  windowed_size(w, width, height);
  w->cursor_shape = WP_CURSOR_SHAPE_DEVICE_V1_SHAPE_DEFAULT;
  w->repeat_rate = 25;
  w->repeat_delay = 600;
  w->display = wl_display_connect(NULL);
  if (!w->display) { free(w); *error = 1; return NULL; }
  w->xkb = xkb_context_new(XKB_CONTEXT_NO_FLAGS);
  w->registry = wl_display_get_registry(w->display);
  wl_registry_add_listener(w->registry, &registry_listener, w);
  wl_display_roundtrip(w->display);
  if (!w->compositor || !w->wm || !w->xkb) { rw_close(w); *error = 2; return NULL; }
  wl_display_roundtrip(w->display); /* seat capabilities and output scales */

  w->surface = wl_compositor_create_surface(w->compositor);
  wl_surface_add_listener(w->surface, &surface_listener, w);
  if (w->viewporter) w->viewport = wp_viewporter_get_viewport(w->viewporter, w->surface);
  if (w->fractional_manager && w->viewporter) {
    w->fractional = wp_fractional_scale_manager_v1_get_fractional_scale(w->fractional_manager, w->surface);
    wp_fractional_scale_v1_add_listener(w->fractional, &fractional_listener, w);
  }
  w->xdg_surface = xdg_wm_base_get_xdg_surface(w->wm, w->surface);
  xdg_surface_add_listener(w->xdg_surface, &xdg_surface_listener, w);
  w->toplevel = xdg_surface_get_toplevel(w->xdg_surface);
  xdg_toplevel_add_listener(w->toplevel, &toplevel_listener, w);
  xdg_toplevel_set_title(w->toplevel, title);
  xdg_toplevel_set_app_id(w->toplevel, title);
  if (w->decoration_manager) {
    w->decoration = zxdg_decoration_manager_v1_get_toplevel_decoration(w->decoration_manager, w->toplevel);
    zxdg_toplevel_decoration_v1_add_listener(w->decoration, &decoration_listener, w);
    zxdg_toplevel_decoration_v1_set_mode(w->decoration, ZXDG_TOPLEVEL_DECORATION_V1_MODE_SERVER_SIDE);
  }
  if (w->data_manager && w->seat) {
    w->data_device = wl_data_device_manager_get_data_device(w->data_manager, w->seat);
    wl_data_device_add_listener(w->data_device, &device_listener, w);
  }
  if (w->primary_manager && w->seat) {
    w->primary_device = zwp_primary_selection_device_manager_v1_get_device(w->primary_manager, w->seat);
    zwp_primary_selection_device_v1_add_listener(w->primary_device, &primary_device_listener, w);
  }
  if (w->text_manager && w->seat) {
    w->text_input = zwp_text_input_manager_v3_get_text_input(w->text_manager, w->seat);
    zwp_text_input_v3_add_listener(w->text_input, &text_listener, w);
  }
  if (w->exporter) {
    w->exported = zxdg_exporter_v2_export_toplevel(w->exporter, w->surface);
    zxdg_exported_v2_add_listener(w->exported, &exported_listener, w);
  }
  if (fullscreen) xdg_toplevel_set_fullscreen(w->toplevel, NULL); /* before the first commit: the first configure has the screen's size */
  wl_surface_commit(w->surface); /* no buffer: asks for the first configure (the export's handle comes with it) */
  for (int i = 0; i < 20 && !w->configured; ++i) if (wl_display_roundtrip(w->display) < 0) break;
  if (!w->configured) { rw_close(w); *error = 3; return NULL; }
  return w;
}

void rw_close(rw *w) {
  if (!w) return;
  for (int i = 0; i < w->write_count; ++i) { close(w->writes[i].fd); free(w->writes[i].text); }
  if (w->paste_fd >= 0) close(w->paste_fd);
  if (w->drop_fd >= 0) close(w->drop_fd);
  free(w->drop_buf);
  if (w->drag) offer_free(w->drag);
  declined_done(w);
  if (w->uri_drag) end_uri_drag(w, w->uri_drag, -1);
  free(w->paste_buf);
  if (w->source) wl_data_source_destroy(w->source);
  drop_source_data(w);
  for (int i = 0; i < w->read_count; ++i) { close(w->reads[i].fd); free(w->reads[i].mime); }
  free(w->selection_mimes);
  if (w->selection) offer_free(w->selection);
  if (w->data_device) wl_data_device_destroy(w->data_device);
  if (w->primary_source) zwp_primary_selection_source_v1_destroy(w->primary_source);
  if (w->primary_offer) zwp_primary_selection_offer_v1_destroy(w->primary_offer);
  if (w->primary_pending) zwp_primary_selection_offer_v1_destroy(w->primary_pending);
  if (w->primary_device) zwp_primary_selection_device_v1_destroy(w->primary_device);
  if (w->primary_manager) zwp_primary_selection_device_manager_v1_destroy(w->primary_manager);
  free(w->primary_text);
  if (w->text_input) zwp_text_input_v3_destroy(w->text_input);
  if (w->locked_pointer) zwp_locked_pointer_v1_destroy(w->locked_pointer);
  if (w->relative_pointer) zwp_relative_pointer_v1_destroy(w->relative_pointer);
  free(w->preedit_pending); free(w->preedit_shown); free(w->commit_pending); free(w->surrounding);
  if (w->cursor_device) wp_cursor_shape_device_v1_destroy(w->cursor_device);
  if (w->decoration) zxdg_toplevel_decoration_v1_destroy(w->decoration);
  if (w->exported) zxdg_exported_v2_destroy(w->exported);
  if (w->inhibitor) zwp_keyboard_shortcuts_inhibitor_v1_destroy(w->inhibitor);
  free(w->exported_handle);
  if (w->toplevel) xdg_toplevel_destroy(w->toplevel);
  if (w->xdg_surface) xdg_surface_destroy(w->xdg_surface);
  if (w->fractional) wp_fractional_scale_v1_destroy(w->fractional);
  if (w->viewport) wp_viewport_destroy(w->viewport);
  if (w->surface) wl_surface_destroy(w->surface);
  if (w->pinch) zwp_pointer_gesture_pinch_v1_destroy(w->pinch);
  if (w->gestures) zwp_pointer_gestures_v1_destroy(w->gestures);
  if (w->pointer) wl_pointer_destroy(w->pointer);
  if (w->keyboard) wl_keyboard_destroy(w->keyboard);
  for (int i = 0; i < w->output_count; ++i) wl_output_destroy(w->outputs[i].output);
  if (w->seat) wl_seat_destroy(w->seat);
  if (w->text_manager) zwp_text_input_manager_v3_destroy(w->text_manager);
  if (w->relative_manager) zwp_relative_pointer_manager_v1_destroy(w->relative_manager);
  if (w->constraints) zwp_pointer_constraints_v1_destroy(w->constraints);
  if (w->exporter) zxdg_exporter_v2_destroy(w->exporter);
  if (w->inhibit_manager) zwp_keyboard_shortcuts_inhibit_manager_v1_destroy(w->inhibit_manager);
  if (w->decoration_manager) zxdg_decoration_manager_v1_destroy(w->decoration_manager);
  if (w->cursor_manager) wp_cursor_shape_manager_v1_destroy(w->cursor_manager);
  if (w->cursor_surface) wl_surface_destroy(w->cursor_surface);
  early_free(w);
  if (w->picture_viewport) wp_viewport_destroy(w->picture_viewport);
  if (w->picture_surface) wl_surface_destroy(w->picture_surface);
  for (int i = 0; i < PICTURE_SLOTS; ++i) if (w->pictures[i].buffer) wl_buffer_destroy(w->pictures[i].buffer);
  if (w->picture_memory) munmap(w->picture_memory, PICTURE_BYTES * PICTURE_SLOTS);
  if (w->cursor_theme) wl_cursor_theme_destroy(w->cursor_theme);
  if (w->shm) wl_shm_destroy(w->shm);
  if (w->frame_callback) wl_callback_destroy(w->frame_callback);
  if (w->presentation) wp_presentation_destroy(w->presentation);
  if (w->fractional_manager) wp_fractional_scale_manager_v1_destroy(w->fractional_manager);
  if (w->viewporter) wp_viewporter_destroy(w->viewporter);
  if (w->data_manager) wl_data_device_manager_destroy(w->data_manager);
  if (w->wm) xdg_wm_base_destroy(w->wm);
  if (w->compositor) wl_compositor_destroy(w->compositor);
  if (w->registry) wl_registry_destroy(w->registry);
  if (w->display) { wl_display_flush(w->display); wl_display_disconnect(w->display); }
  xkb_compose_state_unref(w->compose);
  xkb_state_unref(w->xkb_state);
  xkb_keymap_unref(w->keymap);
  free(w->keymap_text);
  xkb_context_unref(w->xkb);
  for (int i = w->queue_head; i < w->queue_len; ++i) free(w->queue[i].text);
  free(w->queue);
  free(w);
}

void *rw_display(rw *w) { return w->display; }
void *rw_surface(rw *w) { return w->surface; }
int32_t rw_protocols(rw *w) {
  return (w->viewporter ? HAS_VIEWPORTER : 0) | (w->fractional ? HAS_FRACTIONAL : 0) | (w->cursor_manager ? HAS_CURSOR_SHAPE : 0)
       | (w->decoration_manager ? HAS_DECORATION : 0) | (w->text_input ? HAS_TEXT_INPUT : 0) | (w->data_device ? HAS_DATA_DEVICE : 0)
       | (w->seat ? HAS_SEAT : 0) | (w->pointer ? HAS_POINTER : 0) | (w->keyboard ? HAS_KEYBOARD : 0)
       | (w->server_decorated ? SERVER_DECORATED : 0) | (w->cursor_theme ? HAS_CURSOR_THEME : 0)
       | (w->presentation ? HAS_PRESENTATION : 0) | (w->gestures ? HAS_GESTURES : 0);
}
/* Logical size, scale in 120ths, key repeat (rate per second, delay ms). */
void rw_state(rw *w, int32_t *width, int32_t *height, int32_t *scale120, int32_t *rate, int32_t *delay) {
  *width = w->width;
  *height = w->height;
  *scale120 = w->applied_scale120 > 0 ? w->applied_scale120 : 120;
  *rate = w->repeat_rate;
  *delay = w->repeat_delay;
}

/* Reads and dispatches what arrived, waiting at most timeout_ms (-1: until something does). 0, or -1 once the
 * connection is lost. Safe beside the Vulkan WSI, which reads its own queue on the same display. */
int32_t rw_dispatch(rw *w, int32_t timeout_ms, int32_t worker_fd) {
  struct wl_display *d = w->display;
  if (w->failed) return -1;
  /* The graphics driver reads the socket for its own queue and puts our events here. Whoever waits for one must come back for it. */
  int handled = 0;
  do {
    int events = wl_display_dispatch_pending(d);
    if (events < 0) return -1;
    handled += events;
  } while (wl_display_prepare_read(d) != 0);
  if (handled) timeout_ms = 0;
  if (wl_display_flush(d) < 0 && errno != EAGAIN) { wl_display_cancel_read(d); return -1; }
  struct pollfd fds[7 + MAX_WRITES];
  int count = 0;
  fds[count++] = (struct pollfd){.fd = wl_display_get_fd(d), .events = POLLIN};
  if (w->paste_fd >= 0) fds[count++] = (struct pollfd){.fd = w->paste_fd, .events = POLLIN};
  if (w->drop_fd >= 0) fds[count++] = (struct pollfd){.fd = w->drop_fd, .events = POLLIN};
  /* readable until the host serves it: waking is all poll has to do */
  int wake = count;
  if (w->wake_fd >= 0) fds[count++] = (struct pollfd){.fd = w->wake_fd, .events = POLLIN};
  if (w->watch_fd >= 0) fds[count++] = (struct pollfd){.fd = w->watch_fd, .events = POLLIN};
  if (worker_fd >= 0) fds[count++] = (struct pollfd){.fd = worker_fd, .events = POLLIN};
  if (w->portal_fd >= 0) fds[count++] = (struct pollfd){.fd = w->portal_fd, .events = POLLIN};
  for (int i = 0; i < w->write_count; ++i) fds[count++] = (struct pollfd){.fd = w->writes[i].fd, .events = POLLOUT};
  /* Events queued by an earlier dispatch must not wait for the socket. */
  if (w->queue_len > w->queue_head) timeout_ms = 0;
  int ready = poll(fds, (nfds_t)count, timeout_ms);
  /* One whose other end is gone would wake every wait from here on. This wait ends, so the host still finds out. */
  if (ready > 0 && w->wake_fd >= 0 && (fds[wake].revents & (POLLERR | POLLHUP | POLLNVAL))) w->wake_fd = -1;
  if (ready > 0 && (fds[0].revents & POLLIN)) {
    if (wl_display_read_events(d) < 0) return -1;
  } else {
    wl_display_cancel_read(d);
    if (ready > 0 && (fds[0].revents & (POLLERR | POLLHUP))) return -1;
  }
  if (wl_display_dispatch_pending(d) < 0) return -1;
  service(w);
  wl_display_flush(d);
  return w->failed ? -1 : 0;
}

/* Also wake rw_dispatch when fd is readable (-1: no such descriptor). */
void rw_set_wake_fd(rw *w, int32_t fd) { w->wake_fd = fd; }
/* The same for the app's own descriptor. */
void rw_set_watch_fd(rw *w, int32_t fd) { w->watch_fd = fd; }
/* The keymap's bytes when a new one came since the last call, else 0. They live until the next dispatch. */
size_t rw_take_keymap(rw *w, const char **text) {
  if (!w->keymap_changed) return 0;
  w->keymap_changed = 0;
  *text = w->keymap_text;
  return w->keymap_length;
}
/* The same for the desktop portal's bus connection. */
void rw_set_portal_fd(rw *w, int32_t fd) { w->portal_fd = fd; }
/* The toplevel's xdg-foreign-unstable-v2 handle, or NULL (no exporter, or its handle has not arrived). */
const char *rw_exported_handle(rw *w) { return w->exported_handle; }

/* Pops the oldest event into *out; 0 when the queue is empty. */
int32_t rw_next(rw *w, rw_event *out) {
  if (w->queue_head == w->queue_len) { w->queue_head = w->queue_len = 0; return 0; }
  *out = w->queue[w->queue_head++];
  return 1;
}
void rw_event_free(char *text) { free(text); }

void rw_resize(rw *w, int32_t width, int32_t height) {
  windowed_size(w, width, height);
  if (!w->resizable) size_hints(w);
  apply_geometry(w);
}
/* Asks the compositor to minimise the window; it then gets no frame callbacks until shown again. */
void rw_minimize(rw *w) { xdg_toplevel_set_minimized(w->toplevel); wl_display_flush(w->display); }
void rw_set_fullscreen(rw *w, int32_t enabled) {
  if (enabled) xdg_toplevel_set_fullscreen(w->toplevel, NULL); else xdg_toplevel_unset_fullscreen(w->toplevel);
  wl_display_flush(w->display);
}
/* Whether the compositor can leave its own shortcuts to this window; asks for it while enabled. */
int32_t rw_inhibit_shortcuts(rw *w, int32_t enabled) {
  if (!w->inhibit_manager || !w->seat) return 0;
  if (enabled && !w->inhibitor) w->inhibitor = zwp_keyboard_shortcuts_inhibit_manager_v1_inhibit_shortcuts(w->inhibit_manager, w->surface, w->seat);
  else if (!enabled && w->inhibitor) { zwp_keyboard_shortcuts_inhibitor_v1_destroy(w->inhibitor); w->inhibitor = NULL; }
  wl_display_flush(w->display);
  return 1;
}
void rw_set_resizable(rw *w, int32_t enabled) {
  w->resizable = enabled;
  size_hints(w);
  wl_surface_commit(w->surface);
}
int32_t rw_resizable(rw *w) { return w->resizable; }
int32_t rw_fullscreen(rw *w) { return w->fullscreen; }
void rw_set_title(rw *w, const char *title) {
  xdg_toplevel_set_title(w->toplevel, title);
  wl_display_flush(w->display);
}
void rw_min_size(rw *w, int32_t *width, int32_t *height) {
  *width = w->min_width;
  *height = w->min_height;
}
void rw_set_min_size(rw *w, int32_t width, int32_t height) {
  w->min_width = width;
  w->min_height = height;
  windowed_size(w, w->normal_width, w->normal_height);
  size_hints(w);
  apply_geometry(w);
  wl_surface_commit(w->surface);
}
/* shape is a cursor-shape-v1 code, or 0 to hide the cursor.
 * 0 set by cursor-shape-v1, 2 from the XCursor theme (or remembered for the next pointer enter); 1 neither. */
int32_t rw_set_cursor(rw *w, int32_t shape) {
  w->cursor_shape = shape;
  set_cursor_now(w);
  return w->cursor_manager ? 0 : theme_cursor(w) ? 2 : 1;
}
/* The picture CURSOR_PICTURE shows: premultiplied ARGB8888 rows, at most PICTURE_SIDE each way (the caller checks),
 * covering logical_w x logical_h points. 0 kept, 1 no shared memory. */
int32_t rw_set_cursor_picture(rw *w, const uint8_t *pixels, size_t stride, int32_t width, int32_t height, int32_t logical_w,
                              int32_t logical_h, int32_t hot_x, int32_t hot_y) {
  if (!make_pictures(w)) return 1;
  /* The compositor copies or holds one or two buffers. With all of them held, the oldest is overwritten. */
  int slot = (w->picture_last + 1) % PICTURE_SLOTS;
  for (int i = 0; i < PICTURE_SLOTS && w->pictures[slot].busy; ++i) slot = (slot + 1) % PICTURE_SLOTS;
  uint8_t *to = w->picture_memory + slot * PICTURE_BYTES;
  if (!w->picture_viewport) memset(to, 0, PICTURE_BYTES); /* nothing crops the buffer, so the rest must be clear */
  for (int32_t y = 0; y < height; ++y) memcpy(to + (size_t)y * PICTURE_SIDE * 4, pixels + (size_t)y * stride, (size_t)width * 4);
  if (w->picture_viewport) {
    wp_viewport_set_source(w->picture_viewport, 0, 0, wl_fixed_from_int(width), wl_fixed_from_int(height));
    wp_viewport_set_destination(w->picture_viewport, logical_w, logical_h);
  } else if (w->compositor_version >= 3) {
    int32_t scale = (width + logical_w / 2) / logical_w; /* 256 divides by 1, 2 and 4 only */
    wl_surface_set_buffer_scale(w->picture_surface, scale >= 4 ? 4 : scale >= 2 ? 2 : 1);
  }
  wl_surface_attach(w->picture_surface, w->pictures[slot].buffer, 0, 0);
  wl_surface_damage(w->picture_surface, 0, 0, INT32_MAX, INT32_MAX);
  wl_surface_commit(w->picture_surface);
  w->pictures[slot].busy = 1;
  w->picture_last = slot;
  int moved = w->picture_hot_x != hot_x || w->picture_hot_y != hot_y;
  w->picture_hot_x = hot_x;
  w->picture_hot_y = hot_y;
  if (moved && w->cursor_shape == CURSOR_PICTURE) set_cursor_now(w);
  return 0;
}
/* The text around the caret (at most 4000 bytes, the protocol's bound; NULL: none) and the cursor and anchor as
 * byte offsets into it, sent to the input method with the text input state. 0 kept; 4 out of memory. */
int32_t rw_set_surrounding(rw *w, const char *text, int32_t cursor, int32_t anchor) {
  char *owned = text ? strdup(text) : NULL;
  if (text && !owned) return 4;
  free(w->surrounding);
  w->surrounding = owned;
  w->surround_cursor = cursor;
  w->surround_anchor = anchor;
  text_sync(w);
  return 0;
}
/* Off with a sequence shown, what it showed is gone and so is the sequence: its keys were for where the typing was then. */
void rw_set_compose_preview(rw *w, int enabled) {
  w->compose_preview = enabled;
  if (!enabled && w->compose_shown) {
    xkb_compose_state_reset(w->compose);
    w->compose_shown = 0;
  }
}
/* 0 applied (or applied when the surface gains text focus); 1 no text-input-v3. */
int32_t rw_set_text_input(rw *w, int32_t enabled, int32_t x, int32_t y, int32_t width, int32_t height, int32_t secure) {
  if (w->text_enabled && secure != w->text_secure) {
    text_off(w);
    zwp_text_input_v3_commit(w->text_input);
  }
  w->text_secure = secure;
  w->text_wanted = enabled;
  w->text_rect[0] = x; w->text_rect[1] = y; w->text_rect[2] = width; w->text_rect[3] = height;
  text_sync(w);
  return w->text_input ? 0 : 1;
}
void rw_reset_text_input(rw *w) {
  if (!w->text_enabled) return;
  text_off(w);
  zwp_text_input_v3_commit(w->text_input);
  text_sync(w);
}
/* A drag uses the implicit grab for the actual left press, not the selection serial. That grab ends here, so the press is
 * cancelled: its release goes to the compositor. */
int32_t rw_start_uri_drag(rw *w, const char *uri, size_t len) {
  if (!w->data_device || !w->surface || !w->left_press_serial || (w->uri_drag && !w->uri_drag_dropped) || !len || len > 8192
      || wl_proxy_get_version((struct wl_proxy *)w->data_device) < 3
      || memchr(uri, '\0', len) || memchr(uri, '\r', len) || memchr(uri, '\n', len)) return 0;
  char *owned = malloc(len + 2);
  if (!owned) return 0;
  memcpy(owned, uri, len);
  memcpy(owned + len, "\r\n", 2);
  struct wl_data_source *source = wl_data_device_manager_create_data_source(w->data_manager);
  if (!source) { free(owned); return 0; }
  if (w->uri_drag) end_uri_drag(w, w->uri_drag, 1); /* the last one's target never said that it was done */
  w->uri_drag = source;
  w->uri_drag_text = owned;
  w->uri_drag_len = len + 2;
  w->uri_drag_result = 0;
  wl_data_source_add_listener(source, &uri_drag_listener, w);
  wl_data_source_offer(source, "text/uri-list");
  for (int i = 0; i < TEXT_MIMES; ++i) wl_data_source_offer(source, text_mimes[i]);
  wl_data_source_set_actions(source, WL_DATA_DEVICE_MANAGER_DND_ACTION_COPY);
  wl_data_device_start_drag(w->data_device, source, w->surface, NULL, w->left_press_serial);
  w->left_press_serial = 0;
  push_kind(w, RW_BUTTON, BTN_LEFT, -1, 0, 0, 0);
  wl_display_flush(w->display);
  return 1;
}

int32_t rw_take_uri_drag_result(rw *w) {
  int32_t result = w->uri_drag_result;
  w->uri_drag_result = 0;
  return result;
}

static void new_source(rw *w) {
  if (w->source) wl_data_source_destroy(w->source);
  drop_source_data(w);
  w->source = wl_data_device_manager_create_data_source(w->data_manager);
  wl_data_source_add_listener(w->source, &source_listener, w);
}
/* Offers len bytes: text (mime NULL) or an image. 0 offered as the selection; 1 no data device; 4 out of memory. */
int32_t rw_clipboard_set(rw *w, const char *bytes, size_t len, const char *mime) {
  if (!w->data_device) return 1;
  char *owned = malloc(len + 1), *image = mime ? strdup(mime) : NULL, *mimes = NULL;
  if (!owned || (mime && !image) || asprintf(&mimes, mime ? "%s\n" : "%s\n%s\n%s\n", mime ? mime : text_mimes[0], text_mimes[1], text_mimes[2]) < 0) {
    free(owned);
    free(image);
    return 4;
  }
  memcpy(owned, bytes, len);
  owned[len] = 0;
  new_source(w);
  w->source_text = owned;
  w->source_len = len;
  w->source_image = image;
  free(w->selection_mimes);
  w->selection_mimes = mimes;
  w->selection_changed = 1;
  if (mime) wl_data_source_offer(w->source, mime);
  else for (int i = 0; i < TEXT_MIMES; ++i) wl_data_source_offer(w->source, text_mimes[i]);
  wl_data_device_set_selection(w->data_device, w->source, w->serial);
  wl_display_flush(w->display);
  return 0;
}
/* Offers several formats of one clipboard item. Ownership is copied atomically. */
int32_t rw_clipboard_set_formats(rw *w, const clipboard_format *formats, size_t count) {
  if (!w->data_device || !w->serial || !count || count > MAX_FORMATS) return 1;
  owned_format owned[MAX_FORMATS] = {0};
  size_t total = 0, used = 0;
  char mimes[MAX_FORMATS * 256 + 1];
  int result = 1;
  for (size_t i = 0; i < count; ++i) {
    const clipboard_format *format = &formats[i];
    size_t n = strnlen(format->mime, 256);
    if (!n || n >= 256 || strpbrk(format->mime, "\r\n") || format->len > MAX_FORMAT_BYTES - total) goto fail;
    for (size_t j = 0; j < i; ++j) if (!strcmp(owned[j].mime, format->mime)) goto fail;
    total += format->len;
    owned[i].mime = strdup(format->mime);
    owned[i].bytes = malloc(format->len + 1);
    owned[i].len = format->len;
    if (!owned[i].mime || !owned[i].bytes) { result = 4; goto fail; }
    memcpy(owned[i].bytes, format->bytes, format->len);
    owned[i].bytes[format->len] = 0;
    memcpy(mimes + used, format->mime, n);
    used += n;
    mimes[used++] = '\n';
  }
  mimes[used] = 0;
  char *names = strdup(mimes);
  if (!names) { result = 4; goto fail; }
  new_source(w);
  memcpy(w->formats, owned, count * sizeof(*owned));
  w->format_count = count;
  free(w->selection_mimes);
  w->selection_mimes = names;
  w->selection_changed = 1;
  for (size_t i = 0; i < count; ++i) wl_data_source_offer(w->source, owned[i].mime);
  wl_data_device_set_selection(w->data_device, w->source, w->serial);
  wl_display_flush(w->display);
  return 0;
fail:
  free_formats(owned, count);
  return result;
}
/* Offers another program's clipboard: newline-separated types whose reads arrive through rw_take_request. None (an empty
 * string) withdraws it. 0, or 1 without a data device. */
int32_t rw_forward_selection(rw *w, const char *mimes) {
  if (!w->data_device) return 1;
  if (!*mimes) {
    if (!w->source || !w->source_forwards) return 0;
    wl_data_source_destroy(w->source);
    w->source = NULL;
    drop_source_data(w);
    wl_display_flush(w->display);
    return 0;
  }
  new_source(w);
  w->source_forwards = 1;
  w->selection_changed = 0;
  while (*mimes) {
    size_t len = strcspn(mimes, "\n");
    char *mime = strndup(mimes, len);
    if (mime && len) wl_data_source_offer(w->source, mime);
    free(mime);
    mimes += len + (mimes[len] == '\n');
  }
  wl_data_device_set_selection(w->data_device, w->source, w->serial);
  wl_display_flush(w->display);
  return 0;
}
/* The oldest read of a forwarded selection: its fd, with the type in *mime for rw_event_free. -1 when there is none. */
int32_t rw_take_request(rw *w, char **mime) {
  if (!w->read_count) return -1;
  int fd = w->reads[0].fd;
  *mime = w->reads[0].mime;
  memmove(w->reads, w->reads + 1, sizeof w->reads[0] * (size_t)--w->read_count);
  return fd;
}
/* Whether the clipboard outside, or what this window copied, changed since the last call; its types in *mimes. */
int32_t rw_take_selection(rw *w, const char **mimes) {
  *mimes = w->selection_mimes ? w->selection_mimes : "";
  int changed = w->selection_changed;
  w->selection_changed = 0;
  return changed;
}
/* Has the clipboard written as mime into fd, which is consumed. */
void rw_receive_selection(rw *w, const char *mime, int32_t fd) {
  const owned_format *format = find_format(w, mime);
  if (format) { queue_write(w, format->bytes, format->len, fd); return; }
  if (w->source_text) { write_source(w, fd); return; }
  if (w->selection && !w->source) { wl_data_offer_receive(w->selection, mime, fd); wl_display_flush(w->display); }
  close(fd);
}
int32_t rw_primary_set_text(rw *w, const char *bytes, size_t len) {
  if (!w->primary_device || !w->serial) return 1;
  if (!len || len > 512 * 1024) return 1;
  char *owned = malloc(len);
  if (!owned) return 4;
  memcpy(owned, bytes, len);
  if (w->primary_source) zwp_primary_selection_source_v1_destroy(w->primary_source);
  free(w->primary_text);
  w->primary_text = owned;
  w->primary_len = len;
  w->primary_source = zwp_primary_selection_device_manager_v1_create_source(w->primary_manager);
  zwp_primary_selection_source_v1_add_listener(w->primary_source, &primary_source_listener, w);
  for (int i = 0; i < TEXT_MIMES; ++i) zwp_primary_selection_source_v1_offer(w->primary_source, text_mimes[i]);
  zwp_primary_selection_device_v1_set_selection(w->primary_device, w->primary_source, w->serial);
  wl_display_flush(w->display);
  return 0;
}
void rw_receive_primary_text(rw *w, int32_t fd) {
  if (w->primary_source) { queue_write(w, w->primary_text, w->primary_len, fd); return; }
  for (int i = 0; w->primary_offer && i < TEXT_MIMES; ++i) {
    if (!(w->primary_types & (1U << i))) continue;
    zwp_primary_selection_offer_v1_receive(w->primary_offer, text_mimes[i], fd);
    wl_display_flush(w->display);
    break;
  }
  close(fd);
}
/* The offer's types unless it is this window's own copy. A forwarded selection counts: its reads come back through
 * rw_take_request, so it can be pasted, but not by rw_clipboard_get, which waits without dispatching. */
static intptr_t outside_bits(rw *w) { return w->source && !w->source_forwards ? 0 : offer_bits(w->selection); }
int32_t rw_clipboard_has_text(rw *w) {
  return own_text(w) || (outside_bits(w) & (URI_LIST - 1)) != 0;
}
/* Starts a text or media paste. 0 the compositor's offer, 1 this window's own source, 2 none. */
int32_t rw_request_paste(rw *w, int32_t media) {
  if (w->paste_fd >= 0) return 0;
  if (media && w->source) for (int i = 0; i <= CLIPBOARD_IMAGES; ++i) {
    const owned_format *format = find_format(w, media_mimes[i]);
    const char *bytes = format ? format->bytes : NULL;
    size_t len = format ? format->len : 0;
    if (!format && w->source_image && !strcmp(w->source_image, media_mimes[i])) {
      bytes = w->source_text;
      len = w->source_len;
    }
    if (bytes && len && len <= (i == 0 ? MAX_URI_BYTES : MAX_IMAGE_BYTES)) {
      char *owned = malloc(len + 1);
      if (!owned) break;
      memcpy(owned, bytes, len);
      owned[len] = 0;
      push(w, (rw_event){.kind = RW_PASTE_MEDIA, .a = i + 1, .b = (int32_t)len, .text = owned});
      return 1;
    }
  }
  intptr_t mimes = outside_bits(w);
  int fds[2];
  if (media) for (int i = 0; i <= CLIPBOARD_IMAGES; ++i) {
    if (!(mimes & (URI_LIST << i)) || transfer_pipe(fds) != 0) continue;
    wl_data_offer_receive(w->selection, media_mimes[i], fds[1]);
    close(fds[1]);
    w->paste_fd = fds[0];
    w->paste_media = i + 1;
    wl_display_flush(w->display);
    return 0;
  }
  for (int i = 0; i < TEXT_MIMES; ++i) {
    if (!(mimes & (1 << i)) || transfer_pipe(fds) != 0) continue;
    wl_data_offer_receive(w->selection, text_mimes[i], fds[1]);
    close(fds[1]);
    w->paste_fd = fds[0];
    wl_display_flush(w->display);
    return 0;
  }
  const char *text = own_text(w);
  push(w, (rw_event){.kind = RW_PASTE, .text = copy(text)});
  return text ? 1 : 2;
}
/* Synchronous clipboard text: this window's own selection, else the offer read through a pipe until EOF, timeout_ms in
 * all or MAX_TEXT_BYTES; a payload cut short by either is dropped. NULL when there is no text. The writer is another
 * client, so nothing here needs this connection dispatched. */
char *rw_clipboard_get(rw *w, int32_t timeout_ms) {
  const char *local = own_text(w);
  if (local) return copy(local);
  intptr_t mimes = w->source ? 0 : offer_bits(w->selection);
  for (int i = 0; i < TEXT_MIMES; ++i) {
    int fds[2];
    if (!(mimes & (1 << i)) || transfer_pipe(fds) != 0) continue;
    wl_data_offer_receive(w->selection, text_mimes[i], fds[1]);
    close(fds[1]);
    wl_display_flush(w->display);
    char *text = NULL;
    size_t len = 0, cap = 0;
    struct pollfd fd = {.fd = fds[0], .events = POLLIN};
    int64_t end = now_ms() + timeout_ms;
    int done = 0;
    while (!done) {
      int64_t left = end - now_ms();
      int ready = left > 0 ? poll(&fd, 1, (int)left) : 0;
      if (ready < 0 && errno == EINTR) continue;
      done = ready > 0 ? drain(fds[0], &text, &len, &cap, MAX_TEXT_BYTES) : -1;
    }
    close(fds[0]);
    if (done < 0) { free(text); text = NULL; }
    return text ? text : copy("");
  }
  return NULL;
}
/* Relative pointer mode: hide the cursor, lock the pointer in place and report RW_RELATIVE motion.
 * Returns which halves are missing: 1 no pointer constraints (the pointer is not locked), 2 no relative pointer. */
int32_t rw_set_relative(rw *w, int32_t enabled) {
  w->relative = enabled;
  if (w->locked_pointer) { zwp_locked_pointer_v1_destroy(w->locked_pointer); w->locked_pointer = NULL; }
  if (w->relative_pointer) { zwp_relative_pointer_v1_destroy(w->relative_pointer); w->relative_pointer = NULL; }
  if (enabled && w->pointer && w->constraints)
    w->locked_pointer = zwp_pointer_constraints_v1_lock_pointer(w->constraints, w->surface, w->pointer, NULL,
                                                                ZWP_POINTER_CONSTRAINTS_V1_LIFETIME_PERSISTENT);
  if (enabled && w->pointer && w->relative_manager) {
    w->relative_pointer = zwp_relative_pointer_manager_v1_get_relative_pointer(w->relative_manager, w->pointer);
    zwp_relative_pointer_v1_add_listener(w->relative_pointer, &relative_listener, w);
  }
  set_cursor_now(w);
  wl_display_flush(w->display);
  return (enabled && !w->locked_pointer ? 1 : 0) | (enabled && !w->relative_pointer ? 2 : 0);
}
