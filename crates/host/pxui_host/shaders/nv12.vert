#version 450
// A triangle that covers the target; nv12.frag works from the pixel's position alone.
void main() { gl_Position = vec4(float((gl_VertexIndex << 1) & 2) * 2.0 - 1.0, float(gl_VertexIndex & 2) * 2.0 - 1.0, 0.0, 1.0); }
