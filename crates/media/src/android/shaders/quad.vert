// One triangle that covers the target. `uv` is the place in the picture, (0, 0) at its top
// left: offscreen targets keep the picture's rows in order (row 0 first), the window has its
// origin at the bottom, so `flip` is 1 for the window and 0 otherwise.
uniform float flip;
out vec2 uv;

void main() {
    vec2 corner = vec2(float((gl_VertexID << 1) & 2), float(gl_VertexID & 2));
    uv = vec2(corner.x, mix(corner.y, 1.0 - corner.y, flip));
    gl_Position = vec4(corner * 2.0 - 1.0, 0.0, 1.0);
}
