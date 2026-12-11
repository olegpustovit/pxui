#include <metal_stdlib>
#include <metal_raytracing>
using namespace metal;
using namespace raytracing;
// Matches MTLAccelerationStructureUserIDInstanceDescriptor (17 four-byte words).
struct NativeInstance {
  packed_float3 columns[4];
  uint options, mask, function_table_offset, blas_index, user_id;
};
static_assert(sizeof(NativeInstance) == 68, "Metal instance ABI");
kernel void write_native_instances(device NativeInstance *records [[buffer(0)]],
                                   constant float &shift [[buffer(1)]],
                                   uint i [[thread_position_in_grid]]) {
  records[i] = {{packed_float3(1, 0, 0), packed_float3(0, 1, 0), packed_float3(0, 0, 1),
                 packed_float3(float(i) * 8 + shift, 0, 0)}, 0, 255, 0, 0, i + 7};
}
struct Hit { uint hit; uint primitive; uint instance; float t; float2 barycentrics; };
kernel void trace(primitive_acceleration_structure scene [[buffer(0)]], device const float4 *rays [[buffer(1)]], device Hit *hits [[buffer(2)]], uint i [[thread_position_in_grid]]) { ray r(rays[i*2].xyz, rays[i*2+1].xyz, 0.001f, 100.0f); intersector<triangle_data> isect; isect.assume_geometry_type(geometry_type::triangle); auto h = isect.intersect(r, scene); bool hit = h.type == intersection_type::triangle; hits[i].hit = hit ? 1u : 0u; hits[i].primitive = hit ? h.primitive_id : 0u; hits[i].instance = 0u; hits[i].t = hit ? h.distance : 0.0f; hits[i].barycentrics = hit ? h.triangle_barycentric_coord : float2(0.0f); }
kernel void trace_instances(instance_acceleration_structure scene [[buffer(0)]], device const float4 *rays [[buffer(1)]], device Hit *hits [[buffer(2)]], uint i [[thread_position_in_grid]]) { ray r(rays[i*2].xyz, rays[i*2+1].xyz, 0.001f, 100.0f); intersector<triangle_data, instancing> isect; isect.assume_geometry_type(geometry_type::triangle); auto h = isect.intersect(r, scene); bool hit = h.type == intersection_type::triangle; hits[i].hit = hit ? 1u : 0u; hits[i].primitive = hit ? h.primitive_id : 0u; hits[i].instance = hit ? h.instance_id : 0u; hits[i].t = hit ? h.distance : 0.0f; hits[i].barycentrics = hit ? h.triangle_barycentric_coord : float2(0.0f); }
