#version 450
// Video to RGB: limited range, BT.709 from 720 lines up and BT.601 below, which is what a player that says nothing means.
layout(set = 0, binding = 1) uniform texture2D luma;
layout(set = 0, binding = 2) uniform texture2D chroma;
layout(set = 0, binding = 3) uniform sampler samp;
layout(location = 0) flat in float scale;
layout(location = 0) out vec4 out_color;

void main() {
  float y = (texelFetch(sampler2D(luma, samp), ivec2(gl_FragCoord.xy), 0).r * scale - 16.0) / 219.0;
  // A colour sample sits on every second pixel's column, between two rows.
  vec2 at = vec2(gl_FragCoord.x * 0.5 + 0.25, gl_FragCoord.y * 0.5) / vec2(textureSize(sampler2D(chroma, samp), 0));
  vec2 c = (textureLod(sampler2D(chroma, samp), at, 0.0).rg * scale - 128.0) / 224.0;
  vec2 k = textureSize(sampler2D(luma, samp), 0).y >= 720 ? vec2(0.2126, 0.0722) : vec2(0.299, 0.114);
  float r = y + 2.0 * (1.0 - k.x) * c.y;
  float b = y + 2.0 * (1.0 - k.y) * c.x;
  float g = (y - k.x * r - k.y * b) / (1.0 - k.x - k.y);
  out_color = vec4(clamp(vec3(r, g, b), 0.0, 1.0), 1.0);
}
