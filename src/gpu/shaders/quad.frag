#version 450

// Batched boxes and textured quads (`quad_fs` in `metal_scene.rs`; the
// vertex format is in `src/gpu/batch.rs`). A textured quad: `v_p` is the
// texture coordinate, kept within `v_a2`; `v_a1` the distances to its edges
// in device pixels (for their coverage); `v_a3` the tint times the opacity
// (premultiplied). Nearest or bilinear is the sampler bound with the
// texture.
layout(location = 0) in vec2 v_p;
layout(location = 1) in vec4 v_a1;
layout(location = 2) in vec4 v_a2;
layout(location = 3) in vec4 v_a3;
layout(location = 4) in float v_mode;
layout(location = 0) out vec4 outColor;
layout(set = 0, binding = 0) uniform sampler2D tex;
// The push-constant offset matches `CLIPS` in `src/gpu/vk/record.rs`.
layout(push_constant) uniform Push {
    layout(offset = 64) vec4 clip[4];
} pc;

// A box: `v_p` is the device position, `v_a1` the rect, `v_a2` the color,
// `v_a3` the radius and stroke. Coverage is the exact overlap of the pixel
// with a sharp box (or ring), or a signed distance for rounded corners.
float span(float p, float h) {
    return max(min(h, p + 0.5) - max(-h, p - 0.5), 0.0);
}

float boxcov(vec2 p, vec2 h) {
    h = max(h, vec2(0.0));
    return span(p.x, h.x) * span(p.y, h.y);
}

float sdf(vec2 p, vec2 h, float r) {
    vec2 d = abs(p) - (h - vec2(r));
    return length(max(d, vec2(0.0))) + min(max(d.x, d.y), 0.0) - r;
}

// The rounded clips in force (`RoundSet` in `src/gpu/ops.rs`): two, each
// `clip[2i]` = center, axis and `clip[2i + 1]` = half size, radius, on.
// `clipcov` is the least of their coverages, from the signed distance of the
// pixel's center (`gl_FragCoord`: device pixels) to each; a draw's coverage
// is the least of its own and that, as the software renderer intersects a
// clip's mask with a shape's.
float clip1(vec4 a, vec4 b, vec2 p) {
    if (b.w < 0.5) {
        return 1.0;
    }
    vec2 d = p - a.xy;
    vec2 q = abs(vec2(dot(d, a.zw), dot(d, vec2(-a.w, a.z))));
    vec2 e = q - (b.xy - vec2(b.z));
    float s = length(max(e, vec2(0.0))) + min(max(e.x, e.y), 0.0) - b.z;
    return clamp(0.5 - s, 0.0, 1.0);
}

float clipcov() {
    vec2 p = gl_FragCoord.xy;
    return min(clip1(pc.clip[0], pc.clip[1], p), clip1(pc.clip[2], pc.clip[3], p));
}

vec4 quadBox(float clipped) {
    float radius = v_a3.x;
    float stroke = v_a3.y;
    vec2 c = (v_a1.xy + v_a1.zw) * 0.5;
    vec2 h = (v_a1.zw - v_a1.xy) * 0.5;
    vec2 p = v_p - c;
    float w = stroke * 0.5;
    float cov;
    if (radius <= 0.0) {
        if (stroke > 0.0) {
            cov = boxcov(p, h + vec2(w)) - boxcov(p, h - vec2(w));
        } else {
            cov = boxcov(p, h);
        }
    } else {
        float r = min(radius, min(h.x, h.y));
        float d = sdf(p, h, r);
        if (stroke > 0.0) {
            cov = clamp(0.5 - (d - w), 0.0, 1.0) - clamp(0.5 - (d + w), 0.0, 1.0);
        } else {
            cov = clamp(0.5 - d, 0.0, 1.0);
        }
    }
    return v_a2 * min(cov, clipped);
}

void main() {
    float clipped = clipcov();
    if (v_mode < 0.5) {
        outColor = quadBox(clipped);
        return;
    }
    vec4 t = texture(tex, clamp(v_p, v_a2.xy, v_a2.zw));
    if (v_mode < 1.5) {
        t.rgb *= t.a;
    }
    t *= v_a3;
    float cov = clamp(min(v_a1.x, v_a1.z) + 0.5, 0.0, 1.0)
              * clamp(min(v_a1.y, v_a1.w) + 0.5, 0.0, 1.0);
    outColor = t * min(cov, clipped);
}
