import type { Viewport } from '../../common/useCanvasViewport';
import { surfaceVertex, surfaceFragment } from './surfaceGL';
import type { SurfaceBatch } from './surfaceInstances';
import { pourCoverage } from './paintWindow';
import { STRIDE } from './copperInstances';

// One oriented quad per segment (including native arcs) or via. Work in
// chord-local coordinates to keep small radii accurate at high zoom.
const vertex = `#version 300 es
layout(location=0) in vec4 ends;
layout(location=1) in vec4 shape;
layout(location=2) in vec4 colors;
uniform vec4 view;
uniform float pixel;
uniform float cssPixel;
out vec2 p;
flat out vec4 geom;
flat out vec4 ink;
flat out float halfChord;
void main() {
  vec2 delta = ends.zw - ends.xy;
  float len = length(delta);
  vec2 axis = len > 0.0 ? delta/len : vec2(1,0);
  halfChord = len * 0.5;
  geom = shape;
  if (shape.w < 0.0) geom.w = cssPixel;
  ink = colors;
  float pad = shape.x + geom.w * 0.5 + pixel;
  float b = abs(shape.y);
  float extent = b > 1.0 ? halfChord * (b + 1.0/b) * 0.5 : halfChord;
  float sag = -shape.y * halfChord;
  p = vec2((gl_VertexID & 1) == 0 ? -extent-pad : extent+pad,
           gl_VertexID < 2 ? min(sag,0.0)-pad : max(sag,0.0)+pad);
  vec2 pos = ends.xy + delta*0.5 + axis*p.x + vec2(-axis.y,axis.x)*p.y;
  gl_Position = vec4(((pos-view.xy)/view.zw*2.0-1.0)*vec2(1,-1),0,1);
}`;

const fragment = `#version 300 es
precision highp float;
precision highp int;
in vec2 p;
flat in vec4 geom;
flat in vec4 ink;
flat in float halfChord;
uniform float pixel;
out vec4 result;
vec3 rgb(float c) {
  int n = int(c);
  return vec3(n >> 16, (n >> 8) & 255, n & 255) / 255.0;
}
float coverage(float sd) { return clamp(0.5-sd/pixel,0.0,1.0); }
float traceDistance() {
  float h = halfChord;
  float b = geom.y;
  float dx = abs(p.x)-h;
  if (b == 0.0 || h == 0.0) return length(vec2(max(dx,0.0),p.y));
  float cy = h * (1.0/b-b) * 0.5;
  float radius = length(vec2(h,cy));
  vec2 q = p-vec2(0,cy);
  // Outside the swept angle the nearest point is a round end cap.
  if (-sign(b)*q.y*h < sign(b)*cy*abs(p.x)) return length(vec2(dx,p.y));
  // Rationalized |length(q)-radius| avoids cancellation on shallow arcs.
  return abs(dot(p,p)-2.0*p.y*cy-h*h)/(length(q)+radius);
}
void main() {
  vec3 color = rgb(ink.x);
  float alpha;
  if (geom.z > 0.0) {
    float d = length(p);
    color = mix(color,rgb(ink.y),coverage(-p.x));
    color = mix(color,rgb(ink.z),coverage(geom.x-geom.w*0.5-d));
    color = mix(color,vec3(15,23,42)/255.0,coverage(d-geom.z-0.2));
    color = mix(color,vec3(5,8,15)/255.0,coverage(d-geom.z+0.2));
    alpha = coverage(d-geom.x-geom.w*0.5);
  } else {
    alpha = coverage(traceDistance()-geom.x);
  }
  result = vec4(color,alpha*ink.w);
}`;

export type PlaneKind = 'traces' | 'vias' | 'pads' | 'pours';
export function createCopperRenderer(canvas: HTMLCanvasElement, kind: PlaneKind = 'traces') {
  const surface = kind === 'pads' || kind === 'pours';
  const gl = canvas.getContext('webgl2', {
    stencil: kind === 'pours', alpha: true, depth: false, antialias: false, premultipliedAlpha: true,
    failIfMajorPerformanceCaveat: true,
  });
  if (!gl) throw new Error('WebGL 2 unavailable');
  // Some browsers still offer CPU rasterizers with the caveat flag.
  const info = gl.getExtension('WEBGL_debug_renderer_info');
  if (info && /SwiftShader|llvmpipe|softpipe|software rasterizer/i.test(gl.getParameter(info.UNMASKED_RENDERER_WEBGL))) {
    throw new Error('Software WebGL renderer');
  }
  if (kind === 'pours' && !gl.getParameter(gl.STENCIL_BITS)) throw new Error('Stencil buffer unavailable');
  const program = gl.createProgram();
  const buffer = gl.createBuffer();
  if (!program || !buffer) {
    gl.deleteBuffer(buffer);
    gl.deleteProgram(program);
    throw new Error('WebGL allocation failed');
  }
  const dispose = () => {
    gl.deleteBuffer(buffer);
    gl.deleteProgram(program);
  };
  try {
    for (const [type, source] of [[gl.VERTEX_SHADER, surface ? surfaceVertex : vertex], [gl.FRAGMENT_SHADER, surface ? surfaceFragment : fragment]] as const) {
      const shader = gl.createShader(type);
      if (!shader) throw new Error('Shader allocation failed');
      gl.shaderSource(shader, source);
      gl.compileShader(shader);
      gl.attachShader(program, shader);
      gl.deleteShader(shader);
    }
    gl.linkProgram(program);
    if (!gl.getProgramParameter(program, gl.LINK_STATUS)) throw new Error(gl.getProgramInfoLog(program) ?? 'Shader link failed');
    gl.useProgram(program);
    gl.bindBuffer(gl.ARRAY_BUFFER, buffer);
    for (let i = 0; i < 3; i++) {
      gl.enableVertexAttribArray(i);
      gl.vertexAttribDivisor(i, 1);
    }
    const drawRange = (first: number, end: number, mask = false) => {
      if (end <= first) return;
      for (let i = 0; i < 3; i++) {
        gl.vertexAttribPointer(i, 4, gl.FLOAT, false, STRIDE * 4, first * STRIDE * 4 + i * 16);
      }
      gl.drawArraysInstanced(mask ? gl.TRIANGLES : gl.TRIANGLE_STRIP, 0, mask ? 3 : 4, end - first);
    };
    gl.enable(gl.BLEND);
    gl.blendFuncSeparate(gl.SRC_ALPHA, gl.ONE_MINUS_SRC_ALPHA, gl.ONE, gl.ONE_MINUS_SRC_ALPHA);
    const view = gl.getUniformLocation(program, 'view');
    const pixel = gl.getUniformLocation(program, 'pixel');
    const cssPixel = gl.getUniformLocation(program, 'cssPixel');
    let current: Float32Array | undefined;
    return {
      dispose,
      release: () => gl.getExtension('WEBGL_lose_context')?.loseContext(),
      draw(input: Float32Array | SurfaceBatch, v: Viewport, width: number) {
        const data = input instanceof Float32Array ? input : input.data;
        if (data !== current) {
          gl.bufferData(gl.ARRAY_BUFFER, data, gl.STATIC_DRAW);
          if (gl.getError() !== gl.NO_ERROR) return false;
          current = data;
        }
        gl.viewport(0, 0, canvas.width, canvas.height);
        gl.uniform4f(view, v.x, v.y, v.width, v.height);
        gl.uniform1f(pixel, v.width / canvas.width);
        gl.uniform1f(cssPixel, v.width / width);
        gl.clear(gl.COLOR_BUFFER_BIT);
        if (input instanceof Float32Array) {
          drawRange(0, data.length / STRIDE);
        } else {
          const box = { left: v.x, top: v.y, right: v.x + v.width, bottom: v.y + v.height };
          for (const plane of input.pours) {
            // Avoid stencil clears on board-wide rectangular planes. Snap
            // shared edges to the same pixel centre rule on either side.
            if (plane.bounds) {
              const [left, top, right, bottom] = plane.bounds;
              const x = (u: number) => Math.ceil((u - v.x) * canvas.width / v.width - 0.5);
              const y = (u: number) => Math.ceil((u - v.y) * canvas.height / v.height - 0.5);
              if (right > box.left && left < box.right && bottom > box.top && top < box.bottom) {
                gl.enable(gl.SCISSOR_TEST);
                gl.scissor(x(left), canvas.height - y(bottom), x(right) - x(left), y(bottom) - y(top));
                drawRange(plane.maskEnd, plane.clippedEnd);
                gl.disable(gl.SCISSOR_TEST);
              }
            } else {
              const coverage = plane.outline && !plane.evenOdd && plane.outline.length < 128
                ? pourCoverage(box, plane.outline) : 'edge';
              if (coverage === 'edge') {
                gl.enable(gl.STENCIL_TEST);
                gl.clear(gl.STENCIL_BUFFER_BIT);
                gl.colorMask(false, false, false, false);
                gl.stencilFunc(gl.ALWAYS, 0, 0xff);
                gl.stencilOpSeparate(gl.FRONT, gl.KEEP, gl.KEEP, plane.evenOdd ? gl.INVERT : gl.INCR_WRAP);
                gl.stencilOpSeparate(gl.BACK, gl.KEEP, gl.KEEP, plane.evenOdd ? gl.INVERT : gl.DECR_WRAP);
                drawRange(plane.first, plane.maskEnd, true);
                gl.colorMask(true, true, true, true);
                gl.stencilFunc(gl.NOTEQUAL, 0, 0xff);
                gl.stencilOp(gl.KEEP, gl.KEEP, gl.KEEP);
              }
              if (coverage !== 'outside') drawRange(plane.maskEnd, plane.clippedEnd);
              if (coverage === 'edge') gl.disable(gl.STENCIL_TEST);
            }
            drawRange(plane.clippedEnd, plane.end);
          }
        }
        return true;
      },
    };
  } catch (error) {
    dispose();
    throw error;
  }
}
