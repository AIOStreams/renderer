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
uniform mediump sampler2D uBehind;
// A mask that was drawn to a texture, where its part of the page starts and what takes pixels there.
uniform mediump sampler2D uCut;
uniform vec4 uCutFrom;
uniform vec2 uCutLast;
uniform bool uIsCut;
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

// Its colours, gone some way to grey, or only its outline.
mediump vec4 picture() {
  mediump vec4 c = texture(uPicture, vUv);
  if (vKind.z > 0.5) return c.a * vColor;
  if (vKind.y != 0.0) c.rgb = clamp(mix(c.rgb, vec3(dot(c.rgb, vec3(0.2126, 0.7152, 0.0722))), vKind.y), 0.0, c.a);
  return c * vColor;
}

float masked() {
  float cover = 1.0;
  if (uIsCut) cover = texture(uCut, clamp((vPos - uCutFrom.xy) * uCutFrom.zw, vec2(0.0), uCutLast)).a;
  for (int i = 0; i < uMasks; i++)
    cover *= ramp(dot(uMask[i].xyz, vec3(vPos, 1.0)), uMask[i].w).a;
  return cover;
}
