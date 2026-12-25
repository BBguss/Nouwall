// Constructs that shaders written for Shadertoy use a lot. Shared by the
// translation tests here and the compiler test in the app crate.

pub const TEXTURES: &str = "void mainImage(out vec4 c, in vec2 f) { vec2 uv = f / iResolution.xy; c = texture(iChannel0, uv) + texture(iChannel2, uv, 1.) + textureLod(iChannel2, uv, 0.) + texelFetch(iChannel0, ivec2(f), 0) + texture2D(iChannel0, uv) + vec4(textureSize(iChannel0, 0), 0, 0); }";

pub const TEXTURE_IN_LOOP: &str = "void mainImage(out vec4 c, in vec2 f) { c = vec4(0); for (int i = 0; i < int(f.x); i++) c += texture(iChannel0, f * float(i)) + texture(iChannel0, f, 2.); }";

pub const CONSTRUCTS: &[(&str, &str)] = &[
    ("loops", "void mainImage(out vec4 c, in vec2 f) { float s = 0.; for (int i = 0; i < 100; i++) { if (i == 7) continue; if (s > 9.) break; s += .1; } int k = 0; while (k < 5) { k++; } do { k--; } while (k > 0); c = vec4(s + float(k)); }"),
    ("matrices", "mat2 rot(float a) { float s = sin(a), c = cos(a); return mat2(c, -s, s, c); }\nvoid mainImage(out vec4 c, in vec2 f) { vec2 p = f / iResolution.xy; p *= rot(iTime); p = rot(.5) * p; mat3 m = mat3(1.0); vec3 q = m * vec3(p, 1.); q.xy *= mat2(1, 2, 3, 4); c = vec4(q, m[1][1]); }"),
    ("arrays", "const vec3 pal[3] = vec3[3](vec3(1, 0, 0), vec3(0, 1, 0), vec3(0, 0, 1));\nvoid mainImage(out vec4 c, in vec2 f) { float w[4]; for (int i = 0; i < 4; i++) w[i] = float(i); int n = int(mod(f.x, 3.0)); c = vec4(pal[n] * w[n], 1.); }"),
    ("early return", "float map(vec3 p) { if (p.x > 1.) return 1.; return length(p); }\nvoid mainImage(out vec4 c, in vec2 f) { c = vec4(0); if (f.x < 10.) { c = vec4(1); return; } for (int i = 0; i < 64; i++) { if (map(vec3(f, float(i))) < .01) { c = vec4(.5); return; } } }"),
    ("out parameters", "void split(in vec2 p, out float a, inout float b) { a = p.x; b += p.y; }\nvoid mainImage(out vec4 c, in vec2 f) { float a, b = 1.; split(f, a, b); c = vec4(a, b, 0, 1); }"),
    ("macros", "#define PI 3.14159\n#define S(a, b, t) smoothstep(a, b, t)\n#define T iTime\nvoid mainImage(out vec4 c, in vec2 f) { c = vec4(S(0., 1., sin(T * PI))); }"),
    ("structs", "struct Ray { vec3 o; vec3 d; };\nRay make(vec2 uv) { return Ray(vec3(0, 0, -3), normalize(vec3(uv, 1))); }\nvoid mainImage(out vec4 c, in vec2 f) { Ray r = make(f / iResolution.y); vec3 p = r.o + r.d * 2.; c = vec4(p, 1); }"),
    ("switch", "void mainImage(out vec4 c, in vec2 f) { int i = int(f.x) % 3; switch (i) { case 0: c = vec4(1); break; case 1: c = vec4(.5); default: c = vec4(0); } }"),
    ("bits", "uint h(uint x) { x ^= x >> 16u; x *= 0x7feb352du; return x ^ (x >> 15u); }\nvoid mainImage(out vec4 c, in vec2 f) { uint n = h(uint(f.x) + uint(f.y) * 1920u); c = vec4(float(n & 255u) / 255.); }"),
    ("derivatives", "void mainImage(out vec4 c, in vec2 f) { float d = length(f); float w = fwidth(d); c = vec4(smoothstep(-w, w, d - 50.) + dFdx(d) + dFdy(d)); }"),
    ("maths", "void mainImage(out vec4 c, in vec2 f) { vec3 n = normalize(vec3(f, 1)); vec3 r = reflect(n, vec3(0, 1, 0)); c = vec4(mod(r, 2.) + atan(n.y, n.x) + exp2(-n.z) + fract(n) + sign(r) + clamp(r, 0., 1.) + pow(abs(n), vec3(2)), inversesqrt(2.)); }"),
    ("comparisons", "void mainImage(out vec4 c, in vec2 f) { bvec2 b = lessThan(f, vec2(10)); c = all(b) ? vec4(1) : any(b) ? vec4(.5) : vec4(0); }"),
    ("frame rate and sizes", "void mainImage(out vec4 c, in vec2 f) { c = vec4(iFrameRate, iTimeDelta, iChannelTime[1], iChannelResolution[2].x) + float(iFrame) * iSampleRate; }"),
];
