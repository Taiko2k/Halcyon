#version 460
#include "common.glsl"
// A record in its sleeve: matt card with the cover on the front. pc.color: aimed at (0..1), playing
// (0..1), it has a cover, and a number of its own (0..1).
layout(set = 1, binding = 0) uniform sampler2D cover;

layout(location = 0) in vec3 v_pos;
layout(location = 1) in vec3 v_normal;
layout(location = 2) in vec2 v_uv;
layout(location = 3) flat in uint v_part;
layout(location = 4) flat in vec3 v_eye;

layout(location = 0) out vec4 o;   // premultiplied: opaque

const uint FRONT = 0u, BACK = 1u, SPINE = 2u;
const vec3 LIGHT = vec3(-0.4304, 0.7652, 0.4783);
const vec3 LILAC = vec3(0.479, 0.314, 0.956);      // #B898FA, linear
const vec3 CARD = vec3(0.016, 0.015, 0.019);       // a sleeve without a cover
const float AMBIENT = 0.42, DIFFUSE = 0.50;
const float WEAR = 0.010;                          // the worn edge, of the width

float hash(vec2 p) { return fract(sin(dot(p, vec2(127.1, 311.7))) * 43758.5453); }

float noise(vec2 p) {
    vec2 i = floor(p), f = fract(p);
    f = f * f * (3.0 - 2.0 * f);
    return mix(mix(hash(i), hash(i + vec2(1, 0)), f.x), mix(hash(i + vec2(0, 1)), hash(i + vec2(1, 1)), f.x), f.y);
}

// The label of a record, for a sleeve without a cover.
vec3 blank(vec2 uv, float own) {
    float r = length(uv - 0.5), px = fwidth(r);
    float disc = 1.0 - smoothstep(0.36 - px, 0.36 + px, r);
    float label = 1.0 - smoothstep(0.125 - px, 0.125 + px, r);
    float hole = 1.0 - smoothstep(0.012 - px, 0.012 + px, r);
    vec3 tint = mix(LILAC, vec3(0.80, 0.28, 0.50), own) * 0.30;
    vec3 c = mix(CARD, CARD * 0.35, disc);
    return mix(mix(c, tint, label), CARD, hole);
}

void main() {
    bool has = pc.color.z > 0.5;
    float lit = pc.color.x, playing = pc.color.y, own = pc.color.w;
    vec3 mean = has ? textureLod(cover, vec2(0.5), 16.0).rgb : CARD * 2.0;
    vec3 c;
    if (v_part == FRONT) {
        c = has ? texture(cover, v_uv).rgb : blank(v_uv, own);
    } else if (v_part == BACK) {
        // The colours of the front, dark, with a small picture of it.
        c = mix(mean * 0.35, CARD, 0.45);
        vec2 at = (v_uv - vec2(0.09)) / 0.36;
        if (has && all(greaterThan(at, vec2(0.0))) && all(lessThan(at, vec2(1.0)))) c = textureGrad(cover, at, dFdx(v_uv) / 0.36, dFdy(v_uv) / 0.36).rgb;
    } else if (v_part == SPINE) {
        c = mean * 0.55 + 0.01;
    } else {
        c = vec3(0.30, 0.28, 0.27);   // cut card
    }
    if (v_part <= BACK) {
        // Paler where it was often touched: at the edges, more at the corners, and faintly around the
        // disc inside.
        vec2 in_ = min(v_uv, 1.0 - v_uv);
        float edge = min(in_.x, in_.y), corner = in_.x + in_.y;
        float seen = 1.0 - smoothstep(0.002, 0.008, fwidth(v_uv.x));   // too fine from afar
        float rough = noise(v_uv * 60.0 + own * 91.0);
        float worn = (1.0 - smoothstep(0.0, WEAR * (0.4 + rough), edge)) * 0.45 + (1.0 - smoothstep(0.0, 0.035, corner)) * 0.5 * rough;
        float ring = smoothstep(0.012, 0.0, abs(length(v_uv - 0.5) - 0.465)) * 0.05 * rough;
        c = mix(c, vec3(0.42, 0.40, 0.38), clamp(worn + ring, 0.0, 0.6) * seen);
    }

    vec3 n = normalize(v_normal), v = normalize(v_eye - v_pos);
    float light = AMBIENT + DIFFUSE * max(dot(n, LIGHT), 0.0) + 0.10 * max(n.y, 0.0);
    float sheen = 0.05 * pow(max(dot(n, normalize(v + LIGHT)), 0.0), 24.0);
    // In the hand one wants to see the picture as it is.
    c = c * mix(light, 1.0, 0.35 * lit) + sheen;

    // A lilac frame while it is aimed at, and a calmer one while it plays.
    vec2 in_ = min(v_uv, 1.0 - v_uv);
    float edge = v_part <= BACK ? min(in_.x, in_.y) : 0.0;
    float px = max(fwidth(edge), 1e-5);
    float frame_ = 1.0 - smoothstep(0.011 - px, 0.011 + px, edge);
    float halo = exp(-edge * 34.0) * 0.30;
    c = mix(c, LILAC * 1.05, clamp(max(lit * frame_, playing * frame_ * 0.8), 0.0, 1.0));
    c += LILAC * halo * max(lit * 0.6, playing);
    o = vec4(c, 1.0);
}
