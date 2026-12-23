#version 450
// A triangle that covers the target; nv12.frag works from the pixel's position. The second three vertices are for P010.
layout(location = 0) flat out float scale;
void main() {
  int i = gl_VertexIndex % 3;
  scale = gl_VertexIndex < 3 ? 255.0 : 65535.0 / 256.0; // a whole sample in eight-bit steps
  gl_Position = vec4(float((i << 1) & 2) * 2.0 - 1.0, float(i & 2) * 2.0 - 1.0, 0.0, 1.0);
}
