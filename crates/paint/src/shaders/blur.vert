IN vec2 aCorner;
uniform HIGHEST vec2 uDrawn;
OUT vec2 vTexel;

void main() {
  vTexel = aCorner * uDrawn;
  gl_Position = vec4(aCorner * 2.0 - 1.0, 0.0, 1.0);
}
