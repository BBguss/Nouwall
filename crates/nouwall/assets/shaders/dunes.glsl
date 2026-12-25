// Dunes: layers of sand under a low sun (nouwall built-in, CC0).
// @param palette choice 2 [Dawn|Day|Dusk|Night] "Light" "Cahaya"
// @param haze float 0.6 0.0..1.0 "Haze" "Kabut"
// @param speed float 1.0 0.0..3.0 "Speed" "Kecepatan"
float ridge(float x, float seed) {
    vec3 w = sin(x * vec3(0.5, 1.7, 4.3) + seed * vec3(3.7, 7.1, 1.9));
    // The folded wave gives crests instead of round hills.
    return 0.75 - 1.5 * abs(w.x) + 0.30 * w.y + 0.08 * w.z;
}

void mainImage(out vec4 fragColor, in vec2 fragCoord) {
    vec2 uv = fragCoord / iResolution.xy;
    float aspect = iResolution.x / iResolution.y;
    float t = iTime * 0.012 * speed;

    vec3 top = vec3(0.17, 0.13, 0.33);
    vec3 low = vec3(0.98, 0.56, 0.36);
    vec3 sand = vec3(0.46, 0.20, 0.24);
    vec3 sun = vec3(1.0, 0.80, 0.55);
    vec2 at = vec2(0.66, 0.60);
    if (palette == 0) {
        top = vec3(0.36, 0.50, 0.72); low = vec3(0.98, 0.80, 0.72); sand = vec3(0.60, 0.42, 0.42); sun = vec3(1.0, 0.93, 0.80); at = vec2(0.30, 0.62);
    } else if (palette == 1) {
        top = vec3(0.20, 0.47, 0.76); low = vec3(0.78, 0.89, 0.94); sand = vec3(0.80, 0.58, 0.36); sun = vec3(1.0, 0.98, 0.90); at = vec2(0.72, 0.84);
    } else if (palette == 3) {
        top = vec3(0.02, 0.03, 0.09); low = vec3(0.10, 0.15, 0.30); sand = vec3(0.09, 0.11, 0.21); sun = vec3(0.80, 0.86, 1.0); at = vec2(0.72, 0.80);
    }

    vec3 col = mix(low, top, smoothstep(0.42, 1.0, uv.y));
    float d = length((uv - at) * vec2(aspect, 1.0));
    col += sun * 0.30 * exp(-d * 5.0);
    col = mix(col, sun, smoothstep(0.052, 0.046, d));

    float px = 1.5 / iResolution.y;
    for (int i = 0; i < 5; i++) {
        float k = float(i);
        float near = k / 4.0;
        float x = (uv.x * aspect) * mix(2.6, 1.1, near) + t * (1.0 + 2.5 * near) + k * 5.3;
        float h = mix(0.50, 0.10, near) + mix(0.030, 0.085, near) * ridge(x, k);
        float depth = max(h - uv.y, 0.0);
        // Slope of the ridge: the side towards the sun is lit. The border
        // between light and shade runs down the dune at an angle.
        float s = x + depth * 2.6;
        float slope = (ridge(s + 0.06, k) - ridge(s - 0.06, k)) * 8.0;
        float lit = clamp(0.5 + 0.5 * slope * clamp((at.x - uv.x) * 4.0, -1.0, 1.0), 0.0, 1.0);
        vec3 dune = sand * mix(1.15, 0.42, near);
        dune = mix(dune * 0.72, dune + sun * 0.16, lit * exp(-depth * 7.0));
        dune = mix(dune, low, haze * (1.0 - near) * 0.75);
        col = mix(col, dune, smoothstep(-px, px, h - uv.y));
    }
    col += (fract(sin(dot(fragCoord, vec2(12.9898, 78.233))) * 43758.5453) - 0.5) / 160.0;
    fragColor = vec4(col, 1.0);
}
