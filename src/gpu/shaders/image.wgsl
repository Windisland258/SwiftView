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
    // 1 = 高质量放大（Catmull-Rom 双三次），用于小图 / 小视频放大到适应窗口
    @location(2) @interpolate(flat) hq: f32,
};

@vertex
fn vs(@builtin(vertex_index) vi: u32, @location(0) dst: vec4<f32>, @location(1) uvr: vec4<f32>, @location(2) prm: vec4<f32>) -> VOut {
    let c = vec2<f32>(f32(vi & 1u), f32(vi >> 1u));
    let p = dst.xy + c * dst.zw;
    var o: VOut;
    o.pos = vec4<f32>(p.x / g.viewport.x * 2.0 - 1.0, 1.0 - p.y / g.viewport.y * 2.0, 0.0, 1.0);
    // prm.z = 顺时针 90° 的次数：把屏幕上的角点换回原图里的角点
    let r = u32(prm.z + 0.5);
    var cs = c;
    if r == 1u { cs = vec2<f32>(c.y, 1.0 - c.x); }
    else if r == 2u { cs = vec2<f32>(1.0 - c.x, 1.0 - c.y); }
    else if r == 3u { cs = vec2<f32>(1.0 - c.y, c.x); }
    o.uv = mix(uvr.xy, uvr.zw, cs);
    o.alpha = prm.x;
    o.hq = prm.y;
    return o;
}

// 9 次双线性采样合成 16 点 Catmull-Rom：比线性放大锐利得多，又没有最近邻的锯齿
fn catmull_rom(uv: vec2<f32>) -> vec4<f32> {
    let size = vec2<f32>(textureDimensions(tex, 0));
    let sp = uv * size;
    let t1 = floor(sp - 0.5) + 0.5;
    let f = sp - t1;
    let w0 = f * (-0.5 + f * (1.0 - 0.5 * f));
    let w1 = 1.0 + f * f * (-2.5 + 1.5 * f);
    let w2 = f * (0.5 + f * (2.0 - 1.5 * f));
    let w3 = f * f * (-0.5 + 0.5 * f);
    let w12 = w1 + w2;
    let p0 = (t1 - 1.0) / size;
    let p3 = (t1 + 2.0) / size;
    let p12 = (t1 + w2 / w12) / size;
    var c = vec4<f32>(0.0);
    c += textureSampleLevel(tex, samp, vec2<f32>(p0.x, p0.y), 0.0) * w0.x * w0.y;
    c += textureSampleLevel(tex, samp, vec2<f32>(p12.x, p0.y), 0.0) * w12.x * w0.y;
    c += textureSampleLevel(tex, samp, vec2<f32>(p3.x, p0.y), 0.0) * w3.x * w0.y;
    c += textureSampleLevel(tex, samp, vec2<f32>(p0.x, p12.y), 0.0) * w0.x * w12.y;
    c += textureSampleLevel(tex, samp, vec2<f32>(p12.x, p12.y), 0.0) * w12.x * w12.y;
    c += textureSampleLevel(tex, samp, vec2<f32>(p3.x, p12.y), 0.0) * w3.x * w12.y;
    c += textureSampleLevel(tex, samp, vec2<f32>(p0.x, p3.y), 0.0) * w0.x * w3.y;
    c += textureSampleLevel(tex, samp, vec2<f32>(p12.x, p3.y), 0.0) * w12.x * w3.y;
    c += textureSampleLevel(tex, samp, vec2<f32>(p3.x, p3.y), 0.0) * w3.x * w3.y;
    return clamp(c, vec4<f32>(0.0), vec4<f32>(1.0));
}

@fragment
fn fs(i: VOut) -> @location(0) vec4<f32> {
    // 隐式导数采样必须在统一控制流里，先采样再按开关选择
    let lin = textureSample(tex, samp, i.uv);
    var c = lin;
    if i.hq > 0.5 {
        c = catmull_rom(i.uv);
    }
    // 透明区域显示深色棋盘格（屏幕空间 10px），输出不透明像素，分块叠在预览层上也不会透出
    let cell = vec2<i32>(floor(i.pos.xy / 10.0));
    let odd = ((cell.x + cell.y) & 1) == 1;
    let bg = select(g.checker_a.rgb, g.checker_b.rgb, odd);
    // alpha 只用于切图淡入淡出，平时恒为 1（不透明）
    return vec4<f32>(c.rgb * c.a + bg * (1.0 - c.a), i.alpha);
}
