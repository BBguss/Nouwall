// Strings: threads of light that swing with the sound of the computer
// (nouwall built-in, CC0). Without sound they move on their own.
// @param first color #ff7a59 "First colour" "Warna pertama"
// @param second color #6a7dff "Second colour" "Warna kedua"
// @param reaction float 1.0 0.0..2.0 "Reaction to sound" "Reaksi suara"
// @param speed float 1.0 0.0..3.0 "Speed" "Kecepatan"
void mainImage(out vec4 fragColor, in vec2 fragCoord) {
    vec2 uv = (2.0 * fragCoord - iResolution.xy) / iResolution.y;
    float half_width = iResolution.x / iResolution.y;
    float t = iTime * 0.35 * speed;
    vec3 sound = clamp(iAudio.xyz * reaction, 0.0, 1.0);

    vec3 col = mix(second, first, 0.5 + 0.5 * uv.x / half_width) * (0.035 + 0.05 * sound.x) * exp(-1.4 * uv.y * uv.y);
    // Fixed at both ends, widest in the middle.
    float x = uv.x / half_width;
    float swing = 1.0 - x * x;
    swing *= swing;
    for (int i = 0; i < 7; i++) {
        float k = float(i) / 6.0;
        float a = 0.10 + 0.12 * k;
        a += 0.42 * mix(sound.x, sound.y, k) * (0.5 + 0.5 * sin(k * 9.0));
        float y = a * swing * sin(uv.x * (1.3 + 1.1 * k) + t * (1.0 + 0.6 * k) + k * 5.0);
        y += 0.05 * sound.z * swing * sin(uv.x * 17.0 - t * 9.0 + k * 12.0);
        float d = abs(uv.y - y);
        vec3 tint = mix(first, second, k);
        col += tint * (0.0042 / (d + 0.0042) * 0.55 + 0.035 * exp(-d * 9.0)) * (0.55 + 0.45 * swing);
    }
    col = 1.0 - exp(-col * 1.35);
    fragColor = vec4(col, 1.0);
}
