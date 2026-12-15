// One half-displacement per 8x8 output tile. Search symmetrically around
// the midpoint so translations in either direction have the same cost.
constexpr sampler pixelSampler(coord::pixel, address::clamp_to_edge, filter::linear);

static float residual(texture2d<float> a, texture2d<float> b, float2 p, float2 v) {
    float cost = 0;
    for (int j = -3; j <= 3; j += 2) {
        for (int i = -3; i <= 3; i += 2) {
            float2 q = p + float2(i,j);
            cost += abs(a.sample(pixelSampler,q-v).r - b.sample(pixelSampler,q+v).r);
        }
    }
    return cost / 16.0 + 0.001 * length(v);
}

fragment float4 midpoint_motion(VertexOut in [[stage_in]],
                               texture2d<float> a [[texture(0)]],
                               texture2d<float> b [[texture(1)]]) {
    float2 p = in.position.xy * 8.0;
    float2 best = 0;
    float original = residual(a,b,p,best);
    float score = original;
    if (original > 0.01) {
        for (float step = 4.0; step >= 0.5; step *= 0.5) {
            float2 base = best;
            for (int y = -1; y <= 1; ++y) {
                for (int x = -1; x <= 1; ++x) {
                    if (x == 0 && y == 0) continue;
                    float2 candidate = base + float2(x,y) * step;
                    float c = residual(a,b,p,candidate);
                    if (c < score) { best = candidate; score = c; }
                }
            }
        }
    }
    return float4(best, 1.0 - smoothstep(0.035,0.12,score), 1);
}

// Fall back to the earlier picture when matching is unreliable. Reuse the
// luma field for UV, whose texels span two luma samples in each dimension.
fragment float4 midpoint_plane(VertexOut in [[stage_in]],
                              texture2d<float> a [[texture(0)]],
                              texture2d<float> b [[texture(1)]],
                              texture2d<float> flow [[texture(2)]],
                              texture2d<float> luma [[texture(3)]]) {
    float scale = float(luma.get_width()) / float(a.get_width());
    float2 p = in.position.xy;
    float3 f = flow.sample(pixelSampler, p * (scale / 8.0)).xyz;
    float2 v = f.xy / scale;
    float2 left = a.sample(pixelSampler,p-v).rg;
    float2 right = b.sample(pixelSampler,p+v).rg;
    float2 diff = abs(right-left);
    float weight = f.z * (1.0 - smoothstep(0.06,0.20,max(diff.x,diff.y)));
    return float4(mix(a.read(uint2(p)).rg, 0.5*(left+right), weight),0,1);
}
