#extension GL_OES_EGL_image_external_essl3 : require
// A decoded frame as it is. The driver turns the decoder's YUV into RGB.
precision highp float;

uniform samplerExternalOES frame;
// Where the picture lies in the decoder's buffer: offset and size, then the centres of its
// first and last pixels, all in texture coordinates. Buffers are often larger than the picture.
uniform vec4 crop;
uniform vec4 bounds;
in vec2 uv;
out vec4 color;

void main() {
    color = vec4(texture(frame, clamp(crop.xy + uv * crop.zw, bounds.xy, bounds.zw)).rgb, 1.0);
}
