// Silk: slow folds of cloth in soft light (nouwall built-in, CC0).
// @param shade color #1b2a5c "Cloth" "Kain"
// @param light color #d9b8ff "Light" "Cahaya"
// @param folds float 1.0 0.5..2.5 "Folds" "Lipatan"
// @param speed float 1.0 0.0..3.0 "Speed" "Kecepatan"
void mainImage(out vec4 fragColor, in vec2 fragCoord) {
    vec2 uv = (2.0 * fragCoord - iResolution.xy) / iResolution.y;
    float t = iTime * 0.09 * speed;
    vec2 p = mat2(0.86, 0.51, -0.51, 0.86) * uv * vec2(1.7, 0.75) * folds + vec2(0.3, 1.1);
    // Bend the cloth a few times, each fold finer than the last.
    for (int i = 1; i < 5; i++) {
        float k = float(i);
        p += 0.58 / k * sin(k * 1.25 * p.yx + vec2(t * 1.3 + k * 1.9, k * 4.3 - t));
    }
    float a = p.x * 3.4 + p.y * 1.3;
    float height = 0.5 + 0.5 * sin(a);
    float facing = 0.5 + 0.5 * cos(a + 0.55);
    float sheen = 0.5 + 0.5 * sin(p.y * 2.1 - p.x * 0.7 + 0.8);
    vec3 col = mix(shade * 0.22, shade, height);
    col = mix(col, light, (0.12 + 0.34 * sheen) * facing * facing * facing);
    col += light * 0.30 * pow(facing, 22.0) * sheen;
    col *= 1.0 - 0.22 * dot(uv, uv) / 3.0;
    // A little noise hides banding in the dark parts.
    col += (fract(sin(dot(fragCoord, vec2(12.9898, 78.233))) * 43758.5453) - 0.5) / 160.0;
    fragColor = vec4(col, 1.0);
}
