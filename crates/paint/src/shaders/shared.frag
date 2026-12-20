IN vec2 vUv;
IN vec2 vPos;
// Where in each mask's ramp the pixel is.
IN vec3 vMask;
FLAT IN lowp vec4 vColor;
FLAT IN vec3 vKind;
FLAT IN vec4 vShape;
FLAT IN vec4 vRadii;
FLAT IN vec4 vClip;
FLAT IN vec4 vClipRadii;
uniform mediump sampler2D uPicture;
uniform mediump sampler2D uAtlas;
uniform mediump sampler2D uRamps;
uniform mediump sampler2D uBehind;
uniform mediump sampler2D uUnder;
// A mask that was drawn to a texture, where its part of the page starts and what takes pixels there.
uniform mediump sampler2D uCut;
uniform vec4 uCutFrom;
uniform vec2 uCutLast;
uniform HIGHEST vec4 uMask[3];

#ifndef SORTED
uniform bool uIsCut;
uniform int uMasks;
#define CUT uIsCut
#define MASKS uMasks
#endif

// The signed distance from `p` to the edge of a rounded box half `size` large around 0, in pixels.
float edge(vec2 p, vec2 size, vec4 radii) {
  vec2 side = p.x < 0.0 ? radii.xw : radii.yz;
  float r = min(p.y < 0.0 ? side.x : side.y, min(size.x, size.y));
  vec2 q = abs(p) - size + r;
  return length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - r;
}

float inside(vec2 p, vec2 size, vec4 radii) {
  return clamp(0.5 - edge(p, size, radii), 0.0, 1.0);
}

float inClip() {
  return inside(vPos - vClip.xy, vClip.zw, vClipRadii);
}

vec2 onPage() {
  return vPos + vShape.xy;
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
  if (CUT) cover = texture(uCut, clamp((onPage() - uCutFrom.xy) * uCutFrom.zw, vec2(0.0), uCutLast)).a;
  if (MASKS > 0) cover *= ramp(vMask.x, uMask[0].w).a;
  if (MASKS > 1) cover *= ramp(vMask.y, uMask[1].w).a;
  if (MASKS > 2) cover *= ramp(vMask.z, uMask[2].w).a;
  return cover;
}
