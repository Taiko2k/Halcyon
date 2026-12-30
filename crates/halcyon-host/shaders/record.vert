#version 460
#include "common.glsl"
// Records: model = size, turn, place. The colour says how it is: see record.frag.

layout(location = 0) in vec3 a_pos;
layout(location = 1) in vec3 a_normal;
layout(location = 2) in vec2 a_uv;
layout(location = 3) in uint a_part;

layout(location = 0) out vec3 v_pos;
layout(location = 1) out vec3 v_normal;
layout(location = 2) out vec2 v_uv;
layout(location = 3) flat out uint v_part;
layout(location = 4) flat out vec3 v_eye;

void main() {
    vec4 p = pc.model * vec4(a_pos, 1.0);
    v_pos = p.xyz;
    v_normal = normalize(mat3(pc.model) * a_normal);
    v_uv = a_uv;
    v_part = a_part;
    v_eye = frame.cam_pos[gl_ViewIndex].xyz;
    gl_Position = frame.view_proj[gl_ViewIndex] * p;
}
