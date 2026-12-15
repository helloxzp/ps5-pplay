#extension GL_OES_EGL_image_external_essl3 : require
// The finest luma level: a quarter of the picture each way, every pixel the mean of 4x4 of the
// picture's. Four taps, each between four pixels, where linear filtering averages them.
precision highp float;

uniform samplerExternalOES frame;
uniform vec4 crop;
uniform vec4 bounds;
// One pixel of the picture, in picture coordinates.
uniform vec2 pixel;
in vec2 uv;
out vec4 level;

float luma(vec2 at) {
    vec3 rgb = texture(frame, clamp(crop.xy + at * crop.zw, bounds.xy, bounds.zw)).rgb;
    return dot(rgb, vec3(0.2126, 0.7152, 0.0722));
}

void main() {
    float sum = luma(uv + vec2(-1.0, -1.0) * pixel) + luma(uv + vec2(1.0, -1.0) * pixel)
        + luma(uv + vec2(-1.0, 1.0) * pixel) + luma(uv + vec2(1.0, 1.0) * pixel);
    level = vec4(sum * 0.25);
}
