// 图片四边形：每个实例 = 一个纹理块（整图 / 预览层 / 2048² 分块）
struct Globals {
    viewport: vec2<f32>,
    _pad: vec2<f32>,
    checker_a: vec4<f32>,
    checker_b: vec4<f32>,
};

@group(0) @binding(0) var<uniform> g: Globals;
@group(0) @binding(1) var samp: sampler;
@group(1) @binding(0) var tex: texture_2d<f32>;

struct VOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) alpha: f32,
};

@vertex
fn vs(@builtin(vertex_index) vi: u32, @location(0) dst: vec4<f32>, @location(1) uvr: vec4<f32>, @location(2) prm: vec4<f32>) -> VOut {
    let c = vec2<f32>(f32(vi & 1u), f32(vi >> 1u));
    let p = dst.xy + c * dst.zw;
    var o: VOut;
    o.pos = vec4<f32>(p.x / g.viewport.x * 2.0 - 1.0, 1.0 - p.y / g.viewport.y * 2.0, 0.0, 1.0);
    o.uv = mix(uvr.xy, uvr.zw, c);
    o.alpha = prm.x;
    return o;
}

@fragment
fn fs(i: VOut) -> @location(0) vec4<f32> {
    let c = textureSample(tex, samp, i.uv);
    // 透明区域显示深色棋盘格（屏幕空间 10px），输出不透明像素，分块叠在预览层上也不会透出
    let cell = vec2<i32>(floor(i.pos.xy / 10.0));
    let odd = ((cell.x + cell.y) & 1) == 1;
    let bg = select(g.checker_a.rgb, g.checker_b.rgb, odd);
    // alpha 只用于切图淡入淡出，平时恒为 1（不透明）
    return vec4<f32>(c.rgb * c.a + bg * (1.0 - c.a), i.alpha);
}
