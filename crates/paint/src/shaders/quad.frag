void main() {
  mediump vec4 c;
  float cover = masked();
  if (vKind.x < 0.5) {
    c = vColor * ramp(vUv.x, vUv.y);
    cover *= inside(vShape, vRadii);
  } else if (vKind.x < 1.5) {
    c = vColor * texture(uAtlas, vUv).r;
  } else if (vKind.x < 2.5) {
    c = picture();
    if (vRadii != vec4(0.0)) cover *= inside(vShape, vRadii);
  } else if (vKind.x > 3.5) {
    c = vColor * ramp(length(vUv), vKind.y);
    cover *= inside(vShape, vRadii);
  } else {
    float d = edge(vShape, vRadii);
    float sigma = vKind.y;
    float a = sigma > 0.3 ? 1.0 - smoothstep(-1.8 * sigma, 1.8 * sigma, d) : clamp(0.5 - d, 0.0, 1.0);
    if (vKind.z > 0.5) a = (1.0 - a) * inside(vClip, vClipRadii);
    else if (vKind.z > -0.5) a *= 1.0 - inside(vClip, vClipRadii);
    c = vColor * a;
  }
  bool isHollow = vKind.x > 2.5 && vKind.x < 3.5 && vKind.z > -0.5;
  if (!isHollow && vClip.z < 1e6) cover *= inside(vClip, vClipRadii);
  oColor = c * cover;
}
