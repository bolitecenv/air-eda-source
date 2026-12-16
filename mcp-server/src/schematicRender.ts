/** Browser-independent review image from the API's resolved sheet geometry.
 * This is a schematic review rendering, not a screenshot or an ERC result. */
import { Resvg } from '@resvg/resvg-js';
import { get } from './apiClient.js';

type XY = { x: number; y: number };
type Pair = [number, number];
type Primitive =
  | { kind: 'rectangle'; x1: number; y1: number; x2: number; y2: number }
  | { kind: 'polyline'; points: Pair[] }
  | { kind: 'circle'; cx: number; cy: number; r: number }
  | { kind: 'arc'; x1: number; y1: number; xm: number; ym: number; x2: number; y2: number };
type Pin = XY & { number: string; name?: string; inner_x: number; inner_y: number };
type Symbol = { width: number; height: number; cx: number; cy: number; unresolved: boolean; pins: Pin[]; primitives: Primitive[] };
type Port = XY & { id: string; name: string; side: string; width: number; connected: boolean; net_name?: string };
export interface Sheet {
  symbols: Record<string, Symbol>;
  wires: { key: string; net: string; points: Pair[] }[];
  junctions: XY[];
  labels: (XY & { net: string; dx: number; points: Pair[] })[];
  pin_anchors: (XY & { pin: string; component_id: string; view_id: string; connected: boolean })[];
  hierarchy?: {
    instances: (XY & { id: string; name: string; refdes: string; width: number; height: number; ports: Port[] })[];
    terminals: Port[];
    net_labels: (XY & { key: string; net: string; connected: boolean })[];
    pin_labels: (XY & { name: string; anchor: string; pin_x: number; pin_y: number; connected: boolean })[];
  } | null;
}
type Annotation = XY & { kind: string; text?: string; font_size?: number; width?: number; height?: number; points?: XY[]; color?: string; stroke_width?: number };
export interface Module {
  id: string; name: string;
  components: { id: string; refdes: string; value?: string; symbol_ref?: string }[];
  layout: { components: Record<string, XY & { rotation?: number }>; no_connects?: string[]; label_mirrors?: string[]; annotations?: Record<string, Annotation> };
}
export async function readSchematicSheet(projectId: string, moduleId?: string) {
  const base = `/api/v1/projects/${encodeURIComponent(projectId)}`;
  const id = moduleId ?? (await get<{ top_module_id: string }>(`${base}/hierarchy`)).top_module_id;
  if (!id) throw new Error('API did not return a top_module_id');
  const path = `${base}/modules/${encodeURIComponent(id)}`;
  // Sheet may migrate legacy geometry on first read; read its module afterwards.
  const sheet = await get<Sheet>(`${path}/sheet`);
  const module = await get<Module>(path);
  return { project_id: projectId, module_id: id, module, sheet };
}
const escape = (s: unknown) => String(s ?? '').replace(/[&<>"']/g, c => ({'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;',"'":'&apos;'}[c]!));
const n = (v: number) => { if (!Number.isFinite(v)) throw new Error('Non-finite sheet coordinate'); return Number(v.toFixed(4)); };
export type ViewBox = XY & { width: number; height: number };

export function schematicSvg(sheet: Sheet, module: Module, options: { max_dimension?: number; viewport?: ViewBox } = {}) {
  const fragments: string[] = [];
  let minX = Infinity, minY = Infinity, maxX = -Infinity, maxY = -Infinity;
  let transform = (x: number, y: number): Pair => [x, y];
  const include = (x: number, y: number) => {
    const [wx, wy] = transform(x, y); n(wx); n(wy);
    minX = Math.min(minX, wx); minY = Math.min(minY, wy); maxX = Math.max(maxX, wx); maxY = Math.max(maxY, wy);
  };
  const line = (points: Pair[], color = '#246c66', width = 2) => {
    points.forEach(([x, y]) => include(x,y));
    fragments.push(`<polyline points="${points.map(([x,y])=>`${n(x)},${n(y)}`).join(' ')}" fill="none" stroke="${color}" stroke-width="${n(width)}"/>`);
  };
  const circle = (x: number,y: number,r: number,closed = true,color = '#246c66') => {
    include(x-r,y-r); include(x+r,y+r);
    fragments.push(`<circle cx="${n(x)}" cy="${n(y)}" r="${n(r)}" fill="${closed?color:'#fffef9'}" stroke="${color}" stroke-width="1.5"/>`);
  };
  const text = (x: number, y: number, value: unknown, size = 14, anchor = 'start', rotation = 0) => {
    const label = String(value ?? ''); if (!label) return;
    // Conservative text bounds, transformed with the symbol, keep auto-fit useful.
    const width = [...label].reduce((sum,c)=>sum+(c.charCodeAt(0)>255?size:size*.68),0);
    const start = anchor === 'end' ? -width : anchor === 'middle' ? -width/2 : 0;
    const a = rotation*Math.PI/180;
    for (const [dx,dy] of [[start,-size],[start+width,-size],[start,size*.3],[start+width,size*.3]]) include(x+dx*Math.cos(a)-dy*Math.sin(a), y+dx*Math.sin(a)+dy*Math.cos(a));
    fragments.push(`<text x="${n(x)}" y="${n(y)}" font-size="${n(size)}" text-anchor="${anchor}"${rotation?` transform="rotate(${n(rotation)} ${n(x)} ${n(y)})"`:''}>${escape(label)}</text>`);
  };
  const rect = (x: number,y: number,w: number,h: number,color = '#1b2940') => line([[x,y],[x+w,y],[x+w,y+h],[x,y+h],[x,y]],color,1.6);
  const warnings: string[] = [];
  for (const wire of sheet.wires) line(wire.points);
  for (const junction of sheet.junctions) circle(junction.x,junction.y,4);
  const connected = new Set(sheet.pin_anchors.filter(p=>p.connected).map(p=>p.pin));
  const noConnect = new Set(module.layout.no_connects ?? []);
  const unplaced: string[] = [], unresolved: string[] = [];
  for (const [key,symbol] of Object.entries(sheet.symbols)) {
    const owner = sheet.pin_anchors.find(p=>p.view_id===key)?.component_id ?? (key.startsWith('symbol-unit:') ? key.slice('symbol-unit:'.length).split(':unit-')[0] : key.split('#')[0]);
    const component = module.components.find(c=>c.id===owner);
    const placement = module.layout.components[key] ?? module.layout.components[owner];
    if (!placement) { unplaced.push(key); continue; }
    const angle = (placement.rotation ?? 0)*Math.PI/180;
    transform = (x,y) => [placement.x+symbol.cx+(x-symbol.cx)*Math.cos(angle)-(y-symbol.cy)*Math.sin(angle),placement.y+symbol.cy+(x-symbol.cx)*Math.sin(angle)+(y-symbol.cy)*Math.cos(angle)];
    fragments.push(`<g data-view-id="${escape(key)}" transform="translate(${n(placement.x)} ${n(placement.y)}) rotate(${n(placement.rotation ?? 0)} ${n(symbol.cx)} ${n(symbol.cy)})">`);
    if (symbol.unresolved) { unresolved.push(key); rect(0,0,symbol.width,symbol.height,'#b45309'); text(10,symbol.cy,'Unresolved symbol',12); }
    for (const p of symbol.primitives) {
      if (p.kind === 'rectangle') rect(p.x1,p.y1,p.x2-p.x1,p.y2-p.y1);
      else if (p.kind === 'polyline') line(p.points,'#1b2940',1.6);
      else if (p.kind === 'circle') circle(p.cx,p.cy,p.r,false,'#1b2940');
      else if (p.kind === 'arc') line(arcPoints(p),'#1b2940',1.6);
    }
    for (const pin of symbol.pins) {
      line([[pin.x,pin.y],[pin.inner_x,pin.inner_y]],'#1b2940',1.6);
      const dx=pin.x-pin.inner_x,dy=pin.y-pin.inner_y,vertical=Math.abs(dy)>Math.abs(dx);
      text(vertical?(pin.x+pin.inner_x)/2-4:pin.inner_x+dx*.25,vertical?(pin.y+pin.inner_y)/2:pin.inner_y+dy*.25-2,pin.number,10,'middle',vertical?(dy<0?90:-90):0);
      const len=Math.hypot(dx,dy)||1;
      const name=(pin.name??'').trim();
      if (name && name!=='~') text(pin.inner_x-dx/len*8,pin.inner_y-dy/len*8+(vertical?0:3),name,11,vertical?'start':dx<0?'start':'end',vertical?(dy<0?90:-90):0);
      const token=`${owner}:${pin.number}`;
      if (noConnect.has(token)) { line([[pin.x-5,pin.y-5],[pin.x+5,pin.y+5]],'#2563eb'); line([[pin.x+5,pin.y-5],[pin.x-5,pin.y+5]],'#2563eb'); }
      else circle(pin.x,pin.y,3,connected.has(token));
    }
    const multi=symbol.pins.length>2, upright=!multi&&symbol.height>symbol.width;
    const x=multi?symbol.width+12:upright?symbol.width-4:symbol.cx, anchor=multi||upright?'start':'middle';
    text(x,multi?12:upright?symbol.cy-8:12,(component?.refdes??owner)+(key.startsWith('symbol-unit:')?` · ${key.slice(key.lastIndexOf(':')+1)}`:key.includes('#')?` · ${key.split('#')[1]}`:''),15,anchor);
    text(x,multi?30:upright?symbol.cy+8:symbol.height-6,component?.value,14,anchor);
    fragments.push('</g>'); transform=(x,y)=>[x,y];
  }
  for (const label of sheet.labels) { line(label.points); text(label.x+(label.dx<0?-5:5),label.y-5,label.net,14,label.dx<0?'end':'start'); }
  const lower = new Set<string>();
  const port = (p: Port) => {
    circle(p.x,p.y,3.2,p.connected);
    const name=p.name+(p.width>1?`[${p.width}]`:'');
    if(p.side==='top'||p.side==='bottom'){
      if(p.side==='bottom')lower.add(`${p.x},${p.y}`);
      text(p.x,p.y+(p.side==='top'?14:-12),name,12,'middle');
    }else text(p.x+(p.side==='left'?12:-12),p.y-8,name,14,p.side==='left'?'start':'end');
  };
  for (const instance of sheet.hierarchy?.instances??[]) {
    rect(instance.x,instance.y,instance.width,instance.height); text(instance.x+12,instance.y+(instance.ports.some(p=>p.side==="top")?36:20),`${instance.refdes} / ${instance.name}`,15); instance.ports.forEach(port);
  }
  for (const p of sheet.hierarchy?.terminals??[]) { port(p); if(p.net_name&&p.net_name!==p.name)text(p.x,p.y+16,p.net_name,12); }
  for (const label of sheet.hierarchy?.net_labels??[]) { const mirror=module.layout.label_mirrors?.includes(label.key);circle(label.x,label.y,3,label.connected);text(label.x+(mirror?-6:6),label.y+(lower.has(`${label.x},${label.y}`)?15:-6),label.net,14,mirror?'end':'start'); }
  for (const label of sheet.hierarchy?.pin_labels??[]) { if(label.connected)line([[label.pin_x,label.pin_y],[label.x,label.pin_y],[label.x,label.y]]);text(label.x,label.y-5,label.name,14,label.anchor==='end'?'end':'start'); }
  for (const annotation of Object.values(module.layout.annotations??{})) {
    if (annotation.kind==='text') {
      (annotation.text??'').split('\n').forEach((row,index)=>text(annotation.x,annotation.y+index*(annotation.font_size??14)*1.3,row,annotation.font_size??14));
    } else if (annotation.kind==='rect') rect(annotation.x,annotation.y,annotation.width??0,annotation.height??0,'#64748b');
    else if (annotation.kind==='wire') line((annotation.points??[]).map(p=>[p.x,p.y]),'#64748b',annotation.stroke_width??2);
    else warnings.push(`Unsupported annotation: ${annotation.kind}`);
  }
  const viewport = options.viewport ?? (Number.isFinite(minX)?{x:minX-40,y:minY-40,width:Math.max(100,maxX-minX+80),height:Math.max(100,maxY-minY+80)}:{x:0,y:0,width:800,height:600});
  if (!(viewport.width>0&&viewport.height>0)) throw new Error('Viewport must have positive dimensions');
  const max=options.max_dimension??1800;
  if (!Number.isFinite(max)||max<256||max>4096) throw new Error('max_dimension must be 256..4096');
  const scale=Math.min(max/viewport.width,max/viewport.height);
  const width=Math.max(1,Math.round(viewport.width*scale)),height=Math.max(1,Math.round(viewport.height*scale));
  const svg=`<svg xmlns="http://www.w3.org/2000/svg" width="${width}" height="${height}" viewBox="${n(viewport.x)} ${n(viewport.y)} ${n(viewport.width)} ${n(viewport.height)}"><style>text{font-family:Arial,sans-serif;fill:#213443}</style><rect x="${n(viewport.x)}" y="${n(viewport.y)}" width="${n(viewport.width)}" height="${n(viewport.height)}" fill="#fffef9"/>${fragments.join('')}</svg>`;
  return {svg,width,height,viewport,unresolved_symbols:unresolved,unplaced_symbols:unplaced,warnings};
}
function arcPoints(p: Extract<Primitive,{kind:'arc'}>): Pair[] {
  const {x1:ax,y1:ay,xm:bx,ym:by,x2:cx,y2:cy}=p;
  const d=2*(ax*(by-cy)+bx*(cy-ay)+cx*(ay-by));
  if(Math.abs(d)<1e-6)return [[ax,ay],[cx,cy]];
  const ux=((ax*ax+ay*ay)*(by-cy)+(bx*bx+by*by)*(cy-ay)+(cx*cx+cy*cy)*(ay-by))/d;
  const uy=((ax*ax+ay*ay)*(cx-bx)+(bx*bx+by*by)*(ax-cx)+(cx*cx+cy*cy)*(bx-ax))/d;
  const norm=(a:number)=>(a+Math.PI*4)%(Math.PI*2);
  const a=Math.atan2(ay-uy,ax-ux),mid=norm(Math.atan2(by-uy,bx-ux)-a),end=norm(Math.atan2(cy-uy,cx-ux)-a);
  const sweep=mid<=end?end:end-Math.PI*2,r=Math.hypot(ax-ux,ay-uy);
  return Array.from({length:33},(_,i)=>[ux+r*Math.cos(a+sweep*i/32),uy+r*Math.sin(a+sweep*i/32)]);
}
export function schematicPng(svg: string): Buffer {
  return Buffer.from(new Resvg(svg,{font:{loadSystemFonts:true}}).render().asPng());
}
