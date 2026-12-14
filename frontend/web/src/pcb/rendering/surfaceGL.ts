import { RECT, TRIANGLE, ELLIPSE, MASK } from './surfaceInstances';

// Same vertex layout as copperGL, with a local box instead of endpoints.
// Signed half-width preserves reflection of asymmetric pads.
export const surfaceVertex = `#version 300 es
layout(location=0) in vec4 box;
layout(location=1) in vec4 shape;
layout(location=2) in vec4 colors;
uniform vec4 view;
uniform float pixel;
uniform float cssPixel;
out vec2 p;
flat out vec2 halfSize;
flat out vec4 geom;
flat out vec4 ink;
void main() {
  vec2 pos;
  geom = shape;
  ink = colors;
  halfSize = abs(box.zw);
  if (shape.z == ${MASK}.0) {
    pos = gl_VertexID == 0 ? box.xy : (gl_VertexID == 1 ? box.zw : shape.xy);
    p = vec2(0);
  } else if (shape.z == 0.0) {
    vec2 delta = box.zw-box.xy;
    float len = length(delta);
    vec2 axis = len > 0.0 ? delta/len : vec2(1,0);
    halfSize = vec2(0.5*len+shape.x,shape.x);
    geom.z = ${RECT}.0;
    p = (halfSize+pixel)*vec2((gl_VertexID & 1)==0?-1:1,gl_VertexID<2?-1:1);
    pos = box.xy+0.5*delta+axis*p.x+vec2(-axis.y,axis.x)*p.y;
  } else {
    if (shape.w < 0.0) geom.w = -shape.w*cssPixel;
    geom.x = min(shape.x, min(halfSize.x,halfSize.y));
    vec2 axis = vec2(cos(shape.y),sin(shape.y));
    p = (halfSize+geom.w*0.5+pixel)*vec2((gl_VertexID & 1)==0?-1:1,gl_VertexID<2?-1:1);
    pos = box.xy + axis*(sign(box.z)*p.x) + vec2(-axis.y,axis.x)*p.y;
  }
  gl_Position = vec4(((pos-view.xy)/view.zw*2.0-1.0)*vec2(1,-1),0,1);
}`;

export const surfaceFragment = `#version 300 es
precision highp float;
precision highp int;
in vec2 p;
flat in vec2 halfSize;
flat in vec4 geom;
flat in vec4 ink;
uniform float pixel;
uniform float cssPixel;
out vec4 result;
vec3 rgb(float c) {
  int n = int(c);
  return vec3(n >> 16, (n >> 8) & 255, n & 255) / 255.0;
}
float distanceToEdge() {
  if (geom.z == ${ELLIPSE}.0) {
    float k = length(p/halfSize);
    return k == 0.0 ? -min(halfSize.x,halfSize.y) : k*(k-1.0)/length(p/(halfSize*halfSize));
  }
  if (geom.z == ${TRIANGLE}.0) {
    return max(dot(p,normalize(halfSize.yx)),max(-p.x-halfSize.x,-p.y-halfSize.y));
  }
  vec2 q = abs(p)-halfSize+geom.x;
  return length(max(q,vec2(0))) + min(max(q.x,q.y),0.0) - geom.x;
}
void main() {
  if (geom.z == ${MASK}.0) { result = vec4(0); return; }
  float d = distanceToEdge();
  float stroke = geom.w;
  if (ink.z > 0.0) {
    vec2 size = halfSize*2.0;
    vec2 xy = p+halfSize;
    float along = abs(p.x)-halfSize.x > abs(p.y)-halfSize.y
      ? (p.x>0.0 ? size.x+xy.y : 2.0*(size.x+size.y)-xy.y)
      : (p.y>0.0 ? 2.0*size.x+size.y-xy.x : xy.x);
    if (mod(along/cssPixel,8.0)>=5.0) stroke=0.0;
  }
  float edge = clamp(0.5-(abs(d)-stroke*0.5)/pixel,0.0,1.0);
  float a = stroke>0.0 ? min(stroke/pixel,edge) : 0.0;
  float b = clamp(0.5-d/pixel,0.0,1.0)*ink.w*(1.0-a);
  // Negative ink.z scales the entire pad, including its stroke. Positive
  // values select the dashed back-side outline.
  float opacity = ink.z < 0.0 ? -ink.z : 1.0;
  result = vec4((rgb(ink.x)*b + rgb(ink.y)*a)/max(a+b,0.000001),(a+b)*opacity);
}`;
