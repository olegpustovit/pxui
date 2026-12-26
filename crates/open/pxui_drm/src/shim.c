/* Atomic screen host. The hot path uses fixed storage for KMS objects and properties.
 * Device discovery, GBM surface construction and keyboard maps belong to the seat activation path. */
#define _GNU_SOURCE
#include <errno.h>
#include <sys/stat.h>
#include <fcntl.h>
#include <poll.h>
#include <stdbool.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
#include <time.h>
#include <gbm.h>
#include <xf86drm.h>
#include <xf86drmMode.h>
#include <drm_fourcc.h>
#include <libseat.h>
#include <libinput.h>
#include <libudev.h>
#include <xkbcommon/xkbcommon.h>
#include <xkbcommon/xkbcommon-compose.h>
#include <xkbcommon/xkbcommon-keysyms.h>
#include <sys/mman.h>
#include <sys/ioctl.h>
#include <dirent.h>
#include <linux/kd.h>
#include <linux/vt.h>
#include <sys/sysmacros.h>
#include <signal.h>
#include <pthread.h>
#include <stdatomic.h>
#include <sys/eventfd.h>
#include <linux/sync_file.h>

// Count only this shim's heap requests. System libraries own their internal allocations.
static _Thread_local uint64_t allocations;
uint64_t pxui_drm_allocations(void) { return allocations; }
#define calloc(n,size) (allocations++, calloc((n),(size)))
#define malloc(size) (allocations++, malloc(size))
#define realloc(ptr,size) (allocations++, realloc((ptr),(size)))

#define COUNT(a) (sizeof(a)/sizeof((a)[0]))
enum { FB, CRTC, SX, SY, SW, SH, X, Y, W, H, IN, DAMAGE, FORMATS, TYPE, NPROP };
static const char *names[NPROP] = {"FB_ID","CRTC_ID","SRC_X","SRC_Y","SRC_W","SRC_H",
    "CRTC_X","CRTC_Y","CRTC_W","CRTC_H","IN_FENCE_FD","FB_DAMAGE_CLIPS","IN_FORMATS","type"};
struct plane { uint32_t id, prop[NPROP]; uint64_t old[NPROP]; };
struct output {
    uint32_t conn, route, crtc, active, mode, out, vrr;
    uint32_t mm_w,mm_h;
    bool capable,internal; uint64_t old_vrr;
    drmModeModeInfo timing;
    struct plane primary, cursor, overlay;
    uint64_t mods[128]; unsigned count;
};

static uint32_t property(int fd, uint32_t id, uint32_t type, const char *name, uint64_t *value) {
    drmModeObjectPropertiesPtr props = drmModeObjectGetProperties(fd,id,type);
    uint32_t found = 0;
    if (!props) return 0;
    for (unsigned i=0; i<props->count_props && !found; i++) {
        drmModePropertyPtr p = drmModeGetProperty(fd,props->props[i]);
        if (!p) continue;
        if (!strcmp(p->name,name)) {
            found=p->prop_id;
            if (value) *value=props->prop_values[i];
        }
        drmModeFreeProperty(p);
    }
    drmModeFreeObjectProperties(props);
    return found;
}

static int preferred(const drmModeModeInfo *m, int n) {
    for (int i=0;i<n;i++) if (m[i].type & DRM_MODE_TYPE_PREFERRED) return i;
    return n ? 0 : -1;
}

static void assign(struct output *o, struct plane p, bool rgb, bool argb) {
    for (int i=0;i<=H;i++) if (!p.prop[i]) return;
    if (p.old[CRTC] && p.old[CRTC]!=o->crtc) return;
    struct plane *slot = NULL;
    switch (p.old[TYPE]) {
    case DRM_PLANE_TYPE_PRIMARY: if (rgb) slot=&o->primary; break;
    case DRM_PLANE_TYPE_CURSOR: if (argb) slot=&o->cursor; break;
    case DRM_PLANE_TYPE_OVERLAY: if (rgb || argb) slot=&o->overlay; break;
    }
    if (slot && (!slot->id || p.old[CRTC])) *slot=p;
}

static bool planes(int fd, struct output *o, int index) {
    drmModePlaneResPtr res=drmModeGetPlaneResources(fd);
    if (!res) return false;
    for (unsigned i=0;i<res->count_planes;i++) {
        drmModePlanePtr raw=drmModeGetPlane(fd,res->planes[i]);
        if (!raw) continue;
        if (raw->possible_crtcs & (1u<<index)) {
            struct plane p={.id=raw->plane_id};
            bool rgb=false,argb=false;
            for (unsigned j=0;j<raw->count_formats;j++) {
                rgb |= raw->formats[j]==DRM_FORMAT_XRGB8888;
                argb |= raw->formats[j]==DRM_FORMAT_ARGB8888;
            }
            for (int j=0;j<NPROP;j++) p.prop[j]=property(fd,p.id,DRM_MODE_OBJECT_PLANE,names[j],&p.old[j]);
            if (p.prop[TYPE]) assign(o,p,rgb,argb);
        }
        drmModeFreePlane(raw);
    }
    drmModeFreePlaneResources(res);
    if (!o->primary.id) return false;
    uint64_t cap=0;
    drmGetCap(fd,DRM_CAP_ADDFB2_MODIFIERS,&cap);
    if (cap && o->primary.old[FORMATS]) {
        drmModePropertyBlobPtr blob=drmModeGetPropertyBlob(fd,o->primary.old[FORMATS]);
        if (blob) {
            drmModeFormatModifierIterator it={0};
            while (drmModeFormatModifierBlobIterNext(blob,&it))
                if (it.fmt==DRM_FORMAT_XRGB8888 && o->count<COUNT(o->mods)) o->mods[o->count++]=it.mod;
            drmModeFreePropertyBlob(blob);
        }
    }
    return true;
}

// The first screen that can show us, but `home` before any other.
static bool discover(int fd, struct output *o, bool probe, uint32_t home) {
    if (drmSetClientCap(fd,DRM_CLIENT_CAP_ATOMIC,1)) return false;
    drmModeResPtr r=drmModeGetResources(fd);
    if (!r) return false;
    bool ok=false;
    for (int n=home?-r->count_connectors:0;n<r->count_connectors && !ok;n++) {
        int i=n<0?n+r->count_connectors:n;
        if (home && (r->connectors[i]==home)!=(n<0)) continue;
        drmModeConnectorPtr c=probe?drmModeGetConnector(fd,r->connectors[i]):drmModeGetConnectorCurrent(fd,r->connectors[i]);
        if (!c) continue;
        int mode=preferred(c->modes,c->count_modes);
        if (c->connection==DRM_MODE_CONNECTED && mode>=0) {
            uint32_t mask=0;
            for (int j=0;j<c->count_encoders;j++) {
                drmModeEncoderPtr e=drmModeGetEncoder(fd,c->encoders[j]);
                if (e) { mask|=e->possible_crtcs; drmModeFreeEncoder(e); }
            }
            uint64_t current=0,cap=0;
            uint32_t route=property(fd,c->connector_id,DRM_MODE_OBJECT_CONNECTOR,"CRTC_ID",&current);
            property(fd,c->connector_id,DRM_MODE_OBJECT_CONNECTOR,"vrr_capable",&cap);
            for (int j=0;j<r->count_crtcs && j<32 && !ok;j++) {
                uint32_t id=r->crtcs[j];
                if (!(mask&(1u<<j)) || (current && current!=id)) continue;
                *o=(struct output){.conn=c->connector_id,.route=route,.crtc=id,.timing=c->modes[mode],.capable=cap,
                    .mm_w=c->mmWidth,.mm_h=c->mmHeight,
                    .internal=c->connector_type==DRM_MODE_CONNECTOR_eDP || c->connector_type==DRM_MODE_CONNECTOR_LVDS ||
                        c->connector_type==DRM_MODE_CONNECTOR_DSI};
                uint64_t busy=0;
                o->active=property(fd,id,DRM_MODE_OBJECT_CRTC,"ACTIVE",&busy);
                if (busy && !current) continue;
                o->mode=property(fd,id,DRM_MODE_OBJECT_CRTC,"MODE_ID",NULL);
                o->out=property(fd,id,DRM_MODE_OBJECT_CRTC,"OUT_FENCE_PTR",NULL);
                o->vrr=property(fd,id,DRM_MODE_OBJECT_CRTC,"VRR_ENABLED",&o->old_vrr);
                ok=route && o->active && o->mode && planes(fd,o,j);
            }
        }
        drmModeFreeConnector(c);
    }
    drmModeFreeResources(r);
    return ok;
}

static struct gbm_bo *allocate(struct gbm_device *dev, const struct output *o) {
    unsigned flags=GBM_BO_USE_SCANOUT|GBM_BO_USE_RENDERING;
    int w=o->timing.hdisplay,h=o->timing.vdisplay;
    if (o->count) {
        struct gbm_bo *bo=gbm_bo_create_with_modifiers2(dev,w,h,GBM_FORMAT_XRGB8888,o->mods,o->count,flags);
        if (bo) return bo;
    }
    return gbm_bo_create(dev,w,h,GBM_FORMAT_XRGB8888,flags);
}

int pxui_drm_probe(int card,int render,uint32_t *info,uint64_t *modifier) {
    struct output o={0};
    if (card<0) { o.timing.hdisplay=3840; o.timing.vdisplay=2160; }
    else if (!discover(card,&o,false,0)) return -1;
    else
    fprintf(stderr,"%s@%u crtc=%u primary=%u cursor=%u overlay=%u modifiers=%u in=%u out=%u damage=%u vrr=%d\n",
        o.timing.name,o.timing.vrefresh,o.crtc,o.primary.id,o.cursor.id,o.overlay.id,o.count,
        o.primary.prop[IN],o.out,o.primary.prop[DAMAGE],o.capable && o.vrr);
    struct gbm_device *dev=gbm_create_device(render);
    if (!dev) return -1;
    struct gbm_bo *bo=allocate(dev,&o);
    // With no card access, first learn a native modifier and then exercise the explicit list path.
    if (bo && card<0 && gbm_bo_get_modifier(bo)!=DRM_FORMAT_MOD_INVALID) {
        o.mods[0]=gbm_bo_get_modifier(bo); o.count=1;
        gbm_bo_destroy(bo);
        bo=gbm_bo_create_with_modifiers2(dev,3840,2160,GBM_FORMAT_XRGB8888,o.mods,1,
                GBM_BO_USE_SCANOUT|GBM_BO_USE_RENDERING);
    }
    int handle=bo && gbm_bo_get_plane_count(bo)==1 ? gbm_bo_get_fd(bo) : -1;
    if (bo) {
        info[0]=gbm_bo_get_width(bo); info[1]=gbm_bo_get_height(bo); info[2]=gbm_bo_get_stride(bo); info[3]=gbm_bo_get_offset(bo,0); *modifier=gbm_bo_get_modifier(bo);
        fprintf(stderr,"%s pitch=%u modifier=%#llx planes=%d\n",gbm_device_get_backend_name(dev),gbm_bo_get_stride(bo),
            (unsigned long long)gbm_bo_get_modifier(bo),gbm_bo_get_plane_count(bo));
        gbm_bo_destroy(bo);
        if (handle>=0) {
            struct gbm_import_fd_modifier_data data={.width=info[0],.height=info[1],.format=GBM_FORMAT_XRGB8888,
                .num_fds=1,.fds={handle},.strides={info[2]},.offsets={info[3]},.modifier=*modifier};
            struct gbm_bo *import=gbm_bo_import(dev,GBM_BO_IMPORT_FD_MODIFIER,&data,GBM_BO_USE_SCANOUT);
            fprintf(stderr,"GBM scanout reimport: %s\n", import?"ok":"unsupported");
            if (import) gbm_bo_destroy(import);
            else { close(handle); handle=-1; }
        }
    }
    gbm_device_destroy(dev);
    return handle;
}

int pxui_drm_choices(void) {
    drmModeModeInfo modes[2]={{0},{.type=DRM_MODE_TYPE_PREFERRED}};
    struct output o={.crtc=5};
    struct plane p={.id=1};
    for (int i=0;i<=H;i++) p.prop[i]=i+1;
    p.old[TYPE]=DRM_PLANE_TYPE_PRIMARY;
    assign(&o,p,true,false);
    p.id=2; p.old[CRTC]=6;
    assign(&o,p,true,false);
    p.old[TYPE]=DRM_PLANE_TYPE_CURSOR; p.old[CRTC]=0;
    assign(&o,p,false,true);
    return preferred(modes,2)==1 && preferred(modes,1)==0 && preferred(modes,0)==-1 && o.primary.id==1 && o.cursor.id==2;
}


// One atomic request covers one connector, one CRTC and at most three planes.
// Avoid drmModeAtomicCommit's request duplication and sorting on every flip.
struct batch {
    uint32_t objects[5], counts[5], keys[48], n, used;
    uint64_t values[48];
};
static void add(struct batch *b,uint32_t id,uint32_t key,uint64_t value) {
    if (!key) return;
    if (!b->n || b->objects[b->n-1]!=id) b->objects[b->n++]=id;
    b->counts[b->n-1]++;
    b->keys[b->used]=key;
    b->values[b->used++]=value;
}
static int submit(int fd,struct batch *b,unsigned flags,uint64_t tag) {
    struct drm_mode_atomic req={.flags=flags,.user_data=tag,.count_objs=b->n,
        .objs_ptr=(uintptr_t)b->objects,.count_props_ptr=(uintptr_t)b->counts,
        .props_ptr=(uintptr_t)b->keys,.prop_values_ptr=(uintptr_t)b->values};
    return drmIoctl(fd,DRM_IOCTL_MODE_ATOMIC,&req);
}
static void place(struct batch *b,const struct plane *p,uint32_t crtc,uint32_t fb,int x,int y,unsigned w,unsigned h) {
    if (!p->id) return;
    uint64_t v[]={fb,fb?crtc:0,0,0,w<<16,h<<16,x,y,w,h};
    for (int i=0;i<=(fb?H:CRTC);i++) add(b,p->id,p->prop[i],v[i]);
}
struct buffer { struct gbm_bo *bo; uint32_t fb, dumb; };
enum { BLACK=64 }; // the side of the black picture, 16 KB
struct client {
    uint64_t modifier;
    int32_t fd, fence, x, y;
    uint32_t width,height,stride,offset,format,overlay;
};
// Cursor pictures: five buffers, so one is always free of the one asked for, the one in a commit and the two before.
enum { SHAPES=8, HIDDEN=SHAPES, PICTURE, THEMED, SIDE=256, SLOTS=5 }; // THEMED: a picture of the theme's, not of a program's
struct picture { struct buffer buffer; uint8_t *map; size_t size; uint32_t pitch; };
struct cached {
    struct buffer buffer;
    struct client layout;
    dev_t dev; ino_t ino;
};
struct device { int id,fd; };
struct raw {
    uint64_t us;
    double x,y,dx,dy;
    uint32_t kind,code,down,sym,utf32,mods[4];
    int32_t steps[2];
    uint32_t text;
    uint32_t board; // input::seat::Keyboard, of a key
    uint32_t preview; // what an open sequence shows from this event on: a mark, ENDED, or 0 for no news
    uint32_t composed; // 1: the key only took back a dead key; 2: it types what pxui_drm_composed has
    uint32_t repeats; // a pressed key that repeats while it is down
};
// A shown sequence ended and typed nothing.
enum { ENDED=0x7fffffff };
// Input the thread has read and the caller has not taken yet.
enum { QUEUE=1024 };
// How long a new picture waits for a frame to take it along.
enum { HOLD_NS=50000000 };
// How long a move waits for a frame to carry it, while the caller drags, on a screen that is not slower (see carry_ns);
// a commit this long held its caller up.
enum { CARRY_NS=25000000, SLOW_NS=4000000 };
// The ages' histogram, in quarters of a millisecond; and for how long a refresh is still reckoned from the last flip.
enum { AGES=200, AGE_STEP_NS=250000 };
// How long before the refresh a move that waited behind a frame goes out; more than LATES missing theirs within a minute
// end the waiting.
enum { LATE_NS=2000000, LATES=5 };
static const uint64_t GRID_NS=60000000000;
// What the pointer's thread committed, and how long the slow ones took: on some drivers a commit waits a refresh.
// `slow_ahead` counts the slow moves sent while a frame was on its way. The ages are of the position on the screen at a
// refresh, from its newest motion, at the refreshes where the pointer changed or motion waited: `ages` of them.
// `held` moves waited for a refresh, `held_late` of them past it.
struct pxui_drm_pointer_stats { uint64_t moves,pictures,slow_moves,slow_pictures,longest_ns,carried,
    slow_ahead,ages,age_median_ns,age_p95_ns,age_worst_ns,held,held_late; };
// The pointer as the input thread follows it, in logical points, between bounds the caller gave.
struct track { double x,y,max_x,max_y,scale; bool relative; };
// What a cursor plane shows: fb 0 nothing.
// `heard` is the last motion it has followed.
// `moved` is when that motion happened.
// `version` counts the changes of pictures, for a painted pointer, which has no framebuffers to tell them apart.
struct placed { uint32_t fb; int x,y,hot_x,hot_y; unsigned shape,side; int slot; const uint8_t *map; uint64_t heard,moved; uint32_t version; };
// The pointer to paint where there is no cursor plane: side x side premultiplied ARGB pixels, side to a row, with their
// top left at x,y of the screen. `image` changes with the pixels.
struct pxui_drm_painted { const uint8_t *pixels; int x,y; uint32_t side; uint64_t image; };
struct host;
// Keys spell what was typed, a password at the lock screen too: nothing of them stays behind.
static void forget(struct raw *r,size_t n) { explicit_bzero(r,n*sizeof(*r)); }
static void drop_input(struct host *s);
struct host {
    struct libseat *seat;
    struct udev *udev;
    struct udev_monitor *monitor;
    bool vrr;
    struct libinput *input;
    struct device devices[128];
    struct libinput_device *pointers[128],*keyboards[128];
    enum libinput_led leds; // what the keyboards' lights show
    _Atomic uint32_t unplugged; // keyboards gone so far
    double speed;
    bool natural,configured;
    unsigned held;
    struct xkb_context *ctx;
    struct xkb_keymap *map;
    char *keymap_text;
    struct xkb_state *keys;
    struct xkb_compose_state *compose; // dead keys and compose sequences, loaded at the first one
    bool compose_tried;
    bool compose_preview,compose_shown; // report an open sequence as a composition
    char composed[256]; // more than a character, until the caller takes it
    _Atomic bool enabled,disabling; // libseat may call back on the input thread too, while that opens a device
    bool failed,started,pending,suspended;
    // A screen whose setup or first mode failed is tried again at retry_at, and then ever less often.
    uint64_t retry_at; uint32_t retry_ms;
    bool shown_once; // a frame has reached a screen of ours
    bool lost_damage; // a frame was refused: the screen lacks more than the next one's damage says
    struct device card;
    struct output output;
    uint32_t home; // the screen we began on
    uint64_t others;
    char where[256]; // its card
    bool abroad; // on another card, whose numbers say nothing of ours
    drmModeCrtcPtr saved;
    struct picture black; // a small black one, made with the screen: what a sleep shows when the screen cannot be turned off
    bool left; // the screen still showed a picture of ours when we last let go of it
    unsigned told; // the takedown's steps whose failure has been told, a bit each
    struct gbm_device *gbm;
    uint32_t mode,generation;
    struct buffer frames[2];
    struct picture cursors[SHAPES];
    unsigned cursor_side,scale120;
    struct picture pictures[SLOTS];
    struct picture early[2]; // the whole screen painted by the processor, until a frame of the GPU has replaced it
    unsigned painted; // which of the two is on the screen or on its way
    bool replaced;
    uint32_t *image; // the scaled picture, side x side, kept for a new output
    int side,last_side,slot,scanned[2],hot_x,hot_y;
    uint32_t *themed; // the theme's picture, SIDE to a row
    int themed_x,themed_y; // its hotspot
    bool slot_themed; // which of the two the slot holds
    struct cached imports[4];
    unsigned victim;
    uint32_t front;
    bool overlay;
    unsigned shape;
    int x,y;
    uint64_t tag,flips,stamp,flip_deadline;
    bool repump, basic, blanked;
    // Input is read on one thread and the cursor plane committed on another, so a slow frame, a program starting or
    // a driver opening on the caller's thread holds up neither. `in` guards libinput, the queue and what the plane
    // is to show; `kms` the card and the plane's buffers against a commit of the cursor's; `seats` libseat. Taken
    // in the order kms, in, seats.
    pthread_mutex_t in,kms,seats;
    pthread_cond_t moved;
    pthread_t reader,mover;
    bool threads,quit,want,live,full,lost_input;
    bool claimed; // the caller wants `kms`: the cursor's thread leaves it
    int kick,ready; // eventfds: the input thread looks again; the queue has something
    struct raw queue[QUEUE];
    unsigned head,count;
    struct track at;
    uint32_t width,height; // the mode, for absolute devices
    struct placed shown; // what the plane was last told
    uint32_t shown_crtc;
    int committing; // the slot the cursor's thread has in hand, or -1
    // A new picture rides with the next frame while one is on its way: NVIDIA commits every plane along with a cursor
    // that changes its picture, so one committed alone holds the frame behind it back a refresh.
    bool idle; // the caller sleeps with no frame on its way
    uint64_t parked; // since when a new picture has waited for a frame, or 0
    // While the caller drags something, the pointer goes out with each frame, where the caller has it, so the two move as
    // one. With no frame for carry_ns (a drag held against an edge) the pointer's thread moves it alone, as it does while
    // frames take longer than that to reach the screen, and for the rest of a drag whose frames the card refuses with it.
    bool carry,lapsed,late,refused;
    int carry_x,carry_y;
    uint64_t carry_ns,sent; // when the flip on its way was asked for
    uint64_t heard,taken; // motions read, and those of them the caller had when it last said where the pointer is
    uint64_t waited; // since when a move has waited for a frame, or 0
    struct pxui_drm_pointer_stats stats;
    // Under `in`: the last flip and the time between refreshes, 0 if that varies; whether a frame is on its way and the
    // refresh it should make, 0 unknown.
    uint64_t grid,interval,due;
    bool flying;
    // Whether moves wait (see hold); the refresh one is waiting for, or 0; until when none waits, after one missed it; and
    // when the last LATES missed theirs.
    bool late_pointer;
    uint64_t held_for,hold_off,misses[LATES];
    // Where the caller paints the pointer (see pxui_drm_paint_pointer): asked for, and on for this screen, which has no
    // cursor plane. The pictures are then a plane's, in plain memory.
    bool paint_wanted,painting;
    bool carrying; // the frame being drawn has `drawing` in it
    uint32_t version;
    struct placed pointed,drawing; // what the screen shows of the pointer, and what the frame being drawn was given
    uint64_t drawing_since; // see taken_up
    uint64_t begin; // when a frame for the pointer alone is to begin, 0 none
    unsigned lead; // that long before its refresh, in hundredths of the time between two
    // Times of motion: the newest, the newest the caller took, the first the plane does not have, and the newest of the
    // position that `age_due` shows.
    uint64_t moved_at,taken_at,unshown,aged,age_due,age_worst;
    uint32_t ages[AGES];
    // The fence of the frame of the caller's on its way, plus one, or 0; and when the GPU had finished the last one shown, or 0
    // where that is not known.
    int drawn;
    uint64_t done;
#ifdef PXUI_DRM_TEST_DEVICE
    // How long before a refresh the picture for it has to be there; and how much longer than it took the GPU is taken to need, for
    // the next frame and for the one on its way.
    uint64_t latch, slow, slower;
    uint64_t pace, vblank; // ns between simulated refreshes, 0 for a flip that completes at the next pump, and the one a flip waits for
    int script; // a FIFO of input lines, or -1
    unsigned board; // the kind of keyboard its keys come from
    uint64_t flip_due; // the refresh a flip on its way waits for, for the cursor's thread
    int seen_x,seen_y; // where the simulated plane was last put, and when
    uint64_t seen_at;
    bool log,log_damage;
    int refuse;
    // Stand-ins for the card's refusals: a screen not set up, setups still to refuse (less than 0: nothing is plugged in),
    // flips still to refuse with flip_error, and turnings off with off_error.
    bool dark;
    int setups_to_refuse,flips_to_refuse,flip_error,offs_to_refuse,off_error;
    // Tries still to refuse at the takedown: 2 the black screen, 3 the framebuffers removed, 4 what was there put back,
    // 5 asking what the screen shows.
    int takedowns_to_refuse[6];
    // What the simulated screen scans out: a framebuffer (0 none, CONSOLE what was there before us), whether it is on, and
    // how many flips it has had. A kernel that restores the screen after a sleep shows this again.
    uint32_t sim_fb; bool sim_on; unsigned sim_flips;
    uint32_t dumped;
    enum libinput_led lit[4]; // the first keyboards' lights, and how often any were set
    unsigned lit_times;
#endif
};

#ifdef PXUI_DRM_TEST_DEVICE
enum { CONSOLE=999 };
#endif
uint64_t pxui_drm_now(void);
// When all that a sync_file waits for was done, or 0: not yet, or its driver does not say.
static uint64_t fence_time(int fd) {
    struct sync_fence_info each[4]={0};
    struct sync_file_info all={.num_fences=COUNT(each),.sync_fence_info=(uintptr_t)each};
    if (ioctl(fd,SYNC_IOC_FILE_INFO,&all) || all.status!=1) return 0;
    uint64_t at=0;
    for (unsigned i=0;i<all.num_fences && i<COUNT(each);i++) if (each[i].timestamp_ns>at) at=each[i].timestamp_ns;
    return at;
}
static void forget_fence(struct host *s) {
    if (s->drawn) close(s->drawn-1);
    s->drawn=0;
}
// A frame was handed over; `fence` is what it still waits for, or -1. Direct: how long a client's picture took says nothing about ours.
static void remember_fence(struct host *s,int fence,bool direct) {
    forget_fence(s);
    s->done=direct || fence>=0?0:pxui_drm_now();
    if (fence>=0 && !direct) s->drawn=fcntl(fence,F_DUPFD_CLOEXEC,3)+1;
}
// Its flip is over, so its fence is too.
static void read_fence(struct host *s) {
    if (!s->drawn) return;
    s->done=fence_time(s->drawn-1);
    forget_fence(s);
}
// A lost completion must not block client dispatch forever. Never invent a presentation time.
static int64_t flip_wait(const struct host *s,uint64_t now,int64_t ns) {
    if (!s->pending) return ns;
    int64_t left=s->flip_deadline>now?(int64_t)(s->flip_deadline-now):0;
    return ns<0 || ns>left?left:ns;
}
static bool make_frame(struct host *s,struct buffer *f) {
    const struct output *o=&s->output;
    struct gbm_bo *bo=f->bo=allocate(s->gbm,o);
    if (!bo || gbm_bo_get_plane_count(bo)!=1) return false;
    uint32_t handles[4]={gbm_bo_get_handle(bo).u32}, pitches[4]={gbm_bo_get_stride(bo)}, offsets[4]={gbm_bo_get_offset(bo,0)};
    uint64_t mods[4]={gbm_bo_get_modifier(bo)};
    int fd=s->card.fd,w=o->timing.hdisplay,h=o->timing.vdisplay;
    if (mods[0]!=DRM_FORMAT_MOD_INVALID && !drmModeAddFB2WithModifiers(fd,w,h,DRM_FORMAT_XRGB8888,
        handles,pitches,offsets,mods,&f->fb,DRM_MODE_FB_MODIFIERS)) return true;
    // Never reinterpret a tiled NVIDIA allocation as implicit linear scanout.
    return (mods[0]==DRM_FORMAT_MOD_INVALID || mods[0]==DRM_FORMAT_MOD_LINEAR) &&
        !drmModeAddFB2(fd,w,h,DRM_FORMAT_XRGB8888,handles,pitches,offsets,&f->fb,0);
}

static bool glyph(unsigned shape,int x,int y) {
    if (!shape) return x>=0 && y>=0 && y<22 && (x<=y/2 || (y>=14 && x<=y/2+2 && x>=y/2-1)) && (y<15 || x>=y/2-2);
    int a=abs(x-12), b=abs(y-12);
    if (shape==4 || shape==5) {
        int top=shape==4 ? 2 : 7;
        return (a<7 && y>=10 && y<=20) || (x>=6 && x<=18 && x%4<=1 && y>=top+a/3 && y<12) ||
            (x>=2 && x<=8 && abs(y-x-9)<2);
    }
    if (shape==6 || shape==7) {
        if (shape==7) x=24-x;
        return (abs(x-y)<=1 && a<=9) || (x>=3 && x<=9 && y>=3 && y<=9 && (x<=4 || y<=4)) ||
            (x>=15 && x<=21 && y>=15 && y<=21 && (x>=20 || y>=20));
    }
    if (shape==3) return (a<2 && b<11) || (a<6 && b>=9 && b<11);
    if (shape==2) { int t=a; a=b; b=t; }
    return (a<=11 && b<=1) || (a>=6 && a+b<=11);
}
// A cursor plane shows the pointer, or the caller paints it.
static bool has_pointer(const struct host *s) { return s->output.cursor.id || s->painting; }
// A monitor's identity is queried on acquisition and settings changes. The desktop owns scale preferences.
unsigned pxui_drm_monitor(struct host *s,uint32_t *mm,uint8_t *edid,unsigned capacity) {
    mm[0]=s->output.mm_w; mm[1]=s->output.mm_h;
    if (s->card.fd<0) return 0;
    uint64_t id=0;
    property(s->card.fd,s->output.conn,DRM_MODE_OBJECT_CONNECTOR,"EDID",&id);
    drmModePropertyBlobPtr blob=id?drmModeGetPropertyBlob(s->card.fd,id):NULL;
    if (!blob) return 0;
    unsigned n=blob->length<=capacity ? blob->length : 0;
    if (n) memcpy(edid,blob->data,n);
    drmModeFreePropertyBlob(blob);
    return n;
}
// Keep the hotspot inside the plane. Live changes first remove the plane from scanout.
void pxui_drm_scale(struct host *s,unsigned scale120) {
    if (!has_pointer(s)) return;
    s->version++;
    unsigned side=s->cursor_side;
    s->scale120=scale120>side*5?side*5:scale120;
    for (unsigned i=0;i<SHAPES;i++) {
        struct picture *p=&s->cursors[i];
        for (unsigned y=0;y<side;y++) {
            uint32_t *row=(uint32_t *)(p->map+y*p->pitch);
            for (unsigned x=0;x<side;x++) {
                int a=(x*120+60)/s->scale120,b=(y*120+60)/s->scale120;
                bool edge=glyph(i,a-1,b)||glyph(i,a+1,b)||glyph(i,a,b-1)||glyph(i,a,b+1);
                row[x]=glyph(i,a,b)?0xffffffff:edge?0xff000000:0;
            }
        }
    }
}
static bool make_picture(int fd,struct picture *p,unsigned w,unsigned h,uint32_t format) {
    struct drm_mode_create_dumb d={.width=w,.height=h,.bpp=32};
    if (drmIoctl(fd,DRM_IOCTL_MODE_CREATE_DUMB,&d)) return false;
    p->buffer.dumb=d.handle;
    struct drm_mode_map_dumb m={.handle=d.handle};
    if (drmIoctl(fd,DRM_IOCTL_MODE_MAP_DUMB,&m)) return false;
    void *map=mmap(NULL,d.size,PROT_WRITE,MAP_SHARED,fd,m.offset);
    if (map==MAP_FAILED) return false;
    p->map=map; p->size=d.size; p->pitch=d.pitch;
    uint32_t handles[4]={d.handle},pitches[4]={d.pitch},offsets[4]={0};
    return !drmModeAddFB2(fd,w,h,format,handles,pitches,offsets,&p->buffer.fb,0);
}
// Premultiplied ARGB rows scaled to w x h at the top left of a clear side x side image: a copy at 1:1, else bilinear.
static void scale_picture(uint32_t *to,int side,int w,int h,const uint8_t *from,size_t stride,int sw,int sh) {
    memset(to,0,(size_t)side*side*4);
    if (w==sw && h==sh) {
        for (int y=0;y<h;y++) memcpy(to+y*side,from+y*stride,(size_t)w*4);
        return;
    }
    for (int y=0;y<h;y++) for (int x=0;x<w;x++) {
        // Sample position at the pixel centre, in 1/256 of a source pixel.
        int u=(int)(((2*x+1)*(int64_t)sw*128)/w)-128, v=(int)(((2*y+1)*(int64_t)sh*128)/h)-128;
        u=u<0?0:u>(sw-1)*256?(sw-1)*256:u; v=v<0?0:v>(sh-1)*256?(sh-1)*256:v;
        int x0=u>>8, y0=v>>8, x1=x0+1<sw?x0+1:x0, y1=y0+1<sh?y0+1:y0, fx=u&255, fy=v&255;
        const uint8_t *a=from+y0*stride, *b=from+y1*stride;
        uint8_t *out=(uint8_t *)(to+y*side+x);
        for (int c=0;c<4;c++)
            out[c]=((a[x0*4+c]*(256-fx)+a[x1*4+c]*fx)*(256-fy)+(b[x0*4+c]*(256-fx)+b[x1*4+c]*fx)*fy+32768)>>16;
    }
}
static void tell(int fd) { uint64_t one=1; if (write(fd,&one,8)<0) { /* full: it has been told */ } }
static void hush(int fd) { uint64_t n; if (read(fd,&n,8)<0) { /* nothing there */ } }
// The plane may not show what was asked for: the cursor's thread looks. Under `in`.
static void ask(struct host *s) {
    if (s->painting) return; // there is no plane to put it on: the caller's frames take it
    s->want=true;
    if (s->threads) pthread_cond_signal(&s->moved);
}
// Takes `kms` for the caller. A moving pointer has its thread take it again at once, and a mutex is not fair.
static void claim(struct host *s) {
    pthread_mutex_lock(&s->in); s->claimed=true; pthread_mutex_unlock(&s->in);
    pthread_mutex_lock(&s->kms);
    pthread_mutex_lock(&s->in); s->claimed=false; if (s->threads) pthread_cond_signal(&s->moved); pthread_mutex_unlock(&s->in);
}
static void upload_picture(struct host *s) {
    int slot=0;
    while (slot==s->slot || slot==s->scanned[0] || slot==s->scanned[1] || slot==s->committing) slot++;
    struct picture *p=&s->pictures[slot];
    bool themed=s->shape==THEMED;
    const uint32_t *from=themed?s->themed:s->image;
    size_t row=themed?SIDE:(size_t)s->side;
    for (int y=0;y<s->side;y++) memcpy(p->map+(size_t)y*p->pitch,from+y*row,(size_t)s->side*4);
    s->slot=slot;
    s->slot_themed=themed;
    s->version++;
}
// A commit with the cursor as `p` succeeded.
static void cursor_shown(struct host *s,const struct placed *p) {
    s->shown=*p; s->shown_crtc=s->output.crtc;
    if (p->slot<0 || p->slot==s->scanned[0]) return;
    s->scanned[1]=s->scanned[0]; s->scanned[0]=p->slot;
}
// A picture in plain memory, known by `fb`: a number no card gave out.
static bool memory_picture(struct picture *p,unsigned side,uint32_t fb) {
    void *map=mmap(NULL,(size_t)side*side*4,PROT_READ|PROT_WRITE,MAP_PRIVATE|MAP_ANONYMOUS,-1,0);
    if (map==MAP_FAILED) return false;
    *p=(struct picture){.buffer.fb=fb,.map=map,.size=(size_t)side*side*4,.pitch=side*4};
    return true;
}
static void unpaint(struct host *s) {
    pthread_mutex_lock(&s->in);
    s->painting=s->carrying=false; s->begin=0; s->side=0;
    for (unsigned i=0;i<SHAPES+COUNT(s->pictures);i++) {
        struct picture *p=i<SHAPES?&s->cursors[i]:&s->pictures[i-SHAPES];
        if (p->map) munmap(p->map,p->size);
        *p=(struct picture){0};
    }
    pthread_mutex_unlock(&s->in);
}
// The pointer's pictures for a caller that paints it, as a plane of the largest size would have them.
static void paint_pictures(struct host *s) {
    s->cursor_side=128;
    bool ok=(s->image || (s->image=calloc(SIDE*SIDE,4))) && (s->themed || (s->themed=calloc(SIDE*SIDE,4)));
    for (unsigned i=0;ok && i<SHAPES;i++) ok=memory_picture(&s->cursors[i],s->cursor_side,1+i);
    for (unsigned i=0;ok && i<COUNT(s->pictures);i++) ok=memory_picture(&s->pictures[i],SIDE,1+SHAPES+i);
    if (!ok) { unpaint(s); return; }
    pthread_mutex_lock(&s->in);
    if (s->last_side!=SIDE) memset(s->image,0,SIDE*SIDE*4);
    s->painting=true; s->carrying=false; s->pointed=s->drawing=(struct placed){0};
    s->side=s->last_side=SIDE;
    s->scanned[0]=s->scanned[1]=s->committing=-1;
    pxui_drm_scale(s,s->scale120?s->scale120:120);
    upload_picture(s);
    pthread_mutex_unlock(&s->in);
}
static void release(int fd,struct buffer *f) {
    int rc=f->fb?drmModeRmFB(fd,f->fb):0;
    if (rc && rc!=-ENOENT) fprintf(stderr,"PxUI: could not remove a framebuffer: %s\n",strerror(-rc)); // gone: by the takedown
    if (f->bo) gbm_bo_destroy(f->bo);
    if (f->dumb) {
        struct drm_mode_destroy_dumb d={.handle=f->dumb};
        drmIoctl(fd,DRM_IOCTL_MODE_DESTROY_DUMB,&d);
    }
    *f=(struct buffer){0};
}
static void drop_picture(int fd,struct picture *p) {
    if (p->map) munmap(p->map,p->size);
    release(fd,&p->buffer);
    *p=(struct picture){0};
}
static void drop_early(struct host *s) {
#ifdef PXUI_DRM_TEST_DEVICE
    if (!s->seat) for (unsigned i=0;i<2;i++) s->early[i].buffer.fb=0;
#endif
    for (unsigned i=0;i<2;i++) drop_picture(s->card.fd,&s->early[i]);
    s->painted=0; s->replaced=false;
}
// What the plane is to show now.
static struct placed placement(const struct host *s) {
    struct placed p={.shape=s->shape,.slot=-1,.heard=s->heard,.moved=s->moved_at,.version=s->version};
    if (s->shape>=PICTURE && s->side) {
        bool themed=s->shape==THEMED;
        const struct picture *from=&s->pictures[s->slot];
        p.hot_x=themed?s->themed_x:s->hot_x; p.hot_y=themed?s->themed_y:s->hot_y;
        p.fb=from->buffer.fb; p.map=from->map; p.side=s->side; p.slot=s->slot;
    } else if (s->shape<HIDDEN) {
        const struct picture *from=&s->cursors[s->shape];
        p.hot_x=p.hot_y=s->shape?(12*s->scale120+60)/120:0;
        p.fb=from->buffer.fb; p.map=from->map; p.side=s->cursor_side;
    } else return p;
    p.x=s->x-p.hot_x; p.y=s->y-p.hot_y;
    return p;
}
static void cursor_props(const struct output *o,struct batch *b,const struct placed *p) {
    place(b,&o->cursor,p->fb?o->crtc:0,p->fb,p->x,p->y,p->side,p->side);
}
static void cursor(struct host *s,struct batch *b) {
    struct placed p=placement(s);
    cursor_props(&s->output,b,&p);
}
#ifdef PXUI_DRM_TEST_DEVICE
// With PXUI_DRM_TEST_LOG, where the simulated cursor plane is put and when. With PXUI_DRM_TEST_CURSOR_DUMP, the
// picture on it in that file: "side hotspot_x hotspot_y", then its ARGB rows.
static void simulated_show(struct host *s,const struct placed *p) {
    uint64_t now=pxui_drm_now();
    pthread_mutex_lock(&s->in);
    s->seen_x=p->x; s->seen_y=p->y; s->seen_at=now;
    pthread_mutex_unlock(&s->in);
    if (s->log) fprintf(stderr,"cursor %u %u %d %d %llu\n",p->shape,p->fb,p->x,p->y,(unsigned long long)now);
    const char *path=getenv("PXUI_DRM_TEST_CURSOR_DUMP");
    if (!path || !p->fb || p->fb==s->dumped) return;
    FILE *out=fopen(path,"wb");
    if (!out) return;
    fprintf(out,"%u %d %d\n",p->side,p->hot_x,p->hot_y);
    fwrite(p->map,4,(size_t)p->side*p->side,out);
    fclose(out);
    s->dumped=p->fb;
}
// As NVIDIA's blocking commit of a cursor plane: shown at once, and back only after the frame on its way.
static int simulated_move(struct host *s,const struct placed *p) {
    simulated_show(s,p);
    pthread_mutex_lock(&s->in);
    uint64_t due=s->flip_due,now=pxui_drm_now();
    pthread_mutex_unlock(&s->in);
    if (due>now) {
        struct timespec left={(due-now)/1000000000,(due-now)%1000000000};
        nanosleep(&left,NULL);
    }
    return 0;
}
#endif
// The first refresh after `at`, reckoned from the last flip, or 0 where that is further than `within` from `at` or
// refreshes are not even. `at` may lie before it: a call that waited for a flip is back after that flip was taken. Under `in`.
static uint64_t refresh_after(const struct host *s,uint64_t at,uint64_t within) {
    if (!s->interval || (at<s->grid?s->grid-at:at-s->grid)>within) return 0;
    if (at<s->grid) return s->grid-(s->grid-at-1)/s->interval*s->interval;
    return s->grid+((at-s->grid)/s->interval+1)*s->interval;
}
static void sample(struct host *s,uint64_t age) {
    uint64_t i=age/AGE_STEP_NS;
    s->ages[i<AGES?i:AGES-1]++;
    if (age>s->age_worst) s->age_worst=age;
}
// A position with motion up to `moved` is about to go on the plane: since when motion it does not have the older one
// showed, or 0. What comes from now on is the next one's. Under `in`.
static uint64_t taken_up(struct host *s,uint64_t moved) {
    if (moved<=s->aged) return 0;
    uint64_t since=s->unshown;
    s->unshown=0;
    return since;
}
// That position went on the plane at `at`: it shows from the next refresh on. Under `in`.
static void aged(struct host *s,uint64_t at,uint64_t moved,uint64_t since) {
    uint64_t due=moved>s->aged?refresh_after(s,at,GRID_NS):0;
    if (!due) return;
    if (s->age_due && due>s->age_due) {
        sample(s,s->age_due-s->aged);
        // Refreshes in between showed that position still, while motion waited.
        for (uint64_t k=due-s->interval; since && k>s->age_due && k>=since && due-k<=8*s->interval; k-=s->interval)
            sample(s,k-s->aged);
    }
    s->age_due=due; s->aged=moved;
}
// A frame went to the screen at `at`.
static void flying(struct host *s,uint64_t at) {
    pthread_mutex_lock(&s->in);
    s->flying=true; s->due=refresh_after(s,at,1000000000);
    pthread_mutex_unlock(&s->in);
}
// Whether frames take the pointer along.
static bool riding(const struct host *s) { return s->carry && !s->late && !s->refused; }
// A move behind a frame waits until shortly before the refresh that frame should make: it then comes back soon, and that
// refresh shows where the pointer was just before it. PXUI_DRM_LATE_POINTER=0 switches that off. 0: it goes at once, as
// it does when that refresh is unknown or past, or a move that waited missed its own within the last second (see missed).
// A move that woke past the refresh it waited for goes too: the next frame may be on its way already, and waiting for that
// one would show the pointer late again and count nothing. Under `in`.
static uint64_t hold(const struct host *s,uint64_t now) {
    if (s->held_for && now>=s->held_for) return 0;
    if (!s->late_pointer || !s->flying || !s->due || riding(s) || now<s->hold_off || now+LATE_NS>=s->due) return 0;
    return s->due-LATE_NS;
}
// A move that waited went out at `now`, past its refresh: none waits for a second, and none ever again once more than
// LATES did so within a minute, as on a machine that does not wake in time. True when that has happened. Under `in`.
static bool missed(struct host *s,uint64_t now) {
    s->hold_off=now+1000000000;
    uint64_t n=s->stats.held_late++,*at=&s->misses[n%LATES];
    if (n>=LATES && now-*at<60000000000) s->late_pointer=false;
    *at=now;
    return !s->late_pointer;
}
// Puts on the plane what was last asked for. The commit is of the cursor alone: shown at once, and back after any
// frame on its way, which no frame's commit waits for in turn (NVIDIA queues no flip for a cursor that only moves,
// so none is refused as busy on its account). A picture already there only moves, by the call other drivers never hold
// up. A new picture waits for the frame on its way, unless \p now.
static void show(struct host *s,bool now) {
    if (now) claim(s); else pthread_mutex_lock(&s->kms);
    pthread_mutex_lock(&s->in);
    bool go=s->want && s->live && s->output.cursor.id,waiting=false;
    s->want=s->want && !s->live; // kept for when frames are shown again
    s->held_for=0; // a move that waited goes now, on whoever's account
    struct placed p={0};
    uint32_t crtc=s->output.crtc;
    bool picture=false;
    if (go) {
        p=placement(s);
        if (!now && riding(s)) {
            // The next frame takes it, whether or not the caller sleeps until then; nothing moves before.
            s->parked=0;
            bool news=p.fb!=s->shown.fb || p.x!=s->shown.x || p.y!=s->shown.y || crtc!=s->shown_crtc;
            if (!s->waited && news) s->waited=pxui_drm_now();
            waiting=s->waited && pxui_drm_now()-s->waited<s->carry_ns;
            if (waiting) { p=s->shown; p.slot=-1; }
        } else if (!now && !s->idle && (p.fb!=s->shown.fb || crtc!=s->shown_crtc)) {
            if (!s->parked) s->parked=pxui_drm_now();
            waiting=pxui_drm_now()-s->parked<HOLD_NS;
            if (waiting) {
                // Until a frame takes the new picture along, the old one follows the pointer.
                p=s->shown; p.slot=-1;
                if (p.fb) { p.x=s->x-p.hot_x; p.y=s->y-p.hot_y; p.moved=s->moved_at; }
            }
        }
        s->committing=p.slot;
        picture=p.fb!=s->shown.fb || crtc!=s->shown_crtc;
        go=picture || p.x!=s->shown.x || p.y!=s->shown.y;
    }
    bool ahead=s->flying;
    uint64_t since=go?taken_up(s,p.moved):0;
    pthread_mutex_unlock(&s->in);
    int rc=-1;
    uint64_t from=pxui_drm_now();
    if (go) {
#ifdef PXUI_DRM_TEST_DEVICE
        if (!s->seat) rc=simulated_move(s,&p);
        else
#endif
        if (p.fb && p.fb==s->shown.fb && crtc==s->shown_crtc) rc=drmModeMoveCursor(s->card.fd,crtc,p.x,p.y);
        if (rc && s->card.fd>=0) {
            struct batch b={0};
            cursor_props(&s->output,&b,&p);
            rc=submit(s->card.fd,&b,0,0);
        }
    }
    uint64_t took=pxui_drm_now()-from;
    pthread_mutex_lock(&s->in);
    if (!rc) { cursor_shown(s,&p); aged(s,from,p.moved,since); }
    if (go) {
        if (picture) { s->stats.pictures++; if (took>=SLOW_NS) s->stats.slow_pictures++; }
        else { s->stats.moves++; if (took>=SLOW_NS) { s->stats.slow_moves++; s->stats.slow_ahead+=ahead; } }
        if (took>s->stats.longest_ns) s->stats.longest_ns=took;
    }
    if (!waiting) s->parked=0;
    s->committing=-1;
    pthread_mutex_unlock(&s->in);
    pthread_mutex_unlock(&s->kms);
}
static void *cursor_thread(void *data) {
    struct host *s=data;
    pthread_mutex_lock(&s->in);
    while (!s->quit) {
        if (s->parked && pxui_drm_now()-s->parked>=HOLD_NS) s->want=true;
        if (s->waited && !s->lapsed && pxui_drm_now()-s->waited>=s->carry_ns) s->lapsed=s->want=true;
        bool carried=s->waited && !s->lapsed;
        if (s->claimed) pthread_cond_wait(&s->moved,&s->in);
        else if (s->want && s->live) {
            uint64_t now=pxui_drm_now(),until=hold(s,now);
            if (until) { // the next motion wakes it too, and finds the same time
                s->held_for=s->due;
                struct timespec at={until/1000000000,until%1000000000};
                pthread_cond_timedwait(&s->moved,&s->in,&at);
                continue;
            }
            bool no_more=false;
            if (s->held_for) {
                s->stats.held++;
                if (now>=s->held_for) no_more=missed(s,now);
                s->held_for=0;
            }
            pthread_mutex_unlock(&s->in);
            show(s,false);
            if (no_more) fprintf(stderr,"pointer: more than %d moves held for a refresh missed it within a minute; none is held now\n",LATES);
            pthread_mutex_lock(&s->in);
        } else {
            s->held_for=0; // the screen went off: what waited is not late
            if ((s->parked || carried) && s->live) {
                uint64_t due=s->parked?s->parked+HOLD_NS:UINT64_MAX;
                if (carried && s->waited+s->carry_ns<due) due=s->waited+s->carry_ns;
                struct timespec until={due/1000000000,due%1000000000};
                pthread_cond_timedwait(&s->moved,&s->in,&until);
            } else pthread_cond_wait(&s->moved,&s->in);
        }
    }
    pthread_mutex_unlock(&s->in);
    return NULL;
}
// Whether the caller sleeps with no frame on its way: then a picture waiting for one waits no longer.
static void idle(struct host *s,bool on) {
    pthread_mutex_lock(&s->in);
    s->idle=on;
    if (on && s->parked) ask(s);
    pthread_mutex_unlock(&s->in);
}
static bool motion(const struct raw *r) { return r->kind==2 || r->kind==3; }
// Motions the caller has not taken: the input thread knows better than the caller where the pointer is.
static unsigned moving(const struct host *s) {
    unsigned n=0;
    for (unsigned i=0;i<s->count;i++) n+=motion(&s->queue[(s->head+i)%QUEUE]);
    return n;
}
// Between two refreshes, or 0.
static uint64_t period(const struct host *s) {
#ifdef PXUI_DRM_TEST_DEVICE
    if (!s->seat) return s->pace;
#endif
    const drmModeModeInfo *m=&s->output.timing;
    uint64_t ns=m->clock? (uint64_t)m->htotal*m->vtotal*1000000/m->clock : 0;
    if (m->flags&DRM_MODE_FLAG_INTERLACE) ns/=2;
    if (m->flags&DRM_MODE_FLAG_DBLSCAN) ns*=2;
    if (m->vscan>1) ns*=m->vscan;
    return ns;
}
// Frames no longer take the pointer along, or do again: what has waited for one is over.
static void unwait(struct host *s) {
    s->lapsed=false; s->waited=0;
    ask(s);
}
// The flip on its way reached the screen at `stamp`.
static void landed(struct host *s,uint64_t stamp) {
    s->pending=false; s->flips++; s->stamp=stamp;
    pthread_mutex_lock(&s->in);
    s->grid=stamp; s->interval=s->vrr?0:period(s); s->flying=false;
    bool late=s->carry && stamp>s->sent && stamp-s->sent>=s->carry_ns;
    if (late!=s->late) { s->late=late; unwait(s); }
    pthread_mutex_unlock(&s->in);
}
// The plane's place for the tracked pointer.
static void aim(struct host *s) {
    if (!(s->at.scale>0)) return;
    int x=(int)(s->at.x*s->at.scale+.5),y=(int)(s->at.y*s->at.scale+.5);
    if (x==s->x && y==s->y) return;
    s->x=x; s->y=y;
    ask(s);
}
int pxui_drm_cursor(struct host *s,unsigned shape,int x,int y) {
    if (shape>THEMED || !has_pointer(s)) return -1;
    pthread_mutex_lock(&s->in);
    if (!moving(s)) { s->x=x; s->y=y; }
    s->shape=shape;
    if (shape>=PICTURE && s->side && s->slot_themed!=(shape==THEMED)) upload_picture(s);
    ask(s);
    pthread_mutex_unlock(&s->in);
    return 0;
}
// Where the caller's pointer is, in points, and the bounds it keeps it in: what the input thread follows it with.
void pxui_drm_track(struct host *s,double x,double y,double max_x,double max_y,double scale,int relative,int carry) {
    pthread_mutex_lock(&s->in);
    s->at.max_x=max_x; s->at.max_y=max_y; s->at.scale=scale; s->at.relative=relative!=0;
    if (carry && !relative && has_pointer(s)) {
        uint64_t ns=period(s)*3/2;
        s->carry_ns=ns>CARRY_NS?ns:CARRY_NS;
        s->carry=true; s->carry_x=(int)(x*scale+.5); s->carry_y=(int)(y*scale+.5);
    } else if (s->carry) {
        s->carry=s->late=s->refused=false; unwait(s);
    }
    s->taken=s->heard-moving(s);
    if (!moving(s)) { s->at.x=x; s->at.y=y; aim(s); }
    pthread_mutex_unlock(&s->in);
}
// The age that `percent` of the samples do not pass, to a quarter of a millisecond. Under `in`.
static uint64_t age_of(const struct host *s,uint64_t samples,unsigned percent) {
    uint64_t seen=0;
    for (unsigned i=0;i<AGES;i++) {
        seen+=s->ages[i];
        uint64_t top=(uint64_t)(i+1)*AGE_STEP_NS;
        if (seen*100>=samples*percent) return i==AGES-1 || top>s->age_worst?s->age_worst:top;
    }
    return 0;
}
void pxui_drm_pointer_stats(struct host *s,struct pxui_drm_pointer_stats *out) {
    pthread_mutex_lock(&s->in);
    *out=s->stats;
    for (unsigned i=0;i<AGES;i++) out->ages+=s->ages[i];
    if (out->ages) { out->age_median_ns=age_of(s,out->ages,50); out->age_p95_ns=age_of(s,out->ages,95); }
    out->age_worst_ns=s->age_worst;
    pthread_mutex_unlock(&s->in);
}
int pxui_drm_rescale(struct host *s,unsigned scale120) {
    if (s->painting) {
        pthread_mutex_lock(&s->in);
        pxui_drm_scale(s,scale120);
        pthread_mutex_unlock(&s->in);
        return 0;
    }
    if (!s->output.cursor.id) return 0;
    if (s->pending || s->blanked) return -1;
    pthread_mutex_lock(&s->in);
    unsigned old=s->shape;
    // Our own shapes are rewritten in their buffers: off the plane first.
    bool hide=s->started && old<HIDDEN;
    if (hide) { s->shape=HIDDEN; ask(s); }
    pthread_mutex_unlock(&s->in);
    if (hide) show(s,true);
    pthread_mutex_lock(&s->in);
    bool gone=!hide || !s->shown.fb;
    if (gone) pxui_drm_scale(s,scale120);
    s->shape=old;
    ask(s);
    pthread_mutex_unlock(&s->in);
    return gone?0:-1;
}
int pxui_drm_cursor_side(const struct host *s) { return has_pointer(s)?s->side:0; }
// What a frame drawn now shows of a painted pointer. In a drag it is where the caller had it, as what it drags is. Under `in`.
static struct placed to_paint(const struct host *s) {
    struct placed p=placement(s);
    if (s->carry && p.fb) { p.x=s->carry_x-p.hot_x; p.y=s->carry_y-p.hot_y; p.heard=s->taken; p.moved=s->taken_at; }
    return p;
}
// The caller paints the pointer into its frames where the screen has no cursor plane, as pxui_drm_painted gives it.
// 1 where it is to.
int pxui_drm_paint_pointer(struct host *s) {
    s->paint_wanted=true;
    if (s->enabled && !s->output.cursor.id && !s->painting) paint_pictures(s);
    return s->painting;
}
// 0 where a cursor plane shows the pointer or nothing does, 1 where the caller paints it and it is hidden, 2 shown.
int pxui_drm_painting(struct host *s) {
    if (!s->painting) return 0;
    pthread_mutex_lock(&s->in);
    int shown=placement(s).fb!=0;
    pthread_mutex_unlock(&s->in);
    return 1+shown;
}
// The pointer for the frame about to be drawn, as it is now: 0 where there is none in it.
int pxui_drm_painted(struct host *s,struct pxui_drm_painted *out) {
    if (!s->painting) return 0;
    pthread_mutex_lock(&s->in);
    struct placed p=to_paint(s);
    s->drawing=p; s->carrying=true; s->begin=0;
    s->drawing_since=taken_up(s,p.moved);
    pthread_mutex_unlock(&s->in);
    if (!p.fb) return 0;
    *out=(struct pxui_drm_painted){.pixels=p.map,.x=p.x,.y=p.y,.side=p.side,.image=(uint64_t)p.version<<32|p.fb};
    return 1;
}
// Nothing was to be drawn: the frame on screen has the pointer as the last pxui_drm_painted gave it.
void pxui_drm_painted_kept(struct host *s) {
    pthread_mutex_lock(&s->in);
    if (s->carrying) { s->pointed=s->drawing; s->carrying=false; }
    pthread_mutex_unlock(&s->in);
}
// When to begin a frame for the pointer alone, in pxui_drm_now's time, while the screen shows it elsewhere or as another
// picture; 0 while it shows it as it is. That frame is for the first refresh it can still begin `lead` before, and never
// begins later than that: what comes after is in the frame for the next. At once where refreshes are not known or not even.
uint64_t pxui_drm_pointer_due(struct host *s) {
    if (!s->painting) return 0;
    uint64_t now=pxui_drm_now();
    pthread_mutex_lock(&s->in);
    struct placed p=to_paint(s);
    const struct placed *q=&s->pointed;
    if (p.fb==q->fb && (!p.fb || (p.x==q->x && p.y==q->y && p.version==q->version))) s->begin=0;
    else {
        uint64_t lead=s->interval*s->lead/100;
        // The caller's sleep ends a little late, so it is to end this much sooner. A lead of a whole refresh, as a test
        // may ask for, leaves no room to begin sooner: that frame may begin as much later.
        uint64_t margin=lead/4,early=s->interval-lead<margin?s->interval-lead:margin;
        if (!s->begin || now>s->begin+margin) {
            uint64_t after=now+lead-1;
            if (s->flying && s->due>after) after=s->due;
            // A grid from long ago has drifted.
            uint64_t refresh=s->grid+1000000000>now?refresh_after(s,after,GRID_NS):0;
            s->begin=refresh?refresh-lead-early:now;
        }
    }
    uint64_t at=s->begin;
    pthread_mutex_unlock(&s->in);
    return at;
}
// The picture shape THEMED shows, w x h rows of the plane's own pixels. On screen at once if the theme's shape is.
int pxui_drm_themed(struct host *s,const uint32_t *from,int w,int h,int hot_x,int hot_y) {
    if (!s->side || w>s->side || h>s->side) return -1;
    memset(s->themed,0,(size_t)SIDE*SIDE*4);
    for (int y=0;y<h;y++) memcpy(s->themed+(size_t)y*SIDE,from+(size_t)y*w,(size_t)w*4);
    pthread_mutex_lock(&s->in);
    s->themed_x=hot_x; s->themed_y=hot_y;
    if (s->shape==THEMED) { upload_picture(s); ask(s); } else s->slot_themed=false;
    pthread_mutex_unlock(&s->in);
    return 0;
}
// The picture shape PICTURE shows, w x h device pixels scaled from sw x sh. The next cursor call puts it on screen.
int pxui_drm_picture(struct host *s,const uint8_t *from,size_t stride,int sw,int sh,int w,int h,int hot_x,int hot_y) {
    if (!s->side || w>s->side || h>s->side) return -1;
    scale_picture(s->image,s->side,w,h,from,stride,sw,sh);
    pthread_mutex_lock(&s->in);
    s->hot_x=hot_x; s->hot_y=hot_y;
    upload_picture(s);
    ask(s);
    pthread_mutex_unlock(&s->in);
    return 0;
}


static bool readable(int fd,int timeout) {
    struct pollfd p={fd,POLLIN,0};
    int rc;
    do { rc=poll(&p,1,timeout); } while (rc<0 && errno==EINTR);
    return rc>0 && (p.revents&POLLIN);
}
static void layout(struct batch *b,struct output *o,uint32_t mode,uint32_t route) {
    add(b,o->conn,o->route,route);
    add(b,o->crtc,o->mode,mode);
    add(b,o->crtc,o->active,mode!=0);
}
// Only explicit single-plane RGB layouts. Never guess tiled NVIDIA storage from an implicit modifier.
static bool eligible(const struct output *o,const struct client *c) {
    if (!c->width || !c->height || c->width>o->timing.hdisplay || c->height>o->timing.vdisplay ||
        c->stride<c->width*4 || c->stride>INT32_MAX || c->offset>INT32_MAX || c->modifier==DRM_FORMAT_MOD_INVALID ||
        (c->format!=DRM_FORMAT_XRGB8888 && c->format!=DRM_FORMAT_ARGB8888)) return false;
    if (!c->overlay) return c->width==o->timing.hdisplay && c->height==o->timing.vdisplay;
    return o->overlay.id && c->x>=0 && c->y>=0 && (unsigned)c->x<=o->timing.hdisplay-c->width && (unsigned)c->y<=o->timing.vdisplay-c->height;
}
static bool matches(const struct cached *slot,const struct stat *st,const struct client *c) {
    const struct client *p=&slot->layout;
    return slot->buffer.fb && slot->dev==st->st_dev && slot->ino==st->st_ino && p->modifier==c->modifier &&
        p->width==c->width && p->height==c->height && p->stride==c->stride && p->offset==c->offset && p->format==c->format;
}
static uint32_t import_frame(struct host *s,const struct client *c) {
    struct stat st;
    if (!eligible(&s->output,c) || fstat(c->fd,&st)) return 0;
    for (unsigned i=0;i<COUNT(s->imports);i++) if (matches(&s->imports[i],&st,c)) return s->imports[i].buffer.fb;
    struct cached *slot;
    do { slot=&s->imports[s->victim++%COUNT(s->imports)]; } while (s->front && slot->buffer.fb==s->front);
    release(s->card.fd,&slot->buffer);
    struct gbm_import_fd_modifier_data data={.width=c->width,.height=c->height,.format=c->format,
        .num_fds=1,.fds={c->fd},.strides={c->stride},.offsets={c->offset},.modifier=c->modifier};
    struct gbm_bo *bo=gbm_bo_import(s->gbm,GBM_BO_IMPORT_FD_MODIFIER,&data,GBM_BO_USE_SCANOUT);
    if (!bo) return 0;
    uint32_t handles[4]={gbm_bo_get_handle(bo).u32}, pitches[4]={c->stride}, offsets[4]={c->offset};
    uint64_t mods[4]={c->modifier};
    uint32_t fb=0;
    if (drmModeAddFB2WithModifiers(s->card.fd,c->width,c->height,c->format,handles,pitches,offsets,mods,&fb,DRM_MODE_FB_MODIFIERS)) {
        gbm_bo_destroy(bo); return 0;
    }
    *slot=(struct cached){.buffer={.fb=fb,.bo=bo},.layout=*c,.dev=st.st_dev,.ino=st.st_ino};
    return fb;
}
typedef int (*atomic_submit)(int,struct batch *,unsigned,uint64_t);
// The frame just sent shows the painted pointer as the caller was given it, or none.
static void painted_flying(struct host *s) {
    struct placed p={0};
    pthread_mutex_lock(&s->in);
    if (s->carrying) p=s->drawing;
    uint64_t since=s->carrying?s->drawing_since:0;
    s->carrying=false; s->pointed=p; s->begin=0;
    if (p.fb) aged(s,s->sent,p.moved,since);
    pthread_mutex_unlock(&s->in);
#ifdef PXUI_DRM_TEST_DEVICE
    if (!s->seat && s->card.fd<0) simulated_show(s,&p);
#endif
}
static int commit(struct host *s,uint32_t fb,int fence,const void *damage,unsigned count,int *out,const struct client *client,atomic_submit send_batch) {
    int fd=s->card.fd;
    struct output *o=&s->output;
    struct plane *p=&o->primary;
    uint32_t imported=client?import_frame(s,client):0;
    if (client && !imported) return -1;
    bool overlay=client && client->overlay;
    if (client && !overlay) { fb=imported; fence=client->fence; }
    if (overlay && client->fence>=0 && !o->overlay.prop[IN] && !readable(client->fence,1000)) return -1;
    if (fence>=0 && (s->basic || !p->prop[IN]) && !readable(fence,1000)) return -1;
    uint32_t blob=0;
    if (!s->basic && p->prop[DAMAGE] && count && s->started && !s->front && !s->lost_damage)
        drmModeCreatePropertyBlob(fd,damage,count*sizeof(struct drm_mode_rect),&blob);
    struct batch b={0};
    unsigned flags=DRM_MODE_PAGE_FLIP_EVENT;
    if (!s->started) {
        layout(&b,o,s->mode,o->crtc);
        flags|=DRM_MODE_ATOMIC_ALLOW_MODESET;
    } else flags|=DRM_MODE_ATOMIC_NONBLOCK;
    if (!s->basic) add(&b,o->crtc,o->vrr,s->vrr);
    unsigned out_index=b.used;
    if (!s->basic) add(&b,o->crtc,o->out,0);
    place(&b,p,o->crtc,fb,0,0,o->timing.hdisplay,o->timing.vdisplay);
    if (!s->basic && fence>=0) add(&b,p->id,p->prop[IN],fence);
    if (!s->basic) add(&b,p->id,p->prop[DAMAGE],blob);
    // A frame carries the cursor when it sets the mode, has a new picture to take along, or while the caller drags.
    // Otherwise its moves are its own thread's.
    struct placed pointer={.slot=-1};
    bool with=false,rides=false;
    uint64_t since=0;
    if (o->cursor.id) {
        pthread_mutex_lock(&s->in);
        with=!s->started || (s->live && (riding(s) || placement(s).fb!=s->shown.fb));
        pthread_mutex_unlock(&s->in);
    }
    if (with) {
        claim(s); // no commit of the cursor's beside it
        pthread_mutex_lock(&s->in);
        pointer=placement(s);
        rides=riding(s);
        // Where the caller had it when it drew this frame: the input thread may have it further on already. Where its own thread
        // has shown it further on, as before the drag, it stays: never back.
        if (rides && pointer.fb) {
            bool ahead=s->started && s->shown.fb && s->shown.heard>s->taken;
            pointer.x=(ahead?s->shown.x+s->shown.hot_x:s->carry_x)-pointer.hot_x;
            pointer.y=(ahead?s->shown.y+s->shown.hot_y:s->carry_y)-pointer.hot_y;
            pointer.heard=ahead?s->shown.heard:s->taken;
            pointer.moved=ahead?s->shown.moved:s->taken_at;
        }
        s->committing=pointer.slot;
        since=taken_up(s,pointer.moved);
        pthread_mutex_unlock(&s->in);
        cursor_props(o,&b,&pointer);
    }
    if (overlay) {
        place(&b,&o->overlay,o->crtc,imported,client->x,client->y,client->width,client->height);
        if (client->fence>=0) add(&b,o->overlay.id,o->overlay.prop[IN],client->fence);
    } else if (s->overlay || (!s->started && o->overlay.old[FB])) place(&b,&o->overlay,0,0,0,0,0,0);
    int rc=0;
    if (client) rc=send_batch(fd,&b,DRM_MODE_ATOMIC_TEST_ONLY|(flags&DRM_MODE_ATOMIC_ALLOW_MODESET),0);
    if (!s->basic && o->out) b.values[out_index]=(uintptr_t)out;
    if (!rc) rc=send_batch(fd,&b,flags,++s->tag);
    // Drivers on the kernel's own helpers (not NVIDIA's) refuse a flip while a new picture of the cursor's, committed alone, waits for its
    // refresh. Its thread has `kms` until that is over.
    if (rc && errno==EBUSY && s->started && o->cursor.id) {
        if (!with) claim(s);
        for (int i=0;rc && errno==EBUSY && i<20;i++) { if (i) usleep(1000); rc=send_batch(fd,&b,flags,s->tag); }
        int error=errno;
        if (!with) pthread_mutex_unlock(&s->kms);
        errno=error;
    }
    // NVIDIA may accept the primary TEST_ONLY yet reject optional sync properties at modeset.
    // Retry once with the preflight layout. Wait on the renderer first and retain flip events.
    if (rc && !client && !s->started && !s->basic && (errno==EINVAL || errno==EOPNOTSUPP)) {
        if (*out>=0) { close(*out); *out=-1; }
        s->basic=true; s->vrr=false;
        if (with) pthread_mutex_unlock(&s->kms);
        return commit(s,fb,fence,NULL,0,out,NULL,send_batch);
    }
    // Not with the pointer: the frame goes without, and the pointer alone until the drag is over.
    if (rc && rides && s->started && (errno==EINVAL || errno==ERANGE || errno==ENOSPC)) {
        if (blob) drmModeDestroyPropertyBlob(fd,blob);
        pthread_mutex_lock(&s->in);
        s->refused=true; s->committing=-1; unwait(s);
        pthread_mutex_unlock(&s->in);
        pthread_mutex_unlock(&s->kms);
        rc=commit(s,fb,fence,damage,count,out,client,send_batch);
        if (rc) { // the pointer was not why
            int error=errno;
            pthread_mutex_lock(&s->in); s->refused=false; pthread_mutex_unlock(&s->in);
            errno=error;
        }
        return rc;
    }
    if (!rc) { s->sent=pxui_drm_now(); s->flip_deadline=s->sent+2000000000ULL; }
    if (blob) drmModeDestroyPropertyBlob(fd,blob);
    if (!rc) {
        s->front=imported; s->overlay=overlay; s->started=s->pending=true; flying(s,s->sent);
        if (s->retry_ms) fprintf(stderr,"screen is back\n");
        s->shown_once=true; s->lost_damage=false; s->retry_ms=0;
    }
    if (!rc && s->painting) painted_flying(s);
    if (with) {
        pthread_mutex_lock(&s->in);
        if (!rc) {
            cursor_shown(s,&pointer); s->parked=0; s->lapsed=false;
            aged(s,s->sent,pointer.moved,since);
            // Motion since the caller drew this frame waits for the next one, which may not come.
            bool behind=rides && pointer.fb && (pointer.x!=s->x-pointer.hot_x || pointer.y!=s->y-pointer.hot_y);
            s->waited=behind?pxui_drm_now():0;
            if (behind && s->threads) pthread_cond_signal(&s->moved);
            if (rides) s->stats.carried++;
        }
        s->committing=-1;
        pthread_mutex_unlock(&s->in);
        pthread_mutex_unlock(&s->kms);
#ifdef PXUI_DRM_TEST_DEVICE
        if (!rc && !s->seat && s->card.fd<0) simulated_show(s,&pointer);
#endif
    }
    if (!rc && !s->live && !s->blanked) {
        pthread_mutex_lock(&s->in);
        s->live=true;
        ask(s);
        pthread_mutex_unlock(&s->in);
    }
    return rc;
}
static bool start_threads(struct host *s);
static void init_locks(struct host *s) {
    s->lead=25; // a quarter: what a frame with the pointer alone takes, and much to spare
    pthread_mutex_init(&s->in,NULL); pthread_mutex_init(&s->kms,NULL); pthread_mutex_init(&s->seats,NULL);
    pthread_condattr_t clock;
    pthread_condattr_init(&clock);
    pthread_condattr_setclock(&clock,CLOCK_MONOTONIC);
    pthread_cond_init(&s->moved,&clock);
    pthread_condattr_destroy(&clock);
}
// The next try at a screen: soon, then ever less often. The first failure is told.
enum { RETRY_FIRST_MS=250, RETRY_MOST_MS=4000 };
static void retry_later(struct host *s) {
    if (!s->retry_ms) fprintf(stderr,"screen setup failed; trying again\n");
    s->retry_ms=!s->retry_ms?RETRY_FIRST_MS:s->retry_ms<RETRY_MOST_MS/2?s->retry_ms*2:RETRY_MOST_MS;
    s->retry_at=pxui_drm_now()+s->retry_ms*1000000ull;
}
static bool retry_due(const struct host *s) { return s->retry_at && s->enabled && !s->suspended && pxui_drm_now()>=s->retry_at; }
// A sleep of `ns`, or less when a screen is to be tried again.
static int64_t until_retry(const struct host *s,int64_t ns) {
    if (!s->retry_at || !s->enabled || s->suspended) return ns;
    uint64_t now=pxui_drm_now();
    int64_t left=s->retry_at>now?(int64_t)(s->retry_at-now):0;
    return ns<0 || ns>left?left:ns;
}
// The framebuffers that may hold a picture of the desktop's.
enum { PICTURE_FBS=8 };
static unsigned picture_fbs(const struct host *s,uint32_t *fbs) {
    unsigned n=0;
    for (unsigned i=0;i<2;i++) if (s->frames[i].fb) fbs[n++]=s->frames[i].fb;
    for (unsigned i=0;i<2;i++) if (s->early[i].buffer.fb) fbs[n++]=s->early[i].buffer.fb;
    for (unsigned i=0;i<COUNT(s->imports);i++) if (s->imports[i].buffer.fb) fbs[n++]=s->imports[i].buffer.fb;
    return n;
}
// Whether a screen that is on shows one of these, asked of the card. One that cannot be asked counts as showing one.
static bool scanned(struct host *s,const uint32_t *fbs,unsigned n) {
#ifdef PXUI_DRM_TEST_DEVICE
    if (!s->seat) {
        if (s->takedowns_to_refuse[5]) { s->takedowns_to_refuse[5]--; return true; }
        return s->sim_on && s->sim_fb && s->sim_fb!=CONSOLE;
    }
#endif
    int fd=s->card.fd;
    drmModePlaneResPtr planes=drmModeGetPlaneResources(fd);
    if (!planes) return true;
    bool found=false;
    for (uint32_t i=0;!found && i<planes->count_planes;i++) {
        uint64_t fb=0,crtc=0,on=0;
        if (!property(fd,planes->planes[i],DRM_MODE_OBJECT_PLANE,"FB_ID",&fb) ||
            !property(fd,planes->planes[i],DRM_MODE_OBJECT_PLANE,"CRTC_ID",&crtc)) { found=true; break; }
        bool ours=false;
        for (unsigned j=0;j<n;j++) ours|=fbs[j]==fb;
        if (ours && crtc) found=!property(fd,crtc,DRM_MODE_OBJECT_CRTC,"ACTIVE",&on) || on;
    }
    drmModeFreePlaneResources(planes);
    return found;
}
#ifdef PXUI_DRM_TEST_DEVICE
// No seat or card. Export real render-node buffers and acknowledge each commit on the next pump, or
// at the next refresh when PXUI_DRM_TEST_HZ gives a rate.
// PXUI_DRM_TEST_INPUT names a FIFO of input lines: "k CODE DOWN", "b BUTTON DOWN", "m X Y" in pixels,
// "w X Y" for a wheel in 120ths of a notch, "s X Y" for two fingers in pixels ("s 0 0" lifts them),
// "d KIND 0" for the keyboard the next keys are from (0 a PC's, 1 Apple's, 2 a remapper's), and
// "r 1 0" to refuse client buffers and "r 2 0" to refuse painted pictures until "r 0 0", and "v 1 0" to
// leave for another virtual terminal until "v 0 0", and "u 0 0" to pull out a keyboard, and "g N 0" for a GPU
// that needs N microseconds more for each picture from now on.
// "h N 0" plugs the screen in again, its next N setups refused, or with N -1 pulls it out; "f E N" refuses the next N flips
// of our own frames, for lack of memory with E 1 and as not valid with E 0. "p E N" refuses to turn the screen off, the same way.
// "t STEP N" refuses N tries to make the screen black (STEP 2), to remove the framebuffers (3), to put back what was there (4) or to say what it shows (5).
// PXUI_DRM_TEST_LATCH_US: a picture has to be done that long before the refresh that shows it.
// PXUI_DRM_TEST_LOG prints every accepted flip: what it shows and when it was asked for; then "landed", the refresh that showed it and
// when the GPU had it done (0 for a client's own).
// A cursor plane `side` pixels each way on plain memory.
static bool simulated_cursor(struct host *s,int side) {
    side=side>SIDE?SIDE:side<64?64:side;
    s->output.cursor.id=9;
    for (int i=0;i<=H;i++) s->output.cursor.prop[i]=i+1;
    s->image=calloc(SIDE*SIDE,4); s->themed=calloc(SIDE*SIDE,4);
    s->cursor_side=side>=128?128:64;
    bool ok=s->image && s->themed;
    for (unsigned i=0;ok && i<SHAPES;i++) ok=memory_picture(&s->cursors[i],s->cursor_side,10+i);
    for (unsigned i=0;ok && i<COUNT(s->pictures);i++) ok=memory_picture(&s->pictures[i],side,20+i);
    if (!ok) return false;
    s->side=s->last_side=side;
    s->scanned[0]=s->scanned[1]=-1;
    pxui_drm_scale(s,120);
    return true;
}
void pxui_drm_close(struct host *s);
struct host *pxui_drm_test_device(void) {
    struct host *s=calloc(1,sizeof(*s));
    if (s) {
        init_locks(s);
        s->card.fd=-1;
        s->enabled=true;
        s->generation=1;
        const char *hz=getenv("PXUI_DRM_TEST_HZ");
        if (hz && atoi(hz)>0) s->pace=1000000000/atoi(hz);
        const char *lead=getenv("PXUI_DRM_TEST_POINTER_LEAD");
        if (lead && atoi(lead)>=0 && atoi(lead)<=100) s->lead=atoi(lead);
        s->ctx=xkb_context_new(0);
        if (s->ctx) s->map=xkb_keymap_new_from_names(s->ctx,NULL,0);
        const char *latch=getenv("PXUI_DRM_TEST_LATCH_US");
        if (latch) s->latch=(uint64_t)atoi(latch)*1000;
        const char *script=getenv("PXUI_DRM_TEST_INPUT");
        s->script=script?open(script,O_RDWR|O_NONBLOCK|O_CLOEXEC):-1; // a writer of our own: no end of file between two others
        s->log=getenv("PXUI_DRM_TEST_LOG")!=NULL;
        s->log_damage=getenv("PXUI_DRM_TEST_DAMAGE")!=NULL;
        s->frames[0].fb=1; s->frames[1].fb=2;
        s->sim_fb=CONSOLE; s->sim_on=true;
        s->output=(struct output){.conn=1,.route=2,.crtc=3,.mode=4,.active=5,.primary.id=7,
            .timing={.hdisplay=3840,.vdisplay=2160}};
        for (int i=0;i<=H;i++) s->output.primary.prop[i]=i+1;
        s->committing=-1;
        s->width=3840; s->height=2160;
        if ((getenv("PXUI_DRM_TEST_CURSOR") && !simulated_cursor(s,atoi(getenv("PXUI_DRM_TEST_CURSOR")))) || !start_threads(s)) {
            pxui_drm_close(s);
            return NULL;
        }
    }
    return s;
}
// The flip on its way completes at the first refresh that a picture ready at `at` can still make.
static void simulated_due(struct host *s,uint64_t at) {
    s->vblank=((at+s->latch)/s->pace+1)*s->pace;
    pthread_mutex_lock(&s->in);
    s->flip_due=s->vblank;
    s->due=s->flying?s->vblank:s->due;
    pthread_mutex_unlock(&s->in);
}
static void simulated_wait(struct host *s) { simulated_due(s,pxui_drm_now()); }
// Whether the picture on its way is on the screen. As a real one, the screen waits for the GPU, and shows it a refresh or more later
// where that was not done in time.
static bool simulated_shown(struct host *s,uint64_t now) {
    if (!s->pending || now<s->vblank) return false;
    if (!s->pace || (!s->drawn && !s->slower)) return true;
    uint64_t done=s->drawn?fence_time(s->drawn-1):s->sent;
    if (!done) { simulated_due(s,now); return false; }
    done+=s->slower;
    if (done+s->latch>s->vblank) simulated_due(s,done);
    if (now<s->vblank) return false;
    forget_fence(s);
    if (!s->front) s->done=done;
    return true;
}
static int simulated_flip(int fd,struct batch *b,unsigned flags,uint64_t tag) {
    return fd==-1 && tag && b->used>=10 && (flags&DRM_MODE_PAGE_FLIP_EVENT) ? 0 : -1;
}
// The screen goes, as drop_output takes it, and nothing of it stays.
static void simulated_drop(struct host *s) {
    pthread_mutex_lock(&s->in);
    s->live=s->flying=false;
    pthread_mutex_unlock(&s->in);
    s->started=s->pending=s->blanked=false;
    drop_early(s);
    s->front=0; s->overlay=false; s->dark=true;
}
static void simulated_connect(struct host *s) {
    s->retry_at=0;
    s->dark=s->setups_to_refuse!=0;
    if (s->setups_to_refuse>0) { s->setups_to_refuse--; retry_later(s); }
    else if (s->setups_to_refuse<0) s->retry_ms=0; // nothing is plugged in: the news of it brings it back
    else s->generation++;
}
// "h N 0", "f E N", "p E N" and "t STEP N" of the input script.
void pxui_drm_test_plug(struct host *s,int refusals) {
    s->setups_to_refuse=refusals; s->retry_ms=0;
    simulated_drop(s); simulated_connect(s);
}
void pxui_drm_test_refuse_flips(struct host *s,int no_memory,int count) { s->flip_error=no_memory?ENOMEM:EINVAL; s->flips_to_refuse=count; }
void pxui_drm_test_refuse_power(struct host *s,int no_memory,int count) { s->off_error=no_memory?ENOMEM:EINVAL; s->offs_to_refuse=count; }
void pxui_drm_test_refuse_takedown(struct host *s,int step,int count) { if (step>=2 && step<=5) s->takedowns_to_refuse[step]=count; }
// 0 off, 1 on with no plane, 2 what was there before us, else 2 and the number of the flip on it.
unsigned pxui_drm_test_screen(const struct host *s) { return !s->sim_on?0:!s->sim_fb?1:s->sim_fb==CONSOLE?2:2+s->sim_flips; }
static void simulated_says(const struct host *s,const char *when) {
    if (!s->log) return;
    unsigned at=pxui_drm_test_screen(s);
    if (at>2) fprintf(stderr,"%s: picture %u\n",when,at-2);
    else fprintf(stderr,"%s: %s\n",when,at==0?"off":at==1?"black":"console");
}
// The sleep, as drop_output lets go of a screen: what was there is put back and our framebuffers go.
static void simulated_sleep(struct host *s) {
    if (s->started) {
        if (s->takedowns_to_refuse[4]) s->takedowns_to_refuse[4]--;
        else { s->sim_fb=CONSOLE; s->sim_on=true; }
    }
    if (s->sim_fb && s->sim_fb!=CONSOLE) {
        if (s->takedowns_to_refuse[3]) s->takedowns_to_refuse[3]--;
        else s->sim_fb=0;
    }
    s->left=scanned(s,NULL,0);
    simulated_says(s,"sleep");
}
uint32_t pxui_drm_test_retry_wait(struct host *s) { return s->retry_at?s->retry_ms:0; }
#endif
// A pause can arrive while rendering or race the ioctl. Leave the transition visible to
// the next pump, even if an enable followed the disable in the very same dispatch.
static void deactivate(struct host *s);
// libseat's events, and then what a pause asks: off the card and the input devices before it is acknowledged.
static int seat_dispatch(struct host *s,int ms) {
    pthread_mutex_lock(&s->seats);
    int rc=libseat_dispatch(s->seat,ms);
    bool off=s->disabling,on=s->enabled;
    s->disabling=false;
    pthread_mutex_unlock(&s->seats);
    if (off) {
        s->enabled=false; // an enable right behind it is for what is opened next, not for the card still here
        deactivate(s);
        pthread_mutex_lock(&s->seats);
        if (libseat_disable_seat(s->seat)) s->failed=true;
        if (on) s->enabled=true;
        pthread_mutex_unlock(&s->seats);
    }
    return rc;
}
static int check_seat(struct host *s) {
    if (seat_dispatch(s,0)<0 || s->failed) return -1;
    if (s->enabled && s->card.fd>=0) return 0;
    s->repump=true;
    return 1;
}
// Only toggle ACTIVE. Retain the mode, planes, input and the front buffer across idle.
int pxui_drm_internal(struct host *s) { return s->output.internal; }
int pxui_drm_power(struct host *s,int on) {
    if (!s->started || s->pending || s->suspended) return 1;
    struct batch b={0};
    add(&b,s->output.crtc,s->output.active,on);
#ifdef PXUI_DRM_TEST_DEVICE
    if (!s->seat) {
        if (b.used!=1 || b.objects[0]!=3 || b.keys[0]!=5 || b.values[0]!=(unsigned)on) return -1;
        if (!on && s->offs_to_refuse) {
            s->offs_to_refuse--;
            if (s->log) fprintf(stderr,"power off refused %llu\n",(unsigned long long)pxui_drm_now());
            return s->off_error==ENOMEM?1:-1; // as a commit that failed
        }
    } else
#endif
    {
        int status=check_seat(s);
        if (status) return status;
    }
    claim(s); // no commit of the cursor's beside it
    if (s->seat && submit(s->card.fd,&b,DRM_MODE_ATOMIC_ALLOW_MODESET,0)) {
        int error=errno;
        pthread_mutex_unlock(&s->kms);
        return check_seat(s)>0 || error==ENOMEM ? 1 : -1;
    }
    s->blanked=!on;
#ifdef PXUI_DRM_TEST_DEVICE
    if (!s->seat) s->sim_on=on;
    if (s->log) fprintf(stderr,"power %s %llu\n",on?"on with the picture before":"off",(unsigned long long)pxui_drm_now());
#endif
    pthread_mutex_lock(&s->in);
    s->live=s->started && on;
    if (on) ask(s);
    pthread_mutex_unlock(&s->in);
    pthread_mutex_unlock(&s->kms);
    return 0;
}
// On again with the next frame, which sets the mode as the first one did: what the screen had when it went off is not shown.
int pxui_drm_wake_drawn(struct host *s) {
    if (!s->blanked || s->pending || s->suspended) return 1;
#ifdef PXUI_DRM_TEST_DEVICE
    if (s->seat)
#endif
    {
        int status=check_seat(s);
        if (status) return status;
    }
    s->started=s->blanked=false;
#ifdef PXUI_DRM_TEST_DEVICE
    if (s->log) fprintf(stderr,"power on with the next %llu\n",(unsigned long long)pxui_drm_now());
#endif
    return 0;
}
static void events(struct host *s);
#ifdef PXUI_DRM_TEST_DEVICE
static void simulated_log(const struct host *s,const char *what) {
    if (s->log) fprintf(stderr,"%s %llu\n",what,(unsigned long long)pxui_drm_now());
}
static bool simulated_take_down(struct host *s,int step) {
    static const char *const done[]={"","power off","screen black","framebuffers removed"};
    static const char *const refused[]={"","power off refused","screen not black","framebuffers not removed"};
    int *left=step==1?&s->offs_to_refuse:&s->takedowns_to_refuse[step];
    if (*left) { (*left)--; simulated_log(s,refused[step]); return false; }
    if (step==1) s->sim_on=false; else s->sim_fb=0;
    simulated_log(s,done[step]);
    return true;
}
#endif
// One try at a step of the takedown. Whether it is off the screen counts is asked of the card afterwards; true: the card took
// the call, and the screen may no longer be as it was.
static bool take_down(struct host *s,int step,const uint32_t *fbs,unsigned n) {
#ifdef PXUI_DRM_TEST_DEVICE
    if (!s->seat) return simulated_take_down(s,step);
#endif
    static const char *const what[]={"","turn the screen off","make the screen black","remove the framebuffers"};
    const struct output *o=&s->output;
    struct batch b={0};
    int error=0;
    if (step==1) add(&b,o->crtc,o->active,0);
    if (step==2) {
        place(&b,&o->cursor,0,0,0,0,0,0);
        place(&b,&o->overlay,0,0,0,0,0,0);
        // The black picture by itself, which some drivers want instead of no plane at all.
        if (s->black.buffer.fb) {
            struct batch with=b;
            place(&with,&o->primary,o->crtc,s->black.buffer.fb,0,0,BLACK,BLACK);
            if (!submit(s->card.fd,&with,DRM_MODE_ATOMIC_ALLOW_MODESET,0)) return true;
        }
        place(&b,&o->primary,0,0,0,0,0,0);
    }
    if (step<3) { if (submit(s->card.fd,&b,DRM_MODE_ATOMIC_ALLOW_MODESET,0)) error=errno; }
    // The kernel takes them off their planes itself, and says nothing when it cannot.
    else for (unsigned i=0;i<n;i++) { int rc=drmModeRmFB(s->card.fd,fbs[i]); if (rc && rc!=-ENOENT) error=-rc; }
    if (error && !(s->told&1u<<step)) {
        s->told|=1u<<step;
        fprintf(stderr,"PxUI: could not %s: %s\n",what[step],strerror(error));
    }
    return !error;
}
// For a sleep, when nothing drawn so far may be seen again: a driver that restores the screen on waking puts back what was
// on it, before anyone of ours runs. Turns the screen off, or else shows the small black picture or no plane, which needs no new
// memory for pictures, or else with `last` removes our framebuffers, asking the card after each. 1, 2, 3: the step after which no picture
// of ours is shown. 0: one still is, or the card cannot be asked.
int pxui_drm_blank(struct host *s,int last) {
    if (s->suspended || !s->enabled || (s->seat && s->card.fd<0)) return !s->left;
    uint32_t fbs[PICTURE_FBS];
    unsigned n=picture_fbs(s,fbs);
    claim(s); // no commit of the cursor's beside these
    if (s->seat && s->pending && readable(s->card.fd,100)) events(s);
    int done=0;
    bool changed=false;
    for (int step=1;!done && step<=(last?3:2);step++) {
        changed|=take_down(s,step,fbs,n);
        if (!scanned(s,fbs,n)) done=step;
    }
    // A screen that took a step may be off, also when it could not be asked: a next frame sets the mode again, as a flip on an
    // output that is off is refused, and there is nothing to put back.
    if (done || changed) {
        s->started=s->blanked=false;
        if (done) s->pending=false; // else its flip still lands
        pthread_mutex_lock(&s->in); s->live=false; if (done) s->flying=false; pthread_mutex_unlock(&s->in);
    }
    pthread_mutex_unlock(&s->kms);
    return done;
}
// Memory for a picture of the whole screen that needs no graphics driver, until the first frame of the GPU.
uint8_t *pxui_drm_early(struct host *s,uint32_t *pitch) {
    const drmModeModeInfo *m=&s->output.timing;
    struct picture *p=&s->early[!s->painted];
    if (!s->enabled || s->pending || s->replaced || s->front || (s->started && !s->early[s->painted].buffer.fb)) return NULL;
    if (!p->map) {
#ifdef PXUI_DRM_TEST_DEVICE
        if (!s->seat) {
            size_t size=(size_t)m->hdisplay*m->vdisplay*4;
            void *map=mmap(NULL,size,PROT_READ|PROT_WRITE,MAP_PRIVATE|MAP_ANONYMOUS,-1,0);
            if (map==MAP_FAILED) return NULL;
            *p=(struct picture){.buffer.fb=4+!s->painted,.map=map,.size=size,.pitch=m->hdisplay*4};
        } else
#endif
        if (s->card.fd<0 || !make_picture(s->card.fd,p,m->hdisplay,m->vdisplay,DRM_FORMAT_XRGB8888)) {
            drop_picture(s->card.fd,p);
            return NULL;
        }
    }
    *pitch=p->pitch;
    return p->map;
}
static int painted_frame(struct host *s,unsigned next,int *out,atomic_submit send) {
    bool basic=s->basic,vrr=s->vrr;
    int rc=commit(s,s->early[next].buffer.fb,-1,NULL,0,out,NULL,send);
    if (!rc) s->painted=next;
    else { s->basic=basic; s->vrr=vrr; } // it says nothing about the frames of the GPU
    return rc;
}
// As pxui_drm_present. A refusal leaves the screen to the first frame of the GPU.
int pxui_drm_present_early(struct host *s) {
    int out=-1;
    unsigned next=!s->painted;
    if (!s->enabled || s->pending || s->replaced || !s->early[next].buffer.fb) return -1;
    atomic_submit send=submit;
#ifdef PXUI_DRM_TEST_DEVICE
    if (!s->seat) {
        if (s->suspended) return 1;
        if (s->refuse==2) return -1;
        send=simulated_flip;
        if (s->pace) simulated_wait(s);
        if (s->log) fprintf(stderr,"flip early %llu\n",(unsigned long long)pxui_drm_now());
        s->sim_fb=s->early[next].buffer.fb; s->sim_on=true; s->sim_flips++;
    } else
#endif
    {
        int status=check_seat(s);
        if (status) return status;
    }
    int rc=painted_frame(s,next,&out,send);
    if (out>=0) close(out);
    return rc?-1:0;
}
static void disconnect(struct host *s);
// What a refused frame of our own means to the caller. 2: no memory for it, and the picture before stays. 1: the screen did
// not take its mode, and is set up again from the start. -1: a fault.
static int refused(struct host *s,int error) {
    if (error==ENOMEM) { s->lost_damage=true; return 2; }
    // At the very start there is no screen to go back to: the caller has to know.
    if (s->started || !s->shown_once) return -1;
#ifdef PXUI_DRM_TEST_DEVICE
    if (!s->seat) simulated_drop(s); else
#endif
    disconnect(s);
    retry_later(s);
    return 1;
}
static int next_frame(struct host *s,unsigned index,int fence,const void *damage,unsigned count,int *out,const struct client *client,atomic_submit send) {
    bool early=s->early[s->painted].buffer.fb && !s->replaced;
    // What the picture on the screen lacks is not in the damage.
    int rc=commit(s,s->frames[index].fb,fence,damage,early?0:count,out,client,send);
    if (rc && !client && early) {
        // A driver may not flip from the processor's linear picture to its own layout. Then as without one: the first frame sets the mode.
        s->started=false;
        rc=commit(s,s->frames[index].fb,fence,NULL,0,out,NULL,send);
        s->started=true;
    }
    if (!rc) s->replaced=s->early[0].buffer.fb || s->early[1].buffer.fb; // also one that was never shown
    return rc;
}
int pxui_drm_present(struct host *s,unsigned index,int fence,const void *damage,unsigned count,int *out,const struct client *client) {
    if (!s->enabled || s->pending || index>=2 || count>8) return -1;
    if (s->retry_at) return 1; // no screen until the next try
    if (!s->frames[index].fb) return -1;
#ifdef PXUI_DRM_TEST_DEVICE
    if (!s->seat && (s->suspended || s->dark)) return 1;
    if (!s->seat) {
        // A client buffer gets the size and format checks of a real card, but no import.
        if (client) {
            if (s->refuse==1 || client->overlay || !eligible(&s->output,client) || (client->fence>=0 && !s->pace && !readable(client->fence,1000))) return -1;
            s->front=3; s->started=s->pending=true; s->sent=pxui_drm_now(); flying(s,s->sent);
            if (s->painting) painted_flying(s);
            remember_fence(s,client->fence,false);
            s->done=0;
        } else if (s->flips_to_refuse) {
            s->flips_to_refuse--;
            return refused(s,s->flip_error);
        } else if (s->started && !s->sim_on) {
            return refused(s,EINVAL); // as the kernel refuses a flip on an output that is off
        } else if (next_frame(s,index,fence,damage,count,out,NULL,simulated_flip)) return -1;
        else remember_fence(s,fence,false);
        pthread_mutex_lock(&s->in);
        s->slower=client?0:s->slow;
        pthread_mutex_unlock(&s->in);
        if (s->pace) simulated_wait(s);
        if (s->log_damage) { // the rectangles of the frame the screen has to read anew, as x1,y1,x2,y2
            const struct drm_mode_rect *r=damage;
            fprintf(stderr,"damage");
            for (unsigned i=0;i<count;i++) fprintf(stderr," %d,%d,%d,%d",r[i].x1,r[i].y1,r[i].x2,r[i].y2);
            fprintf(stderr,"\n");
        }
        if (s->log) fprintf(stderr,"flip %s %llu\n",client?"client":"drawn",(unsigned long long)pxui_drm_now());
        s->sim_fb=client?3:s->frames[index].fb; s->sim_on=true; s->sim_flips++;
        return 0;
    }
#endif
    int status=check_seat(s);
    if (status) return status;
    if (!next_frame(s,index,fence,damage,count,out,client,submit)) { remember_fence(s,fence,client && !client->overlay); return 0; }
    int error=errno;
    if (check_seat(s)>0) return 1;
    if (client) return -1; // the caller composes it instead
    const char *what=s->started?"flip":"modeset";
    int rc=refused(s,error);
    if (rc<0) fprintf(stderr,"KMS %s failed: %s\n",what,strerror(error));
    return rc;
}
int pxui_drm_export(struct host *s,unsigned index,uint32_t *pitch,uint32_t *offset,uint64_t *modifier) {
#ifdef PXUI_DRM_TEST_DEVICE
    if (!s->seat && index<2) {
        int render=open("/dev/dri/renderD128",O_RDWR|O_CLOEXEC);
        if (render<0) return -1;
        uint32_t info[4]={0};
        int result=pxui_drm_probe(-1,render,info,modifier);
        close(render);
        *pitch=info[2]; *offset=info[3];
        return result;
    }
#endif
    if (index>=2 || !s->frames[index].bo) return -1;
    struct gbm_bo *bo=s->frames[index].bo;
    *pitch=gbm_bo_get_stride(bo); *offset=gbm_bo_get_offset(bo,0); *modifier=gbm_bo_get_modifier(bo);
    return gbm_bo_get_fd(bo);
}
static void events(struct host *s) {
    union { struct drm_event_vblank align; char bytes[4096]; } buf;
    ssize_t len=read(s->card.fd,buf.bytes,sizeof(buf.bytes));
    for (ssize_t i=0;i+sizeof(struct drm_event)<= (size_t)(len>0?len:0);) {
        struct drm_event_vblank v={0};
        memcpy(&v.base,buf.bytes+i,sizeof(v.base));
        if (v.base.length<sizeof(v.base) || v.base.length>len-i) break;
        if (v.base.type==DRM_EVENT_FLIP_COMPLETE && v.base.length>=sizeof(v)) {
            memcpy(&v,buf.bytes+i,sizeof(v));
            if (s->pending && v.user_data==s->tag) {
                landed(s,(uint64_t)v.tv_sec*1000000000+v.tv_usec*1000);
            }
        }
        i+=v.base.length;
    }
}
static void restore(struct host *s) {
    struct output *o=&s->output;
    int fd=s->card.fd;
    if (!s->started || !s->saved) return;
    if (s->pending && readable(fd,100)) events(s);
    uint32_t mode=0;
    if (s->saved->mode_valid && drmModeCreatePropertyBlob(fd,&s->saved->mode,sizeof(s->saved->mode),&mode)) return;
    struct batch b={0};
    layout(&b,o,mode,mode?o->crtc:0);
    add(&b,o->crtc,o->vrr,o->old_vrr);
    struct plane *planes[]={&o->primary,&o->cursor,&o->overlay};
    for (unsigned j=0;j<COUNT(planes);j++) {
        struct plane *p=planes[j];
        if (p->id) for (int i=0;i<=H;i++) add(&b,p->id,p->prop[i],p->old[i]);
    }
    if (submit(fd,&b,DRM_MODE_ATOMIC_ALLOW_MODESET,0) &&
        (!mode || drmModeSetCrtc(fd,o->crtc,s->saved->buffer_id,s->saved->x,s->saved->y,&o->conn,1,&s->saved->mode)))
        fprintf(stderr,"PxUI: could not put the screen back as it was: %s\n",strerror(errno));
    if (mode) drmModeDestroyPropertyBlob(fd,mode);
}
// With `kms` held.
static void drop_output(struct host *s) {
    int fd=s->card.fd;
    if (fd<0) return;
    pthread_mutex_lock(&s->in);
    s->live=s->late=s->refused=s->lapsed=s->flying=false; s->grid=s->age_due=0; s->waited=0; s->shown=(struct placed){0};
    s->width=s->height=0;
    pthread_mutex_unlock(&s->in);
    uint32_t fbs[PICTURE_FBS];
    unsigned shown=picture_fbs(s,fbs);
    if (s->enabled) restore(s);
    s->pending=s->started=s->blanked=false;
    if (s->saved) drmModeFreeCrtc(s->saved);
    s->saved=NULL;
    for (unsigned i=0;i<2;i++) release(fd,&s->frames[i]);
    if (s->painting) unpaint(s);
    for (unsigned i=0;i<SHAPES;i++) drop_picture(fd,&s->cursors[i]);
    for (unsigned i=0;i<COUNT(s->pictures);i++) drop_picture(fd,&s->pictures[i]);
    drop_early(s);
    drop_picture(fd,&s->black);
    s->side=0;
    for (unsigned i=0;i<COUNT(s->imports);i++) release(fd,&s->imports[i].buffer);
    s->front=0; s->overlay=false;
    s->left=scanned(s,fbs,shown);
    if (s->left) fprintf(stderr,"PxUI: a picture of ours is still on the screen\n");
    if (s->gbm) gbm_device_destroy(s->gbm);
    if (s->mode) drmModeDestroyPropertyBlob(fd,s->mode);
    s->mode=0; s->basic=false; s->vrr=false; s->gbm=NULL; s->output=(struct output){0};
    pthread_mutex_lock(&s->seats);
    libseat_close_device(s->seat,s->card.id);
    pthread_mutex_unlock(&s->seats);
    close(fd); s->card.fd=-1;
}
static void disconnect(struct host *s) {
    claim(s);
    drop_output(s);
    pthread_mutex_unlock(&s->kms);
}
static bool at_home(const struct host *s) { return s->card.fd>=0 && !s->abroad && s->output.conn==s->home; }
// The other connected screens, a bit each. `same`, for which every screen is asked: ours still is, with the mode we chose.
static uint64_t screens(int fd,const struct output *o,bool *same) {
    uint64_t others=0;
    drmModeResPtr r=drmModeGetResources(fd);
    for (int i=0;r && i<r->count_connectors;i++) {
        drmModeConnectorPtr c=same?drmModeGetConnector(fd,r->connectors[i]):drmModeGetConnectorCurrent(fd,r->connectors[i]);
        if (!c) continue;
        if (c->connection==DRM_MODE_CONNECTED) {
            int mode=preferred(c->modes,c->count_modes);
            if (c->connector_id!=o->conn) others|=1ull<<(i&63);
            else if (same) {
                uint64_t lost=0; // the link broke, and only setting the mode again brings the picture back
                property(fd,o->conn,DRM_MODE_OBJECT_CONNECTOR,"link-status",&lost);
                *same=!lost && mode>=0 && !memcmp(&c->modes[mode],&o->timing,sizeof(o->timing));
            }
        }
        drmModeFreeConnector(c);
    }
    if (r) drmModeFreeResources(r);
    return others;
}
// A second screen came or went and ours is as it was: nothing on it has to change. Any other news may be about ours, also
// when it is back already, and the one we began on is wanted back when it returns.
static bool elsewhere(struct host *s) {
    if (!at_home(s)) return false;
    bool same=false;
    uint64_t before=s->others;
    s->others=screens(s->card.fd,&s->output,&same);
    return same && s->others!=before;
}
static bool setup(struct host *s) {
    int fd=s->card.fd;
    struct output *o=&s->output;
    if (!discover(fd,o,true,s->abroad?0:s->home)) return false;
    s->others=screens(fd,o,NULL);
    s->saved=drmModeGetCrtc(fd,o->crtc);
    s->gbm=gbm_create_device(fd);
    if (!s->saved || !s->gbm || drmModeCreatePropertyBlob(fd,&o->timing,sizeof(o->timing),&s->mode)) return false;
    for (unsigned i=0;i<2;i++) if (!make_frame(s,&s->frames[i])) return false;
    // Black around it, the rest of the screen is black too. Without it a sleep has the other ways left.
    if (make_picture(fd,&s->black,BLACK,BLACK,DRM_FORMAT_XRGB8888)) memset(s->black.map,0,s->black.size);
    else drop_picture(fd,&s->black);
    if (o->cursor.id) {
        uint64_t cw=64,ch=64;
        drmGetCap(fd,DRM_CAP_CURSOR_WIDTH,&cw); drmGetCap(fd,DRM_CAP_CURSOR_HEIGHT,&ch);
        int side=cw<ch?cw:ch;
        side=side>SIDE?SIDE:side<64?64:side;
        s->cursor_side=side>=128?128:64;
        for (unsigned i=0;i<SHAPES;i++) if (!make_picture(fd,&s->cursors[i],s->cursor_side,s->cursor_side,DRM_FORMAT_ARGB8888)) {
            o->cursor.id=0; break;
        }
        pxui_drm_scale(s,120);
        bool ok=(s->image || (s->image=calloc(SIDE*SIDE,4))) && (s->themed || (s->themed=calloc(SIDE*SIDE,4)));
        for (unsigned i=0;ok && i<COUNT(s->pictures);i++) ok=make_picture(fd,&s->pictures[i],side,side,DRM_FORMAT_ARGB8888);
        s->scanned[0]=s->scanned[1]=s->committing=-1;
        // Another card may want another size: the client's next picture fills it.
        if (ok && side!=s->last_side) memset(s->image,0,SIDE*SIDE*4);
        if (ok) {
            pthread_mutex_lock(&s->in);
            s->side=s->last_side=side;
            upload_picture(s);
            pthread_mutex_unlock(&s->in);
        }
    }
    struct batch b={0};
    layout(&b,o,s->mode,o->crtc);
    place(&b,&o->primary,o->crtc,s->frames[0].fb,0,0,o->timing.hdisplay,o->timing.vdisplay);
    unsigned flags=DRM_MODE_ATOMIC_ALLOW_MODESET|DRM_MODE_ATOMIC_TEST_ONLY;
    if (submit(fd,&b,flags,0)) return false;
    pthread_mutex_lock(&s->in);
    cursor(s,&b);
    pthread_mutex_unlock(&s->in);
    if (o->cursor.id && submit(fd,&b,flags,0)) o->cursor.id=0;
    if (!o->cursor.id && s->paint_wanted && !s->painting) {
        for (unsigned i=0;i<SHAPES;i++) drop_picture(fd,&s->cursors[i]); // made for a plane that the card then refused
        for (unsigned i=0;i<COUNT(s->pictures);i++) drop_picture(fd,&s->pictures[i]);
        paint_pictures(s);
    }
    s->generation++;
    return true;
}
// Whether a screen is plugged into this card. `unsure` answers for one that cannot be asked.
static bool plugged(int fd,bool unsure) {
    drmModeResPtr r=drmModeGetResources(fd);
    if (!r) return unsure || errno==ENOMEM;
    bool any=false;
    for (int i=0;!any && i<r->count_connectors;i++) {
        drmModeConnectorPtr c=drmModeGetConnectorCurrent(fd,r->connectors[i]);
        if (!c) { any=errno==ENOMEM; continue; }
        any=c->connection==DRM_MODE_CONNECTED;
        drmModeFreeConnector(c);
    }
    drmModeFreeResources(r);
    return any;
}
// A screen that is there and could not be set up is tried again; with none there, the monitor tells when one comes.
static bool connect_output(struct host *s) {
    s->retry_at=0;
    DIR *dir=opendir("/dev/dri");
    if (!dir) { if (errno!=ENOENT) retry_later(s); return false; }
    claim(s);
    bool there=false;
    struct dirent *entry;
    // The card we know comes first.
    for (bool known=s->where[0];;) {
        if (!(entry=readdir(dir))) {
            if (!known) break;
            known=false; rewinddir(dir);
            continue;
        }
        if (strncmp(entry->d_name,"card",4) || (s->where[0] && !strcmp(entry->d_name,s->where)!=known)) continue;
        char path[300];
        snprintf(path,sizeof(path),"/dev/dri/%s",entry->d_name);
        pthread_mutex_lock(&s->seats);
        int fd=-1,id=libseat_open_device(s->seat,path,&fd);
        pthread_mutex_unlock(&s->seats);
        if (id<0) { there|=known; continue; }
        s->card=(struct device){id,fd};
        s->abroad=s->where[0] && !known;
        if (setup(s)) {
            if (!s->where[0]) { snprintf(s->where,sizeof(s->where),"%s",entry->d_name); s->home=s->output.conn; }
            break;
        }
        there|=plugged(fd,known);
        drop_output(s);
    }
    closedir(dir);
    if (s->card.fd>=0) {
        pthread_mutex_lock(&s->in);
        s->width=s->output.timing.hdisplay; s->height=s->output.timing.vdisplay;
        pthread_mutex_unlock(&s->in);
    }
    pthread_mutex_unlock(&s->kms);
    if (s->card.fd<0) { if (there) retry_later(s); else s->retry_ms=0; }
    return s->card.fd>=0;
}
static int input_open(const char *path,int flags,void *data) {
    struct host *s=data;
    for (unsigned i=0;i<COUNT(s->devices);i++) if (s->devices[i].fd<0) {
        pthread_mutex_lock(&s->seats);
        int fd=-1,id=libseat_open_device(s->seat,path,&fd);
        pthread_mutex_unlock(&s->seats);
        if (s->threads) tell(s->ready);
        if (id<0) return -errno;
        s->devices[i]=(struct device){id,fd};
        fcntl(fd,F_SETFL,flags&O_NONBLOCK);
        fcntl(fd,F_SETFD,FD_CLOEXEC);
        return fd;
    }
    return -EMFILE;
}
static void input_close(int fd,void *data) {
    struct host *s=data;
    for (unsigned i=0;i<COUNT(s->devices);i++) if (s->devices[i].fd==fd) {
        pthread_mutex_lock(&s->seats);
        libseat_close_device(s->seat,s->devices[i].id);
        pthread_mutex_unlock(&s->seats);
        s->devices[i].fd=-1;
        close(fd); return;
    }
}
static const struct libinput_interface interface={input_open,input_close};
static void enable(struct libseat *seat,void *data) { (void)seat; ((struct host *)data)->enabled=true; }
static void forget_device(struct host *s,struct libinput_device **slot) {
    if (*slot && s->seat) libinput_device_unref(*slot); // the simulated ones are only numbers
    *slot=NULL;
}
// With `in` held, as the two below.
static void light(struct host *s,unsigned i) {
#ifdef PXUI_DRM_TEST_DEVICE
    if (!s->seat) { s->lit_times++; if (i<COUNT(s->lit)) s->lit[i]=s->leds; return; }
#endif
    libinput_device_led_update(s->keyboards[i],s->leds);
}
// The lights of one that comes may still be the console's, or another session's.
static void keyboard_added(struct host *s,struct libinput_device *dev) {
    for (unsigned i=0;i<COUNT(s->keyboards);i++) if (!s->keyboards[i]) {
        s->keyboards[i]=s->seat?libinput_device_ref(dev):dev;
        light(s,i);
        return;
    }
}
static void device_removed(struct host *s,struct libinput_device *dev) {
    for (unsigned i=0;i<COUNT(s->pointers);i++) {
        if (s->pointers[i]==dev) forget_device(s,&s->pointers[i]);
        if (s->keyboards[i]==dev) { forget_device(s,&s->keyboards[i]); s->unplugged++; }
    }
}
// The kernel leaves the lights to who reads the keys.
static void lights(struct host *s) {
    if (!s->keys) return;
    enum libinput_led leds=0;
    if (xkb_state_led_name_is_active(s->keys,XKB_LED_NAME_NUM)>0) leds|=LIBINPUT_LED_NUM_LOCK;
    if (xkb_state_led_name_is_active(s->keys,XKB_LED_NAME_CAPS)>0) leds|=LIBINPUT_LED_CAPS_LOCK;
    if (xkb_state_led_name_is_active(s->keys,XKB_LED_NAME_SCROLL)>0) leds|=LIBINPUT_LED_SCROLL_LOCK;
    if (leds==s->leds) return; // only the caller's thread changes them
    pthread_mutex_lock(&s->in);
    s->leds=leds;
    for (unsigned i=0;i<COUNT(s->keyboards);i++) if (s->keyboards[i]) light(s,i);
    pthread_mutex_unlock(&s->in);
#ifdef PXUI_DRM_TEST_DEVICE
    if (s->log) fprintf(stderr,"lights %u\n",(unsigned)leds);
#endif
}
// Keys held before are gone, and what they locked. The layout stays.
static void fresh_keys(struct host *s) {
    uint32_t group=0;
    if (s->keys) {
        group=xkb_state_serialize_layout(s->keys,XKB_STATE_LAYOUT_LOCKED);
        xkb_state_unref(s->keys);
    }
    s->keys=xkb_state_new(s->map);
    if (s->keys) xkb_state_update_mask(s->keys,0,0,0,0,0,group);
    lights(s);
}
static void deactivate(struct host *s) {
    pthread_mutex_lock(&s->in);
    struct libinput *input=s->input;
    s->input=NULL;
    s->held=0;
    s->live=false;
    if (s->seat) drop_input(s); // what is not taken yet went to the screen we are leaving
    s->retry_at=0; s->retry_ms=0;
    if (s->compose) xkb_compose_state_reset(s->compose);
    s->compose_shown=false;
    for (unsigned i=0;i<COUNT(s->pointers);i++) { forget_device(s,&s->pointers[i]); forget_device(s,&s->keyboards[i]); }
    if (input) libinput_unref(input);
    pthread_mutex_unlock(&s->in);
    if (s->threads) tell(s->kick);
    disconnect(s);
}
static void disable(struct libseat *seat,void *data) {
    (void)seat;
    struct host *s=data;
    s->enabled=false;
    s->disabling=true;
}
// The session owner can also signal PrepareForSleep. Reopen devices on the first awake pump,
// including a fresh mode and modifier query after GPU power loss.
void pxui_drm_suspend(struct host *s,int suspend) {
#ifdef PXUI_DRM_TEST_DEVICE
    if (!s->seat && s->suspended && !suspend) { simulated_says(s,"wake"); simulated_connect(s); fresh_keys(s); }
    if (!s->seat && suspend) { if (!s->suspended) simulated_sleep(s); s->pending=s->started=s->blanked=false; pthread_mutex_lock(&s->in); s->flying=false; pthread_mutex_unlock(&s->in); }
#endif
    s->suspended=suspend;
    if (!suspend) return;
    deactivate(s);
}
static const struct libseat_seat_listener listener={enable,disable};
static bool activate(struct host *s) {
    fresh_keys(s);
    pthread_mutex_lock(&s->in);
    // An object of libudev's is for one thread: libinput gets its own, the monitor of the cards stays with the caller.
    struct udev *udev=udev_new();
    s->input=udev?libinput_udev_create_context(&interface,s,udev):NULL;
    if (udev) udev_unref(udev);
    bool ok=s->keys && s->input && !libinput_udev_assign_seat(s->input,libseat_seat_name(s->seat));
    s->lost_input=false;
    pthread_mutex_unlock(&s->in);
    if (s->threads) tell(s->kick);
    return ok;
}
static void stop_threads(struct host *s);
void pxui_drm_close(struct host *s) {
    stop_threads(s);
    deactivate(s);
    forget_fence(s);
    if (s->seat) libseat_close_seat(s->seat);
    if (s->keys) xkb_state_unref(s->keys);
    free(s->keymap_text);
    free(s->image);
    free(s->themed);
#ifdef PXUI_DRM_TEST_DEVICE
    if (!s->seat) {
        if (s->script>=0) close(s->script);
        if (s->painting) unpaint(s);
        for (unsigned i=0;i<SHAPES;i++) drop_picture(-1,&s->cursors[i]);
        for (unsigned i=0;i<COUNT(s->pictures);i++) drop_picture(-1,&s->pictures[i]);
    }
#endif
    xkb_compose_state_unref(s->compose);
    if (s->map) xkb_keymap_unref(s->map);
    if (s->ctx) xkb_context_unref(s->ctx);
    if (s->monitor) udev_monitor_unref(s->monitor);
    if (s->udev) udev_unref(s->udev);
    drop_input(s);
    free(s);
}
// Keep the serialized map until replacement or close. A layout toggle changes the group, not the map.
const char *pxui_drm_take_keymap(struct host *s) {
    if (!s->map || s->keymap_text) return NULL;
    s->keymap_text=xkb_keymap_get_as_string(s->map,XKB_KEYMAP_FORMAT_TEXT_V1);
    return s->keymap_text;
}
struct host *pxui_drm_open(void) {
    struct host *s=calloc(1,sizeof(*s));
    if (!s) return NULL;
    init_locks(s);
    s->card.fd=-1;
    s->committing=-1;
    for (unsigned i=0;i<COUNT(s->devices);i++) s->devices[i].fd=-1;
    s->udev=udev_new();
    s->ctx=xkb_context_new(0);
    if (!s->ctx || !s->udev) goto fail;
    s->monitor=udev_monitor_new_from_netlink(s->udev,"udev");
    if (!s->monitor || udev_monitor_filter_add_match_subsystem_devtype(s->monitor,"drm",NULL)<0 ||
        udev_monitor_enable_receiving(s->monitor)<0) goto fail;
    s->map=xkb_keymap_new_from_names(s->ctx,NULL,0);
    s->seat=libseat_open_seat(&listener,s);
    if (!s->map || !s->seat) goto fail;
    if (!s->enabled && seat_dispatch(s,1000)<0) goto fail;
    if (!s->enabled || !start_threads(s) || !activate(s) || !connect_output(s)) goto fail;
    return s;
fail:
    pxui_drm_close(s); return NULL;
}
uint64_t pxui_drm_now(void) {
    struct timespec now;
    clock_gettime(CLOCK_MONOTONIC,&now);
    return (uint64_t)now.tv_sec*1000000000+now.tv_nsec;
}
int pxui_drm_switch(struct host *s,int vt) {
    if (!s->seat || !s->enabled || s->suspended || vt<1 || vt>12) return -1;
    pthread_mutex_lock(&s->seats);
    int rc=libseat_switch_session(s->seat,vt);
    pthread_mutex_unlock(&s->seats);
    return rc;
}
int pxui_drm_vrr(struct host *s,int on) {
    if (s->basic || !s->output.capable || !s->output.vrr || s->pending) return -1;
    struct batch b={0};
    add(&b,s->output.crtc,s->output.vrr,on);
    if (submit(s->card.fd,&b,DRM_MODE_ATOMIC_TEST_ONLY,0)) return -1;
    s->vrr=on;
    return 0;
}
// Whether a device is this card or one of its connectors, "card1" or "card1-DP-1".
static bool of_card(const char *name,const char *card) {
    size_t n=strlen(card);
    return !strncmp(name,card,n) && (!name[n] || name[n]=='-');
}
static bool hotplug(struct host *s) {
    if (!readable(udev_monitor_get_fd(s->monitor),0)) return false;
    struct udev_device *d;
    bool changed=false;
    while ((d=udev_monitor_receive_device(s->monitor))) {
        const char *action=udev_device_get_action(d);
        const char *name=udev_device_get_sysname(d);
        if (name && !strncmp(name,"card",4) && action && (!strcmp(action,"add") ||
            !strcmp(action,"remove") || !strcmp(action,"change")) && (!at_home(s) || of_card(name,s->where))) changed=true;
        udev_device_unref(d);
    }
    return changed;
}
struct snapshot { uint64_t flips,stamp,period,done; uint32_t generation,width,height,active,unplugged; };
int pxui_drm_pump(struct host *s,struct snapshot *state) {
#ifdef PXUI_DRM_TEST_DEVICE
    if (!s->seat) {
        uint64_t now=pxui_drm_now();
        if (simulated_shown(s,now)) {
            landed(s,s->pace?s->vblank:now);
            read_fence(s);
            if (s->log) fprintf(stderr,"landed %llu %llu\n",(unsigned long long)s->stamp,(unsigned long long)s->done);
        }
        if (s->replaced && !s->pending) drop_early(s);
        if (retry_due(s)) simulated_connect(s);
        *state=(struct snapshot){s->flips,s->stamp,s->pace?s->pace:16666667,s->done,s->generation,3840,2160,!s->suspended && !s->dark,s->unplugged};
        return 0;
    }
#endif
    if (seat_dispatch(s,0)<0 || s->failed) return -1;
    s->repump=false;
    bool changed=hotplug(s);
    if (s->enabled && !s->suspended && !s->input) {
        if (!activate(s)) return -1;
        changed=true;
    }
    if (changed && s->enabled && !s->suspended && !elsewhere(s)) {
        s->retry_ms=0; // news: soon again, if this fails
        disconnect(s);
        // No connector is a resting state. The monitor wakes us when one reappears.
        connect_output(s);
    } else if (retry_due(s)) connect_output(s);
    pthread_mutex_lock(&s->in);
    bool lost=s->lost_input;
    pthread_mutex_unlock(&s->in);
    if (lost) return -1;
    if (s->card.fd>=0 && readable(s->card.fd,0)) events(s);
    if (!s->pending) read_fence(s);
    if (s->replaced && !s->pending) drop_early(s); // their memory goes back with the first frame of the GPU on the screen
    if (s->pending && !flip_wait(s,pxui_drm_now(),-1)) {
        fprintf(stderr,"KMS flip did not complete in two seconds\n");
        return -1;
    }
    const drmModeModeInfo *m=&s->output.timing;
    *state=(struct snapshot){s->flips,s->stamp,period(s),s->done,s->generation,m->hdisplay,m->vdisplay,s->card.fd>=0,s->unplugged};
    return 0;
}
static bool queued(struct host *s) {
    pthread_mutex_lock(&s->in);
    bool any=s->count>0 || s->lost_input;
    pthread_mutex_unlock(&s->in);
    return any;
}
/* 1 if the other end of extra is gone: it would wake every wait from here on. */
// The caller's sleep. One longer than a paced frame's, with no flip on its way, is time with no frame coming.
static int rest(struct host *s,struct pollfd *fds,unsigned count,int64_t ns) {
    struct timespec timeout={ns/1000000000,ns%1000000000};
    bool long_one=!s->pending && (ns<0 || ns>20000000);
    if (long_one) idle(s,true);
    int ready=ppoll(fds,count,ns<0?NULL:&timeout,NULL);
    if (long_one) idle(s,false);
    return ready;
}
int pxui_drm_wait(struct host *s,int wake,int extra,int watch,int64_t ns) {
#ifdef PXUI_DRM_TEST_DEVICE
    if (!s->seat) {
        if (s->pending) {
            if (!s->pace) return 0;
            int64_t left=(int64_t)(s->vblank-pxui_drm_now());
            if (left<=0) return 0;
            if (ns<0 || ns>left) ns=left;
        }
        if (queued(s)) return 0;
        ns=until_retry(s,ns);
        struct pollfd pollers[]={{wake,POLLIN,0},{extra,POLLIN,0},{watch,POLLIN,0},{s->ready,POLLIN,0}};
        return rest(s,pollers,COUNT(pollers),ns)>0 && (pollers[1].revents&(POLLERR|POLLHUP|POLLNVAL));
    }
#endif
    if (s->repump || s->disabling || (s->enabled && !s->suspended && !s->input)) return 0;
    if (s->pending) ns=flip_wait(s,pxui_drm_now(),ns);
    if (queued(s)) return 0;
    ns=until_retry(s,ns);
    struct pollfd fds[]={{udev_monitor_get_fd(s->monitor),POLLIN,0},{wake,POLLIN,0},{extra,POLLIN,0},{watch,POLLIN,0},{s->card.fd,POLLIN,0},
        {libseat_get_fd(s->seat),POLLIN,0},{s->ready,POLLIN,0}};
    return rest(s,fds,COUNT(fds),ns)>0 && (fds[2].revents&(POLLERR|POLLHUP|POLLNVAL));
}
/* Which kind of keyboard a key comes from. A remapper such as Toshy types on a virtual keyboard of its own. */
static uint32_t board(struct libinput_device *dev) {
    const char *name=libinput_device_get_name(dev);
    unsigned vendor=libinput_device_get_id_vendor(dev);
    if (!strncmp(name,"XWayKeyz (virtual)",18) || !strcmp(name,"Keyszer (virtual) Keyboard")) return 2;
    return vendor==0x05ac || vendor==0x004c || !strncmp(name,"Apple",5);
}
static void modifiers(struct host *s,uint32_t *mods) {
    mods[0]=xkb_state_serialize_mods(s->keys,XKB_STATE_MODS_DEPRESSED);
    mods[1]=xkb_state_serialize_mods(s->keys,XKB_STATE_MODS_LATCHED);
    mods[2]=xkb_state_serialize_mods(s->keys,XKB_STATE_MODS_LOCKED);
    mods[3]=xkb_state_serialize_layout(s->keys,XKB_STATE_LAYOUT_EFFECTIVE);
}
// xkbcommon resolves XKB_DEFAULT_RULES, MODEL, LAYOUT, VARIANT and OPTIONS when names are NULL.
// Keep the level-zero shortcut key separate from the character produced with Shift/Caps/group.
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
// No input method runs on a session of its own: dead keys and compose sequences are composed here, as the locale spells
// them (~/.XCompose too).
static struct xkb_compose_state *composer(struct host *s) {
    if (s->compose_tried) return s->compose;
    s->compose_tried=true;
    const char *locale=getenv("LC_ALL");
    if (!locale || !*locale) locale=getenv("LC_CTYPE");
    if (!locale || !*locale) locale=getenv("LANG");
    // The C locale composes nothing.
    if (!locale || !*locale || !strcmp(locale,"POSIX") || (locale[0]=='C' && (!locale[1] || locale[1]=='.'))) locale="en_US.UTF-8";
    struct xkb_compose_table *table=xkb_compose_table_new_from_locale(s->ctx,locale,XKB_COMPOSE_COMPILE_NO_FLAGS);
    if (!table) table=xkb_compose_table_new_from_locale(s->ctx,"en_US.UTF-8",XKB_COMPOSE_COMPILE_NO_FLAGS);
    if (table) s->compose=xkb_compose_state_new(table,XKB_COMPOSE_STATE_NO_FLAGS);
    xkb_compose_table_unref(table);
    return s->compose;
}
// The one character that is all of a text, or 0.
static uint32_t only_character(const char *text,int length) {
    const unsigned char *t=(const unsigned char *)text;
    int bytes=t[0]<0x80 ? 1 : t[0]>=0xf0 ? 4 : t[0]>=0xe0 ? 3 : 2;
    if (length!=bytes) return 0;
    uint32_t character=bytes==1 ? t[0] : t[0]&(0x7fu>>bytes);
    for (int i=1;i<bytes;i++) character=character<<6|(t[i]&0x3f);
    return character;
}
// What a sequence shows while open: the mark of a dead key, else what the key types.
static uint32_t compose_mark(xkb_keysym_t sym,uint32_t typed) {
    static const uint16_t marks[]={0x60,0xb4,0x5e,0x7e,0xaf,0x2d8,0x2d9,0xa8,0x2da,0x2dd,0x2c7,0xb8,0x2db}; // dead_grave .. dead_ogonek
    if (sym>=XKB_KEY_dead_grave && sym<XKB_KEY_dead_grave+sizeof(marks)/sizeof(*marks)) return marks[sym-XKB_KEY_dead_grave];
    return typed ? typed : 0xb7;
}
// Off with a sequence shown, what it showed is gone and so is the sequence: its keys were for where the typing was then.
void pxui_drm_set_compose_preview(struct host *s,int32_t enabled) {
    s->compose_preview=enabled;
    if (!enabled && s->compose_shown) {
        xkb_compose_state_reset(s->compose);
        s->compose_shown=false;
    }
}
// The composed text of more than one character, once. Its bytes without the zero.
int pxui_drm_composed(struct host *s,char *text) {
    int length=(int)strlen(s->composed);
    memcpy(text,s->composed,sizeof(s->composed));
    explicit_bzero(s->composed,sizeof(s->composed));
    return length;
}
// What a pressed key types once composed: nothing while a sequence is open or when the key cancels it, its result when it closes,
// else its own. Backspace takes back a sequence that is open, and nothing before it. True: the sequence took the key.
static bool compose(struct host *s,struct raw *r,xkb_keycode_t key) {
    xkb_keysym_t sym=xkb_state_key_get_one_sym(s->keys,key);
    bool starts=(sym>=XKB_KEY_dead_grave && sym<=XKB_KEY_dead_greek) || sym==XKB_KEY_Multi_key;
    if (!s->compose && !starts) return false;
    struct xkb_compose_state *c=composer(s);
    if (c && sym==XKB_KEY_BackSpace && xkb_compose_state_get_status(c)==XKB_COMPOSE_COMPOSING) {
        xkb_compose_state_reset(c);
        r->text=0;
        r->composed=1;
        if (s->compose_shown) r->preview=ENDED;
        s->compose_shown=false;
        return true;
    }
    if (!c || xkb_compose_state_feed(c,sym)!=XKB_COMPOSE_FEED_ACCEPTED) return false;
    enum xkb_compose_status status=xkb_compose_state_get_status(c);
    if (status==XKB_COMPOSE_NOTHING) return false;
    if (status==XKB_COMPOSE_COMPOSING) {
        if (s->compose_preview) { r->preview=compose_mark(sym,r->text); s->compose_shown=true; }
        r->text=0;
        return true;
    }
    r->text=0;
    // A key carries one character. A sequence, one of the person's own (~/.XCompose) above all, may name more.
    if (status==XKB_COMPOSE_COMPOSED) {
        int length=xkb_compose_state_get_utf8(c,s->composed,sizeof(s->composed));
        r->text=only_character(s->composed,length);
        if (!r->text && length>0 && length<(int)sizeof(s->composed)) r->composed=2;
        else explicit_bzero(s->composed,sizeof(s->composed));
    }
    xkb_compose_state_reset(c);
    // The text ends the composition shown, several characters of it too; with none to type, it has to be ended.
    if (s->compose_shown && !r->text && r->composed!=2) r->preview=ENDED;
    s->compose_shown=false;
    return true;
}
static void keyboard(struct host *s,struct raw *r) {
    if (r->down) s->held++;
    else if (s->held) s->held--;
    unsigned key=r->code+8;
    bool taken=false;
    r->sym=shortcut_symbol(s->map,key,xkb_state_key_get_layout(s->keys,key));
    r->utf32=xkb_keysym_to_utf32(r->sym);
    if (r->down && xkb_state_mod_names_are_active(s->keys,XKB_STATE_MODS_EFFECTIVE,
        XKB_STATE_MATCH_ANY|XKB_STATE_MATCH_NON_EXCLUSIVE,XKB_MOD_NAME_CTRL,XKB_MOD_NAME_ALT,XKB_MOD_NAME_LOGO,NULL)==0) {
        r->text=xkb_state_key_get_utf32(s->keys,key);
        taken=compose(s,r,key);
    }
    r->repeats=r->down && !taken && xkb_keymap_key_repeats(s->map,key);
    xkb_state_update_key(s->keys,key,r->down?XKB_KEY_DOWN:XKB_KEY_UP);
    modifiers(s,r->mods);
    lights(s);
}
void pxui_drm_set_layout(struct host *s,uint32_t group,uint32_t *mods) {
    if (!s->keys || group>=xkb_keymap_num_layouts(s->map)) return;
    // Keep the held keys' part. A held group key adds to the locked group.
    uint32_t base=xkb_state_serialize_layout(s->keys,XKB_STATE_LAYOUT_DEPRESSED);
    modifiers(s,mods);
    xkb_state_update_mask(s->keys,mods[0],mods[1],mods[2],base,0,group);
    modifiers(s,mods);
    lights(s);
}
// Do not split a key press across maps or synthesize an unmatched modifier release.
int pxui_drm_keymap(struct host *s,const char *layouts,const char *options,uint32_t *mods) {
    if (s->held) return 1;
    if (!s->ctx || !layouts || !*layouts || !options) return -1;
    struct xkb_rule_names rules={.layout=layouts,.variant="",.options=options};
    struct xkb_keymap *map=xkb_keymap_new_from_names(s->ctx,&rules,0);
    if (!map) return -1;
    struct xkb_state *keys=xkb_state_new(map);
    if (!keys) { xkb_keymap_unref(map); return -1; }
    if (s->keys) {
        uint32_t locked=xkb_state_serialize_mods(s->keys,XKB_STATE_MODS_LOCKED);
        uint32_t group=xkb_state_serialize_layout(s->keys,XKB_STATE_LAYOUT_LOCKED);
        xkb_state_update_mask(keys,0,0,locked,0,0,group<xkb_keymap_num_layouts(map)?group:0);
        xkb_state_unref(s->keys);
    }
    if (s->map) xkb_keymap_unref(s->map);
    free(s->keymap_text);
    s->keymap_text=NULL;
    s->keys=keys;
    s->map=map;
    modifiers(s,mods);
    lights(s);
    return 0;
}
int pxui_drm_test_layout(void) {
    struct host s={0};
    struct xkb_rule_names rules={.layout="us,ru",.options="grp:alt_shift_toggle"};
    s.ctx=xkb_context_new(0);
    if (!s.ctx) return 0;
    s.map=xkb_keymap_new_from_names(s.ctx,&rules,0);
    if (s.map) s.keys=xkb_state_new(s.map);
    struct raw keys[]={{.code=30,.down=1},{.code=30},{.code=56,.down=1},{.code=42,.down=1},
        {.code=42},{.code=56},{.code=30,.down=1},{.code=30},{.code=42,.down=1},{.code=30,.down=1}};
    // Chosen from outside, then moved on by its keys from there.
    struct raw chosen[]={{.code=30,.down=1},{.code=30},{.code=56,.down=1},{.code=42,.down=1},{.code=42},{.code=56},{.code=30,.down=1}};
    uint32_t first[4]={0},bad[4]={9,9,9,9};
    bool deferred=false,changed=false;
    if (s.keys) {
        for (unsigned i=0;i<COUNT(keys);i++) keyboard(&s,&keys[i]);
        deferred=pxui_drm_keymap(&s,"us","",bad)==1;
        keyboard(&s,&(struct raw){.code=30});
        keyboard(&s,&(struct raw){.code=42});
        pxui_drm_set_layout(&s,0,first);
        pxui_drm_set_layout(&s,2,bad);
        for (unsigned i=0;i<COUNT(chosen);i++) keyboard(&s,&chosen[i]);
        keyboard(&s,&(struct raw){.code=30});
        uint32_t next[4];
        changed=!pxui_drm_keymap(&s,"us","",next) && !next[0] && !next[3];
        xkb_state_unref(s.keys);
    }
    if (s.map) xkb_keymap_unref(s.map);
    xkb_context_unref(s.ctx);
    return deferred && changed && !first[3] && bad[3]==9 && chosen[0].text=='a' && chosen[6].text==0x444 && chosen[6].sym=='a' && keys[0].text=='a' && !keys[1].text && keys[6].mods[3]==1 && keys[6].text==0x444 && keys[9].text==0x424;
}
static bool configure_pointer(struct host *s,struct libinput_device *dev) {
    bool ok=true;
    if (libinput_device_config_accel_is_available(dev))
        ok=libinput_device_config_accel_set_speed(dev,s->speed)==LIBINPUT_CONFIG_STATUS_SUCCESS;
    if (libinput_device_config_scroll_has_natural_scroll(dev))
        ok&=libinput_device_config_scroll_set_natural_scroll_enabled(dev,s->natural)==LIBINPUT_CONFIG_STATUS_SUCCESS;
    return ok;
}
int pxui_drm_pointer(struct host *s,double speed,int natural) {
    if (!(speed>=-1. && speed<=1.)) return -1;
    pthread_mutex_lock(&s->in);
    s->speed=speed;
    s->natural=natural!=0;
    s->configured=true;
    bool ok=true;
    for (unsigned i=0;i<COUNT(s->pointers);i++) if (s->pointers[i]) ok&=configure_pointer(s,s->pointers[i]);
    pthread_mutex_unlock(&s->in);
    return ok?0:-1;
}
static bool translate(struct host *s,struct libinput_event *e,struct raw *r) {
    enum libinput_event_type type=libinput_event_get_type(e);
    *r=(struct raw){0};
    if (type==LIBINPUT_EVENT_DEVICE_ADDED || type==LIBINPUT_EVENT_DEVICE_REMOVED) {
        struct libinput_device *dev=libinput_event_get_device(e);
        if (type==LIBINPUT_EVENT_DEVICE_ADDED) {
            if (libinput_device_has_capability(dev,LIBINPUT_DEVICE_CAP_KEYBOARD)) keyboard_added(s,dev);
            if (!libinput_device_has_capability(dev,LIBINPUT_DEVICE_CAP_POINTER)) return false;
            if (s->configured) configure_pointer(s,dev);
            for (unsigned i=0;i<COUNT(s->pointers);i++) if (!s->pointers[i]) {
                s->pointers[i]=libinput_device_ref(dev);
                break;
            }
        } else device_removed(s,dev);
        return false;
    }
    if (type==LIBINPUT_EVENT_KEYBOARD_KEY) {
        struct libinput_event_keyboard *k=libinput_event_get_keyboard_event(e);
        r->kind=1; r->us=libinput_event_keyboard_get_time_usec(k);
        r->code=libinput_event_keyboard_get_key(k);
        r->down=libinput_event_keyboard_get_key_state(k)==LIBINPUT_KEY_STATE_PRESSED;
        if (libinput_event_keyboard_get_seat_key_count(k)!=r->down) return false;
        r->board=board(libinput_event_get_device(e));
        return true;
    }
    if (type<LIBINPUT_EVENT_POINTER_MOTION || type>LIBINPUT_EVENT_POINTER_SCROLL_CONTINUOUS) return false;
    struct libinput_event_pointer *p=libinput_event_get_pointer_event(e);
    r->us=libinput_event_pointer_get_time_usec(p);
    switch (type) {
    case LIBINPUT_EVENT_POINTER_MOTION:
        r->kind=2; r->x=libinput_event_pointer_get_dx(p); r->y=libinput_event_pointer_get_dy(p);
        r->dx=libinput_event_pointer_get_dx_unaccelerated(p); r->dy=libinput_event_pointer_get_dy_unaccelerated(p); break;
    case LIBINPUT_EVENT_POINTER_MOTION_ABSOLUTE:
        r->kind=3; r->x=libinput_event_pointer_get_absolute_x_transformed(p,s->width);
        r->y=libinput_event_pointer_get_absolute_y_transformed(p,s->height); break;
    case LIBINPUT_EVENT_POINTER_BUTTON:
        r->kind=4; r->code=libinput_event_pointer_get_button(p);
        r->down=libinput_event_pointer_get_button_state(p)==LIBINPUT_BUTTON_STATE_PRESSED;
        return libinput_event_pointer_get_seat_button_count(p)==r->down;
    case LIBINPUT_EVENT_POINTER_SCROLL_WHEEL:
    case LIBINPUT_EVENT_POINTER_SCROLL_FINGER:
    case LIBINPUT_EVENT_POINTER_SCROLL_CONTINUOUS:
        r->kind=type==LIBINPUT_EVENT_POINTER_SCROLL_WHEEL?5:type==LIBINPUT_EVENT_POINTER_SCROLL_FINGER?6:7;
        for (int i=0;i<2;i++) {
            enum libinput_pointer_axis a=i?LIBINPUT_POINTER_AXIS_SCROLL_VERTICAL:LIBINPUT_POINTER_AXIS_SCROLL_HORIZONTAL;
            if (!libinput_event_pointer_has_axis(p,a)) continue;
            double value=libinput_event_pointer_get_scroll_value(p,a);
            if (i) r->y=value; else r->x=value;
            if (r->kind==5) r->steps[i]=libinput_event_pointer_get_scroll_value_v120(p,a);
        }
        break;
    default: return false;
    }
    return true;
}
// The same arithmetic as the caller's for where motion takes the pointer, so the plane can go there now.
static void follow(struct host *s,const struct raw *r) {
    const struct track *t=&s->at;
    if ((r->kind!=2 && r->kind!=3) || t->relative || !(t->scale>0)) return;
    double x=r->kind==2?t->x+r->x:r->x/t->scale, y=r->kind==2?t->y+r->y:r->y/t->scale;
    s->at.x=x<0?0:x>t->max_x?t->max_x:x;
    s->at.y=y<0?0:y>t->max_y?t->max_y:y;
    int px=s->x,py=s->y;
    aim(s);
    if (s->x==px && s->y==py) return;
    s->moved_at=r->us*1000;
    if (!s->unshown) s->unshown=s->moved_at;
}
static void drop_input(struct host *s) {
    forget(s->queue,QUEUE);
    s->head=s->count=0;
}
static void receive(struct host *s,const struct raw *r) {
    follow(s,r);
    struct raw *last=s->count?&s->queue[(s->head+s->count-1)%QUEUE]:NULL;
    // The caller is far behind: motion after motion adds up, so keys and buttons keep their room.
    if (s->count>=QUEUE/2 && r->kind==2 && last->kind==2) {
        last->us=r->us; last->x+=r->x; last->y+=r->y; last->dx+=r->dx; last->dy+=r->dy;
        return;
    }
    s->queue[(s->head+s->count)%QUEUE]=*r;
    s->heard+=motion(r);
    if (!s->count++ && s->threads) tell(s->ready);
}
#ifdef PXUI_DRM_TEST_DEVICE
// PXUI_DRM_TEST_INPUT's lines so far. One write of a whole line is atomic on a pipe.
static void take_script(struct host *s) {
    while (s->count<QUEUE) {
        char line[64], kind; double a,b; size_t n=0;
        while (n<sizeof(line)-1 && read(s->script,line+n,1)==1 && line[n]!='\n') n++;
        line[n]=0;
        if (!n || sscanf(line,"%c %lf %lf",&kind,&a,&b)!=3) return;
        struct raw r={.us=pxui_drm_now()/1000};
        if (kind=='d') { s->board=(unsigned)a; continue; }
        if (kind=='u') { s->unplugged++; continue; }
        if (kind=='g') { s->slow=(uint64_t)a*1000; continue; }
        if (kind=='r') r.code=a; // kind 0: for the caller
        else if (kind=='v') r.code=a!=0?8:9;
        else if (kind=='h') { r.code=10; r.x=a; }
        else if (kind=='f') { r.code=11; r.x=a; r.y=b; }
        else if (kind=='p') { r.code=12; r.x=a; r.y=b; }
        else if (kind=='t') { r.code=13; r.x=a; r.y=b; }
        else if (kind=='m') { r.kind=3; r.x=a; r.y=b; }
        else if (kind=='w') { r.kind=5; r.steps[0]=(int)a; r.steps[1]=(int)b; r.x=a/8; r.y=b/8; }
        else if (kind=='s') { r.kind=6; r.x=a; r.y=b; }
        else { r.kind=kind=='k'?1:4; r.code=a; r.down=b!=0; r.board=r.kind==1?s->board:0; }
        receive(s,&r);
    }
}
#endif
static void *input_thread(void *data) {
    struct host *s=data;
    pthread_mutex_lock(&s->in);
    while (!s->quit) {
        int fd=-1;
#ifdef PXUI_DRM_TEST_DEVICE
        if (!s->seat) { take_script(s); fd=s->script; }
#endif
        if (s->input) {
            if (libinput_dispatch(s->input) && !s->lost_input) { s->lost_input=true; tell(s->ready); }
            struct libinput_event *e;
            struct raw r;
            while (s->count<QUEUE && (e=libinput_get_event(s->input))) {
                if (translate(s,e,&r)) receive(s,&r);
                libinput_event_destroy(e);
            }
            forget(&r,1);
            if (!s->lost_input) fd=libinput_get_fd(s->input);
        }
        // A full queue waits for the caller to take from it, which says so.
        s->full=s->count==QUEUE;
        if (s->full) fd=-1;
        pthread_mutex_unlock(&s->in);
        struct pollfd fds[]={{s->kick,POLLIN,0},{fd,POLLIN,0}};
        if (poll(fds,2,-1)>0 && fds[0].revents) hush(s->kick);
        pthread_mutex_lock(&s->in);
    }
    pthread_mutex_unlock(&s->in);
    return NULL;
}
// With signals blocked, so they reach the caller's threads as before, except a crash's own.
static bool start_threads(struct host *s) {
    s->kick=eventfd(0,EFD_CLOEXEC|EFD_NONBLOCK);
    s->ready=eventfd(0,EFD_CLOEXEC|EFD_NONBLOCK);
    if (s->kick<0 || s->ready<0) return false;
    sigset_t all,old;
    sigfillset(&all);
    int crashes[]={SIGSEGV,SIGBUS,SIGILL,SIGFPE,SIGTRAP,SIGSYS};
    for (unsigned i=0;i<COUNT(crashes);i++) sigdelset(&all,crashes[i]);
    pthread_sigmask(SIG_SETMASK,&all,&old);
    s->threads=true;
    const char *late=getenv("PXUI_DRM_LATE_POINTER");
    s->late_pointer=!late || strcmp(late,"0");
    bool ok=!pthread_create(&s->reader,NULL,input_thread,s);
    if (ok && pthread_create(&s->mover,NULL,cursor_thread,s)) {
        pthread_mutex_lock(&s->in); s->quit=true; pthread_mutex_unlock(&s->in);
        tell(s->kick);
        pthread_join(s->reader,NULL);
        ok=false;
    }
    pthread_sigmask(SIG_SETMASK,&old,NULL);
    if (!ok) { s->threads=false; close(s->kick); close(s->ready); return false; }
    pthread_setname_np(s->reader,"pxui-input");
    pthread_setname_np(s->mover,"pxui-cursor");
    return true;
}
static void stop_threads(struct host *s) {
    if (!s->threads) return;
    pthread_mutex_lock(&s->in);
    s->quit=true;
    pthread_cond_broadcast(&s->moved);
    pthread_mutex_unlock(&s->in);
    tell(s->kick);
    pthread_join(s->reader,NULL);
    pthread_join(s->mover,NULL);
    s->threads=false;
    close(s->kick); close(s->ready);
}
int pxui_drm_next(struct host *s,struct raw *r) {
    for (;;) {
        pthread_mutex_lock(&s->in);
        bool got=s->count>0;
        if (got) { *r=s->queue[s->head]; forget(&s->queue[s->head],1); s->head=(s->head+1)%QUEUE; s->count--; }
        if (got && motion(r)) s->taken_at=r->us*1000;
        if (!s->count && s->threads) hush(s->ready);
        if (s->full && s->threads) { s->full=false; tell(s->kick); }
        pthread_mutex_unlock(&s->in);
        if (!got) return 0;
#ifdef PXUI_DRM_TEST_DEVICE
        if (!r->kind) {
            if (r->code<8) { s->refuse=r->code; continue; }
            if (r->code==11) { pxui_drm_test_refuse_flips(s,r->x!=0,(int)r->y); continue; }
            if (r->code==12) { pxui_drm_test_refuse_power(s,r->x!=0,(int)r->y); continue; }
            if (r->code==13) { pxui_drm_test_refuse_takedown(s,(int)r->x,(int)r->y); continue; }
            if (r->code==10) pxui_drm_test_plug(s,(int)r->x);
            else pxui_drm_suspend(s,r->code==8);
            tell(s->ready); // the next pump has the news, now
            return 0;
        }
#endif
        if (r->kind==1) keyboard(s,r);
        // A dead key pressed before a click was meant for where the typing was then.
        if (r->kind==4 && r->down && s->compose) {
            xkb_compose_state_reset(s->compose);
            if (s->compose_shown) r->preview=ENDED;
            s->compose_shown=false;
        }
        return 1;
    }
}
// Emulate the atomic ioctl after GBM import. A rejected TEST_ONLY must never submit a real flip.
static int fake_submit(int fd,struct batch *b,unsigned flags,uint64_t tag) {
    (void)fd;
    bool test=flags&DRM_MODE_ATOMIC_TEST_ONLY;
    if (b->n<3 || b->used>COUNT(b->keys) || b->counts[0]!=1 || b->counts[1]!=3) return -1;
    if (test) {
        if (tag || b->values[3] || flags!=(DRM_MODE_ATOMIC_TEST_ONLY|DRM_MODE_ATOMIC_ALLOW_MODESET)) return -1;
        if (b->values[4]==42) return -1;
        return 0;
    }
    if (!(flags&DRM_MODE_PAGE_FLIP_EVENT) || !tag || !b->values[3]) return -1;
    if (b->n==4 && (b->values[14]!=41 || b->values[20]!=4)) return -1;
    return 0;
}
static int reject_optional(int fd,struct batch *b,unsigned flags,uint64_t tag) {
    (void)fd;
    if (tag==1 && b->used>13) { errno=EINVAL; return -1; }
    if (tag==2 && b->used==13 && (flags&DRM_MODE_PAGE_FLIP_EVENT)) return 0;
    errno=EIO;
    return -1;
}
static int only_modeset(int fd,struct batch *b,unsigned flags,uint64_t tag) {
    (void)fd; (void)b; (void)tag;
    if (flags&DRM_MODE_ATOMIC_ALLOW_MODESET) return 0;
    errno=EINVAL;
    return -1;
}
static int refuse_all(int fd,struct batch *b,unsigned flags,uint64_t tag) {
    (void)fd; (void)b; (void)flags; (void)tag;
    errno=EINVAL;
    return -1;
}
// A flip refused twice as busy, as beside a commit of the cursor's.
static int busy_twice(int fd,struct batch *b,unsigned flags,uint64_t tag) {
    static int times;
    (void)fd; (void)b; (void)flags; (void)tag;
    if (times++<2) { errno=EBUSY; return -1; }
    return 0;
}
int pxui_drm_fake_client(int fd) {
    struct stat st;
    if (fstat(fd,&st)) return 0;
    struct host s={.card.fd=fd,.mode=1};
    struct output *o=&s.output;
    *o=(struct output){.conn=1,.route=2,.crtc=3,.mode=4,.active=5,.out=6,
        .timing={.hdisplay=640,.vdisplay=480},.primary.id=7,.overlay.id=8};
    for (int i=0;i<=H;i++) o->primary.prop[i]=o->overlay.prop[i]=i+1;
    int out=-1;
    struct client c={.fd=fd,.format=DRM_FORMAT_XRGB8888,.width=640,.height=480,.stride=2560,.fence=-1};
    s.imports[0]=(struct cached){.buffer.fb=42,.layout=c,.dev=st.st_dev,.ino=st.st_ino};
    if (!commit(&s,9,-1,NULL,0,&out,&c,fake_submit) || s.pending || s.tag) return 0;
    if (commit(&s,9,-1,NULL,0,&out,NULL,fake_submit) || !s.pending || s.front) return 0;
    // From a painted picture to the first frame: a refused flip sets the mode instead, and only a picture gets that second try.
    s.frames[0].fb=9; s.early[0].buffer.fb=5; s.started=true; s.pending=false;
    if (!next_frame(&s,0,-1,NULL,0,&out,NULL,refuse_all) || s.replaced || s.pending || !s.started) return 0;
    if (next_frame(&s,0,-1,NULL,0,&out,NULL,only_modeset) || !s.replaced || !s.pending || !s.started) return 0;
    s.pending=false;
    if (!next_frame(&s,0,-1,NULL,0,&out,NULL,only_modeset) || s.pending) return 0;
    o->cursor.id=9;
    if (next_frame(&s,0,-1,NULL,0,&out,NULL,busy_twice) || !s.pending || pthread_mutex_trylock(&s.kms)) return 0;
    pthread_mutex_unlock(&s.kms);
    o->cursor.id=0; s.pending=false;
    // A refused first picture: the GPU still gets its fences and VRR, and its first frame gives the memory back.
    s.early[0].buffer.fb=0; s.early[1].buffer.fb=5; s.vrr=true;
    s.started=s.pending=s.basic=s.replaced=false;
    if (!painted_frame(&s,1,&out,refuse_all) || s.basic || !s.vrr || s.painted || s.started) return 0;
    if (next_frame(&s,0,-1,NULL,0,&out,NULL,only_modeset) || !s.replaced) return 0;
    s.early[1].buffer.fb=0; s.vrr=false;
    s.started=s.pending=s.basic=s.replaced=false;
    s.imports[0].buffer.fb=41;
    if (commit(&s,9,-1,NULL,0,&out,&c,fake_submit) || s.front!=41 || s.overlay) return 0;
    s.started=s.pending=false;
    c.width=320; c.overlay=1; c.x=4;
    s.imports[0].layout=c;
    if (commit(&s,9,-1,NULL,0,&out,&c,fake_submit) || !s.overlay) return 0;
    c.x=321;
    if (eligible(o,&c)) return 0;
    c.x=0; o->overlay.id=0;
    if (eligible(o,&c)) return 0;
    s.started=s.pending=false; s.tag=0;
    if (commit(&s,9,-1,NULL,0,&out,NULL,reject_optional) || !s.pending || !s.basic) return 0;
    if (flip_wait(&s,s.flip_deadline-40,-1)!=40 || flip_wait(&s,s.flip_deadline-40,20)!=20 ||
        flip_wait(&s,s.flip_deadline,-1)!=0) return 0;
    s.started=s.pending=s.basic=false; s.tag=2;
    return commit(&s,9,-1,NULL,0,&out,NULL,reject_optional) && !s.pending && !s.started && s.tag==3;
}
// Pictures on plain memory: exact at 1:1, blended when scaled, never written while on screen or just before.
int pxui_drm_test_picture(void) {
    static uint32_t image[64*64],maps[SLOTS][64*64];
    static struct host s={.side=64,.image=image,.shape=PICTURE,.scanned={-1,-1},.committing=-1,.started=true,.x=100,.y=50};
    s.output.crtc=3; s.output.cursor.id=9;
    for (int i=0;i<=H;i++) s.output.cursor.prop[i]=i+1;
    for (unsigned i=0;i<SLOTS;i++) s.pictures[i]=(struct picture){.buffer.fb=20+i,.map=(uint8_t *)maps[i],.pitch=256};
    static uint32_t shapes[SHAPES][64*64];
    s.cursor_side=64; s.shape=3; s.started=false;
    for (unsigned i=0;i<SHAPES;i++) s.cursors[i]=(struct picture){.buffer.fb=10+i,.map=(uint8_t *)shapes[i],.pitch=256};
    for (int scale=180;scale<=240;scale+=60) {
        pxui_drm_scale(&s,scale);
        int hot=scale/10;
        struct batch b={0};
        cursor(&s,&b);
        if ((int)b.values[X]!=100-hot || (int)b.values[Y]!=50-hot || shapes[3][hot*64+hot]!=0xffffffff) return 0;
    }
    s.shape=PICTURE; s.started=true;
    uint32_t two[4]={0xff000000,0xffffffff,0xff000000,0xffffffff};
    for (int i=0;i<8;i++) {
        s.want=false;
        if (pxui_drm_picture(&s,(uint8_t *)two,8,2,2,2,2,1,2) || !s.want) return 0;
        if (s.slot==s.scanned[0] || s.slot==s.scanned[1]) return 0;
        uint32_t *map=maps[s.slot];
        if (map[0]!=two[0] || map[1]!=two[1] || map[2] || map[65]!=two[3] || map[128]) return 0;
        struct batch b={0};
        cursor(&s,&b);
        if (b.values[FB]!=20u+s.slot || (int)b.values[X]!=99 || (int)b.values[Y]!=48 || b.values[W]!=64) return 0;
        struct placed p=placement(&s);
        cursor_shown(&s,&p);
        if (s.scanned[0]!=s.slot) return 0;
    }
    if (pxui_drm_picture(&s,(uint8_t *)two,8,2,2,4,4,0,0)) return 0;
    uint32_t *map=maps[s.slot];
    if (map[0]!=0xff000000 || map[1]!=0xff404040 || map[2]!=0xffbfbfbf || map[3]!=0xffffffff || map[4]) return 0;
    return pxui_drm_picture(&s,(uint8_t *)two,8,2,2,65,4,0,0)==-1;
}
#ifdef PXUI_DRM_TEST_DEVICE
// Waits up to a second for the plane to be at x, y. When it was put there, else 0.
static uint64_t test_reaches(struct host *s,int x,int y) {
    for (int i=0;i<10000;i++) {
        pthread_mutex_lock(&s->in);
        uint64_t at=s->seen_at;
        bool there=at && s->seen_x==x && s->seen_y==y;
        pthread_mutex_unlock(&s->in);
        if (there) return at;
        usleep(100);
    }
    return 0;
}
// Waits up to a second for the plane to have that shape. How long it took, else a second.
static uint64_t test_shows(struct host *s,unsigned shape) {
    uint64_t from=pxui_drm_now();
    for (int i=0;i<10000;i++) {
        pthread_mutex_lock(&s->in);
        bool there=s->shown.fb && s->shown.shape==shape;
        pthread_mutex_unlock(&s->in);
        if (there) return pxui_drm_now()-from;
        usleep(100);
    }
    return 1000000000;
}
// A card that takes no cursor along with a frame, and says so.
static int test_no_cursor(int fd,struct batch *b,unsigned flags,uint64_t tag) {
    for (unsigned i=0;i<b->used;i++) if (b->objects[i]==9) { errno=EINVAL; return -1; }
    return simulated_flip(fd,b,flags,tag);
}
static bool test_rests(struct host *s,int x,int y) {
    pthread_mutex_lock(&s->in);
    bool there=s->seen_x==x && s->seen_y==y;
    pthread_mutex_unlock(&s->in);
    return there;
}
// The input thread has read this line.
static bool test_input(struct host *s,int fd,const char *line) {
    pthread_mutex_lock(&s->in);
    uint64_t heard=s->heard;
    pthread_mutex_unlock(&s->in);
    if (write(fd,line,strlen(line))<0) return false;
    for (int i=0;i<10000;i++) {
        pthread_mutex_lock(&s->in);
        bool read=s->heard>heard;
        pthread_mutex_unlock(&s->in);
        if (read) return true;
        usleep(100);
    }
    return false;
}
// The hard parts of a drag: its start, its last motion, frames that come late, never or not with the pointer, and its end.
int pxui_drm_test_drag(void) {
    int pipes[2],step=0,out=-1;
    struct host *s=calloc(1,sizeof(*s));
    if (!s || pipe2(pipes,O_NONBLOCK|O_CLOEXEC)) return 0;
    init_locks(s);
    s->card.fd=-1; s->committing=-1; s->script=pipes[0]; s->output.crtc=3; s->output.cursor.id=8; s->started=s->live=true;
    if (!simulated_cursor(s,64) || !start_threads(s)) return 0;
    // A slow screen: a move waits longer for its frame there, and this test for a busy machine.
    s->pace=100000000;
    s->output.primary.id=7;
    for (int i=0;i<=H;i++) s->output.primary.prop[i]=i+1;
    const uint64_t wait=150000000;
    struct raw r;
#define FRAME(flip) (s->pending=false,commit(s,1,-1,NULL,0,&out,NULL,flip))
#define TAKE(x,y,carry) do { while (pxui_drm_next(s,&r)) {} pxui_drm_track(s,x,y,99,99,1,0,carry); } while (0)
    TAKE(10,10,0);
    pxui_drm_cursor(s,0,10,10);
    step=2; if (!test_reaches(s,10,10)) goto out;
    // It starts with the pointer further on than the caller knows: the first frame does not pull it back.
    step=3; if (!test_input(s,pipes[1],"m 20 20 0\n") || !test_reaches(s,20,20)) goto out;
    pxui_drm_track(s,10,10,99,99,1,0,1);
    step=4; if (FRAME(simulated_flip) || !test_rests(s,20,20)) goto out;
    // The next frame has it where the caller drew it. Motion since is not lost when no other frame comes.
    step=5; if (!test_input(s,pipes[1],"m 30 30 0\n")) goto out;
    TAKE(30,30,1);
    step=6; if (!test_input(s,pipes[1],"m 40 40 0\n")) goto out;
    uint64_t from=pxui_drm_now();
    step=7; if (FRAME(simulated_flip) || !test_rests(s,30,30)) goto out;
    uint64_t at=test_reaches(s,40,40);
    step=8; if (!at || at-from<wait*4/5) goto out;
    // It went alone, and the frame that comes after all is older: not back to 30.
    step=9; if (FRAME(simulated_flip) || !test_rests(s,40,40)) goto out;
    TAKE(40,40,1);
    // A frame the processor of graphics holds up for long: the pointer goes on beside it.
    from=pxui_drm_now();
    pthread_mutex_lock(&s->in); s->flip_due=from+600000000; pthread_mutex_unlock(&s->in);
    step=10; if (FRAME(simulated_flip) || !test_input(s,pipes[1],"m 50 50 0\n")) goto out;
    at=test_reaches(s,50,50);
    step=11; if (!at || at-from>=450000000) goto out;
    // It took that long: until one is quick again the pointer waits for none.
    landed(s,s->sent+600000000);
    pthread_mutex_lock(&s->in); s->flip_due=0; pthread_mutex_unlock(&s->in);
    uint64_t carried=s->stats.carried;
    TAKE(50,50,1);
    step=12; if (FRAME(simulated_flip) || s->stats.carried!=carried) goto out;
    claim(s); pthread_mutex_unlock(&s->kms); // the thread is out of the commit that was held up
    from=pxui_drm_now();
    step=13; if (!test_input(s,pipes[1],"m 60 60 0\n")) goto out;
    at=test_reaches(s,60,60);
    step=14; if (!at || at-from>=wait*4/5) goto out;
    landed(s,s->sent+1000000);
    TAKE(60,60,1);
    step=15; if (FRAME(simulated_flip) || s->stats.carried!=carried+1) goto out;
    // A card that refuses the pointer in a frame still gets the frame, and the pointer goes alone at once.
    step=16; if (FRAME(test_no_cursor) || s->stats.carried!=carried+1) goto out;
    from=pxui_drm_now();
    step=17; if (!test_input(s,pipes[1],"m 70 70 0\n")) goto out;
    at=test_reaches(s,70,70);
    step=18; if (!at || at-from>=wait*4/5) goto out;
    // A frame refused for another reason is an error, as ever, and the drag goes on as it was.
    TAKE(70,70,0);
    TAKE(70,70,1);
    s->output.primary.id=9;
    step=19; if (!FRAME(test_no_cursor) || s->refused) goto out;
    s->output.primary.id=7;
    // The drag ends with motion no frame has shown: at once where the hand is. And one that ends as the screen goes, too.
    step=20; if (FRAME(simulated_flip) || !test_input(s,pipes[1],"m 80 80 0\n") || test_rests(s,80,80)) goto out;
    from=pxui_drm_now();
    pxui_drm_track(s,70,70,99,99,1,0,0);
    at=test_reaches(s,80,80);
    step=21; if (!at || at-from>=wait*4/5) goto out;
    TAKE(80,80,1);
    step=22; if (!test_input(s,pipes[1],"m 90 90 0\n")) goto out;
    pthread_mutex_lock(&s->in); s->live=false; pthread_mutex_unlock(&s->in);
    TAKE(90,90,0);
    usleep(50000);
    step=23; if (!test_rests(s,80,80) || FRAME(simulated_flip) || !test_reaches(s,90,90)) goto out;
    step=1;
#undef TAKE
#undef FRAME
out:
    close(pipes[1]);
    pxui_drm_close(s);
    return step;
}
// Sixty frames at `hz`, each due at the next refresh, a mouse moving every 2 ms beside them: what the stats then say.
// With `late` 0 no move waits for the refresh; otherwise they do as by default.
int pxui_drm_test_age(int hz,int late,struct pxui_drm_pointer_stats *out) {
    int pipes[2],step=0,fence=-1;
    struct host *s=calloc(1,sizeof(*s));
    if (!s || pipe2(pipes,O_NONBLOCK|O_CLOEXEC)) return 0;
    init_locks(s);
    s->card.fd=-1; s->committing=-1; s->script=pipes[0]; s->output.crtc=3; s->output.cursor.id=8; s->started=s->live=true;
    if (!simulated_cursor(s,64) || !start_threads(s)) return 0;
    if (!late) s->late_pointer=false;
    s->pace=1000000000/hz;
    s->output.primary.id=7;
    for (int i=0;i<=H;i++) s->output.primary.prop[i]=i+1;
    pxui_drm_track(s,0,0,3000,3000,1,0,0);
    pxui_drm_cursor(s,0,0,0);
    struct raw r;
    for (int frame=0,x=0;frame<60;frame++) {
        step=2; if (commit(s,1,-1,NULL,0,&fence,NULL,simulated_flip)) goto out;
        simulated_wait(s);
        while (pxui_drm_now()+1000000<s->vblank) {
            char line[32];
            int n=snprintf(line,sizeof(line),"m %d %d 0\n",x%2000,x%2000);
            x+=3;
            step=3; if (write(pipes[1],line,n)!=n) goto out;
            usleep(2000);
        }
        while (pxui_drm_now()<s->vblank) usleep(100);
        landed(s,s->vblank);
        while (pxui_drm_next(s,&r)) {}
    }
    pxui_drm_pointer_stats(s,out);
    step=1;
out:
    close(pipes[1]);
    pxui_drm_close(s);
    return step;
}
// Held moves that miss their refresh: any number spread wider than LATES to a minute leave the waiting on, and so do
// LATES close together; one more ends it.
int pxui_drm_test_missed(void) {
    const uint64_t second=1000000000;
    struct host *s=calloc(1,sizeof(*s));
    if (!s) return 0;
    s->late_pointer=true;
    uint64_t now=second;
    int step=2;
    for (int i=0;i<20;i++) if (missed(s,now+=12*second) || s->hold_off!=now+second) goto out;
    step=3; now+=100*second;
    for (int i=0;i<LATES;i++) if (missed(s,now+=second)) goto out;
    step=4; if (!missed(s,now+=second) || s->late_pointer || s->stats.held_late!=20+LATES+1) goto out;
    // It woke late, and the next frame is on its way: it goes now, where one that has not waited yet does wait.
    step=5; s->late_pointer=s->flying=true; s->hold_off=0; s->due=now+16000000;
    if (hold(s,now)!=s->due-LATE_NS) goto out;
    s->held_for=now-1000000; if (hold(s,now)) goto out;
    s->held_for=s->due; if (hold(s,now)!=s->due-LATE_NS) goto out;
    step=1;
out:
    free(s);
    return step;
}
// A caller that takes nothing: the plane still goes where the input says, within the caller's bounds, and past a
// frame on its way. The caller then finds every event.
int pxui_drm_test_movement(void) {
    int pipes[2],step=0;
    struct host *s=calloc(1,sizeof(*s));
    if (!s || pipe2(pipes,O_NONBLOCK|O_CLOEXEC)) return 0;
    init_locks(s);
    s->card.fd=-1; s->committing=-1; s->script=pipes[0]; s->output.crtc=3; s->output.cursor.id=8; s->started=s->live=true;
    if (!simulated_cursor(s,64) || !start_threads(s)) return 0;
    pxui_drm_track(s,10,10,99,99,2,0,0);
    pxui_drm_cursor(s,0,20,20);
    struct raw r;
    step=2; if (!test_reaches(s,20,20)) goto out;
    step=3; if (write(pipes[1],"m 100 60 0\n",11)!=11 || !test_reaches(s,100,60)) goto out;
    step=4; if (!pxui_drm_next(s,&r) || r.kind!=3 || r.x!=100 || pxui_drm_next(s,&r)) goto out;
    // Within the bounds the caller gave.
    step=5; if (write(pipes[1],"m 4000 -5 0\n",12)!=12 || !test_reaches(s,198,0)) goto out;
    // While a flip is on its way the first move is shown at once, the next one after it, as on NVIDIA.
    uint64_t due=pxui_drm_now()+300000000;
    pthread_mutex_lock(&s->in); s->flip_due=due; pthread_mutex_unlock(&s->in);
    step=6; if (write(pipes[1],"m 30 30 0\n",10)!=10) goto out;
    uint64_t first=test_reaches(s,30,30);
    step=7; if (write(pipes[1],"m 40 40 0\n",10)!=10) goto out;
    uint64_t second=test_reaches(s,40,40);
    step=8; if (!first || first>=due) goto out;
    step=9; if (second<due) goto out;
    // A new picture waits for the frame on its way, the old one following the pointer meanwhile.
    pxui_drm_cursor(s,1,40,40);
    step=12; if (write(pipes[1],"m 50 50 0\n",10)!=10 || !test_reaches(s,50,50) || test_shows(s,0)>=1000000) goto out;
    // The frame takes it along.
    int out_fence=-1;
    step=13; if (commit(s,1,-1,NULL,0,&out_fence,NULL,simulated_flip) || test_shows(s,1)>=1000000) goto out;
    s->pending=false;
    // With no frame coming it goes as soon as the caller sleeps, and in the end without it.
    pxui_drm_cursor(s,2,50,50);
    idle(s,true);
    step=14; if (test_shows(s,2)>=HOLD_NS*4/5) goto out;
    idle(s,false);
    pxui_drm_cursor(s,3,50,50);
    uint64_t took=test_shows(s,3);
    step=15; if (took<HOLD_NS*4/5 || took>=1000000000) goto out;
    // Relative motion, as for a game that holds the pointer, leaves it where it is.
    while (pxui_drm_next(s,&r)) {}
    pxui_drm_track(s,20,20,99,99,2,1,0);
    step=10; if (write(pipes[1],"m 60 60 0\n",10)!=10) goto out;
    for (int i=0;i<1000 && !queued(s);i++) usleep(100);
    usleep(20000);
    step=11; if (!queued(s) || s->shown.x!=28 || s->shown.y!=28) goto out; // 40, 40 less shape 3's hot spot
    // Carried while the caller drags: a move waits for the frame, which takes the pointer where the caller has it.
    while (pxui_drm_next(s,&r)) {}
    pxui_drm_track(s,20,20,99,99,2,0,0);
    pxui_drm_cursor(s,0,40,40);
    step=16; if (!test_reaches(s,40,40)) goto out;
    pxui_drm_track(s,20,20,99,99,2,0,1);
    step=17; if (write(pipes[1],"m 90 90 0\n",10)!=10) goto out;
    usleep(10000);
    pthread_mutex_lock(&s->in); bool waits=s->seen_x==40 && s->seen_y==40; pthread_mutex_unlock(&s->in);
    step=18; if (!waits) goto out;
    while (pxui_drm_next(s,&r)) {}
    pxui_drm_track(s,45,45,99,99,2,0,1);
    s->pending=false;
    step=19; if (commit(s,1,-1,NULL,0,&out_fence,NULL,simulated_flip) || s->seen_x!=90 || s->seen_y!=90) goto out;
    s->pending=false;
    // With no frame it goes alone after a while, the caller asleep or not.
    idle(s,true);
    uint64_t from=pxui_drm_now();
    step=20; if (write(pipes[1],"m 100 100 0\n",12)!=12) goto out;
    uint64_t at=test_reaches(s,100,100);
    step=21; if (!at || at-from<CARRY_NS*4/5) goto out;
    idle(s,false);
    // Let go: at once again.
    while (pxui_drm_next(s,&r)) {}
    pxui_drm_track(s,50,50,99,99,2,0,0);
    from=pxui_drm_now();
    step=22; if (write(pipes[1],"m 120 120 0\n",12)!=12) goto out;
    at=test_reaches(s,120,120);
    step=23; if (!at || at-from>=CARRY_NS*4/5) goto out;
    struct pxui_drm_pointer_stats stats;
    pxui_drm_pointer_stats(s,&stats);
    step=24; if (!stats.moves || !stats.pictures || stats.carried!=1) goto out;
    step=1;
out:
    close(pipes[1]);
    pxui_drm_close(s);
    return step;
}
#endif
#ifdef PXUI_DRM_TEST_DEVICE
// Whether nothing of any key is left in the queue's storage.
static bool blank(const struct host *s) {
    const unsigned char *p=(const unsigned char *)s->queue;
    for (size_t i=0;i<sizeof(s->queue);i++) if (p[i]) return false;
    return true;
}
struct step { uint32_t kind,code,typed,composed; };
// Presses, and lets go of, each in turn: whether every press typed what it should and showed `previews`' of it, nothing if
// that is NULL, and no release either.
static bool types(struct host *s,const struct step *steps,size_t count,const uint32_t *previews) {
    bool ok=true;
    for (size_t i=0;ok && i<count;i++) {
        struct raw in={.kind=steps[i].kind,.code=steps[i].code,.down=1},got;
        pthread_mutex_lock(&s->in); receive(s,&in); pthread_mutex_unlock(&s->in);
        ok=pxui_drm_next(s,&got) && got.text==steps[i].typed && got.composed==steps[i].composed && got.preview==(previews ? previews[i] : 0);
        if (in.kind!=1) continue;
        in.down=0;
        pthread_mutex_lock(&s->in); receive(s,&in); pthread_mutex_unlock(&s->in);
        ok=ok && pxui_drm_next(s,&got) && !got.text && !got.composed && !got.preview;
    }
    return ok;
}
// Dead keys type their character, and nothing of one is left for later once the pointer is pressed. German: code 13 is
// the dead acute accent, 18 is e, 32 is d, 31 is s, 35 is h; here 97 is Compose.
int pxui_drm_test_compose(void) {
    struct host *s=pxui_drm_test_device();
    if (!s) return 0;
    struct xkb_rule_names rules={.layout="de",.options="compose:rctrl"};
    struct xkb_keymap *german=xkb_keymap_new_from_names(s->ctx,&rules,0);
    if (german) { xkb_keymap_unref(s->map); s->map=german; s->keys=xkb_state_new(s->map); }
    if (!german || !s->keys) { pxui_drm_close(s); return 0; }
    static const struct step system[]={
        {1,13,0,0},{1,18,0xe9,0}, // dead acute, e
        {1,18,'e',0},
        {1,13,0,0},{1,13,0xb4,0}, // the accent itself
        {1,13,0,0},{1,32,0,0},{1,32,'d',0}, // a sequence there is not types nothing
        {1,13,0,0},{1,14,0,1},{1,18,'e',0}, // Backspace takes back the dead key alone
        {1,14,8,0},
        {1,13,0,0},{4,0x110,0,0},{1,18,'e',0}, // a click in between
        {1,97,0,0},{1,24,0,0},{1,46,0xa9,0}, // Compose, o, c
    };
    bool ok=types(s,system,sizeof(system)/sizeof(*system),NULL);
    // With a preview: the marks. A key that does not fit, Backspace and a click end it, and a composed character needs no end.
    static const struct step shown[]={
        {1,13,0,0},{1,18,0xe9,0},
        {1,13,0,0},{1,32,0,0},
        {1,13,0,0},{1,14,0,1},{1,18,'e',0},
        {1,13,0,0},{4,0x110,0,0},{1,18,'e',0},
        {1,97,0,0},{1,24,0,0},{1,46,0xa9,0},
    };
    static const uint32_t previews[]={0xb4,0, 0xb4,ENDED, 0xb4,ENDED,0, 0xb4,ENDED,0, 0xb7,'o',0};
    s->compose_preview=true;
    ok=ok && types(s,shown,sizeof(shown)/sizeof(*shown),previews);
    // Turned off with a sequence shown, the sequence is gone too.
    static const struct step open[]={{1,13,0,0}},after[]={{1,18,'e',0}};
    static const uint32_t mark[]={0xb4};
    ok=ok && types(s,open,1,mark);
    pxui_drm_set_compose_preview(s,0);
    ok=ok && types(s,after,1,NULL);
    // A sequence of one's own, as ~/.XCompose writes them, may name text and no symbol, and more than a character.
    static const char own[]="<Multi_key> <s> <h> : \"\xf0\x9f\xa4\xb7\"\n<Multi_key> <s> <d> : \"m\xc3\xa9 2\"\n";
    struct xkb_compose_table *table=xkb_compose_table_new_from_buffer(s->ctx,own,sizeof(own)-1,"en_US.UTF-8",
        XKB_COMPOSE_FORMAT_TEXT_V1,XKB_COMPOSE_COMPILE_NO_FLAGS);
    xkb_compose_state_unref(s->compose);
    s->compose=table ? xkb_compose_state_new(table,XKB_COMPOSE_STATE_NO_FLAGS) : NULL;
    xkb_compose_table_unref(table);
    static const struct step one[]={{1,97,0,0},{1,31,0,0},{1,35,0x1f937,0}};
    ok=ok && s->compose && types(s,one,sizeof(one)/sizeof(*one),NULL);
    static const struct step several[]={{1,97,0,0},{1,31,0,0},{1,32,0,2}};
    char text[256];
    ok=ok && types(s,several,sizeof(several)/sizeof(*several),NULL) && pxui_drm_composed(s,text)==5 && !strcmp(text,"m\xc3\xa9 2");
    ok=ok && !pxui_drm_composed(s,text) && !*text;
    // Shown, its text is its end: no other comes before it.
    static const uint32_t shown_several[]={0xb7,'s',0};
    pxui_drm_set_compose_preview(s,1);
    ok=ok && types(s,several,sizeof(several)/sizeof(*several),shown_several) && pxui_drm_composed(s,text)==5;
    pxui_drm_close(s);
    return ok;
}
static void press(struct host *s,uint32_t code) {
    struct raw in={.kind=1,.code=code},got;
    for (uint32_t down=1;down<2;down--) {
        in.down=down;
        pthread_mutex_lock(&s->in); receive(s,&in); pthread_mutex_unlock(&s->in);
        pxui_drm_next(s,&got);
    }
}
// A key of the simulated keyboard; key 0 pulls one out.
void pxui_drm_test_key(struct host *s,uint32_t code,uint32_t down) {
    pthread_mutex_lock(&s->in);
    if (code) receive(s,&(struct raw){.kind=1,.code=code,.down=down,.us=pxui_drm_now()/1000});
    else s->unplugged++;
    pthread_mutex_unlock(&s->in);
}
// The keyboards' lights follow the locks: on a change alone, on a keyboard that comes later, and afresh after a pause.
int pxui_drm_test_lights(void) {
    struct host *s=pxui_drm_test_device();
    if (!s) return 0;
    fresh_keys(s);
    struct libinput_device *first=(void *)1,*second=(void *)2;
#define PLUG(call) (pthread_mutex_lock(&s->in),call,pthread_mutex_unlock(&s->in))
    PLUG(keyboard_added(s,first));
    int ok=s->keys && s->lit_times==1 && s->lit[0]==0;
    press(s,58);
    ok=ok && s->lit_times==2 && s->lit[0]==LIBINPUT_LED_CAPS_LOCK;
    press(s,30); press(s,42);
    ok=ok && s->lit_times==2;
    press(s,69);
    PLUG(keyboard_added(s,second));
    ok=ok && s->lit_times==4 && s->lit[1]==(LIBINPUT_LED_CAPS_LOCK|LIBINPUT_LED_NUM_LOCK) && s->lit[0]==s->lit[1];
    PLUG(device_removed(s,first));
    press(s,58);
    ok=ok && s->lit_times==5 && s->lit[1]==LIBINPUT_LED_NUM_LOCK;
    // Away and back: another session had the lights.
    pxui_drm_suspend(s,1);
    ok=ok && !s->keyboards[0] && !s->keyboards[1];
    pxui_drm_suspend(s,0);
    s->lit[0]=LIBINPUT_LED_SCROLL_LOCK;
    PLUG(keyboard_added(s,first));
    ok=ok && s->lit_times==6 && s->lit[0]==0;
    press(s,58);
    ok=ok && s->lit_times==7 && s->lit[0]==LIBINPUT_LED_CAPS_LOCK;
#undef PLUG
    pxui_drm_close(s);
    return ok;
}
// What is typed does not stay in the queue, once taken or once dropped.
int pxui_drm_test_wipe(void) {
    struct host *s=pxui_drm_test_device();
    if (!s || !(s->keys=xkb_state_new(s->map))) return 0;
    struct raw typed={.kind=1,.code=30,.down=1},got;
    pthread_mutex_lock(&s->in);
    receive(s,&typed); typed.down=0; receive(s,&typed);
    pthread_mutex_unlock(&s->in);
    int ok=pxui_drm_next(s,&got) && got.code==30 && pxui_drm_next(s,&got) && !got.down && !pxui_drm_next(s,&got);
    pthread_mutex_lock(&s->in);
    ok=ok && blank(s);
    receive(s,&typed);
    ok=ok && !blank(s);
    drop_input(s);
    ok=ok && blank(s) && !s->count;
    pthread_mutex_unlock(&s->in);
    pxui_drm_close(s);
    return ok;
}
#endif
// Exercise the real event decoder and atomic property layout without opening a device.
int pxui_drm_fake(int fd) {
    struct host s={.card.fd=fd,.tag=9,.pending=true};
    struct batch b={0};
    struct plane p={.id=2};
    for (int i=0;i<=H;i++) p.prop[i]=i+1;
    place(&b,&p,5,7,-4,1,640,480);
    if (b.used!=10 || b.values[FB]!=7 || b.values[SW]!=(640u<<16) || (int)b.values[X]!=-4) return 0;
    events(&s);
    return !s.pending && s.flips==1 && s.stamp==1000002000;
}


// Refuse ptys, inactive VTs and graphical sessions. Only modetest blocks signals in its supervisor.
struct console { int fd, keyboard; sigset_t saved; };
void pxui_drm_restore(struct console *c) {
    ioctl(c->fd,KDSETMODE,KD_TEXT);
    ioctl(c->fd,KDSKBMODE,c->keyboard);
    close(c->fd);
    sigprocmask(SIG_SETMASK,&c->saved,NULL);
    free(c);
}
struct console *pxui_drm_console(int supervised) {
    struct vt_stat vt;
    struct stat st;
    int mode,keyboard;
    if (fstat(0,&st) || major(st.st_rdev)!=4 || tcgetpgrp(0)!=getpgrp() ||
        ioctl(0,VT_GETSTATE,&vt) || minor(st.st_rdev)!=vt.v_active ||
        ioctl(0,KDGETMODE,&mode) || mode!=KD_TEXT || ioctl(0,KDGKBMODE,&keyboard)) return NULL;
    struct console *c=calloc(1,sizeof(*c));
    if (!c) return NULL;
    c->fd=fcntl(0,F_DUPFD_CLOEXEC,3); c->keyboard=keyboard;
    if (c->fd<0) { free(c); return NULL; }
    sigset_t blocked;
    sigemptyset(&blocked);
    sigaddset(&blocked,SIGINT); sigaddset(&blocked,SIGHUP); sigaddset(&blocked,SIGTERM);
    sigaddset(&blocked,SIGQUIT); sigaddset(&blocked,SIGTSTP);
    if (sigprocmask(SIG_BLOCK,supervised?&blocked:NULL,&c->saved)) { close(c->fd); free(c); return NULL; }
    if (ioctl(c->fd,KDSKBMODE,K_OFF) || ioctl(c->fd,KDSETMODE,KD_GRAPHICS)) {
        pxui_drm_restore(c); return NULL;
    }
    return c;
}
