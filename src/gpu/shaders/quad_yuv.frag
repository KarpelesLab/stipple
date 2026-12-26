#version 450

// Batched boxes and textured quads sampling YUV (NV12, an external image or
// a YuvImage; I420, a YuvImage: `quad_yuv_fs` in `metal_scene/external.rs`):
// `quad.frag` with the texel read from a luma (`.r`) and a chroma (`.rg`:
// Cb, Cr) texture, or for a quad of mode 3 (`MODE_TEX_PLANAR` in
// `src/gpu/batch.rs`: Cb and Cr in planes of their own) Cb from the chroma
// texture and Cr from `chroma2`, and turned into RGB by the matrix in the
// push constants (rows taking `[y, cb, cr, 1]` to r, g and b:
// `YuvColor::rows`). A PQ or HLG picture, or one in BT.2020's primaries,
// then goes through `toSdr`: the steps and constants of
// `src/platform/external/yuv/hdr.rs`. The transfer and the gamut flag
// (`YuvColor::hdr`) ride in the two places the matrix always holds a zero,
// red's weight of Cb (`m0.y`) and blue's of Cr (`m2.z`); the tone curve's
// source peak in blue's weight of Y (`m2.x`) and the target's headroom
// (`YuvConvert::headroom`) in green's (`m1.x`), both always red's
// (`m0.x`), as the three rows weigh Y alike.
layout(location = 0) in vec2 v_p;
layout(location = 1) in vec4 v_a1;
layout(location = 2) in vec4 v_a2;
layout(location = 3) in vec4 v_a3;
layout(location = 4) in float v_mode;
layout(location = 0) out vec4 outColor;
layout(set = 0, binding = 0) uniform sampler2D luma;
layout(set = 0, binding = 1) uniform sampler2D chroma;
layout(set = 0, binding = 2) uniform sampler2D chroma2;
// The push-constant offsets match `YUV_MATRIX` (and `push_yuv`) and `CLIPS`
// in `src/gpu/vk/record.rs`.
layout(push_constant) uniform Push {
    layout(offset = 16) vec4 m0;
    vec4 m1;
    vec4 m2;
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

// PQ's EOTF, to light in units of SDR white (203 cd/m2), and its inverse.
float pqEotf(float e) {
    float p = pow(max(e, 0.0), 0.012683314);
    return pow(max(p - 0.8359375, 0.0) / (18.8515625 - 18.6875 * p), 6.2773946) * 49.261084;
}

float pqInverse(float l) {
    float y = pow(max(l / 49.261084, 0.0), 0.15930176);
    return pow((0.8359375 + 18.8515625 * y) / (1.0 + 18.6875 * y), 78.84375);
}

// HLG's inverse OETF, to scene light.
float hlgInverse(float e) {
    e = clamp(e, 0.0, 1.0);
    return e <= 0.5 ? e * e / 3.0 : (exp((e - 0.55991073) / 0.17883277) + 0.28466892) / 12.0;
}

float srgbDecode(float c) {
    return c <= 0.04045 ? c / 12.92 : pow((c + 0.055) / 1.055, 2.4);
}

float srgbEncode(float c) {
    return c <= 0.0031308 ? c * 12.92 : 1.055 * pow(c, 0.41666667) - 0.055;
}

// R'G'B' (0..1) of a picture in transfer hdr.x (0 SDR, 1 PQ, 2 HLG) and
// primaries hdr.y (1 BT.2020) as sRGB: linear light (HLG through its OOTF
// at 1000 cd/m2), BT.2390's EETF on the brightest channel from the source
// peak hdr.z (in PQ) down to SDR white, or on a target with headroom hdr.w
// (over 1) to that times SDR white, BT.2020 to BT.709, clipped (PQ and HLG
// at the headroom), encoded (the sRGB transfer carried on past 1).
vec3 toSdr(vec3 e, vec4 hdr) {
    bool wide = hdr.y > 0.5;
    vec3 l;
    if (hdr.x > 1.5) {
        vec3 s = vec3(hlgInverse(e.r), hlgInverse(e.g), hlgInverse(e.b));
        float ys = dot(s, wide ? vec3(0.2627, 0.678, 0.0593) : vec3(0.2126, 0.7152, 0.0722));
        l = s * (4.9261084 * pow(max(ys, 0.0), 0.2));
    } else if (hdr.x > 0.5) {
        l = vec3(pqEotf(e.r), pqEotf(e.g), pqEotf(e.b));
    } else {
        l = vec3(srgbDecode(e.r), srgbDecode(e.g), srgbDecode(e.b));
    }
    float m = max(l.r, max(l.g, l.b));
    float top = hdr.x > 0.5 ? max(hdr.w, 1.0) : 1.0;
    if (hdr.x > 0.5) {
        // The knee, KS = 1.5 maxLum - 0.5, maxLum being the target's peak
        // (SDR white, or the headroom; in PQ) over the source's: light
        // under it is left as it is.
        float maxLum = (top > 1.0 ? pqInverse(top) : 0.5806889) / hdr.z;
        float ks = 1.5 * maxLum - 0.5;
        float e1 = min(pqInverse(m) / hdr.z, 1.0);
        if (e1 > ks) {
            float t = (e1 - ks) / (1.0 - ks);
            float t2 = t * t;
            float t3 = t2 * t;
            float e2 = (2.0 * t3 - 3.0 * t2 + 1.0) * ks + (t3 - 2.0 * t2 + t) * (1.0 - ks)
                     + (3.0 * t2 - 2.0 * t3) * maxLum;
            l *= pqEotf(e2 * hdr.z) / m;
        }
    }
    if (wide) {
        l = vec3(dot(l, vec3(1.660491, -0.5876411, -0.0728499)),
                 dot(l, vec3(-0.1245505, 1.1328999, -0.0083494)),
                 dot(l, vec3(-0.0181508, -0.1005789, 1.1187297)));
    }
    l = clamp(l, 0.0, top);
    return vec3(srgbEncode(l.r), srgbEncode(l.g), srgbEncode(l.b));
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
    vec2 uv = clamp(v_p, v_a2.xy, v_a2.zw);
    vec2 c = texture(chroma, uv).rg;
    float c2 = texture(chroma2, uv).r;
    vec4 yuv = vec4(texture(luma, uv).r, c.x, v_mode > 2.5 ? c2 : c.y, 1.0);
    vec4 hdr = vec4(pc.m0.y, pc.m2.z, pc.m2.x, pc.m1.x);
    vec4 m0 = vec4(pc.m0.x, 0.0, pc.m0.zw);
    vec4 m1 = vec4(pc.m0.x, pc.m1.yzw);
    vec4 m2 = vec4(pc.m0.x, pc.m2.y, 0.0, pc.m2.w);
    vec3 rgb = clamp(vec3(dot(m0, yuv), dot(m1, yuv), dot(m2, yuv)), 0.0, 1.0);
    if (hdr.x > 0.5 || hdr.y > 0.5) {
        rgb = toSdr(rgb, hdr);
    }
    vec4 t = vec4(rgb, 1.0) * v_a3;
    float cov = clamp(min(v_a1.x, v_a1.z) + 0.5, 0.0, 1.0)
              * clamp(min(v_a1.y, v_a1.w) + 0.5, 0.0, 1.0);
    outColor = t * min(cov, clipped);
}
