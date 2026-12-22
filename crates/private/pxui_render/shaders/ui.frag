#version 450
#extension GL_EXT_samplerless_texture_functions : require
// pxui_render fragment stage. Line-for-line parallel with ui.metal (fragment half); layout in src/lib.rs.
// Rebuild ui.frag.spv with shaders/build.sh after editing. Output is straight (non-premultiplied) alpha.
layout(set = 0, binding = 2) uniform texture2D mask_tex;
layout(set = 0, binding = 3) uniform texture2D color_tex;
layout(set = 0, binding = 4) uniform sampler samp;
layout(set = 0, binding = 5) uniform texture2D atlas_tex;
layout(set = 0, binding = 6) uniform sampler smooth_samp;
layout(set = 0, binding = 7) uniform texture2D mask2_tex;
layout(set = 0, binding = 8) uniform texture2D color2_tex;
layout(location = 0) in vec4 v_pos;
layout(location = 1) flat in vec4 v_rect;
layout(location = 2) flat in vec4 v_radii;
layout(location = 3) flat in vec4 v_clip;
layout(location = 4) flat in vec4 v_vclip;
layout(location = 5) flat in vec4 v_color;
layout(location = 6) flat in vec4 v_color2;
layout(location = 7) flat in vec4 v_p0;
layout(location = 8) flat in vec4 v_p2;
layout(location = 9) flat in vec4 v_misc;
layout(location = 10) flat in uvec2 v_kf;
layout(location = 11) in vec2 v_tp;
layout(location = 12) flat in vec4 v_uvr;
layout(location = 0) out vec4 out_color;

const uint INSTANCE_CLIP = 256u, VIEW_CLIP = 512u, OPAQUE_INTERIOR = 1024u;
const uint RECT = 0u, MASK = 1u, IMAGE = 2u, SHADOW = 3u, LINE = 4u, ARC = 5u, CURVE = 6u, GRID = 7u, BORDER = 8u, TRIANGLE = 9u;
const uint INNER = 4u, ROUND = 8u;
const float TAU = 6.2831853;

float wrap(float x, float y) { return x - y * floor(x / y); }
float cover(float d, float px) { return clamp(0.5 - d / px, 0.0, 1.0); }
// radii are top-left, top-right, bottom-right, bottom-left (y down)
float sd_triangle(vec2 p,vec2 a,vec2 b,vec2 c) {
  vec2 e0=b-a,e1=c-b,e2=a-c;
  vec2 v0=p-a,v1=p-b,v2=p-c;
  vec2 q0=v0-e0*clamp(dot(v0,e0)/dot(e0,e0),0.0,1.0);
  vec2 q1=v1-e1*clamp(dot(v1,e1)/dot(e1,e1),0.0,1.0);
  vec2 q2=v2-e2*clamp(dot(v2,e2)/dot(e2,e2),0.0,1.0);
  float s=sign(e0.x*e2.y-e0.y*e2.x);
  vec2 d=min(min(vec2(dot(q0,q0),s*(v0.x*e0.y-v0.y*e0.x)),vec2(dot(q1,q1),s*(v1.x*e1.y-v1.y*e1.x))),vec2(dot(q2,q2),s*(v2.x*e2.y-v2.y*e2.x)));
  return -sqrt(d.x)*sign(d.y);
}
float sd_rect(vec2 p, vec4 r, vec4 radii) {
  vec2 half_ = (r.zw - r.xy) * 0.5;
  vec2 q = p - (r.xy + r.zw) * 0.5;
  float rad = q.x < 0.0 ? (q.y < 0.0 ? radii.x : radii.w) : (q.y < 0.0 ? radii.y : radii.z);
  rad = min(rad, min(half_.x, half_.y));
  vec2 d = abs(q) - half_ + rad;
  return length(max(d, 0.0)) + min(max(d.x, d.y), 0.0) - rad;
}
float erf_(float x) {
  float s = sign(x), a = abs(x);
  float t = 1.0 + (0.278393 + (0.230389 + 0.078108 * (a * a)) * a) * a;
  t *= t;
  return s - s / (t * t);
}
// coverage of a shape whose signed distance is d, blurred by a gaussian of deviation sigma
float blurred(float d, float sigma) { return 0.5 - 0.5 * erf_(d / (sigma * 1.4142136)); }
// straight-alpha top over bottom
vec4 over(vec4 top, vec4 bottom) {
  float a = top.a + bottom.a * (1.0 - top.a);
  if (a <= 0.0) return vec4(0.0);
  return vec4((top.rgb * top.a + bottom.rgb * bottom.a * (1.0 - top.a)) / a, a);
}
// premultiplied interpolation of two straight-alpha colours
vec4 mix_premul(vec4 a, vec4 b, float t) {
  vec4 m = mix(vec4(a.rgb * a.a, a.a), vec4(b.rgb * b.a, b.a), t);
  return m.a > 0.0 ? vec4(m.rgb / m.a, m.a) : vec4(0.0);
}
// signed distance to a stroke at arc length s and offset t from its centre line of length len;
// dash = (on, off, phase) in points, on = 0 is solid
float stroke(float s, float t, float len, float w, vec4 dash, bool round_) {
  float lo = 0.0, hi = len;
  float period = dash.x + dash.y;
  if (dash.x > 0.0 && period > 0.0) {
    float m = wrap(s + dash.z, period);
    if (m > dash.x + dash.y * 0.5) m -= period;
    lo = max(s - m, 0.0);
    hi = min(s - m + dash.x, len);
  }
  if (hi < lo) return 1e6;
  float da = max(lo - s, s - hi);
  return round_ ? length(vec2(max(da, 0.0), t)) - w * 0.5 : max(da, abs(t) - w * 0.5);
}
// distance to the quadratic bezier a-b-c (Inigo Quilez, MIT)
float sd_bezier(vec2 pos, vec2 A, vec2 B, vec2 C) {
  vec2 a = B - A, b = A - 2.0 * B + C, c = a * 2.0, d = A - pos;
  if (dot(b, b) < 1e-6) {
    vec2 e = C - A;
    return length(d + e * clamp(dot(-d, e) / max(dot(e, e), 1e-12), 0.0, 1.0));
  }
  float kk = 1.0 / dot(b, b);
  float kx = kk * dot(a, b);
  float ky = kk * (2.0 * dot(a, a) + dot(d, b)) / 3.0;
  float kz = kk * dot(d, a);
  float p = ky - kx * kx, p3 = p * p * p;
  float q = kx * (2.0 * kx * kx - 3.0 * ky) + kz;
  float h = q * q + 4.0 * p3;
  float res;
  if (h >= 0.0) {
    h = sqrt(h);
    vec2 x = (vec2(h, -h) - q) * 0.5;
    vec2 uv = sign(x) * pow(abs(x), vec2(1.0 / 3.0));
    float t = clamp(uv.x + uv.y - kx, 0.0, 1.0);
    vec2 e = d + (c + b * t) * t;
    res = dot(e, e);
  } else {
    float z = sqrt(-p);
    float v = acos(q / (p * z * 2.0)) / 3.0;
    float m = cos(v), n = sin(v) * 1.7320508;
    vec3 t = clamp(vec3(m + m, -n - m, n - m) * z - kx, 0.0, 1.0);
    vec2 e = d + (c + b * t.x) * t.x;
    res = dot(e, e);
    e = d + (c + b * t.y) * t.y;
    res = min(res, dot(e, e));
  }
  return sqrt(res);
}

void main() {
  vec2 p = v_pos.xy;
  uint kind = v_kf.x & 255u, flags = v_kf.y & 255u, ramp = v_kf.y >> 8u;
  if (kind == RECT && flags == 24u && v_misc.x == 0.0) {
    out_color = texelFetch(sampler2D(color_tex, samp), ivec2(gl_FragCoord.xy), 0);
    return;
  }
  bool instance_clip = (v_kf.x & INSTANCE_CLIP) != 0u;
  bool view_clip = (v_kf.x & VIEW_CLIP) != 0u;
  bool rounded_image = kind == IMAGE && dot(v_radii, vec4(1.0)) > 0.0;
  bool smooth_image = kind == IMAGE && (flags & 3u) == 1u;
  // Derivative branches depend only on flat values, and all run before the first discard.
  // Local points per pixel stay rotation invariant for analytic shapes and instance clips.
  vec2 pixel_dx = vec2(0.0), pixel_dy = vec2(0.0);
  float px = 1.0;
  if (instance_clip || (kind != MASK && kind != IMAGE) || rounded_image) {
    pixel_dx = dFdx(p);
    pixel_dy = dFdy(p);
    px = max(sqrt(0.5 * (dot(pixel_dx, pixel_dx) + dot(pixel_dy, pixel_dy))), 1e-4);
  }
  if ((v_kf.x & OPAQUE_INTERIOR) != 0u && all(greaterThanEqual(p, v_p0.xy)) && all(lessThanEqual(p, v_p0.zw))) {
    out_color = (flags & 8u) != 0u ? vec4(texelFetch(sampler2D(color_tex, samp), ivec2(0), 0).rgb, v_color.a) : v_color;
    return;
  }
  float clip_cov = 1.0;
  if (instance_clip) {
    clip_cov = cover(sd_rect(p, v_clip, vec4(v_misc.y)), px);
  }
  if (view_clip) {
    vec2 tx = ((v_kf.x & OPAQUE_INTERIOR) != 0u ? pixel_dx : dFdx(v_tp)), ty = ((v_kf.x & OPAQUE_INTERIOR) != 0u ? pixel_dy : dFdy(v_tp));
    float pxt = max(sqrt(0.5 * (dot(tx, tx) + dot(ty, ty))), 1e-4);
    clip_cov *= cover(sd_rect(v_tp, v_vclip, vec4(0.0)), pxt);
  }
  vec2 uv_dx = vec2(0.0), uv_dy = vec2(0.0);
  if (smooth_image) {
    uv_dx = dFdx(v_pos.zw);
    uv_dy = dFdy(v_pos.zw);
  }
  if (clip_cov <= 0.0) discard;
  vec4 col;
  if (kind == MASK) {
    float mask = (flags & 2u) != 0u ? textureLod(sampler2D(mask2_tex,samp),v_pos.zw,0.0).r : textureLod(sampler2D(mask_tex,samp),v_pos.zw,0.0).r;
    if ((flags & 16u) != 0u) {
      // light text: grow the ink by v_misc.w per neighbouring texel (vertically only from 16 to 20 ppem, in full from 20);
      // the quad is one pixel larger than the glyph, and taps outside its uv rect v_uvr are empty rather than another glyph's
      vec2 ts = 1.0 / vec2((flags & 2u) != 0u ? textureSize(sampler2D(mask2_tex,samp),0) : textureSize(sampler2D(mask_tex,samp),0));
      vec2 lo = v_uvr.xy, hi = v_uvr.zw;
      bool second = (flags & 2u) != 0u;
      vec2 u0 = v_pos.zw;
      float c = all(greaterThanEqual(u0, lo)) && all(lessThan(u0, hi)) ? mask : 0.0;
      vec4 n;
      vec2 t[4] = vec2[4](u0 - vec2(ts.x, 0.0), u0 + vec2(ts.x, 0.0), u0 - vec2(0.0, ts.y), u0 + vec2(0.0, ts.y));
      for (int k = 0; k < 4; k++) {
        float s = second ? textureLod(sampler2D(mask2_tex,samp),t[k],0.0).r : textureLod(sampler2D(mask_tex,samp),t[k],0.0).r;
        n[k] = all(greaterThanEqual(t[k], lo)) && all(lessThan(t[k], hi)) ? s : 0.0;
      }
      float vs = clamp((v_p0.x - 16.0) * 0.25, 0.0, 1.0);
      mask = min(1.0, c + v_misc.w * (max(n.x, n.y) + vs * max(n.z, n.w)));
    }
    col = vec4(v_color.rgb, v_color.a * mask);
  } else if (kind == IMAGE) {
    // SMOOTH (bit 0): a scaled picture, filtered linearly; glyphs and atlas images stay nearest
    // a minified smooth image samples its mip chain (a texture of one level stays at level 0)
    vec2 size = vec2(textureSize(sampler2D(color_tex, smooth_samp), 0)), tx = uv_dx * size, ty = uv_dy * size;
    float lod = max(0.0, 0.5 * log2(max(max(dot(tx, tx), dot(ty, ty)), 1e-8)));
    vec4 texel = (flags & 2u) != 0u ? textureLod(sampler2D(color2_tex,samp),v_pos.zw,0.0) : ((flags & 1u) != 0u ? textureLod(sampler2D(color_tex, smooth_samp), v_pos.zw, lod) : textureLod(sampler2D(color_tex, samp), v_pos.zw, 0.0));
    // PREMULTIPLIED (bit 2) texels go back to straight alpha, which the blend expects; OPAQUE (bit 3) ignores alpha
    if ((flags & 4u) != 0u) texel.rgb = min(texel.rgb / max(texel.a, 1e-4), vec3(1.0));
    if ((flags & 8u) != 0u) texel.a = 1.0;
    col = v_color * texel;
    if (rounded_image) col.a *= cover(sd_rect(p, v_rect, v_radii), px);
  } else if (kind == TRIANGLE) {
    col = vec4(v_color.rgb, v_color.a * cover(sd_triangle(p, v_rect.xy, v_rect.zw, v_p0.xy), px));
  } else if (kind == RECT) {
    float d = sd_rect(p, v_rect, v_radii);
    vec4 fill = v_color;
    if ((flags & 8u) != 0u) fill.rgb = texelFetch(sampler2D(color_tex, samp), ivec2(0), 0).rgb;
    uint grad = flags & 3u;
    if (grad != 0u) {
      vec2 size = max(v_rect.zw - v_rect.xy, vec2(1e-6));
      vec2 q = (p - v_rect.xy) / size;
      float t;
      if (grad == 1u) {
        vec2 e = v_p0.zw - v_p0.xy;
        t = dot(q - v_p0.xy, e) / max(dot(e, e), 1e-12);
      } else if (grad == 2u) {
        t = length((q - v_p0.xy) / max(v_p0.zw, vec2(1e-6)));
      } else {
        vec2 e = (q - v_p0.xy) * size;
        t = wrap(atan(e.y, e.x) / TAU - v_p0.z, 1.0);
      }
      t = clamp(t, 0.0, 1.0);
      fill = ramp != 0u ? texelFetch(atlas_tex, ivec2(int(t * 255.0 + 0.5), int(ramp) - 1), 0) : mix_premul(v_color, v_p2, t);
    }
    if (v_misc.x > 0.0) {
      float inner = d + v_misc.x;
      uint sides = flags >> 4u;  // top 1, right 2, bottom 4, left 8; 0 or 15 = all
      if (sides != 0u && sides != 15u) {
        vec4 s = vec4(float((sides >> 3u) & 1u), float(sides & 1u), -float((sides >> 1u) & 1u), -float((sides >> 2u) & 1u));
        inner = sd_rect(p, v_rect + s * v_misc.x, max(v_radii - v_misc.x, 0.0));
      }
      fill = over(vec4(v_color2.rgb, v_color2.a * (1.0 - cover(inner, px))), fill);
    }
    float coverage = cover(d, px);
    if ((flags & 4u) != 0u && dot(v_radii, vec4(1.0)) == 0.0 && v_misc.x == 0.0) {
      vec2 pixel = max(abs(pixel_dx) + abs(pixel_dy), vec2(1e-4));
      vec2 overlap = clamp(min(p + pixel * 0.5, v_rect.zw) - max(p - pixel * 0.5, v_rect.xy), vec2(0.0), pixel) / pixel;
      coverage = overlap.x * overlap.y;
    }
    col = vec4(fill.rgb, fill.a * coverage);
  } else if (kind == BORDER) {
    // widths (top, right, bottom, left) in p0; colours top, right, bottom (p2), left (kf.y). A pixel takes
    // the side it is nearest to per unit of that side's width: corners split on the CSS mitre line.
    vec4 w = v_p0;
    float d = sd_rect(p, v_rect, v_radii);
    vec4 inner_r = vec4(max(w.x, w.w), max(w.x, w.y), max(w.z, w.y), max(w.z, w.w));
    float id = sd_rect(p, v_rect + vec4(w.w, w.x, -w.y, -w.z), max(v_radii - inner_r, 0.0));
    vec4 e = vec4(p.y - v_rect.y, v_rect.z - p.x, v_rect.w - p.y, p.x - v_rect.x);
    vec4 rel = vec4(w.x > 0.0 ? e.x / w.x : 1e9, w.y > 0.0 ? e.y / w.y : 1e9, w.z > 0.0 ? e.z / w.z : 1e9, w.w > 0.0 ? e.w / w.w : 1e9);
    vec4 c = v_color;
    float best = rel.x;
    if (rel.y < best) { best = rel.y; c = v_color2; }
    if (rel.z < best) { best = rel.z; c = v_p2; }
    if (rel.w < best) { c = unpackUnorm4x8(v_kf.y); }
    col = vec4(c.rgb, c.a * cover(d, px) * (1.0 - cover(id, px)));
  } else if (kind == GRID) {
    // the box (v_rect) the quad of a rect instance would cover, under the grid's single triangle
    if (p.x < v_rect.x || p.y < v_rect.y || p.x >= v_rect.z || p.y >= v_rect.w) discard;
    // the dot nearest p: one of the four around its cell (dots at origin + i * spacing, `dot` wide)
    vec2 cell = floor((p - v_p0.xy) / v_p2.x);
    float d = 1e6;
    for (int k = 0; k < 4; k++) {
      vec2 at = v_p0.xy + (cell + vec2(float(k & 1), float(k >> 1))) * v_p2.x;
      d = min(d, sd_rect(p, vec4(at, at + v_p2.y), vec4(0.0)));
    }
    col = vec4(v_color.rgb, v_color.a * cover(d, px));
  } else if (kind == SHADOW) {
    float sigma = sqrt(v_p0.z * v_p0.z + 0.25 * px * px);
    vec4 shape = v_rect + v_p0.xyxy;
    if ((flags & INNER) == 0u) {
      float d = sd_rect(p, shape + vec4(-v_p0.w, -v_p0.w, v_p0.w, v_p0.w), max(v_radii + v_p0.w, 0.0));
      col = vec4(v_color.rgb, v_color.a * blurred(d, sigma));
    } else {
      float d = sd_rect(p, shape + vec4(v_p0.w, v_p0.w, -v_p0.w, -v_p0.w), max(v_radii - v_p0.w, 0.0));
      col = vec4(v_color.rgb, v_color.a * cover(sd_rect(p, v_rect, v_radii), px) * (1.0 - blurred(d, sigma)));
    }
  } else {
    bool round_ = (flags & ROUND) != 0u;
    float w = v_misc.x;
    float d;
    if (kind == LINE) {
      vec2 e = v_rect.zw - v_rect.xy;
      float len = length(e);
      vec2 dir = len > 1e-6 ? e / len : vec2(1.0, 0.0);
      vec2 q = p - v_rect.xy;
      d = stroke(dot(q, dir), dot(q, vec2(-dir.y, dir.x)), len, w, v_p2, round_);
    } else if (kind == ARC) {
      vec2 q = p - v_rect.xy;
      float sweep = abs(v_p0.y);
      float ang = atan(q.y, q.x) - v_p0.x;
      if (v_p0.y < 0.0) ang = -ang;
      ang = wrap(ang, TAU);
      if (ang > sweep + (TAU - sweep) * 0.5) ang -= TAU;
      d = stroke(ang * v_rect.z, length(q) - v_rect.z, sweep * v_rect.z, w, v_p2, round_);
    } else {
      d = sd_bezier(p, v_rect.xy, v_p0.xy, v_rect.zw) - w * 0.5;
    }
    col = vec4(v_color.rgb, v_color.a * cover(d, px));
  }
  out_color = vec4(col.rgb, col.a * clip_cov * v_misc.z);
}
