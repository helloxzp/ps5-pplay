#extension GL_OES_EGL_image_external_essl3 : require
// Luma at every fourth pixel of a frame, each way, for the repeat detector (crate::dedup),
// which reads the result back. Four samples of a row go into one RGBA pixel, so the bytes read
// back are the samples in order. Video range (16 to 235), the scale the detector's thresholds
// are in.
precision highp float;

uniform samplerExternalOES frame;
uniform vec4 crop;
uniform vec4 bounds;
// The picture's size in pixels.
uniform vec2 size;
out vec4 samples;

float luma(vec2 pixel) {
    vec2 at = (pixel + 0.5) / size;
    vec3 rgb = texture(frame, clamp(crop.xy + at * crop.zw, bounds.xy, bounds.zw)).rgb;
    return (16.0 + 219.0 * dot(rgb, vec3(0.2126, 0.7152, 0.0722))) / 255.0;
}

void main() {
    vec2 first = floor(gl_FragCoord.xy) * vec2(16.0, 4.0);
    samples = vec4(
        luma(first),
        luma(first + vec2(4.0, 0.0)),
        luma(first + vec2(8.0, 0.0)),
        luma(first + vec2(12.0, 0.0)));
}
