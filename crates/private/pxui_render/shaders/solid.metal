#include <metal_stdlib>
using namespace metal;

// A run of whole-device-pixel opaque rectangles in the root view.
struct Inst { float4 rect; uint4 a; uint4 b; uint4 c; };
struct VOut {
  float4 position [[position]];
  float4 color [[flat]];
};
vertex VOut solid_vertex(uint vid [[vertex_id]], uint iid [[instance_id]],
                         device const Inst* instances [[buffer(0)]], device const float4* globals [[buffer(1)]]) {
  Inst i = instances[iid];
  float2 corner = float2(vid & 1u, vid >> 1u);
  float2 p = mix(i.rect.xy, i.rect.zw, corner);
  return {float4(p.x / globals[0].x * 2.0 - 1.0, 1.0 - p.y / globals[0].y * 2.0, 0.0, 1.0),
          unpack_unorm4x8_to_float(i.a.z)};
}
fragment float4 solid_fragment(VOut in [[stage_in]]) { return in.color; }
