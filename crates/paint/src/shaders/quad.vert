#version 300 es
precision highp float;
layout(location = 0) in vec2 aPos;
layout(location = 1) in vec2 aUv;
layout(location = 2) in vec4 aColor;
layout(location = 3) in vec3 aKind;
layout(location = 4) in vec4 aShape;
layout(location = 5) in vec4 aRadii;
layout(location = 6) in vec4 aClip;
layout(location = 7) in vec4 aClipRadii;
// What pixels are scaled by, and what is added then.
uniform vec4 uView;
uniform vec4 uMask[3];
out vec2 vUv;
out vec2 vPos;
out vec3 vMask;
flat out lowp vec4 vColor;
flat out vec3 vKind;
flat out vec4 vShape;
flat out vec4 vRadii;
flat out vec4 vClip;
flat out vec4 vClipRadii;

void main() {
  vUv = aUv;
  vPos = aPos;
  vec3 at = vec3(aPos, 1.0);
  vMask = vec3(dot(uMask[0].xyz, at), dot(uMask[1].xyz, at), dot(uMask[2].xyz, at));
  vColor = aColor;
  vKind = aKind;
  vShape = aShape;
  vRadii = aRadii;
  vClip = aClip;
  vClipRadii = aClipRadii;
  gl_Position = vec4(aPos * uView.xy + uView.zw, 0.0, 1.0);
}
