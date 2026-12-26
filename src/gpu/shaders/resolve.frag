#version 450

// Resolving a supersampled path coverage: `aux` is the position in scratch
// texels; four bilinear taps average the pixel's ss×ss block. The
// push-constant offsets match `RESOLVE_*` and `CLIPS` in
// `src/gpu/vk/record.rs`.
layout(location = 0) in vec2 aux;
layout(location = 0) out vec4 outColor;
layout(set = 0, binding = 0) uniform sampler2D tex;
layout(push_constant) uniform Push {
    layout(offset = 16) vec4 color;
    layout(offset = 32) vec2 inv;
    layout(offset = 40) float tap;
    layout(offset = 64) vec4 clip[4];
} pc;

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

void main() {
    float c = texture(tex, (aux + vec2(-pc.tap, -pc.tap)) * pc.inv).r
            + texture(tex, (aux + vec2( pc.tap, -pc.tap)) * pc.inv).r
            + texture(tex, (aux + vec2(-pc.tap,  pc.tap)) * pc.inv).r
            + texture(tex, (aux + vec2( pc.tap,  pc.tap)) * pc.inv).r;
    outColor = pc.color * min(c * 0.25, clipcov());
}
