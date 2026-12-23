#!/bin/sh
# Regenerate the checked-in SPIR-V after editing the GLSL (needs glslangValidator and spirv-val).
set -e
cd "$(dirname "$0")"
for shader in nv12 share; do
for stage in vert frag; do
  glslangValidator -V --target-env vulkan1.1 -o $shader.$stage.spv $shader.$stage
  spirv-val --target-env vulkan1.1 $shader.$stage.spv
done
done
