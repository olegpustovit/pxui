#define _GNU_SOURCE
#include <errno.h>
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

#define COUNT(a) (sizeof(a)/sizeof((a)[0]))
enum { FB, CRTC, SX, SY, SW, SH, X, Y, W, H, IN, DAMAGE, FORMATS, TYPE, NPROP };
static const char *names[NPROP] = {"FB_ID","CRTC_ID","SRC_X","SRC_Y","SRC_W","SRC_H",
    "CRTC_X","CRTC_Y","CRTC_W","CRTC_H","IN_FENCE_FD","FB_DAMAGE_CLIPS","IN_FORMATS","type"};
struct plane { uint32_t id, prop[NPROP]; uint64_t old[NPROP]; };
struct output {
    uint32_t conn, route, crtc, active, mode, out, vrr;
    bool capable;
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

static bool discover(int fd, struct output *o) {
    if (drmSetClientCap(fd,DRM_CLIENT_CAP_ATOMIC,1)) return false;
    drmModeResPtr r=drmModeGetResources(fd);
    if (!r) return false;
    bool ok=false;
    for (int i=0;i<r->count_connectors && !ok;i++) {
        drmModeConnectorPtr c=drmModeGetConnectorCurrent(fd,r->connectors[i]);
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
                *o=(struct output){.conn=c->connector_id,.route=route,.crtc=id,.timing=c->modes[mode],.capable=cap};
                uint64_t busy=0;
                o->active=property(fd,id,DRM_MODE_OBJECT_CRTC,"ACTIVE",&busy);
                if (busy && !current) continue;
                o->mode=property(fd,id,DRM_MODE_OBJECT_CRTC,"MODE_ID",NULL);
                o->out=property(fd,id,DRM_MODE_OBJECT_CRTC,"OUT_FENCE_PTR",NULL);
                o->vrr=property(fd,id,DRM_MODE_OBJECT_CRTC,"VRR_ENABLED",NULL);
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

int pd_probe(int card,int render) {
    struct output o={0};
    if (card<0) { o.timing.hdisplay=3840; o.timing.vdisplay=2160; }
    else if (!discover(card,&o)) return 1;
    else
    fprintf(stderr,"%s@%u crtc=%u primary=%u cursor=%u overlay=%u modifiers=%u in=%u out=%u damage=%u vrr=%d\n",
        o.timing.name,o.timing.vrefresh,o.crtc,o.primary.id,o.cursor.id,o.overlay.id,o.count,
        o.primary.prop[IN],o.out,o.primary.prop[DAMAGE],o.capable && o.vrr);
    struct gbm_device *dev=gbm_create_device(render);
    if (!dev) return 2;
    struct gbm_bo *bo=allocate(dev,&o);
    int handle=bo ? gbm_bo_get_fd(bo) : -1;
    if (bo) {
        fprintf(stderr,"%s pitch=%u modifier=%#llx planes=%d\n",gbm_device_get_backend_name(dev),gbm_bo_get_stride(bo),
            (unsigned long long)gbm_bo_get_modifier(bo),gbm_bo_get_plane_count(bo));
        gbm_bo_destroy(bo);
    }
    if (handle>=0) close(handle);
    gbm_device_destroy(dev);
    return handle>=0 ? 0 : 3;
}

int pd_choices(void) {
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
