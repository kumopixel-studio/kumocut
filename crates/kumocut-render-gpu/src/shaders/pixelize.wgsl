// Adapted from gl-transitions (MIT License) - pixelize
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

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    let p = clamp(u.progress, 0.0, 1.0);
    let d = min(p, 1.0 - p);
    let squares_min = vec2<f32>(20.0, 20.0);
    let steps = 50.0;
    let dist = ceil(d * steps) / steps;
    let square_size = 2.0 * dist / squares_min;
    var sample_uv = clamp(in.uv, vec2<f32>(0.0), vec2<f32>(1.0));
    if dist > 0.0001 {
        sample_uv = clamp((floor(sample_uv / square_size) + 0.5) * square_size, vec2<f32>(0.0), vec2<f32>(1.0));
    }
    let a = textureSampleLevel(from_tex, samp, sample_uv, 0.0);
    let b = textureSampleLevel(to_tex, samp, sample_uv, 0.0);
    return mix(a, b, p);
}
