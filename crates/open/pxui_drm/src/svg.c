/* A theme's scalable cursor drawn at any size, by the desktop's own librsvg and cairo, loaded when first asked. */
#define _GNU_SOURCE
#include <dlfcn.h>
#include <pthread.h>
#include <sched.h>
#include <stdbool.h>
#include <stdint.h>
#include <string.h>

struct area { double x,y,width,height; };
static struct {
    void *(*load)(const uint8_t *,size_t,void *);
    int (*size)(void *,double *,double *);
    int (*render)(void *,void *,const struct area *,void *);
    void (*unref)(void *);
    void *(*surface)(int,int,int);
    void *(*context)(void *);
    void (*context_destroy)(void *);
    void (*flush)(void *);
    const uint8_t *(*data)(void *);
    int (*stride)(void *);
    void (*surface_destroy)(void *);
    int ready;
} svg;
static void load_svg(void) {
    void *r=dlopen("librsvg-2.so.2",RTLD_NOW|RTLD_LOCAL),*c=dlopen("libcairo.so.2",RTLD_NOW|RTLD_LOCAL);
    void *g=dlopen("libgobject-2.0.so.0",RTLD_NOW|RTLD_LOCAL);
    if (!r || !c || !g) return;
    svg.load=(void *(*)(const uint8_t *,size_t,void *))dlsym(r,"rsvg_handle_new_from_data");
    svg.size=(int (*)(void *,double *,double *))dlsym(r,"rsvg_handle_get_intrinsic_size_in_pixels");
    svg.render=(int (*)(void *,void *,const struct area *,void *))dlsym(r,"rsvg_handle_render_document");
    svg.unref=(void (*)(void *))dlsym(g,"g_object_unref");
    svg.surface=(void *(*)(int,int,int))dlsym(c,"cairo_image_surface_create");
    svg.context=(void *(*)(void *))dlsym(c,"cairo_create");
    svg.context_destroy=(void (*)(void *))dlsym(c,"cairo_destroy");
    svg.flush=(void (*)(void *))dlsym(c,"cairo_surface_flush");
    svg.data=(const uint8_t *(*)(void *))dlsym(c,"cairo_image_surface_get_data");
    svg.stride=(int (*)(void *))dlsym(c,"cairo_image_surface_get_stride");
    svg.surface_destroy=(void (*)(void *))dlsym(c,"cairo_surface_destroy");
    svg.ready=svg.load && svg.size && svg.render && svg.unref && svg.surface && svg.context && svg.context_destroy &&
        svg.flush && svg.data && svg.stride && svg.surface_destroy;
}
// Draw the `size` bytes of an SVG, which can name no other file, `*factor` device pixels to one of its own, less
// where that would not fit max x max, into `out` as premultiplied ARGB rows of *width pixels. -1 without librsvg or when it cannot read them.
int pxui_drm_svg(const uint8_t *drawing,size_t size,double *factor,uint32_t *out,uint32_t max,uint32_t *width,uint32_t *height) {
    static pthread_once_t once=PTHREAD_ONCE_INIT;
    pthread_once(&once,load_svg);
    if (!svg.ready) return -1;
    void *handle=svg.load(drawing,size,NULL);
    if (!handle) return -1;
    double w=0,h=0;
    int rc=-1;
    if (svg.size(handle,&w,&h) && w>0 && h>0) {
        double f=*factor, most=max/(w>h?w:h);
        if (f>most) f=most;
        uint32_t across=(uint32_t)(w*f+.5), down=(uint32_t)(h*f+.5);
        if (across && down && across<=max && down<=max) {
            void *surface=svg.surface(0 /* ARGB32 */,across,down), *cr=svg.context(surface);
            struct area area={0,0,w*f,h*f};
            // Its first blur starts a worker thread, kept for good, for each processor this thread may use: let that be one.
            cpu_set_t all,one;
            bool few=!sched_getaffinity(0,sizeof(all),&all);
            if (few) { CPU_ZERO(&one); CPU_SET(sched_getcpu(),&one); few=!sched_setaffinity(0,sizeof(one),&one); }
            int ok=svg.render(handle,cr,&area,NULL);
            if (few) sched_setaffinity(0,sizeof(all),&all);
            if (ok) {
                svg.flush(surface);
                const uint8_t *from=svg.data(surface);
                int stride=svg.stride(surface);
                if (from) {
                    for (uint32_t y=0;y<down;y++) memcpy(out+(size_t)y*across,from+(size_t)y*stride,(size_t)across*4);
                    *factor=f; *width=across; *height=down;
                    rc=0;
                }
            }
            svg.context_destroy(cr);
            svg.surface_destroy(surface);
        }
    }
    svg.unref(handle);
    return rc;
}
