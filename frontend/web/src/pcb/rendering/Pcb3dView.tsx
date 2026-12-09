import { repository, validStep, type OfficialStep } from './officialStep';
import { useEffect, useRef, useState } from 'react';
import * as THREE from 'three';
import type { FootprintGeometry } from '../footprints';
import { isNonPlatedHole, transformFootprintPoint } from '../footprints';
import { clipKnockout, edgeStripKnockouts } from './pourClip';
import type { PcbLayerId, PcbPart, PcbSegment, PcbVia, RenderMask, RenderPour, RenderSilk } from '../types';
import { fetchBoardModels, loadBoardModel, loadFootprintModel, loadOfficialModel, loadParametricModel, type LoadedModel } from './stepModels';
import { mergeBoardMeshes, disposeBoard } from './mergeBoardMeshes';
import { fallbackInstanceMatrix } from './pcb3dGeometry';

type Props = {
  parts: PcbPart[];
  traces: PcbSegment[];
  drawings: PcbSegment[];
  profilePolygon?: Array<[number,number]>;
  vias: PcbVia[];
  pours: RenderPour[];
  silk: RenderSilk[];
  mask: RenderMask[];
  visibleLayers: Set<PcbLayerId>;
  getPartFootprintGeometry: (footprintRef: string) => FootprintGeometry | null;
  /// Lets the server choose each footprint's model (shared contributions
  /// included), exactly as the STEP export does.
  projectId?: string;
};

// The board model is built in millimetres; the editor works in canvas units of
// 10 per mm, and KiCad's 3D models are already in mm.
const MM = 0.1;
const BOARD_THICKNESS = 1.6;
const COPPER_Z = 0.02;
const PAD_Z = 0.05;
const POUR_Z = 0.01;
const MASK_Z = 0.07;
const SILK_Z = 0.09;

const COLOR = {
  substrate: 0x9c7b4a,
  mask: 0x157a3c,
  copper: 0xd9a441,
  pad: 0xe6c458,
  via: 0xb0803a,
  silk: 0xe8eef5,
  bodyFallback: 0x3b4759,
};

/// Board outline polygon (mm, Y already flipped) from the drawn outline
/// segments; falls back to the extent of everything placed.
function boardOutline(drawings: PcbSegment[], parts: PcbPart[]): THREE.Vector2[] {
  const segments = drawings
    .filter((d) => d.layer === 'board_outline')
    .map((d) => [
      [d.x1, d.y1],
      [d.x2, d.y2],
    ]) as Array<[[number, number], [number, number]]>;

  if (segments.length >= 3) {
    const near = (a: [number, number], b: [number, number]) =>
      Math.abs(a[0] - b[0]) < 0.5 && Math.abs(a[1] - b[1]) < 0.5;
    const remaining = [...segments];
    const first = remaining.shift()!;
    const ring: Array<[number, number]> = [first[0], first[1]];
    while (remaining.length) {
      const tail = ring[ring.length - 1];
      const index = remaining.findIndex(([a, b]) => near(a, tail) || near(b, tail));
      if (index < 0) break;
      const [a, b] = remaining.splice(index, 1)[0];
      const next = near(a, tail) ? b : a;
      if (near(next, ring[0])) break;
      ring.push(next);
    }
    if (ring.length >= 3) {
      return ring.map(([x, y]) => new THREE.Vector2(x * MM, -y * MM));
    }
  }

  const xs: number[] = [];
  const ys: number[] = [];
  for (const part of parts) {
    xs.push(part.x);
    ys.push(part.y);
  }
  for (const d of drawings) {
    xs.push(d.x1, d.x2);
    ys.push(d.y1, d.y2);
  }
  if (xs.length === 0) {
    xs.push(0, 400);
    ys.push(0, 300);
  }
  const pad = 60;
  const x0 = (Math.min(...xs) - pad) * MM;
  const x1 = (Math.max(...xs) + pad) * MM;
  const y0 = -(Math.min(...ys) - pad) * MM;
  const y1 = -(Math.max(...ys) + pad) * MM;
  return [
    new THREE.Vector2(x0, y0),
    new THREE.Vector2(x1, y0),
    new THREE.Vector2(x1, y1),
    new THREE.Vector2(x0, y1),
  ];
}

/// A copper segment drawn as a flat capsule (rectangle + round ends) on a layer.
function copperSegment(seg: PcbSegment, z: number, material: THREE.Material): THREE.Object3D {
  const x1 = seg.x1 * MM;
  const y1 = -seg.y1 * MM;
  const x2 = seg.x2 * MM;
  const y2 = -seg.y2 * MM;
  const width = Math.max(seg.width * MM, 0.05);
  const length = Math.hypot(x2 - x1, y2 - y1);
  const group = new THREE.Group();

  if (length > 1e-6) {
    const bar = new THREE.Mesh(new THREE.PlaneGeometry(length, width), material);
    bar.position.set((x1 + x2) / 2, (y1 + y2) / 2, z);
    bar.rotation.z = Math.atan2(y2 - y1, x2 - x1);
    group.add(bar);
  }
  for (const [cx, cy] of [
    [x1, y1],
    [x2, y2],
  ]) {
    const cap = new THREE.Mesh(new THREE.CircleGeometry(width / 2, 12), material);
    cap.position.set(cx, cy, z);
    group.add(cap);
  }
  return group;
}

export function Pcb3dView({ parts, traces, drawings, profilePolygon, vias, pours, silk, mask, visibleLayers, getPartFootprintGeometry, projectId }: Props) {
  const hostRef = useRef<HTMLDivElement | null>(null);
  const sceneRef = useRef<THREE.Scene | null>(null);
  const partsGroupRef = useRef<THREE.Group | null>(null);
  const cameraRef = useRef<THREE.PerspectiveCamera | null>(null);
  const targetRef = useRef(new THREE.Vector3());
  const drawRef = useRef<() => void>(() => {});
  const framedRef = useRef(false);
  const [status, setStatus] = useState<string>('');

  const [missing, setMissing] = useState<OfficialStep[]>([]);
  const [approved, setApproved] = useState<Set<string>>(() => new Set());
  const [automatic, setAutomatic] = useState(() => localStorage.getItem('air-eda-auto-official-step') === 'yes');
  const [dismissed, setDismissed] = useState(false);
  const [modelError, setModelError] = useState('');

  // One-time renderer / scene / camera setup with orbit + zoom controls.
  useEffect(() => {
    const host = hostRef.current;
    if (!host) {
      return;
    }
    const scene = new THREE.Scene();
    scene.background = new THREE.Color(0x0b0f14);
    sceneRef.current = scene;

    const camera = new THREE.PerspectiveCamera(38, 1, 0.5, 5000);
    cameraRef.current = camera;

    const renderer = new THREE.WebGLRenderer({ antialias: true });
    const restingPixelRatio = Math.min(window.devicePixelRatio, 1.5);
    renderer.setPixelRatio(restingPixelRatio);
    host.appendChild(renderer.domElement);

    scene.add(new THREE.AmbientLight(0xffffff, 0.55));
    const key = new THREE.DirectionalLight(0xffffff, 1.5);
    key.position.set(60, -80, 120);
    scene.add(key);
    const fill = new THREE.DirectionalLight(0xffffff, 0.5);
    fill.position.set(-70, 60, 50);
    scene.add(fill);
    // Light from below as well, so the back of the board is readable when the
    // view is flipped over.
    const under = new THREE.DirectionalLight(0xffffff, 1.1);
    under.position.set(-40, 60, -120);
    scene.add(under);

    // Spherical orbit around the board centre.
    const orbit = { radius: 120, theta: -Math.PI / 2, phi: 1.02 };
    const applyCamera = () => {
      const t = targetRef.current;
      camera.position.set(
        t.x + orbit.radius * Math.sin(orbit.phi) * Math.cos(orbit.theta),
        t.y + orbit.radius * Math.sin(orbit.phi) * Math.sin(orbit.theta),
        t.z + orbit.radius * Math.cos(orbit.phi),
      );
      camera.up.set(0, 0, 1);
      camera.lookAt(t);
      drawRef.current();
    };
    applyCamera();

    let dragging = false;
    let lastX = 0;
    let lastY = 0;
    let wheelTimer: ReturnType<typeof setTimeout> | undefined;
    const restoreQuality = () => {
      renderer.setPixelRatio(restingPixelRatio);
      drawRef.current();
    };
    const onDown = (e: PointerEvent) => {
      dragging = true;
      clearTimeout(wheelTimer);
      renderer.setPixelRatio(Math.min(restingPixelRatio, 0.75));
      lastX = e.clientX;
      lastY = e.clientY;
      renderer.domElement.setPointerCapture(e.pointerId);
    };
    const onMove = (e: PointerEvent) => {
      if (!dragging) return;
      orbit.theta -= (e.clientX - lastX) * 0.01;
      orbit.phi = Math.min(Math.PI - 0.05, Math.max(0.05, orbit.phi - (e.clientY - lastY) * 0.01));
      lastX = e.clientX;
      lastY = e.clientY;
      applyCamera();
    };
    const onUp = (e: PointerEvent) => {
      dragging = false;
      if (renderer.domElement.hasPointerCapture(e.pointerId)) renderer.domElement.releasePointerCapture(e.pointerId);
      restoreQuality();
    };
    const onWheel = (e: WheelEvent) => {
      e.preventDefault();
      renderer.setPixelRatio(Math.min(restingPixelRatio, 0.75));
      clearTimeout(wheelTimer);
      wheelTimer = setTimeout(restoreQuality, 180);
      orbit.radius = Math.min(1200, Math.max(8, orbit.radius * (e.deltaY > 0 ? 1.12 : 0.89)));
      applyCamera();
    };
    renderer.domElement.addEventListener('pointerdown', onDown);
    renderer.domElement.addEventListener('pointermove', onMove);
    renderer.domElement.addEventListener('pointerup', onUp);
    renderer.domElement.addEventListener('pointercancel', onUp);
    renderer.domElement.addEventListener('wheel', onWheel, { passive: false });

    const resize = () => {
      const w = host.clientWidth || 800;
      const h = host.clientHeight || 600;
      renderer.setSize(w, h, false);
      camera.aspect = w / h;
      camera.updateProjectionMatrix();
      drawRef.current();
    };
    resize();
    const observer = new ResizeObserver(resize);
    observer.observe(host);

    let raf = 0;
    const draw = () => {
      if (raf) return;
      raf = requestAnimationFrame(() => {
        raf = 0;
        renderer.render(scene, camera);
      });
    };
    drawRef.current = draw;
    draw();

    // Re-frame whenever the board group reports new bounds.
    const frameBoard = (center: THREE.Vector3, size: number) => {
      targetRef.current.copy(center);
      orbit.radius = Math.max(20, size * 2.1);
      applyCamera();
    };
    (host as unknown as { __frameBoard?: typeof frameBoard }).__frameBoard = frameBoard;

    return () => {
      clearTimeout(wheelTimer);
      cancelAnimationFrame(raf);
      drawRef.current = () => {};
      observer.disconnect();
      renderer.domElement.removeEventListener('pointerdown', onDown);
      renderer.domElement.removeEventListener('pointermove', onMove);
      renderer.domElement.removeEventListener('pointerup', onUp);
      renderer.domElement.removeEventListener('pointercancel', onUp);
      renderer.domElement.removeEventListener('wheel', onWheel);
      renderer.dispose();
      host.removeChild(renderer.domElement);
      sceneRef.current = null;
    };
  }, []);

  // Rebuild the board (substrate, copper, pads, vias) from the board data.
  useEffect(() => {
    const scene = sceneRef.current;
    const host = hostRef.current;
    if (!scene || !host) {
      return;
    }
    const previous = scene.getObjectByName('board');
    if (previous) {
      scene.remove(previous);
    }
    const board = new THREE.Group();
    board.name = 'board';

    const outline = profilePolygon && profilePolygon.length>=3 ? profilePolygon.map(([x,y])=>new THREE.Vector2(x*MM,-y*MM)) : boardOutline(drawings, parts);
    const shape = new THREE.Shape(outline);
    const substrate = new THREE.Mesh(
      new THREE.ExtrudeGeometry(shape, { depth: BOARD_THICKNESS, bevelEnabled: false }),
      new THREE.MeshStandardMaterial({ color: COLOR.substrate, roughness: 0.85, metalness: 0.05 }),
    );
    substrate.position.z = -BOARD_THICKNESS;
    board.add(substrate);

    const copperMat = new THREE.MeshStandardMaterial({
      color: COLOR.copper,
      roughness: 0.35,
      metalness: 0.85,
      side: THREE.DoubleSide,
    });
    const padMat = new THREE.MeshStandardMaterial({
      color: COLOR.pad,
      roughness: 0.3,
      metalness: 0.9,
      side: THREE.DoubleSide,
    });

    // Copper pours, with the backend's clearance knock-outs cut back to bare
    // substrate so tracks read against the plane exactly as they do in 2D.
    const substrateMat = new THREE.MeshStandardMaterial({
      color: COLOR.substrate,
      roughness: 0.9,
      metalness: 0.02,
      side: THREE.DoubleSide,
    });
    for (const pour of pours) {
      if (!visibleLayers.has(pour.layer) || pour.outline.length < 3) continue;
      // An inner-layer plane is inside the laminate; drawing it on a face put
      // In1/In4 copper on top of the front.
      if (pour.layer !== 'front_copper' && pour.layer !== 'back_copper') continue;
      const back = pour.layer === 'back_copper';
      const base = back ? -BOARD_THICKNESS - POUR_Z : POUR_Z;
      if (pour.regions) {
        const regions = pour.regions.map((region) => {
          const shape = new THREE.Shape(region.outline.map(([x,y]) => new THREE.Vector2(x*MM,-y*MM)));
          shape.holes = region.holes.map((ring) => new THREE.Path(ring.map(([x,y]) => new THREE.Vector2(x*MM,-y*MM))));
          return shape;
        });
        const mesh = new THREE.Mesh(new THREE.ShapeGeometry(regions), copperMat);
        mesh.position.z = base;
        board.add(mesh);
        continue;
      }
      const poly = new THREE.Shape(pour.outline.map(([x, y]) => new THREE.Vector2(x * MM, -y * MM)));
      const mesh = new THREE.Mesh(new THREE.ShapeGeometry(poly), copperMat);
      mesh.position.z = base;
      board.add(mesh);

      const cutZ = back ? base - 0.004 : base + 0.004;
      // Board-edge clearance strip, then clearance knock-outs — each confined
      // to this pour's outline so it never paints over a neighbouring pour.
      for (const cut of [...edgeStripKnockouts(pour.outline, pour.edgeClearance), ...pour.knockouts]) {
        const clipped = clipKnockout(pour.outline, cut);
        if (clipped.kind === 'outside') continue;
        if (clipped.kind === 'region') {
          const region = new THREE.Shape(clipped.points.map(([x, y]) => new THREE.Vector2(x * MM, -y * MM)));
          const regionMesh = new THREE.Mesh(new THREE.ShapeGeometry(region), substrateMat);
          regionMesh.position.z = cutZ;
          board.add(regionMesh);
        } else if (cut.kind === 'track') {
          const seg = { x1: cut.x1, y1: cut.y1, x2: cut.x2, y2: cut.y2, width: cut.width } as PcbSegment;
          board.add(copperSegment(seg, cutZ, substrateMat));
        } else if (cut.kind === 'disc') {
          const disc = new THREE.Mesh(new THREE.CircleGeometry(cut.r * MM, 16), substrateMat);
          disc.position.set(cut.x * MM, -cut.y * MM, cutZ);
          board.add(disc);
        } else {
          const rect = new THREE.Mesh(new THREE.PlaneGeometry(cut.w * MM, cut.h * MM), substrateMat);
          rect.position.set((cut.x + cut.w / 2) * MM, -(cut.y + cut.h / 2) * MM, cutZ);
          board.add(rect);
        }
      }
      for (const spoke of pour.spokes) {
        const bar = new THREE.Mesh(new THREE.PlaneGeometry(spoke.w * MM, spoke.h * MM), copperMat);
        bar.position.set((spoke.x + spoke.w / 2) * MM, -(spoke.y + spoke.h / 2) * MM, back ? cutZ - 0.002 : cutZ + 0.002);
        board.add(bar);
      }
    }

    for (const trace of traces) {
      if (!visibleLayers.has(trace.layer)) continue;
      const back = trace.layer === 'back_copper';
      if (trace.layer !== 'front_copper' && trace.layer !== 'back_copper') continue;
      board.add(copperSegment(trace, back ? -BOARD_THICKNESS - COPPER_Z : COPPER_Z, copperMat));
    }

    // Solder mask: a sheet over the whole board with a window at every pad, so
    // only the solderable copper is exposed. Slightly translucent, like the real
    // coating, so the copper underneath still reads through it.
    const outlineShapeFor = (openings: RenderMask['openings']) => {
      const shape = new THREE.Shape(outline);
      for (const opening of openings) {
        const hole = new THREE.Path();
        if (opening.kind === 'polygon') {
          opening.points.forEach(([x,y],i) => { if (i === 0) hole.moveTo(x*MM,-y*MM); else hole.lineTo(x*MM,-y*MM); });
          hole.closePath();
        } else if (opening.kind === 'disc') {
          hole.absarc(opening.x * MM, -opening.y * MM, opening.r * MM, 0, Math.PI * 2, false);
        } else {
          const x0 = opening.x * MM;
          const y0 = -opening.y * MM;
          const w = opening.w * MM;
          const h = opening.h * MM;
          hole.moveTo(x0, y0);
          hole.lineTo(x0 + w, y0);
          hole.lineTo(x0 + w, y0 - h);
          hole.lineTo(x0, y0 - h);
          hole.closePath();
        }
        shape.holes.push(hole);
      }
      return shape;
    };
    const regionMaskGeometry = (mask: RenderMask | undefined) => {
      if (!mask?.regions?.length) return new THREE.ShapeGeometry(outlineShapeFor(mask?.openings ?? []));
      const outer = new THREE.Shape(outline);
      for (const region of mask.regions) {
        const hole = new THREE.Path();
        region.outline.forEach(([x,y],i) => { if (i===0) hole.moveTo(x*MM,-y*MM); else hole.lineTo(x*MM,-y*MM); });
        hole.closePath(); outer.holes.push(hole);
      }
      // Mask islands inside openings are separate positive shapes.
      const islands = mask.regions.flatMap((region) => region.holes.map((ring) => new THREE.Shape(ring.map(([x,y]) => new THREE.Vector2(x*MM,-y*MM)))));
      return new THREE.ShapeGeometry([outer, ...islands]);
    };
    const maskMat = new THREE.MeshStandardMaterial({
      color: COLOR.mask,
      roughness: 0.55,
      metalness: 0.0,
      transparent: true,
      opacity: 0.88,
      side: THREE.DoubleSide,
    });
    // Both faces are always coated here, whatever the 2D toggles say: the 2D
    // editor hides the back mask by default so it does not tint the layout,
    // and inheriting that left the underside as bare copper.
    for (const layer of mask) {
      const back = layer.side === 'back';
      const sheet = new THREE.Mesh(regionMaskGeometry(layer), maskMat);
      sheet.position.z = back ? -BOARD_THICKNESS - MASK_Z : MASK_Z;
      board.add(sheet);
    }

    // Both faces carry their printed silk regardless of the 2D layer toggles,
    // just like the solder mask. Use local authored lines in preference to their
    // server-rendered copies so edits appear immediately and only once.
    const authoredSilk = drawings.filter((drawing) => drawing.layer === 'silkscreen' || drawing.layer === 'silkscreen_back');
    const authoredSilkIds = new Set(authoredSilk.map((drawing) => drawing.id));
    const silkStrokes: RenderSilk[] = [
      ...silk.filter((stroke) => !authoredSilkIds.has(stroke.partId)),
      ...authoredSilk.map((drawing): RenderSilk => ({
        partId: drawing.id,
        side: drawing.layer === 'silkscreen_back' ? 'back' : 'front',
        width: drawing.width,
        points: [[drawing.x1, drawing.y1], [drawing.x2, drawing.y2]],
      })),
    ];
    const silkMat = new THREE.MeshBasicMaterial({ color: COLOR.silk, side: THREE.DoubleSide });
    for (const stroke of silkStrokes) {
      const z = stroke.side === 'back' ? -BOARD_THICKNESS - SILK_Z : SILK_Z;
      for (const pair of stroke.points.slice(0, -1).map((p, i) => [p, stroke.points[i + 1]])) {
        const seg = { x1: pair[0][0], y1: pair[0][1], x2: pair[1][0], y2: pair[1][1], width: stroke.width } as PcbSegment;
        board.add(copperSegment(seg, z, silkMat));
      }
    }

    // Pads, taken from the real footprint geometry.
    for (const part of parts) {
      const geometry = getPartFootprintGeometry(part.footprint);
      if (!geometry) continue;
      const back = !!part.flipped;
      for (const pad of geometry.pads) {
        const local = transformFootprintPoint(geometry, part, pad.x + pad.w / 2, pad.y + pad.h / 2);
        const cx = (part.x + local.x) * MM;
        const cy = -(part.y + local.y) * MM;
        const rot = (((part.rotation ?? 0) + (part.flipped ? -(pad.angle ?? 0) : (pad.angle ?? 0))) * Math.PI) / 180;
        // A plated through-hole pad has copper on both faces; an SMD pad only on
        // the side its part sits on; a non-plated hole on neither.
        const npth = isNonPlatedHole(pad);
        const faces = npth ? [] : pad.platedThrough ? [PAD_Z, -BOARD_THICKNESS - PAD_Z] : [back ? -BOARD_THICKNESS - PAD_Z : PAD_Z];
        for (const z of faces) {
          const mesh = new THREE.Mesh(new THREE.PlaneGeometry(pad.w * MM, pad.h * MM), padMat);
          mesh.position.set(cx, cy, z);
          mesh.rotation.z = -rot;
          board.add(mesh);
        }
        if (pad.platedThrough) {
          const r = Math.max(0.1, ((pad.holeDiameter ?? 6) * MM) / 2);
          const barrel = new THREE.Mesh(
            new THREE.CylinderGeometry(r, r, BOARD_THICKNESS + 0.1, 16, 1, true),
            padMat,
          );
          barrel.rotation.x = Math.PI / 2;
          barrel.position.set(cx, cy, -BOARD_THICKNESS / 2);
          board.add(barrel);
        } else if (npth) {
          // Bare drilled wall: the substrate shows, no copper.
          const r = Math.max(0.1, (Math.min(pad.holeWidth ?? 0, pad.holeHeight ?? 0) * MM) / 2);
          const wall = new THREE.Mesh(
            new THREE.CylinderGeometry(r, r, BOARD_THICKNESS + 0.1, 16, 1, true),
            substrateMat,
          );
          wall.rotation.x = Math.PI / 2;
          wall.position.set(cx, cy, -BOARD_THICKNESS / 2);
          board.add(wall);
        }
      }
    }

    // Vias: a plated barrel through the board with a ring on each face.
    const viaMat = new THREE.MeshStandardMaterial({ color: COLOR.via, roughness: 0.4, metalness: 0.9 });
    for (const via of vias) {
      const cx = via.x * MM;
      const cy = -via.y * MM;
      const outer = Math.max(0.15, ((via.diameter ?? 6) * MM) / 2);
      const drill = Math.max(0.05, ((via.drill ?? 3) * MM) / 2);
      const barrel = new THREE.Mesh(
        new THREE.CylinderGeometry(drill, drill, BOARD_THICKNESS + 0.1, 16, 1, true),
        viaMat,
      );
      barrel.rotation.x = Math.PI / 2;
      barrel.position.set(cx, cy, -BOARD_THICKNESS / 2);
      board.add(barrel);
      for (const z of [COPPER_Z, -BOARD_THICKNESS - COPPER_Z]) {
        const ring = new THREE.Mesh(new THREE.RingGeometry(drill, outer, 16), viaMat);
        ring.position.set(cx, cy, z);
        board.add(ring);
      }
    }

    mergeBoardMeshes(board);
    scene.add(board);
    drawRef.current();

    // Frame the camera on the board the first time it is built.
    const box = new THREE.Box3().setFromObject(board);
    const center = box.getCenter(new THREE.Vector3());
    const size = box.getSize(new THREE.Vector3()).length();
    if (!framedRef.current && (parts.length || traces.length || profilePolygon?.length)) {
      (host as unknown as { __frameBoard?: (c: THREE.Vector3, s: number) => void }).__frameBoard?.(center, size);
      framedRef.current = true;
    }
    return () => { scene.remove(board); disposeBoard(board); };
  }, [parts, traces, drawings, profilePolygon, vias, pours, silk, mask, visibleLayers, getPartFootprintGeometry]);

  // Load and place the real 3D model for every placed part.
  useEffect(() => {
    const scene = sceneRef.current;
    if (!scene) {
      return;
    }
    let cancelled = false;
    const previous = partsGroupRef.current;
    if (previous) {
      scene.remove(previous);
    }
    const group = new THREE.Group();
    group.name = 'parts';
    partsGroupRef.current = group;
    scene.add(group);

    // Show every body immediately, using one instanced draw, while STEP files
    // arrive in the background. A loaded model hides just its fallback instance.
    const fallbackMaterial = new THREE.MeshStandardMaterial({ color: COLOR.bodyFallback, roughness: 0.8 });
    const fallbackGeometry = new THREE.BoxGeometry(1, 1, 1);
    const fallback = new THREE.InstancedMesh(fallbackGeometry, fallbackMaterial, parts.length);
    fallback.frustumCulled = false;
    group.add(fallback);
    const hidden = new THREE.Matrix4().makeScale(0, 0, 0);
    const prepared: Array<{ part: PcbPart; geometry: FootprintGeometry; holder: THREE.Group; index: number }> = [];
    parts.forEach((part, index) => {
      const geometry = getPartFootprintGeometry(part.footprint);
      if (!geometry) { fallback.setMatrixAt(index, hidden); return; }
      const origin = transformFootprintPoint(geometry, part, geometry.originX ?? geometry.width / 2, geometry.originY ?? geometry.height / 2);
      const holder = new THREE.Group();
      holder.position.set((part.x + origin.x) * MM, -(part.y + origin.y) * MM, part.flipped ? -BOARD_THICKNESS : 0);
      holder.rotation.z = -(part.rotation ?? 0) * Math.PI / 180;
      if (part.flipped) holder.scale.set(-1, 1, -1);
      holder.updateMatrixWorld(true);
      fallback.setMatrixAt(index, fallbackInstanceMatrix(geometry, holder.matrixWorld, MM));
      prepared.push({ part, geometry, holder, index });
    });
    fallback.instanceMatrix.needsUpdate = true;
    drawRef.current();
    let withModel = 0, completed = 0, next = 0;
    const report = () => setStatus(completed < prepared.length
      ? `3Dモデル読込 ${completed} / ${prepared.length} 件（全体の外形を表示中）`
      : withModel < prepared.length
        ? `3Dモデル ${withModel} 件・外形 ${prepared.length - withModel} 件 / ${parts.length} 件`
        : `3Dモデル ${withModel} / ${parts.length} 件を表示`);
    report();
    const boardModels = projectId ? fetchBoardModels(projectId) : Promise.resolve(null);
    const needed = new Map<string, OfficialStep>();
    const attempts = new Map<string, Promise<LoadedModel | null>>();
    setModelError('');
    setMissing([]);
    const worker = async () => {
      const chosen = await boardModels;
      while (next < prepared.length && !cancelled) {
        const { part, geometry, holder, index } = prepared[next++];
        // The server's choice when it names a model; otherwise the
        // footprint's own lookup (e.g. a KiCad install without a pack).
        const meta = chosen?.[part.footprint];
        if (meta?.geometry === 'none') {
          fallback.setMatrixAt(index, hidden);
          fallback.instanceMatrix.needsUpdate = true;
          withModel++;
          completed++; report();
          drawRef.current();
          continue;
        }
        const pin = geometry.official3d ?? meta?.official_3d;
        let loaded: LoadedModel | null = null;
        let sourceRotation = meta?.model_id ? meta.source_rotation ?? 0 : geometry.model3d?.source_rotation ?? 0;
        let sourceBack = meta?.model_id ? Boolean(meta.source_back) : Boolean(geometry.model3d?.source_back);
        if (meta?.model_id) {
          loaded = await loadBoardModel(meta);
        } else if (pin && meta?.source !== 'contributed') {
          if (validStep(pin)) {
            let attempt = attempts.get(pin.sha256);
            if (!attempt) {
              attempt = loadOfficialModel(pin, automatic || approved.has(pin.sha256));
              attempts.set(pin.sha256, attempt);
            }
            try {
              const result = await attempt;
              if (result) loaded = {object: result.object, offset: pin.offset, scale: pin.scale, rotate: pin.rotate};
            } catch (error) {
              if (!cancelled) setModelError(String((error as Error).message));
            }
            if (!loaded) needed.set(pin.sha256, pin);
            sourceRotation = pin.source_rotation;
            sourceBack = pin.source_back;
          } else if (!cancelled) setModelError('公式モデルの参照情報が無効です。');
        } else {
          loaded = await loadFootprintModel(part.footprint, geometry.model3d);
        }
        // Layer 2: pure-Rust parametric 3D fallback (matches export_board_3d)
        // whenever no external STEP is locally available yet.
        if (!loaded && projectId && meta?.parametric_available) {
          loaded = await loadParametricModel(projectId, part.footprint);
          if (loaded) {
            sourceRotation = 0;
            sourceBack = false;
          }
        }
        if (cancelled) return;
        if (loaded) {
          const model = loaded.object.clone(true);
          model.scale.set(...loaded.scale);
          model.rotation.set(...loaded.rotate.map(angle => -angle * Math.PI / 180) as [number, number, number]);
          model.position.set(...loaded.offset);
          const source = new THREE.Group();
          source.rotation.z = sourceRotation * Math.PI / 180;
          if (sourceBack) source.scale.y = -1;
          source.add(model); holder.add(source); group.add(holder);
          fallback.setMatrixAt(index, hidden);
          fallback.instanceMatrix.needsUpdate = true;
          withModel++;
          drawRef.current();
        }
        completed++; report();
        if (completed % 12 === 0) await new Promise(resolve => setTimeout(resolve, 0));
      }
    };
    void Promise.all(Array.from({ length: Math.min(6, prepared.length) }, worker)).then(() => {
      if (!cancelled) setMissing([...needed.values()]);
    });
    return () => {
      cancelled = true;
      scene.remove(group);
      fallback.dispose(); fallbackGeometry.dispose(); fallbackMaterial.dispose();
      // Real models share the cache's GPU buffers and materials; do not dispose them.
    };
  }, [parts, getPartFootprintGeometry, projectId, automatic, approved]);

  return (
    <div className="pcb-3d-host" ref={hostRef}>
      {status ? <div className="pcb-3d-status" role="status">{status}</div> : null}
      {(missing.length > 0 || automatic || modelError) && <div className="pcb-model-download">
        {dismissed ? <button onClick={() => setDismissed(false)}>3Dモデルの取得設定</button> : <>
          {missing.length > 0 && <><strong>この基板の公式3Dモデル</strong>
            <span>{missing.length} 種類 · {(missing.reduce((n, m) => n + m.size, 0) / (1024 * 1024)).toFixed(2)} MiB</span>
            <button onClick={() => setApproved(new Set(missing.map(m => m.sha256)))}>この基板のモデルを取得</button></>}
          <label><input type="checkbox" checked={automatic} onChange={e => {
            setAutomatic(e.target.checked);
            localStorage.setItem('air-eda-auto-official-step', e.target.checked ? 'yes' : 'no');
          }}/> 今後は必要なモデルを自動取得</label>
          {modelError && <span role="alert">{modelError}</span>}
          <small><a href={repository} target="_blank" rel="noreferrer">KiCad Library team and contributors</a> · <a href="https://www.kicad.org/libraries/license/" target="_blank" rel="noreferrer">CC BY-SA 4.0</a></small>
          <button onClick={() => setDismissed(true)}>{missing.length ? '今回はスキップ' : '閉じる'}</button>
        </>}
      </div>}
    </div>
  );
}
