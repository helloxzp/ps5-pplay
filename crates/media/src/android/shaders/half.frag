// The next luma level: half the one before each way. One tap between four pixels, where
// linear filtering averages them.
precision highp float;

uniform sampler2D finer;
in vec2 uv;
out vec4 level;

void main() {
    level = vec4(texture(finer, uv).r);
}
