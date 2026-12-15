#extension GL_OES_EGL_image_external_essl3 : require
// The picture halfway between two frames, at full size (crate::motion::keep is the weight on
// the CPU). The earlier frame is fetched half a vector back along the forward motion, the later
// one half a vector back along the backward motion, and the two are averaged. Where the picture
// did not change, where the two directions disagree and where the two colours do, the later
// frame is shown as it is.
precision highp float;

uniform samplerExternalOES earlier;
uniform samplerExternalOES later;
// The smoothed vectors of the finest level, and that level's luma for both frames.
uniform sampler2D flow;
uniform sampler2D luma_earlier;
uniform sampler2D luma_later;
uniform vec4 crop;
uniform vec4 bounds;
// One pixel of the finest luma level, in picture coordinates.
uniform vec2 cell;
in vec2 uv;
out vec4 color;

vec2 inside(vec2 at) {
    return clamp(crop.xy + at * crop.zw, bounds.xy, bounds.zw);
}

void main() {
    float moved = abs(texture(luma_earlier, uv).r - texture(luma_later, uv).r);
    float keep = 1.0 - smoothstep(STILL_LO, STILL_HI, moved);
    vec3 made = vec3(0.0);
    if (keep < 1.0) {
        vec4 vectors = (texture(flow, uv) * 255.0 - FLOW_ZERO) / FLOW_SCALE;
        vec3 from_earlier = texture(earlier, inside(uv - 0.5 * vectors.xy * cell)).rgb;
        vec3 from_later = texture(later, inside(uv - 0.5 * vectors.zw * cell)).rgb;
        float apart = length(vectors.xy + vectors.zw);
        float unlike = abs(dot(from_earlier - from_later, vec3(0.2126, 0.7152, 0.0722)));
        float agree = (1.0 - smoothstep(APART_LO, APART_HI, apart))
            * (1.0 - smoothstep(UNLIKE_LO, UNLIKE_HI, unlike));
        keep = max(keep, 1.0 - agree);
        made = 0.5 * (from_earlier + from_later);
    }
    if (keep > 0.0) {
        made = mix(made, texture(later, inside(uv)).rgb, keep);
    }
    color = vec4(made, 1.0);
}
