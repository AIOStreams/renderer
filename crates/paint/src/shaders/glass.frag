// Where its part of the page starts, and what takes pixels from there to the texture.
uniform vec4 uFrom;
// The last texel that is drawn on.
uniform vec2 uLast;
uniform float uBend;
uniform mat4 uColors;
uniform vec4 uAdded;

void main() {
  vec2 at = vPos;
  if (uBend != 0.0) {
    vec4 map = texture(uPicture, vUv);
    at += (map.xy - 0.5 * map.a) * uBend;
  }
  vec4 c = texture(uBehind, clamp((at - uFrom.xy) * uFrom.zw, vec2(0.0), uLast));
  c = uColors * c + uAdded * c.a;
  // Less than one step of the screen's colours, so that a strong blur leaves no bands.
  float grain = fract(52.9829189 * fract(dot(gl_FragCoord.xy, vec2(0.06711056, 0.00583715))));
  c.rgb = clamp(c.rgb + (grain - 0.5) / 255.0, 0.0, c.a);
  float cover = inside(vShape, vRadii) * masked();
  if (vClip.z < 1e6) cover *= inside(vClip, vClipRadii);
  oColor = c * vColor * cover;
}
