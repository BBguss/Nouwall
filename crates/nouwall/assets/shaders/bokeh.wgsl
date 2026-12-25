// Bokeh: lights of a city far out of focus (nouwall built-in, CC0).
// @param warm color #ffb066 "Warm lights" "Lampu hangat"
// @param cool color #5f8dff "Cool lights" "Lampu dingin"
// @param amount float 0.6 0.1..1.0 "Amount" "Jumlah"
// @param speed float 1.0 0.0..3.0 "Speed" "Kecepatan"
fn cell_random(c: vec2<f32>) -> vec3<f32> {
    var q = fract(vec3<f32>(c.xyx) * vec3<f32>(0.1031, 0.1030, 0.0973));
    q += dot(q, q.yxz + 33.33);
    return fract((q.xxy + q.yzz) * q.zyx);
}

fn main_image(frag_coord: vec2<f32>) -> vec4<f32> {
    let res = u.resolution.xy;
    let uv = frag_coord / res.y;
    let t = u.time * p.speed;
    var col = mix(vec3<f32>(0.035, 0.030, 0.055), vec3<f32>(0.012, 0.014, 0.032), uv.y);
    for (var i = 0; i < 4; i++) {
        let k = f32(i);
        // Each layer has its own size, angle and drift, so no grid shows.
        let angle = 0.5 + k * 0.9;
        let turn = mat2x2<f32>(cos(angle), sin(angle), -sin(angle), cos(angle));
        let size = 0.62 - 0.12 * k;
        let q = turn * uv / size + vec2<f32>(0.011 * t * (1.0 + k * 0.4) + k * 7.3, k * 3.1 - 0.007 * t);
        let r = cell_random(floor(q) + k * 19.0);
        if (r.x > p.amount) {
            continue;
        }
        let s = cell_random(floor(q) + k * 19.0 + 71.0);
        let radius = mix(0.14, 0.34, r.y);
        let centre = vec2<f32>(0.5) + (s.xy - 0.5) * (1.0 - 2.0 * radius);
        let d = length(fract(q) - centre) / radius;
        // A lens shows a flat disc with a slightly brighter rim.
        let soft = 0.12 + 0.06 * k;
        let disc = 1.0 - smoothstep(1.0 - soft, 1.0, d);
        let rim = smoothstep(0.45, 1.0 - soft, d) * disc;
        let breathe = 0.65 + 0.35 * sin(t * (0.15 + 0.25 * r.z) + s.z * 6.2831);
        let tint = mix(p.warm, p.cool, smoothstep(0.35, 0.75, s.z));
        col += tint * (0.24 * disc + 0.07 * rim) * breathe;
    }
    return vec4<f32>(col, 1.0);
}
