#version 450
// A run of whole-device-pixel opaque rectangles in the root view.
struct Inst { vec4 rect; uvec4 a; uvec4 b; uvec4 c; };
layout(std430, set = 0, binding = 0) readonly buffer Instances { Inst instances[]; };
layout(std430, set = 0, binding = 1) readonly buffer Globals { vec4 globals[]; };
layout(location = 0) flat out vec4 color;

void main() {
  Inst i = instances[gl_InstanceIndex];
  vec2 corner = vec2(gl_VertexIndex & 1, gl_VertexIndex >> 1);
  vec2 p = mix(i.rect.xy, i.rect.zw, corner);
  gl_Position = vec4(p.x / globals[0].x * 2.0 - 1.0, 1.0 - p.y / globals[0].y * 2.0, 0.0, 1.0);
  color = unpackUnorm4x8(i.a.z);
}
