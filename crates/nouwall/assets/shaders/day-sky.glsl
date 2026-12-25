// Day Sky: the sky as it looks outside right now (nouwall built-in, CC0).
// @param follow_clock bool true "Follow the clock" "Ikuti jam"
// @param hour float 18.0 0.0..24.0 "Hour (without the clock)" "Jam (tanpa ikut jam)"
// @param clouds float 0.45 0.0..1.0 "Clouds" "Awan"
// @param speed float 1.0 0.0..3.0 "Cloud speed" "Kecepatan awan"
float corner(vec2 p) {
    p = fract(p * vec2(0.1031, 0.1030));
    p += dot(p, p.yx + 33.33);
    return fract((p.x + p.y) * p.x);
}

float smoothNoise(vec2 p) {
    vec2 i = floor(p);
    vec2 f = fract(p);
    vec2 s = f * f * (3.0 - 2.0 * f);
    return mix(mix(corner(i), corner(i + vec2(1.0, 0.0)), s.x),
               mix(corner(i + vec2(0.0, 1.0)), corner(i + vec2(1.0, 1.0)), s.x), s.y);
}

void mainImage(out vec4 fragColor, in vec2 fragCoord) {
    vec2 uv = fragCoord / iResolution.xy;
    float aspect = iResolution.x / iResolution.y;
    float h = follow_clock ? iDate.w / 3600.0 : hour;

    // Height of the sun: -1 at midnight, 1 at noon.
    float up = sin((h - 6.0) * 3.14159 / 12.0);
    float day = smoothstep(-0.12, 0.35, up);
    float glow = exp(-up * up * 14.0);
    vec3 top = mix(vec3(0.014, 0.026, 0.075), vec3(0.13, 0.36, 0.68), day);
    vec3 low = mix(vec3(0.055, 0.090, 0.180), vec3(0.62, 0.80, 0.91), day);
    top = mix(top, vec3(0.20, 0.20, 0.42), glow * 0.55);
    low = mix(low, vec3(0.98, 0.55, 0.33), glow * 0.85);
    vec3 col = mix(low, top, pow(uv.y, 0.75));

    // The sun crosses from left to right during the day, the moon at night.
    float along = fract((h - 6.0) / 12.0);
    vec2 at = vec2(mix(0.08, 0.92, along), 0.16 + 0.62 * sin(along * 3.14159));
    float d = length((uv - at) * vec2(aspect, 1.0));
    vec3 body = up > 0.0 ? mix(vec3(1.0, 0.72, 0.45), vec3(1.0, 0.97, 0.88), day) : vec3(0.86, 0.90, 1.0);
    float size = up > 0.0 ? 0.040 : 0.030;
    col += body * (up > 0.0 ? 0.32 : 0.13) * exp(-d * 4.5);
    col = mix(col, body, smoothstep(size, size * 0.88, d));

    float dark = 1.0 - smoothstep(-0.30, 0.0, up);
    if (dark > 0.0) {
        vec2 grid = fragCoord / max(iResolution.y / 540.0, 1.0) / 6.0;
        float r = corner(floor(grid) + 7.0);
        vec2 place = vec2(0.5) + 0.3 * (vec2(fract(r * 91.7), fract(r * 47.3)) - 0.5);
        float star = smoothstep(0.17, 0.0, length(fract(grid) - place)) * step(0.982, r);
        col += star * dark * (0.55 + 0.45 * sin(iTime * (0.4 + fract(r * 311.0)) + r * 900.0)) * smoothstep(0.12, 0.5, uv.y);
    }

    if (clouds > 0.0) {
        vec2 q = vec2(uv.x * aspect * 1.4, uv.y * 3.6) + vec2(iTime * 0.008 * speed, 0.0);
        float n = 0.56 * smoothNoise(q * 1.5) + 0.29 * smoothNoise(q * 3.3 + 11.0) + 0.15 * smoothNoise(q * 7.1 + 23.0);
        float cover = smoothstep(0.80 - 0.50 * clouds, 1.02 - 0.38 * clouds, n) * smoothstep(0.05, 0.35, uv.y);
        vec3 cloud = mix(vec3(0.070, 0.085, 0.140), vec3(0.95, 0.97, 1.0), day);
        cloud = mix(cloud, vec3(1.0, 0.66, 0.52), glow * 0.7);
        col = mix(col, cloud, cover * 0.72);
    }
    col += (fract(sin(dot(fragCoord, vec2(12.9898, 78.233))) * 43758.5453) - 0.5) / 160.0;
    fragColor = vec4(col, 1.0);
}
