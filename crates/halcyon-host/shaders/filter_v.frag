#version 460
#include "filter.glsl"

layout(location = 0) out vec4 o;   // *_SRGB attachment: premultiplied, linear in, encoded by HW

float sd_round_rect(vec2 p, vec2 half_size, float r) {
    vec2 q = abs(p) - half_size + vec2(r);
    return length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - r;
}

// The shadow and the faint edge light around a window, premultiplied. The same maths as halcyon-ui's
// blurred shadows and borders (ui.frag), so that both look alike. `p` is from the window's centre.
const float SHADOW_DROP = 12.0;    // mm
const float SHADOW_SIGMA = 10.0;
const float SHADOW_SPREAD = -4.0;
const float SHADOW_ALPHA = 130.0 / 255.0;
const float EDGE_OUT = 1.0;
const float EDGE_WIDTH = 1.5;
const float EDGE_ALPHA = 34.0 / 255.0;

vec4 surround(vec2 p, vec2 half_size, float r, float mm) {
    float spread = SHADOW_SPREAD * mm;
    float x = sd_round_rect(p - vec2(0.0, SHADOW_DROP * mm), half_size + spread, max(r + spread, 0.0)) / (SHADOW_SIGMA * mm * 1.4142);
    float shade = SHADOW_ALPHA * (0.5 - 0.5 * tanh(1.2 * x + 0.1 * x * x * x));
    float d = sd_round_rect(p, half_size + EDGE_OUT * mm, r + EDGE_OUT * mm);
    float ring = EDGE_ALPHA * (clamp(0.5 - d, 0.0, 1.0) - clamp(0.5 - d - EDGE_WIDTH * mm, 0.0, 1.0));
    return vec4(vec3(ring), ring + shade * (1.0 - ring));
}

void main() {
    vec2 frag = gl_FragCoord.xy;                  // target image px
    vec2 border = vec2(pc.outp.z, pc.deco.x);
    vec2 size = pc.outp.xy;
    // Coverage of the content rectangle (rounded corners), anti-aliased over one pixel.
    float sd = sd_round_rect(frag - (border + 0.5 * size), 0.5 * size, pc.outp.w);
    float cov = clamp(0.5 - sd, 0.0, 1.0);
    vec4 around = vec4(0.0);
    if (cov < 1.0 && pc.deco.y > 0.0) around = surround(frag - (border + 0.5 * size), 0.5 * size, pc.outp.w, pc.deco.y);
    if (cov <= 0.0) {
        o = around * pc.misc.w;
        return;
    }
    ivec2 p = clamp(ivec2(floor(frag - border)), ivec2(0), ivec2(size) - 1);
    int k = pc.lim.x;
    float step = pc.rect.w / size.y;
    float c = pc.rect.y + (float(p.y) + 0.5) * step + pc.misc.z;
    float s = (k == K_BILINEAR) ? 1.0 : max(step, 1.0);
    float r = support(k) * s;
    int base = int(pc.misc.x);
    int lo = clamp(int(floor(pc.rect.y)), base, base + pc.lim.w - 1);
    int hi = clamp(int(ceil(pc.rect.y + pc.rect.w)) - 1, lo, base + pc.lim.w - 1);
    int t0 = int(floor(c - r));
    int t1 = min(int(ceil(c + r)), t0 + MAX_TAPS);
    vec3 acc = vec3(0.0);
    float wsum = 0.0;
    for (int t = t0; t <= t1; t++) {
        float w = weight(k, float(t) + 0.5 - c, s);
        if (w == 0.0) continue;
        acc += w * texelFetch(src, ivec2(p.x, clamp(t, lo, hi) - base), 0).rgb;
        wsum += w;
    }
    vec3 rgb = clamp(acc / max(wsum, 1e-6), 0.0, 1.0);   // negative lobes can undershoot
    o = (vec4(rgb * cov, cov) + around * (1.0 - cov)) * pc.misc.w;
}
