// Post-processing effects WGSL shader for kumocut-render-gpu
struct EffectUniforms {
    kind: u32,
    _pad0: u32,
    progress: f32,
    intensity: f32,
    width: f32,
    height: f32,
    p0: f32,
    p1: f32,
};

@group(0) @binding(0) var<uniform> u: EffectUniforms;
@group(0) @binding(1) var frame_tex: texture_2d<f32>;
@group(0) @binding(2) var samp: sampler;

struct VertexOutput {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) idx: u32) -> VertexOutput {
    var out: VertexOutput;
    let x = f32((idx << 1u) & 2u) * 2.0 - 1.0;
    let y = 1.0 - f32(idx & 2u) * 2.0;
    out.pos = vec4<f32>(x, y, 0.0, 1.0);
    out.uv = vec2<f32>((x + 1.0) * 0.5, (1.0 - y) * 0.5);
    return out;
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    let p = clamp(u.progress, 0.0, 1.0);
    let uv = clamp(in.uv, vec2<f32>(0.0), vec2<f32>(1.0));
    let texel = vec2<f32>(1.0 / max(u.width, 1.0), 1.0 / max(u.height, 1.0));
    var col = textureSampleLevel(frame_tex, samp, uv, 0.0);

    // 0: FlashWhite
    if u.kind == 0u {
        let amt = clamp(u.intensity * (1.0 - p), 0.0, 1.0);
        return mix(col, vec4<f32>(1.0, 1.0, 1.0, col.a), amt);
    }
    // 1: FlashRed
    if u.kind == 1u {
        let amt = clamp(u.intensity * (1.0 - p), 0.0, 1.0);
        return mix(col, vec4<f32>(1.0, 0.08, 0.08, col.a), amt);
    }
    // 2: Shake
    if u.kind == 2u {
        let decay = 1.0 - p;
        let offset_px = vec2<f32>(
            sin(p * 42.0) * u.intensity * decay,
            cos(p * 37.0) * u.intensity * 0.7 * decay,
        );
        let suv = clamp(uv + offset_px * texel, vec2<f32>(0.0), vec2<f32>(1.0));
        return textureSampleLevel(frame_tex, samp, suv, 0.0);
    }
    // 3: FadeIn
    if u.kind == 3u {
        return vec4<f32>(col.rgb * p, col.a);
    }
    // 4: FadeOut
    if u.kind == 4u {
        return vec4<f32>(col.rgb * (1.0 - p), col.a);
    }
    // 5: ZoomPunch
    if u.kind == 5u {
        let scale = 1.0 + (max(u.intensity, 1.0) - 1.0) * sin(p * 3.14159265);
        let zuv = clamp((uv - vec2<f32>(0.5)) / max(scale, 0.01) + vec2<f32>(0.5), vec2<f32>(0.0), vec2<f32>(1.0));
        return textureSampleLevel(frame_tex, samp, zuv, 0.0);
    }
    // 6: Vignette
    if u.kind == 6u {
        let dist = length(uv - vec2<f32>(0.5)) * 1.41421356;
        let vig = 1.0 - clamp(u.intensity, 0.0, 1.0) * smoothstep(0.35, 1.0, dist);
        return vec4<f32>(col.rgb * vig, col.a);
    }
    // 7: ChromaticAberration
    if u.kind == 7u {
        let shift = vec2<f32>(u.intensity * texel.x, 0.0);
        let r = textureSampleLevel(frame_tex, samp, clamp(uv + shift, vec2<f32>(0.0), vec2<f32>(1.0)), 0.0).r;
        let g = col.g;
        let b = textureSampleLevel(frame_tex, samp, clamp(uv - shift, vec2<f32>(0.0), vec2<f32>(1.0)), 0.0).b;
        return vec4<f32>(r, g, b, col.a);
    }
    // 8: Grayscale
    if u.kind == 8u {
        let luma = dot(col.rgb, vec3<f32>(0.2126, 0.7152, 0.0722));
        return vec4<f32>(luma, luma, luma, col.a);
    }
    // 9: Blur
    if u.kind == 9u {
        let rad = max(u.intensity, 0.0);
        var acc = vec4<f32>(0.0);
        var count = 0.0;
        for (var dy = -2; dy <= 2; dy = dy + 1) {
            for (var dx = -2; dx <= 2; dx = dx + 1) {
                let suv = clamp(uv + vec2<f32>(f32(dx), f32(dy)) * (rad * 0.5) * texel, vec2<f32>(0.0), vec2<f32>(1.0));
                acc = acc + textureSampleLevel(frame_tex, samp, suv, 0.0);
                count = count + 1.0;
            }
        }
        return acc / count;
    }

    return col;
}
