// Contours: a map of hills that slowly change shape (nouwall built-in, CC0).
// @param ground color #0e1a24 "Background" "Latar"
// @param line color #58c4b0 "Lines" "Garis"
// @param density float 9.0 4.0..18.0 "Density" "Kerapatan"
// @param fill bool true "Shade the heights" "Warnai ketinggian"
// @param speed float 1.0 0.0..3.0 "Speed" "Kecepatan"
float corner(vec2 p) {
    p = fract(p * vec2(0.1031, 0.1030));
    p += dot(p, p.yx + 33.33);
    return fract((p.x + p.y) * p.x);
}

float smoothNoise(vec2 p) {
    vec2 i = floor(p);
    vec2 f = fract(p);
    vec2 s = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
    return mix(mix(corner(i), corner(i + vec2(1.0, 0.0)), s.x),
               mix(corner(i + vec2(0.0, 1.0)), corner(i + vec2(1.0, 1.0)), s.x), s.y);
}

void mainImage(out vec4 fragColor, in vec2 fragCoord) {
    vec2 uv = fragCoord / iResolution.y;
    float t = iTime * 0.02 * speed;
    vec2 p = uv * 1.7 + vec2(t, 40.0);
    // Two fields sliding over each other change the shapes, not just the place.
    float h = 0.62 * smoothNoise(p) + 0.38 * smoothNoise(p * 1.6 + vec2(17.0 - 2.4 * t, 3.0 + t));
    float level = h * density;
    float width = fwidth(level) + 1e-5;
    float away = abs(fract(level + 0.5) - 0.5) / width;
    float number = floor(level + 0.5);
    float thick = mod(number, 4.0) < 0.5 ? 1.5 : 0.75;
    float ink = 1.0 - smoothstep(thick, thick + 1.0, away);
    vec3 col = ground;
    if (fill) {
        col = mix(ground * 0.75, mix(ground, line, 0.30), smoothstep(0.2, 0.85, floor(level) / density));
    }
    col = mix(col, line, ink * (thick > 1.0 ? 0.85 : 0.42));
    fragColor = vec4(col, 1.0);
}
