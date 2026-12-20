IN vec2 aPos;
IN vec2 aUv;
IN vec4 aColor;
IN vec3 aKind;
IN vec4 aShape;
IN vec4 aRadii;
IN vec4 aClip;
IN vec4 aClipRadii;
// What pixels are scaled by, and what is added then.
uniform vec4 uView;
uniform HIGHEST vec4 uMask[3];
OUT vec2 vUv;
// From its shape's centre, which keeps edges sharp where fragment shaders have half floats alone.
OUT vec2 vPos;
OUT vec3 vMask;
FLAT OUT lowp vec4 vColor;
FLAT OUT vec3 vKind;
FLAT OUT vec4 vShape;
FLAT OUT vec4 vRadii;
// With its centre from the shape's.
FLAT OUT vec4 vClip;
FLAT OUT vec4 vClipRadii;

void main() {
  vUv = aUv;
  vPos = aPos - aShape.xy;
  vec3 at = vec3(aPos, 1.0);
  vMask = vec3(dot(uMask[0].xyz, at), dot(uMask[1].xyz, at), dot(uMask[2].xyz, at));
  vColor = aColor;
  vKind = aKind;
  vShape = aShape;
  vRadii = aRadii;
  vClip = vec4(aClip.xy - aShape.xy, aClip.zw);
  vClipRadii = aClipRadii;
  gl_Position = vec4(aPos * uView.xy + uView.zw, 0.0, 1.0);
}
