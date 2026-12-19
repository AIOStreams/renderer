precision highp float;
in vec2 vUv;
in vec2 vPos;
// Where in each mask's ramp the pixel is.
in vec3 vMask;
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
uniform mediump sampler2D uUnder;
// A mask that was drawn to a texture, where its part of the page starts and what takes pixels there.
uniform mediump sampler2D uCut;
uniform vec4 uCutFrom;
uniform vec2 uCutLast;
uniform vec4 uMask[3];
out mediump vec4 oColor;

#ifndef SORTED
uniform bool uIsCut;
uniform int uMasks;
#define CUT uIsCut
#define MASKS uMasks
#endif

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

// A row past the 256 ramps repeats its gradient past the ends, or past 512 reflects it.
mediump vec4 ramp(float at, float row) {
  if (row >= 256.0) {
    float spread = floor(row / 256.0);
    at = spread == 1.0 ? fract(at) : 1.0 - abs(mod(at, 2.0) - 1.0);
    row -= spread * 256.0;
  }
  return texture(uRamps, vec2(at, (row + 0.5) / 256.0));
}

float masked() {
  float cover = 1.0;
  if (CUT) cover = texture(uCut, clamp((vPos - uCutFrom.xy) * uCutFrom.zw, vec2(0.0), uCutLast)).a;
  for (int i = 0; i < MASKS; i++) cover *= ramp(vMask[i], uMask[i].w).a;
  return cover;
}
