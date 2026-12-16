#version 300 es
precision highp float;
in vec2 vUv;
in vec2 vPos;
flat in lowp vec4 vColor;
flat in vec3 vKind;
flat in vec4 vShape;
flat in vec4 vRadii;
flat in vec4 vClip;
flat in vec4 vClipRadii;
uniform mediump sampler2D uPicture;
uniform mediump sampler2D uAtlas;
uniform mediump sampler2D uRamps;
uniform vec4 uMask[3];
uniform int uMasks;
out mediump vec4 oColor;

// The signed distance to a rounded box's edge, in pixels.
float edge(vec4 b, vec4 radii) {
  vec2 p = vPos - b.xy;
  vec2 side = p.x < 0.0 ? radii.xw : radii.yz;
  float r = min(p.y < 0.0 ? side.x : side.y, min(b.z, b.w));
  vec2 q = abs(p) - b.zw + r;
  return length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - r;
}

float inside(vec4 b, vec4 radii) {
  return clamp(0.5 - edge(b, radii), 0.0, 1.0);
}

mediump vec4 ramp(float at, float row) {
  return texture(uRamps, vec2(at, (row + 0.5) / 256.0));
}

void main() {
  mediump vec4 c;
  float cover = 1.0;
  if (vKind.x < 0.5) {
    c = vColor * ramp(vUv.x, vUv.y);
    cover = inside(vShape, vRadii);
  } else if (vKind.x < 1.5) {
    c = vColor * texture(uAtlas, vUv).r;
  } else if (vKind.x < 2.5) {
    c = texture(uPicture, vUv) * vColor;
  } else if (vKind.x > 3.5) {
    c = vColor * ramp(length(vUv), vKind.y);
    cover = inside(vShape, vRadii);
  } else {
    float d = edge(vShape, vRadii);
    float sigma = vKind.y;
    float a = sigma > 0.3 ? 1.0 - smoothstep(-1.8 * sigma, 1.8 * sigma, d) : clamp(0.5 - d, 0.0, 1.0);
    if (vKind.z > 0.5) a = (1.0 - a) * inside(vClip, vClipRadii);
    else if (vKind.z > -0.5) a *= 1.0 - inside(vClip, vClipRadii);
    c = vColor * a;
  }
  if ((vKind.x < 2.5 || vKind.x > 3.5) && vClip.z < 1e6) cover *= inside(vClip, vClipRadii);
  for (int i = 0; i < uMasks; i++)
    cover *= ramp(dot(uMask[i].xyz, vec3(vPos, 1.0)), uMask[i].w).a;
  oColor = c * cover;
}
