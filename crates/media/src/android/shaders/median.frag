// The median of each vector component over the block and its eight neighbours, which removes
// single wrong vectors and keeps the edge between two motions where it is. The exchanges are
// crate::motion::MEDIAN_NETWORK, in that order; a test reads them from this file.
precision highp float;

uniform sampler2D flow;
out vec4 median;

#define S(a, b) low = min(a, b); b = max(a, b); a = low;

void main() {
    ivec2 at = ivec2(gl_FragCoord.xy);
    ivec2 last = textureSize(flow, 0) - 1;
    vec4 low;
    vec4 v0 = texelFetch(flow, clamp(at + ivec2(-1, -1), ivec2(0), last), 0);
    vec4 v1 = texelFetch(flow, clamp(at + ivec2(0, -1), ivec2(0), last), 0);
    vec4 v2 = texelFetch(flow, clamp(at + ivec2(1, -1), ivec2(0), last), 0);
    vec4 v3 = texelFetch(flow, clamp(at + ivec2(-1, 0), ivec2(0), last), 0);
    vec4 v4 = texelFetch(flow, at, 0);
    vec4 v5 = texelFetch(flow, clamp(at + ivec2(1, 0), ivec2(0), last), 0);
    vec4 v6 = texelFetch(flow, clamp(at + ivec2(-1, 1), ivec2(0), last), 0);
    vec4 v7 = texelFetch(flow, clamp(at + ivec2(0, 1), ivec2(0), last), 0);
    vec4 v8 = texelFetch(flow, clamp(at + ivec2(1, 1), ivec2(0), last), 0);
    S(v0, v3) S(v1, v4) S(v2, v5) S(v0, v1) S(v0, v2) S(v4, v5) S(v3, v5)
    S(v1, v2) S(v3, v4) S(v1, v3) S(v1, v6) S(v4, v6) S(v2, v6)
    S(v2, v3) S(v4, v7) S(v2, v4) S(v3, v7)
    S(v4, v8) S(v3, v8) S(v3, v4)
    median = v4;
}
