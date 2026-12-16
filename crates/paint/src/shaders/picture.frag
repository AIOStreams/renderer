#version 300 es
precision highp float;
in vec2 vUv;
in vec2 vPos;
flat in lowp vec4 vColor;
uniform mediump sampler2D uPicture;
uniform mediump sampler2D uRamps;
uniform vec4 uMask[3];
uniform int uMasks;
out mediump vec4 oColor;

void main() {
  mediump vec4 c = texture(uPicture, vUv) * vColor;
  for (int i = 0; i < uMasks; i++)
    c *= texture(uRamps, vec2(dot(uMask[i].xyz, vec3(vPos, 1.0)), (uMask[i].w + 0.5) / 256.0)).a;
  oColor = c;
}
