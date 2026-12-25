// Adapted from gl-transitions (MIT License) - Swirl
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
    let radius = 0.75;
    let centered = in.uv - vec2<f32>(0.5, 0.5);
    let dist = length(centered);
    var suv = in.uv;
    if dist < radius {
        let percent = (radius - dist) / radius;
        let theta = percent * percent * sin(p * 3.14159265) * 6.0;
        let s = sin(theta);
        let c = cos(theta);
        let rotated = vec2<f32>(dot(centered, vec2<f32>(c, -s)), dot(centered, vec2<f32>(s, c)));
        suv = rotated + vec2<f32>(0.5, 0.5);
    }
    suv = clamp(suv, vec2<f32>(0.0), vec2<f32>(1.0));
    let a = textureSampleLevel(from_tex, samp, suv, 0.0);
    let b = textureSampleLevel(to_tex, samp, suv, 0.0);
    return mix(a, b, p);
}
