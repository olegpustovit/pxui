#version 450
// pxui_render vertex stage. Line-for-line parallel with ui.metal (vertex half); layout in src/lib.rs.
// Rebuild ui.vert.spv with shaders/build.sh after editing.
struct Inst { vec4 rect; uvec4 a; uvec4 b; uvec4 c; };
layout(std430, set = 0, binding = 0) readonly buffer Instances { Inst inst[]; };
layout(std430, set = 0, binding = 1) readonly buffer Globals { vec4 g[]; };
layout(location = 0) out vec4 v_pos;
layout(location = 1) flat out vec4 v_rect;
layout(location = 2) flat out vec4 v_radii;
layout(location = 3) flat out vec4 v_clip;
layout(location = 4) flat out vec4 v_vclip;
layout(location = 5) flat out vec4 v_color;
layout(location = 6) flat out vec4 v_color2;
layout(location = 7) flat out vec4 v_p0;
layout(location = 8) flat out vec4 v_p2;
layout(location = 9) flat out vec4 v_misc;
layout(location = 10) flat out uvec2 v_kf;
layout(location = 11) out vec2 v_tp;
layout(location = 12) flat out vec4 v_uvr;

// Light text (Apple raster, flags bit 4 on a MASK): CoreText thickens light-on-dark stems. extra.x/y are the
// glyph's ppem and device scale (halves); the quad grows one pixel for the grown ink and v_misc.w is the
// extra coverage per neighbouring texel: round(4 * linear Rec.709 luminance) levels of 0.0025 * ppem,
// within 0.33 px less the base dilation (0.006 * ppem, baked into the mask).
const uint LIGHT = 16u;
float light_extra(vec3 srgb, float ppem) {
  vec3 lin = mix(pow((srgb + 0.055) / 1.055, vec3(2.4)), srgb / 12.92, lessThanEqual(srgb, vec3(0.04045)));
  float level = floor(4.0 * dot(lin, vec3(0.2126, 0.7152, 0.0722)) + 0.5);
  return min(0.0025 * ppem * level, max(0.33 - 0.006 * ppem, 0.0));
}
const uint INSTANCE_CLIP = 256u, VIEW_CLIP = 512u, OPAQUE_INTERIOR = 1024u;
const uint RECT = 0u, MASK = 1u, IMAGE = 2u, SHADOW = 3u, LINE = 4u, ARC = 5u, CURVE = 6u, GRID = 7u, BORDER = 8u, TRIANGLE = 9u;
const uint INNER = 4u, PIXELS = 16u;
const float SLIVER = 1.0 / 256.0;  // of a pixel: too little to see, more than points * scale is off by
const vec2 CORNERS[6] = vec2[6](vec2(0, 0), vec2(1, 0), vec2(0, 1), vec2(0, 1), vec2(1, 0), vec2(1, 1));

vec2 i16x2(uint w) { return vec2(float(int(w << 16) >> 16), float(int(w) >> 16)); }

void main() {
  Inst I = inst[gl_InstanceIndex + floatBitsToUint(g[0].z)];  // g[0].z: first instance of this draw (retained layers)
  vec2 c = CORNERS[gl_VertexIndex];
  uint kind = (I.c.x >> 16) & 255u;
  uint flags = I.c.x >> 24;
  uint view = I.c.y & 65535u;
  vec4 va = g[1u + 4u * view];
  vec4 vclip = g[2u + 4u * view];
  vec4 vm = g[3u + 4u * view];
  vec2 piv = g[4u + 4u * view].xy;
  vec2 off = va.xy;
  // quad padding in local units: 1 target pixel of anti-aliasing margin even when the view shrinks
  float pad = max(1.0, 1.0 / max(va.w * sqrt(abs(vm.x * vm.w - vm.y * vm.z)), 1e-3));
  float width = unpackHalf2x16(I.c.x).x;
  vec4 r = I.rect + (kind == ARC ? vec4(off, 0.0, 0.0) : off.xyxy);
  float whole = 0.0;
  if (kind == IMAGE && (flags & PIXELS) != 0u) {
    // one texel per device pixel, within the pixels its box touches; filtered when the view scales or turns it
    float s = abs(g[0].w);
    if (s > 0.0 && va.w == 1.0 && all(equal(vm, vec4(1.0, 0.0, 0.0, 1.0)))) {
      vec2 size = floor((I.rect.zw - I.rect.xy) * s + 0.5);
      r.xy = min(floor(r.xy * s + 0.5), ceil(r.zw * s - SLIVER) - size) / s;
      r.zw = r.xy + size / s;
      whole = s;
    } else {
      flags |= 1u;
    }
  }
  vec4 p0 = (kind == ARC || kind == CURVE || kind == TRIANGLE || kind == GRID) ? vec4(uintBitsToFloat(I.c.zw), 0.0, 0.0) : vec4(unpackHalf2x16(I.c.z), unpackHalf2x16(I.c.w));
  if (kind == CURVE || kind == TRIANGLE || kind == GRID) p0.xy += off;
  vec4 p2 = kind == GRID ? vec4(uintBitsToFloat(I.b.xy), 0.0, 0.0) : (kind == RECT || kind == BORDER) ? unpackUnorm4x8(I.b.x) : vec4(unpackHalf2x16(I.b.x), unpackHalf2x16(I.b.y));
  float h = width * 0.5 + pad;
  vec2 p;
  if (kind == LINE) {
    vec2 d = r.zw - r.xy;
    float len = length(d);
    vec2 dir = len > 1e-6 ? d / len : vec2(1.0, 0.0);
    vec2 n = vec2(-dir.y, dir.x);
    p = mix(r.xy - dir * h, r.zw + dir * h, c.x) + n * ((c.y * 2.0 - 1.0) * h);
  } else {
    vec4 box = r;
    if (kind == ARC) box = vec4(r.xy - (r.z + h), r.xy + (r.z + h));
    if (kind == MASK && (flags & LIGHT) != 0u) box = r + vec4(-1.0, -1.0, 1.0, 1.0) / max(p0.y, 1.0);
    if (kind == CURVE || kind == TRIANGLE) box = vec4(min(min(r.xy, r.zw), p0.xy) - h, max(max(r.xy, r.zw), p0.xy) + h);
    if (kind == RECT || kind == SHADOW || kind == GRID || kind == BORDER) box = r + vec4(-pad, -pad, pad, pad);
    if (kind == SHADOW && (flags & INNER) == 0u) box = r + p0.xyxy + vec4(-1.0, -1.0, 1.0, 1.0) * (p0.w + 3.0 * p0.z + pad);
    p = mix(box.xy, box.zw, c);
    // a grid is one triangle over its box (the second is empty): two triangles' shared diagonal through the
    // dots would interpolate the position differently on each side (lavapipe: 0.06 points), so the dots it
    // crosses differ; the fragment stage keeps the box
    if (kind == GRID) p = gl_VertexIndex < 3 ? mix(box.xy, box.zw, 2.0 * c) : box.xy;
    if (kind == GRID) r = box;
  }
  vec2 uv0 = unpackUnorm2x16(I.b.x), uv1 = unpackUnorm2x16(I.b.y);
  // a light quad is one pixel larger than its glyph: extend the uv the same way (the fragment zeroes what is outside)
  vec2 uv = (kind == MASK && (flags & LIGHT) != 0u) ? mix(uv0, uv1, (p - r.xy) / max(r.zw - r.xy, vec2(1e-6))) : mix(uv0, uv1, c);
  vec2 t = p - piv;
  t = piv + va.w * vec2(vm.x * t.x + vm.y * t.y, vm.z * t.x + vm.w * t.y);
  gl_Position = vec4(t.x / g[0].x * 2.0 - 1.0, 1.0 - t.y / g[0].y * 2.0, 0.0, 1.0);
  v_tp = t;
  v_pos = vec4(p, uv);
  v_rect = r;
  v_radii = vec4(unpackHalf2x16(I.b.z), unpackHalf2x16(I.b.w));
  v_clip = vec4(i16x2(I.a.x), i16x2(I.a.y)) + off.xyxy;
  v_vclip = vclip;
  if (whole > 0.0) {
    // no clip leaves part of a pixel
    v_clip = vec4(floor(v_clip.xy * whole + SLIVER), ceil(v_clip.zw * whole - SLIVER)) / whole;
    v_vclip = vec4(floor(vclip.xy * whole + SLIVER), ceil(vclip.zw * whole - SLIVER)) / whole;
  }
  v_color = unpackUnorm4x8(I.a.z);
  v_color2 = unpackUnorm4x8(I.a.w);
  v_p0 = p0;
  v_p2 = p2;
  v_uvr = vec4(uv0, uv1);
  v_misc = vec4(width, unpackHalf2x16(I.c.y).y, va.z, (kind == MASK && (flags & LIGHT) != 0u) ? light_extra(unpackUnorm4x8(I.a.z).rgb, p0.x) : 0.0);
  // Pack clip presence before adding the view offset to the instance's whole-i16-range sentinel.
  bool legacy = g[0].w == 0.0;
  uint clips = (legacy || I.a.x != 0x80008000u || I.a.y != 0x7fff7fffu || (I.c.y & 0x7fff0000u) != 0u ? INSTANCE_CLIP : 0u)
             | (legacy || any(notEqual(vclip, vec4(-32768.0, -32768.0, 32767.0, 32767.0))) ? VIEW_CLIP : 0u);
  if (g[0].w > 0.0 && kind == RECT && (flags & 3u) == 0u && I.a.z >> 24u == 255u &&
      va.z == 1.0 && va.w == 1.0 && all(equal(vm, vec4(1.0, 0.0, 0.0, 1.0))) && all(equal(piv, vec2(0.0)))) {
    // At 1x and 2x this quad extends one point past the fill. Keep another
    // point for clip AA so every fragment has unit instance-clip coverage.
    if ((clips & INSTANCE_CLIP) != 0u && (g[0].w == 1.0 || g[0].w == 2.0) &&
        I.c.x == 0u && I.b.z == 0u && I.b.w == 0u && (I.c.y & 0x7fff0000u) == 0u &&
        all(greaterThan(r.zw, r.xy)) &&
        all(greaterThanEqual(r.xy, v_clip.xy + 2.0)) && all(greaterThanEqual(v_clip.zw - 2.0, r.zw))) {
      clips &= ~INSTANCE_CLIP;
    }
    // The interior is inset beyond both the antialiased edge and any border.
    float pixel = max(1.0 / g[0].w, 1e-4);
    vec4 radius = v_radii;
    float inset = pixel + max(0.0, width) + max(0.0, max(max(radius.x, radius.y), max(radius.z, radius.w)));
    vec4 inside = r + vec4(inset, inset, -inset, -inset);
    if ((clips & INSTANCE_CLIP) != 0u) {
      float edge = pixel + max(0.0, v_misc.y);
      vec4 clip = v_clip + vec4(edge, edge, -edge, -edge);
      inside = vec4(max(inside.xy, clip.xy), min(inside.zw, clip.zw));
    }
    if ((clips & VIEW_CLIP) != 0u) {
      vec4 clip = vclip + vec4(pixel, pixel, -pixel, -pixel);
      inside = vec4(max(inside.xy, clip.xy), min(inside.zw, clip.zw));
    }
    v_p0 = inside;
    clips |= OPAQUE_INTERIOR;
  }
  v_kf = uvec2(kind | clips, kind == BORDER ? I.b.y : flags | (kind == RECT ? I.b.y << 8u : 0u));  // rect: gradient ramp row + 1 above the flags; border: the left colour
}
