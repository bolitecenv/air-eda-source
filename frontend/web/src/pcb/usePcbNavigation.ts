import { frameWriter } from './rendering/frameWriter';
import { useLayoutEffect, useMemo, useRef, useState } from 'react';
import { DETAIL_WIDTH, paintWindow } from './rendering/paintWindow';
import { flushSync } from 'react-dom';
import type { Viewport } from '../common/useCanvasViewport';

export function zoomAt(v: Viewport, x: number, y: number, factor: number, min: number, max: number): Viewport {
  const width = Math.max(min, Math.min(max, v.width * factor));
  const height = width * v.height / v.width;
  return { x: v.x + x * (v.width - width), y: v.y + y * (v.height - height), width, height };
}

export function previewTransform(base: Viewport, next: Viewport, width: number, height: number) {
  const k = base.width / next.width;
  const dx = (base.x - next.x) * width / next.width;
  const dy = (base.y - next.y) * height / next.height;
  return `matrix(${k},0,0,${k},${dx},${dy})`;
}

// Reuse mounted geometry after small pans, leaving enough overscan for
// the next drag. The live SVG viewBox still follows the exact pointer delta.
export function paintAnchor(previous: Viewport, next: Viewport) {
  if (previous.width !== next.width || previous.height !== next.height || next.width >= DETAIL_WIDTH) return next;
  const box = paintWindow(previous);
  return next.x - next.width / 6 >= box.left && next.y - next.height / 6 >= box.top &&
    next.x + next.width * 7 / 6 <= box.right && next.y + next.height * 7 / 6 <= box.bottom ? previous : next;
}

// Keep the rasterized artwork on one compositor layer while navigating.
// Commit the exact SVG viewport before any hit testing or editing resumes.
export function usePcbNavigation(enabled: boolean, viewport: Viewport, setViewport: (v: Viewport) => void,
  min: number, max: number, sensitivity: number) {
  const port = useRef<HTMLDivElement>(null);
  const [previews] = useState(() => new Set<(v: Viewport) => void>());
  // Programmatic viewport changes (fit, resize, cross-probe) must not
  // inherit a previous drag's paint window.
  const [cache, setCache] = useState<{ view: Viewport; anchor: Viewport } | null>(null);
  const anchor = cache?.view === viewport ? cache.anchor : viewport;
  const box = useMemo(() => anchor.width < DETAIL_WIDTH ? paintWindow(anchor) : null, [anchor]);
  type Pan = { x: number; y: number };
  const resume = useRef<{ pan: Pan | null; bounds: DOMRect } | null>(null);
  useLayoutEffect(() => {
    const host = port.current;
    const surface = host?.firstElementChild as HTMLElement | null;
    if (!enabled || !host || !surface) return;
    host.classList.add('pcb-navigation-enabled');
    let next = viewport;
    const outside = () => box && (next.x < box.left || next.y < box.top ||
      next.x + next.width > box.right || next.y + next.height > box.bottom);
    const continuation = resume.current;
    let pan = continuation?.pan ?? null;
    resume.current = null;
    let timer = 0;
    let bounds = continuation?.bounds;
    // After a long pan the current window can still cover this frame
    // but the next gesture may run out of artwork. Refill only at rest.
    let refill = 0;
    let idle: number | undefined;
    const cancelRefill = () => {
      clearTimeout(refill);
      if (idle !== undefined) window.cancelIdleCallback(idle);
    };
    if (!continuation && (Math.abs(viewport.x - anchor.x) > viewport.width / 3 ||
        Math.abs(viewport.y - anchor.y) > viewport.height / 3)) {
      const recenter = () => {
        if (!bounds) flushSync(() => setCache(null));
      };
      refill = window.setTimeout(() => {
        if (window.requestIdleCallback) idle = window.requestIdleCallback(recenter);
        else recenter();
      }, 140);
    }
    const reset = () => {
      panPaint.cancel();
      cancelRefill();
      clearTimeout(timer);
      pan = null;
      bounds = undefined;
      surface.style.removeProperty('transform');
      host.classList.remove('navigating', 'zooming', 'zoom-in');
    };
    const finish = () => {
      if (!bounds) return;
      reset();
      if (next !== viewport) flushSync(() => {
        // After crossing a tile boundary, center the final artwork on
        // the destination so path batching is independent of the last step.
        const retained = continuation?.pan ? next : paintAnchor(anchor, next);
        setCache(retained === next ? null : { view: next, anchor: retained });
        setViewport(next);
      });
    };
    // A tile boundary is not the end of the gesture. Keep labels hidden
    // until the wheel settles and preserve the original pointer reference.
    if (continuation) {
      host.classList.add('navigating');
      if (!pan) {
        host.classList.add('zooming');
        timer = window.setTimeout(finish, 135);
      }
    }
    const paint = (rect: DOMRect) => {
      if (!host.classList.contains('navigating')) host.classList.add('navigating');
      previews.forEach(draw => draw(next));
      surface.style.transform = previewTransform(viewport, next, rect.width, rect.height) + ' translateZ(0)';
    };
    const wheel = (e: WheelEvent) => {
      if (!e.shiftKey || e.buttons || pan) return;
      const rect = bounds ?? host.getBoundingClientRect();
      if (!rect.width || !rect.height) return;
      e.preventDefault();
      e.stopPropagation();
      cancelRefill();
      bounds = rect;
      const delta = Math.abs(e.deltaY) > Math.abs(e.deltaX) ? e.deltaY : e.deltaX;
      next = zoomAt(next, (e.clientX - rect.left) / rect.width, (e.clientY - rect.top) / rect.height,
        Math.exp(delta * sensitivity), min, max);
      if (outside()) {
        resume.current = { pan: null, bounds: rect };
        finish();
        return;
      }
      host.classList.add('zooming');
      // Constrain the compositor texture when enlarging a small region.
      host.classList.toggle('zoom-in', next.width < viewport.width);
      paint(rect);
      clearTimeout(timer);
      timer = window.setTimeout(finish, 135);
    };
    // The next mouse event must target the final artwork, even on a
    // click that arrives before the wheel debounce expires.
    const pointerDown = (e: PointerEvent) => {
      cancelRefill();
      if (e.button !== 1) finish();
    };
    const down = (e: MouseEvent) => {
      if (e.button !== 1 || (e.buttons & 1)) { finish(); return; }
      const rect = bounds ?? host.getBoundingClientRect();
      if (!rect.width || !rect.height) return;
      e.preventDefault();
      e.stopPropagation();
      clearTimeout(timer);
      cancelRefill();
      bounds = rect;
      pan = { x: e.clientX, y: e.clientY };
    };
    const panPaint = frameWriter<DOMRect>((rect) => {
      // Rebase only when the gesture would expose unmounted copper.
      if (outside()) {
        resume.current = { pan, bounds: rect };
        finish();
        return;
      }
      paint(rect);
    });
    const move = (e: MouseEvent) => {
      if (!bounds) return;
      if (pan && !(e.buttons & 4)) { finish(); return; }
      e.stopPropagation();
      if (!pan) return;
      next = { ...next,
        x: next.x - (e.clientX - pan.x) * next.width / bounds.width,
        y: next.y - (e.clientY - pan.y) * next.height / bounds.height };
      pan = { x: e.clientX, y: e.clientY };
      panPaint.schedule(bounds);
    };
    const up = (e: MouseEvent) => { if (pan && e.button === 1) finish(); };
    host.addEventListener('wheel', wheel, { passive: false, capture: true });
    host.addEventListener('pointerdown', pointerDown, true);
    host.addEventListener('mousedown', down, true);
    host.addEventListener('mousemove', move, true);
    host.addEventListener('mouseleave', finish);
    window.addEventListener('mouseup', up, true);
    window.addEventListener('blur', finish);
    window.addEventListener('keydown', finish, true);
    return () => {
      reset();
      host.removeEventListener('wheel', wheel, true);
      host.classList.remove('pcb-navigation-enabled');
      host.removeEventListener('pointerdown', pointerDown, true);
      host.removeEventListener('mousedown', down, true);
      host.removeEventListener('mousemove', move, true);
      host.removeEventListener('mouseleave', finish);
      window.removeEventListener('mouseup', up, true);
      window.removeEventListener('blur', finish);
      window.removeEventListener('keydown', finish, true);
    };
  }, [enabled, viewport, anchor, box, previews, setViewport, min, max, sensitivity]);
  return { port, box, previews };
}
