#version 450

// The last pass of an extended-range frame into a linear extended sRGB
// swapchain (`src/gpu/vk/exec/hdr.rs`), with `scene.vert`: the frame,
// premultiplied and sRGB-encoded (the encoding carried on past 1 for a PQ
// or HLG picture's highlights), sampled nearest at `aux` (0 to 1 across
// it), its straight colors decoded to linear light, the decoding carried
// on past 1 and mirrored under 0 as extended sRGB has it (`DECODE_MAIN` in
// `src/gpu/gl/scene/hdr.rs`).
layout(location = 0) in vec2 aux;
layout(location = 0) out vec4 outColor;
layout(set = 0, binding = 0) uniform sampler2D tex;

vec3 decode(vec3 e) {
    vec3 a = abs(e);
    vec3 l = mix(pow((a + 0.055) / 1.055, vec3(2.4)), a / 12.92, step(a, vec3(0.04045)));
    return sign(e) * l;
}

void main() {
    vec4 t = texture(tex, aux);
    vec3 c = t.a > 0.0 ? decode(t.rgb / t.a) * t.a : vec3(0.0);
    outColor = vec4(c, t.a);
}
