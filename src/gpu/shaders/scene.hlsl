// The Direct3D 11 scene shaders (src/gpu/d3d/scene.rs), compiled with
// D3DCompile when the executor is created (vs_4_0 / ps_4_0). Each matches its
// MSL twin in src/gpu/metal_scene.rs and its GLSL twin in src/gpu/gl/scene.rs.
//
// One constant buffer feeds every stage: `xf` is the vertex shaders'
// device-to-clip mapping, u1..u7 the pixel shader's own fields (packed by
// src/gpu/d3d/abi.rs's *_constants functions), and `rclip` the rounded clips
// in force for the pixel shaders that draw into the frame or a layer
// (`CLIP_CONSTANTS` in abi.rs).

cbuffer Constants : register(b0) {
    float4 xf;
    float4 u1;
    float4 u2;
    float4 u3;
    float4 u4;
    float4 u5;
    float4 u6;
    float4 u7;
    float4 rclip[4];
};

Texture2D tex0 : register(t0);
// NV12's chroma (`quad_yuv_ps`), tex0 its luma; or I420's Cb, tex2 its Cr.
Texture2D tex1 : register(t1);
Texture2D tex2 : register(t2);
SamplerState smp_bilinear : register(s0);
SamplerState smp_nearest : register(s1);

struct VOut {
    float4 pos : SV_Position;
    float2 aux : TEXCOORD0;
};

// The paths, clips and resolves share one vertex shader: `xy` in device
// pixels mapped to clip space by `xf` (scale.xy, offset.zw), and a
// pass-through `aux`.
VOut vs_main(float4 d : POSITION) {
    VOut o;
    o.pos = float4(d.xy * xf.xy + xf.zw, 0.0, 1.0);
    o.aux = d.zw;
    return o;
}

// Batched boxes and textured quads (src/gpu/batch.rs): every input is a
// vertex attribute, QUAD0..QUAD4 (a0..a4), so a run of them is one draw.
// `a0.xy` in device pixels is mapped to clip space by `xf`.
struct QIn {
    float4 a0 : QUAD0;
    float4 a1 : QUAD1;
    float4 a2 : QUAD2;
    float4 a3 : QUAD3;
    float4 a4 : QUAD4;
};

struct QOut {
    float4 pos : SV_Position;
    float2 p : TEXCOORD0;
    float4 a1 : TEXCOORD1;
    float4 a2 : TEXCOORD2;
    float4 a3 : TEXCOORD3;
    float mode : TEXCOORD4;
};

QOut quad_vs(QIn d) {
    QOut o;
    o.pos = float4(d.a0.xy * xf.xy + xf.zw, 0.0, 1.0);
    o.p = d.a0.zw;
    o.a1 = d.a1;
    o.a2 = d.a2;
    o.a3 = d.a3;
    o.mode = d.a4.x;
    return o;
}

// A box: `p` is the device position, `a1` the rect, `a2` the color, `a3`
// the radius and stroke. Coverage is the exact overlap of the pixel with a
// sharp box (or ring), or a signed distance for rounded corners.
float span1(float p, float h) {
    return max(min(h, p + 0.5) - max(-h, p - 0.5), 0.0);
}
float boxcov(float2 p, float2 h) {
    h = max(h, float2(0.0, 0.0));
    return span1(p.x, h.x) * span1(p.y, h.y);
}
float sdf(float2 p, float2 h, float r) {
    float2 d = abs(p) - (h - float2(r, r));
    return length(max(d, float2(0.0, 0.0))) + min(max(d.x, d.y), 0.0) - r;
}
float4 quad_box(QOut i, float clipped) {
    float2 c = (i.a1.xy + i.a1.zw) * 0.5;
    float2 h = (i.a1.zw - i.a1.xy) * 0.5;
    float2 p = i.p - c;
    float radius = i.a3.x;
    float stroke = i.a3.y;
    float w = stroke * 0.5;
    float cov;
    if (radius <= 0.0) {
        if (stroke > 0.0) {
            cov = boxcov(p, h + float2(w, w)) - boxcov(p, h - float2(w, w));
        } else {
            cov = boxcov(p, h);
        }
    } else {
        float r = min(radius, min(h.x, h.y));
        float d = sdf(p, h, r);
        if (stroke > 0.0) {
            cov = saturate(0.5 - (d - w)) - saturate(0.5 - (d + w));
        } else {
            cov = saturate(0.5 - d);
        }
    }
    return i.a2 * min(cov, clipped);
}

// The rounded clips in force (`RoundSet` in src/gpu/ops.rs): two, each
// rclip[2i] = center, axis and rclip[2i + 1] = half size, radius, on.
// rclip_cov is the least of their coverages, from the signed distance of the
// pixel's center (SV_Position: device pixels) to each; a draw's coverage is
// the least of its own and that, as the software renderer intersects a
// clip's mask with a shape's.
float rclip_one(float4 a, float4 b, float2 p) {
    if (b.w < 0.5) {
        return 1.0;
    }
    float2 d = p - a.xy;
    float2 q = abs(float2(dot(d, a.zw), dot(d, float2(-a.w, a.z))));
    float2 e = q - (b.xy - float2(b.z, b.z));
    float s = length(max(e, float2(0.0, 0.0))) + min(max(e.x, e.y), 0.0) - b.z;
    return saturate(0.5 - s);
}
float rclip_cov(float2 p) {
    return min(rclip_one(rclip[0], rclip[1], p), rclip_one(rclip[2], rclip[3], p));
}

// Boxes only (a batch without a texture): textured quads are left out.
float4 quadbox_ps(QOut i) : SV_Target {
    if (i.mode < 0.5) {
        return quad_box(i, rclip_cov(i.pos.xy));
    }
    return float4(0.0, 0.0, 0.0, 0.0);
}

// Boxes and textured quads: `p` is the texture coordinate, kept within `a2`;
// `a1` the distances to the edges in device pixels (for their coverage);
// `a3` the tint times the opacity (premultiplied). u1.x = nearest.
float4 quad_ps(QOut i) : SV_Target {
    float clipped = rclip_cov(i.pos.xy);
    if (i.mode < 0.5) {
        return quad_box(i, clipped);
    }
    float2 uv = clamp(i.p, i.a2.xy, i.a2.zw);
    float4 c;
    if (u1.x > 0.5) {
        c = tex0.SampleLevel(smp_nearest, uv, 0.0);
    } else {
        c = tex0.SampleLevel(smp_bilinear, uv, 0.0);
    }
    if (i.mode < 1.5) {
        c.rgb *= c.a;
    }
    c *= i.a3;
    float cov = saturate(min(i.a1.x, i.a1.z) + 0.5) * saturate(min(i.a1.y, i.a1.w) + 0.5);
    return c * min(cov, clipped);
}

// PQ's EOTF, to light in units of SDR white (203 cd/m2), and its inverse.
float pq_eotf(float e) {
    float p = pow(max(e, 0.0), 0.012683314);
    return pow(max(p - 0.8359375, 0.0) / (18.8515625 - 18.6875 * p), 6.2773946) * 49.261084;
}

float pq_inverse(float l) {
    float y = pow(max(l / 49.261084, 0.0), 0.15930176);
    return pow((0.8359375 + 18.8515625 * y) / (1.0 + 18.6875 * y), 78.84375);
}

// HLG's inverse OETF, to scene light.
float hlg_inverse(float e) {
    e = saturate(e);
    return e <= 0.5 ? e * e / 3.0 : (exp((e - 0.55991073) / 0.17883277) + 0.28466892) / 12.0;
}

float srgb_decode(float c) {
    return c <= 0.04045 ? c / 12.92 : pow((c + 0.055) / 1.055, 2.4);
}

float srgb_encode(float c) {
    return c <= 0.0031308 ? c * 12.92 : 1.055 * pow(c, 0.41666667) - 0.055;
}

// R'G'B' (0..1) of a picture in transfer hdr.x (0 SDR, 1 PQ, 2 HLG) and
// primaries hdr.y (1 BT.2020) as sRGB: linear light (HLG through its OOTF
// at 1000 cd/m2), BT.2390's EETF on the brightest channel from the source
// peak hdr.z (in PQ) down to SDR white, or on a target with headroom hdr.w
// (over 1) to that times SDR white, BT.2020 to BT.709, clipped (PQ and HLG
// at the headroom), encoded (the sRGB transfer carried on past 1). The
// steps and constants are those of src/platform/external/yuv/hdr.rs.
float3 to_sdr(float3 e, float4 hdr) {
    bool wide = hdr.y > 0.5;
    float3 l;
    if (hdr.x > 1.5) {
        float3 s = float3(hlg_inverse(e.r), hlg_inverse(e.g), hlg_inverse(e.b));
        float3 weights = wide ? float3(0.2627, 0.678, 0.0593) : float3(0.2126, 0.7152, 0.0722);
        l = s * (4.9261084 * pow(max(dot(s, weights), 0.0), 0.2));
    } else if (hdr.x > 0.5) {
        l = float3(pq_eotf(e.r), pq_eotf(e.g), pq_eotf(e.b));
    } else {
        l = float3(srgb_decode(e.r), srgb_decode(e.g), srgb_decode(e.b));
    }
    float m = max(l.r, max(l.g, l.b));
    float top = hdr.x > 0.5 ? max(hdr.w, 1.0) : 1.0;
    if (hdr.x > 0.5) {
        // The knee, KS = 1.5 maxLum - 0.5, maxLum being the target's peak
        // (SDR white, or the headroom; in PQ) over the source's: light
        // under it is left as it is.
        float max_lum = (top > 1.0 ? pq_inverse(top) : 0.5806889) / hdr.z;
        float ks = 1.5 * max_lum - 0.5;
        float e1 = min(pq_inverse(m) / hdr.z, 1.0);
        if (e1 > ks) {
            float t = (e1 - ks) / (1.0 - ks);
            float t2 = t * t;
            float t3 = t2 * t;
            float e2 = (2.0 * t3 - 3.0 * t2 + 1.0) * ks + (t3 - 2.0 * t2 + t) * (1.0 - ks)
                     + (3.0 * t2 - 2.0 * t3) * max_lum;
            l *= pq_eotf(e2 * hdr.z) / m;
        }
    }
    if (wide) {
        l = float3(dot(l, float3(1.660491, -0.5876411, -0.0728499)),
                   dot(l, float3(-0.1245505, 1.1328999, -0.0083494)),
                   dot(l, float3(-0.0181508, -0.1005789, 1.1187297)));
    }
    l = clamp(l, 0.0, top);
    return float3(srgb_encode(l.r), srgb_encode(l.g), srgb_encode(l.b));
}

// `quad_ps` sampling YUV (NV12: an external image or a YuvImage; I420: a
// YuvImage): luma from tex0 (.r), chroma from tex1 (.rg: Cb, Cr) or, for a
// quad of mode 3 (MODE_TEX_PLANAR in src/gpu/batch.rs: Cb and Cr in planes
// of their own), Cb from tex1 and Cr from tex2, turned into RGB by the
// matrix rows u2..u4 (taking [y, cb, cr, 1] to r, g and b). u1.x = nearest;
// u1.yz the transfer and the gamut flag of a PQ, HLG or BT.2020 picture,
// which then goes through to_sdr, tone mapped from the source peak u1.w to
// the target's headroom u5.x.
float4 quad_yuv_ps(QOut i) : SV_Target {
    float clipped = rclip_cov(i.pos.xy);
    if (i.mode < 0.5) {
        return quad_box(i, clipped);
    }
    float2 uv = clamp(i.p, i.a2.xy, i.a2.zw);
    float4 yuv;
    float v;
    if (u1.x > 0.5) {
        yuv = float4(tex0.SampleLevel(smp_nearest, uv, 0.0).r,
                     tex1.SampleLevel(smp_nearest, uv, 0.0).rg, 1.0);
        v = tex2.SampleLevel(smp_nearest, uv, 0.0).r;
    } else {
        yuv = float4(tex0.SampleLevel(smp_bilinear, uv, 0.0).r,
                     tex1.SampleLevel(smp_bilinear, uv, 0.0).rg, 1.0);
        v = tex2.SampleLevel(smp_bilinear, uv, 0.0).r;
    }
    if (i.mode > 2.5) {
        yuv.z = v;
    }
    float3 rgb = saturate(float3(dot(u2, yuv), dot(u3, yuv), dot(u4, yuv)));
    if (u1.y > 0.5 || u1.z > 0.5) {
        rgb = to_sdr(rgb, float4(u1.yzw, u5.x));
    }
    float4 c = float4(rgb, 1.0) * i.a3;
    float cov = saturate(min(i.a1.x, i.a1.z) + 0.5) * saturate(min(i.a1.y, i.a1.w) + 0.5);
    return c * min(cov, clipped);
}

// A flat color (u1): the stencil and cover passes, and stencil clips.
float4 flat_ps() : SV_Target {
    return u1;
}

// Resolving a supersampled path coverage: `aux` is the position in scratch
// texels; four bilinear taps (u2.z apart) average the pixel's ss x ss block.
// u1 = color, u2.xy = 1 / scratch size.
float4 resolve_ps(VOut i) : SV_Target {
    float2 inv = u2.xy;
    float tap = u2.z;
    float c = tex0.SampleLevel(smp_bilinear, (i.aux + float2(-tap, -tap)) * inv, 0.0).r
            + tex0.SampleLevel(smp_bilinear, (i.aux + float2( tap, -tap)) * inv, 0.0).r
            + tex0.SampleLevel(smp_bilinear, (i.aux + float2(-tap,  tap)) * inv, 0.0).r
            + tex0.SampleLevel(smp_bilinear, (i.aux + float2( tap,  tap)) * inv, 0.0).r;
    return u1 * min(c * 0.25, rclip_cov(i.pos.xy));
}

// The last pass of a frame shown in scRGB (the half-float swap chain of a
// window that asked for HDR output, on an output in HDR mode: linear light,
// 1 being 80 cd/m2). The frame was drawn as every other, premultiplied
// sRGB-encoded values (in half floats, past 1 where an HDR picture's light
// is past SDR white), and is read here texel for texel from tex0:
// unpremultiplied, decoded to linear light with the sRGB curve carried on
// past 1, times u1.x (SDR white in scRGB: the display's SDR white level
// over 80 cd/m2), premultiplied again. The app's white comes out at the
// display's SDR white, a picture's highlights above it. Alpha past 1 (an
// added layer's) is 1, as an 8-bit target saturates it.
float4 scrgb_ps(VOut i) : SV_Target {
    float4 c = tex0.Load(int3(int2(i.pos.xy), 0));
    float a = saturate(c.a);
    if (a <= 0.0) {
        return float4(0.0, 0.0, 0.0, 0.0);
    }
    float3 e = c.rgb / a;
    float3 l = float3(srgb_decode(e.r), srgb_decode(e.g), srgb_decode(e.b)) * u1.x;
    return float4(l * a, a);
}
