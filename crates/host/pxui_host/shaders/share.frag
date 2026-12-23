#version 450
layout(set=0,binding=1) uniform texture2D picture;
layout(set=0,binding=2) uniform sampler samp;
layout(location=0) in vec2 texel;
layout(location=1) flat in float opaque;
layout(location=0) out vec4 color;
void main() {
    vec2 uv = texel / vec2(textureSize(sampler2D(picture,samp),0));
    color = textureLod(sampler2D(picture,samp), uv, 0);
    if (opaque > 0) color.a = 1;
}
