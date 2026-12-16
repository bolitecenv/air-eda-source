import { useCallback, useEffect, useRef, useState } from 'react';
import type { MouseEvent as ReactMouseEvent, WheelEvent as ReactWheelEvent } from 'react';

export type Viewport = {
  x: number;
  y: number;
  width: number;
  height: number;
};

export type CanvasViewportOptions = {
  /// Reference size in canvas units. Zoom is expressed relative to it, and it
  /// fixes the aspect ratio the view keeps while zooming.
  baseWidth: number;
  baseHeight: number;
  minZoom?: number;
  maxZoom?: number;
  /// Larger scrolls faster.
  wheelSensitivity?: number;
  /// Hold shift to zoom, so a plain scroll still belongs to the page.
  zoomNeedsShift?: boolean;
  /// Let the element attached with `fitRef` decide the view's aspect ratio.
  /// Otherwise the viewBox keeps base proportions and an element of any other
  /// shape is letterboxed: nothing is drawn, and nothing can be clicked, in
  /// the bands either side.
  fitElementAspect?: boolean;
  fitPage?: { width_mm:number; height_mm:number } | null;
};

const DEFAULTS = {
  minZoom: 0.08,
  maxZoom: 120,
  wheelSensitivity: 0.0022,
  zoomNeedsShift: true,
};

/// Pan and zoom shared by the schematic and PCB editors: shift + wheel zooms
/// about the pointer, and dragging with the middle mouse button pans. Both
/// canvases are endless, so nothing is clamped to a rectangle.
export function useCanvasViewport(options: CanvasViewportOptions) {
  const {
    baseWidth,
    baseHeight,
    minZoom = DEFAULTS.minZoom,
    maxZoom = DEFAULTS.maxZoom,
    wheelSensitivity = DEFAULTS.wheelSensitivity,
    zoomNeedsShift = DEFAULTS.zoomNeedsShift,
    fitElementAspect = false,
  } = options;

  const paperW = (options.fitPage?.width_mm ?? 0) * 20 / 2.54;
  const paperH = (options.fitPage?.height_mm ?? 0) * 20 / 2.54;
  const [viewport, setViewport] = useState<Viewport>({
    x: 0,
    y: 0,
    width: baseWidth,
    height: baseHeight,
  });
  const [panning, setPanning] = useState(false);
  const panOriginRef = useRef<{ clientX: number; clientY: number } | null>(null);

  const zoom = baseWidth / viewport.width;
  const [screenWidth, setScreenWidth] = useState(0);

  // A callback ref rather than a ref object: the canvas unmounts and comes
  // back (the PCB editor's 3D view replaces it), and the observer has to
  // follow the new element.
  const [fitElement, setFitElement] = useState<Element | null>(null);
  const fitRef = useCallback((element: Element | null) => setFitElement(element), []);

  useEffect(() => {
    if (!fitElementAspect || !fitElement) {
      return;
    }
    const observer = new ResizeObserver(([entry]) => {
      const { width, height } = entry.contentRect;
      if (width <= 0 || height <= 0) {
        return;
      }
      setScreenWidth(width);
      // Keep the centre and the zoom; only the height follows the element, so
      // a resize reveals more board rather than rescaling it.
      setViewport((previous) => {
        const nextHeight = previous.width * (height / width);
        if (Math.abs(nextHeight - previous.height) < 1e-6) {
          return previous;
        }
        return { ...previous, y: previous.y + (previous.height - nextHeight) / 2, height: nextHeight };
      });
    });
    observer.observe(fitElement);
    return () => observer.disconnect();
  }, [fitElement, fitElementAspect]);

  /// Canvas coordinates under a client point.
  const toCanvasPoint = useCallback(
    (clientX: number, clientY: number, rect: DOMRect) => {
      if (rect.width <= 0 || rect.height <= 0) {
        return null;
      }
      return {
        x: viewport.x + ((clientX - rect.left) / rect.width) * viewport.width,
        y: viewport.y + ((clientY - rect.top) / rect.height) * viewport.height,
      };
    },
    [viewport],
  );

  const onWheel = useCallback(
    (event: ReactWheelEvent<SVGSVGElement>) => {
      if (zoomNeedsShift && !event.shiftKey) {
        return;
      }
      const rect = event.currentTarget.getBoundingClientRect();
      if (rect.width <= 0 || rect.height <= 0) {
        return;
      }
      event.preventDefault();

      const ratioX = (event.clientX - rect.left) / rect.width;
      const ratioY = (event.clientY - rect.top) / rect.height;
      const anchorX = viewport.x + ratioX * viewport.width;
      const anchorY = viewport.y + ratioY * viewport.height;

      const delta = Math.abs(event.deltaY) > Math.abs(event.deltaX) ? event.deltaY : event.deltaX;
      const factor = Math.exp(delta * wheelSensitivity);
      const nextWidth = Math.min(baseWidth / minZoom, Math.max(baseWidth / maxZoom, viewport.width * factor));
      const nextHeight = nextWidth * (viewport.height / viewport.width);

      setViewport({
        x: anchorX - ratioX * nextWidth,
        y: anchorY - ratioY * nextHeight,
        width: nextWidth,
        height: nextHeight,
      });
    },
    [baseWidth, maxZoom, minZoom, viewport, wheelSensitivity, zoomNeedsShift],
  );

  // Desktop menu zoom shortcuts (Cmd/Ctrl +, -, 0) zoom the canvas about its
  // centre rather than scaling the Chromium UI chrome.
  useEffect(() => {
    const onDesktopZoom = (event: Event) => {
      const action = (event as CustomEvent<'in' | 'out' | 'fit'>).detail;
      if (action === 'fit') {
        setViewport((previous) => {
          const aspect = previous.width > 0 ? previous.height / previous.width : baseHeight / baseWidth;
          if (paperW && paperH) {
            const width = Math.max(paperW, paperH / aspect) * 1.06;
            return {x:(paperW-width)/2,y:(paperH-width*aspect)/2,width,height:width*aspect};
          }
          return { x: 0, y: 0, width: baseWidth, height: baseWidth * aspect };
        });
        return;
      }
      const factor = action === 'in' ? 0.8 : action === 'out' ? 1.25 : 1;
      if (factor === 1) return;
      setViewport((previous) => {
        const nextWidth = Math.min(baseWidth / minZoom, Math.max(baseWidth / maxZoom, previous.width * factor));
        const nextHeight = nextWidth * (previous.height / previous.width);
        return {
          x: previous.x + (previous.width - nextWidth) / 2,
          y: previous.y + (previous.height - nextHeight) / 2,
          width: nextWidth,
          height: nextHeight,
        };
      });
    };
    window.addEventListener('air-desktop:zoom', onDesktopZoom);
    return () => window.removeEventListener('air-desktop:zoom', onDesktopZoom);
  }, [baseHeight, baseWidth, maxZoom, minZoom, paperW, paperH]);

  /// Start a pan if this is the middle button. Returns true when it took the
  /// event, so the caller can skip its own mouse-down handling.
  const beginPan = useCallback((event: ReactMouseEvent<SVGSVGElement>) => {
    if (event.button !== 1) {
      return false;
    }
    event.preventDefault();
    panOriginRef.current = { clientX: event.clientX, clientY: event.clientY };
    setPanning(true);
    return true;
  }, []);

  /// Continue a pan. Returns true while panning, so the caller skips its own
  /// move handling. Ends by itself when the middle button is no longer held.
  const updatePan = useCallback(
    (event: ReactMouseEvent<SVGSVGElement>) => {
      const origin = panOriginRef.current;
      if (!origin) {
        return false;
      }
      if ((event.buttons & 4) === 0) {
        panOriginRef.current = null;
        setPanning(false);
        return false;
      }
      const rect = event.currentTarget.getBoundingClientRect();
      if (rect.width <= 0 || rect.height <= 0) {
        return true;
      }
      event.preventDefault();
      const deltaClientX = event.clientX - origin.clientX;
      const deltaClientY = event.clientY - origin.clientY;
      setViewport((previous) => ({
        ...previous,
        x: previous.x - (deltaClientX / rect.width) * previous.width,
        y: previous.y - (deltaClientY / rect.height) * previous.height,
      }));
      panOriginRef.current = { clientX: event.clientX, clientY: event.clientY };
      return true;
    },
    [],
  );

  const endPan = useCallback(() => {
    if (!panOriginRef.current) {
      return false;
    }
    panOriginRef.current = null;
    setPanning(false);
    return true;
  }, []);

  return { viewport, setViewport, zoom, screenWidth, panning, toCanvasPoint, onWheel, beginPan, updatePan, endPan, fitRef };
}
