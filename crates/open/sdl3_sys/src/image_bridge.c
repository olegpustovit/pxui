#include <limits.h>
#include <stdbool.h>
#include <stdint.h>
#include <string.h>

#include <SDL3/SDL.h>
#include <SDL3_image/SDL_image.h>

#include "floor.h"

_Static_assert(SDL_IMAGE_VERSION >= SDL_VERSIONNUM(PXUI_FLOOR_MAJOR, PXUI_FLOOR_MINOR, PXUI_FLOOR_PATCH),
    "SDL3_image headers are below packaging/sdl3.lock floor");

/* Copies a surface into a tightly packed RGBA8 SDL_malloc buffer; always consumes `source`. */
static bool copy_rgba(SDL_Surface *source, const char *what, int *width, int *height, uint8_t **pixels)
{
  SDL_Surface *surface;
  size_t row_bytes, total_bytes;
  uint8_t *copy;
  int row;
  if (source == NULL) return false;
  if (source->format == SDL_PIXELFORMAT_RGBA32) {
    surface = source;
  } else {
    surface = SDL_ConvertSurface(source, SDL_PIXELFORMAT_RGBA32);
    SDL_DestroySurface(source);
    if (surface == NULL) return false;
  }
  if (surface->w <= 0 || surface->h <= 0 || surface->pixels == NULL ||
      (size_t)surface->w > SIZE_MAX / 4) {
    SDL_SetError("%s has invalid dimensions or no CPU pixels", what);
    SDL_DestroySurface(surface);
    return false;
  }
  row_bytes = (size_t)surface->w * 4;
  if ((size_t)surface->h > SIZE_MAX / row_bytes || surface->pitch < 0 ||
      (size_t)surface->pitch < row_bytes) {
    SDL_SetError("%s byte count or pitch is invalid", what);
    SDL_DestroySurface(surface);
    return false;
  }
  total_bytes = row_bytes * (size_t)surface->h;
  copy = (uint8_t *)SDL_malloc(total_bytes);
  if (copy == NULL) {
    SDL_DestroySurface(surface);
    return false;
  }
  if (!SDL_LockSurface(surface)) {
    SDL_free(copy);
    SDL_DestroySurface(surface);
    return false;
  }
  for (row = 0; row < surface->h; row++) {
    memcpy(copy + ((size_t)row * row_bytes),
        (const uint8_t *)surface->pixels + ((size_t)row * (size_t)surface->pitch), row_bytes);
  }
  SDL_UnlockSurface(surface);
  *width = surface->w;
  *height = surface->h;
  *pixels = copy;
  SDL_DestroySurface(surface);
  return true;
}

const char *pxui_img_get_error(void) { return SDL_GetError(); }
void pxui_img_free(void *pointer) { SDL_free(pointer); }

int pxui_image_version(void) { return IMG_Version(); }
int pxui_image_compiled_version(void) { return SDL_IMAGE_VERSION; }

bool pxui_image_decode(const void *data, size_t length, const char *kind,
    int *width, int *height, uint8_t **pixels)
{
  SDL_IOStream *stream = SDL_IOFromConstMem(data, length);
  SDL_Surface *surface;
  if (stream == NULL) return false;
  surface = kind != NULL ? IMG_LoadTyped_IO(stream, true, kind) : IMG_Load_IO(stream, true);
  return copy_rgba(surface, "decoded image", width, height, pixels);
}

typedef bool (*PxuiImageWrite)(void *, const void *, size_t);
typedef Sint64 (*PxuiImageSeek)(void *, Sint64, int);

typedef struct {
  void *context;
  PxuiImageWrite write;
  PxuiImageSeek seek;
  bool failed;
  size_t written;
} PxuiJpegOutput;

static size_t SDLCALL jpeg_write(void *userdata, const void *bytes, size_t length, SDL_IOStatus *status)
{
  PxuiJpegOutput *output = userdata;
  if (!output->failed && output->write(output->context, bytes, length)) {
    output->written += length;
    return length;
  }
  output->failed = true;
  *status = SDL_IO_STATUS_ERROR;
  return 0;
}

static Sint64 SDLCALL jpeg_seek(void *userdata, Sint64 offset, SDL_IOWhence whence)
{
  PxuiJpegOutput *output = userdata;
  Sint64 position = output->seek(output->context, offset, whence);
  if (position < 0) output->failed = true;
  return position;
}

bool pxui_image_encode_jpeg(uint8_t *rgba, int width, int height, int quality,
                            void *context, PxuiImageWrite write, PxuiImageSeek seek)
{
  if (width <= 0 || height <= 0 || width > INT_MAX / 4) {
    return SDL_SetError("Invalid JPEG image dimensions");
  }
  SDL_Surface *surface = SDL_CreateSurfaceFrom(width, height, SDL_PIXELFORMAT_RGBA32, rgba, width * 4);
  if (surface == NULL) return false;
  PxuiJpegOutput output = { context, write, seek, false, 0 };
  SDL_IOStreamInterface interface;
  SDL_INIT_INTERFACE(&interface);
  interface.write = jpeg_write;
  interface.seek = jpeg_seek;
  SDL_IOStream *stream = SDL_OpenIO(&interface, &output);
  bool saved = stream != NULL && IMG_SaveJPG_IO(surface, stream, true, quality);
  SDL_DestroySurface(surface);
  // SDL_image's libjpeg and tinyjpeg destinations can ignore a short write.
  if (output.failed) return SDL_SetError("JPEG output write or seek failed");
  if (saved && output.written == 0) return SDL_SetError("JPEG encoder wrote no data");
  return saved;
}
