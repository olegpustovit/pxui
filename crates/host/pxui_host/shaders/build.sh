#!/bin/sh
# Regenerate the checked-in SPIR-V after editing the GLSL (needs glslangValidator and spirv-val).
set -e
cd "$(dirname "$0")"
for stage in vert frag; do
  glslangValidator -V --target-env vulkan1.1 -o nv12.$stage.spv nv12.$stage
  spirv-val --target-env vulkan1.1 nv12.$stage.spv
done
