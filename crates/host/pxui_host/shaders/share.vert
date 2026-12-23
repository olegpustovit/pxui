#version 450
// Each layer has a destination in clip coordinates and a crop in texels.
struct Layer { vec4 dest; vec4 src; vec4 flags; };
layout(set=0, binding=0, std140) uniform View { Layer layers[128]; };
layout(location=0) out vec2 texel;
layout(location=1) flat out float opaque;
void main() {
    Layer layer = layers[gl_VertexIndex / 6];
    int i = int[](0,1,2,2,1,3)[gl_VertexIndex % 6];
    vec2 corner = vec2(i & 1, i >> 1);
    gl_Position = vec4(layer.dest.xy + layer.dest.zw * corner, 0, 1);
    texel = layer.src.xy + layer.src.zw * corner;
    opaque = layer.flags.x;
}
