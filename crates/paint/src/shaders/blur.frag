#version 300 es
precision highp float;
in vec2 vTexel;
uniform mediump sampler2D uPicture;
// How much of the texture is drawn on, and the size of a texel.
uniform vec2 uDrawn;
uniform vec2 uTexel;
uniform vec2 uAlong;
// Each a distance between two texels, for the sampler to mix, and the weight of both.
uniform vec2 uTaps[16];
uniform int uCount;
out mediump vec4 oColor;

// Past an edge it goes back the way it came.
mediump vec4 at(vec2 texel) {
  texel = uDrawn - abs(uDrawn - abs(texel));
  return texture(uPicture, texel * uTexel);
}

void main() {
  mediump vec4 c = at(vTexel) * uTaps[0].y;
  for (int i = 1; i < uCount; i++)
    c += (at(vTexel + uAlong * uTaps[i].x) + at(vTexel - uAlong * uTaps[i].x)) * uTaps[i].y;
  oColor = c;
}
