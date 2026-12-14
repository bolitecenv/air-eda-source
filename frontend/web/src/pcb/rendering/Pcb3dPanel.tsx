import { Component, lazy, Suspense, useEffect, useState, type ComponentProps, type ReactNode } from 'react';
import { useText } from '../../common/language';

// Keep three.js and the STEP tessellator out of the 2D editor.
const Viewer = lazy(() => import('./Pcb3dView').then(m => ({ default: m.Pcb3dView })));

class ViewerBoundary extends Component<{ children: ReactNode; fallback: ReactNode }> {
  state = { failed: false };
  static getDerivedStateFromError() { return { failed: true }; }
  render() { return this.state.failed ? this.props.fallback : this.props.children; }
}

export function Pcb3dPanel(props: Omit<ComponentProps<typeof Viewer>, 'onFirstFrame'>) {
  const text = useText();
  const [start, setStart] = useState(false);
  const [ready, setReady] = useState(false);
  useEffect(() => {
    // Paint the indicator before synchronous WebGL and mesh construction,
    // including on repeat visits when the module is already cached.
    let frame = requestAnimationFrame(() => {
      frame = requestAnimationFrame(() => setStart(true));
    });
    return () => cancelAnimationFrame(frame);
  }, []);

  return <ViewerBoundary fallback={<div className="pcb-3d-loading" role="alert">
    {text('3D表示を開始できませんでした。2Dに戻って再度お試しください。',
      'Could not start the 3D viewer. Switch to 2D and try again.')}
  </div>}>
    <div className="pcb-3d-panel">
      {!ready && <div className="pcb-3d-loading" role="status">
        <span className="pcb-3d-spinner" aria-hidden="true" />
        {text('3D表示を準備中…', 'Preparing 3D view…')}
        <small>{text(`部品 ${props.parts.length} 個・ビア ${props.vias.length.toLocaleString('ja-JP')} 段`,
          `${props.parts.length} parts · ${props.vias.length.toLocaleString('en-US')} vias`)}</small>
      </div>}
      {start && <Suspense fallback={null}>
        <Viewer {...props} onFirstFrame={setReady} />
      </Suspense>}
    </div>
  </ViewerBoundary>;
}
