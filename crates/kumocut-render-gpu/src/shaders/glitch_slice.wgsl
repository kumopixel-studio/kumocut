// Adapted from gl-transitions (MIT License) - GlitchMemories / GlitchDisplace
struct TransitionUniforms {
    progress: f32,
    width: f32,
    height: f32,
    ratio: f32,
    p0: f32,
    p1: f32,
    p2: f32,
    p3: f32,
};

@group(0) @binding(0) var<uniform> u: TransitionUniforms;
@group(0) @binding(1) var from_tex: texture_2d<f32>;
@group(0) @binding(2) var to_tex: texture_2d<f32>;
@group(0) @binding(3) var samp: sampler;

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

fn hash11(v: f32) -> f32 {
    return fract(sin(v * 127.1 + 31.7) * 43758.5453123);
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    let p = clamp(u.progress, 0.0, 1.0);
    let band = floor(in.uv.y * 18.0);
    let h = hash11(band + floor(p * 12.0) * 7.0) - 0.5;
    let amp = sin(p * 3.14159265) * 0.09;
    let shift = vec2<f32>(h * amp, 0.0);
    let r_uv = clamp(in.uv + shift * 1.4, vec2<f32>(0.0), vec2<f32>(1.0));
    let g_uv = clamp(in.uv + shift, vec2<f32>(0.0), vec2<f32>(1.0));
    let b_uv = clamp(in.uv - shift * 0.8, vec2<f32>(0.0), vec2<f32>(1.0));

    let a_r = textureSampleLevel(from_tex, samp, r_uv, 0.0).r;
    let a_g = textureSampleLevel(from_tex, samp, g_uv, 0.0).g;
    let a_b = textureSampleLevel(from_tex, samp, b_uv, 0.0).b;
    let a_a = textureSampleLevel(from_tex, samp, g_uv, 0.0).a;

    let b_r = textureSampleLevel(to_tex, samp, r_uv, 0.0).r;
    let b_g = textureSampleLevel(to_tex, samp, g_uv, 0.0).g;
    let b_b = textureSampleLevel(to_tex, samp, b_uv, 0.0).b;
    let b_a = textureSampleLevel(to_tex, samp, g_uv, 0.0).a;

    let from_c = vec4<f32>(a_r, a_g, a_b, a_a);
    let to_c = vec4<f32>(b_r, b_g, b_b, b_a);
    return mix(from_c, to_c, p);
}
