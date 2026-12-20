// A program for one sort of quad has these as constants, see programs.rs. In the one for any, each quad says.
#ifdef SORTED
#define OUTLINED false
#else
uniform bool uIsTinted;
// A single colour is tinted already, and is in no row of the ramps.
#define TINTED (uIsTinted && (KIND != 0 || vUv.y > 0.0))
#define OUTLINED (vKind.z > 0.5)
#define KIND int(vKind.x + 0.5)
#define PLAIN false
#define ROUND (vRadii != vec4(0.0))
#define EDGED (KIND == 0 || KIND == 4 || (KIND == 2 && ROUND))
#define SIDE int(floor(vKind.z + 0.5))
#define CLIPPED (vClip.z < 1e6 && (KIND != 3 || SIDE < 0))
#define BLURRED (vKind.y > 0.3)
#define COVERED (KIND == 2 && vKind.z < 0.0)
#define PAIRED false
#endif

uniform mediump vec4 uTint[3];
uniform vec4 uFromUpper;

mediump vec4 tinted(mediump vec4 c) {
  if (TINTED) c.rgb = clamp(vec3(dot(uTint[0], c), dot(uTint[1], c), dot(uTint[2], c)), 0.0, c.a);
  return c;
}

mediump vec4 picture() {
  mediump vec4 c = texture(uPicture, vUv);
  c = OUTLINED ? c.a * vColor : tinted(c) * vColor;
  if (PAIRED) c += tinted(texture(uUnder, vUv * uFromUpper.xy + uFromUpper.zw)) * (1.0 - c.a);
  return c;
}

float shadow() {
  float d = edge(vPos, vShape.zw, vRadii);
  float a = BLURRED ? 1.0 - smoothstep(-1.8 * vKind.y, 1.8 * vKind.y, d) : clamp(0.5 - d, 0.0, 1.0);
  if (SIDE > 0) return (1.0 - a) * inClip();
  return SIDE == 0 ? a * (1.0 - inClip()) : a;
}

float shape() {
  if (ROUND) return inside(vPos, vShape.zw, vRadii);
  vec2 past = abs(vPos) - vShape.zw;
  return clamp(0.5 - max(past.x, past.y), 0.0, 1.0);
}

void main() {
  mediump vec4 c = vColor;
  float cover = masked();
  if (KIND == 1) c *= texture(uAtlas, vUv).r;
  else if (KIND == 2) c = picture();
  else if (KIND == 3) cover *= shadow();
  else if (KIND == 4) c *= tinted(ramp(length(vUv), vKind.y));
  else if (!PLAIN) c *= tinted(ramp(vUv.x, vUv.y));
  if (EDGED) cover *= shape();
  if (CLIPPED) cover *= inClip();
  if (COVERED) cover *= (1.0 + vKind.z) / (1.0 + cover * vKind.z);
  oColor = c * cover;
}
