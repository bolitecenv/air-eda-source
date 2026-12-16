import { packageBlocks, packagePreview } from './packagePreview';
import { surfaceVias } from './surfaceVias';
import { traceChords } from '../traceArc';
import { repository, validStep, type OfficialStep } from './officialStep';
import { useEffect, useRef, useState } from 'react';
import * as THREE from 'three';
import { RoomEnvironment } from 'three/examples/jsm/environments/RoomEnvironment.js';
import { useErrorText, useText } from '../../common/language';
import type { FootprintGeometry } from '../footprints';
import { isNonPlatedHole, transformFootprintPoint } from '../footprints';
import { clipKnockout, edgeStripKnockouts } from './pourClip';
import type { PcbLayerId, PcbPart, PcbSegment, PcbVia, RenderMask, RenderPour, RenderSilk } from '../types';
import { fetchBoardModels, loadBoardModel, loadFootprintModel, loadOfficialModel, loadParametricModel, loadRegistryModel, type LoadedModel } from './stepModels';
import { mergeBoardMeshes, disposeBoard } from './mergeBoardMeshes';
import {
  createHoleBarrelGeometry,
  createPadShape,
  isNonPopulatedFootprint,
  padHoleDimensionsMm,
  sampleHolePolygon,
  selectSafePolygonHoles,
  subtractConvexHolesFromFlatGeometry,
  type BoardDrillHole,
} from './pcb3dGeometry';

type Props = {
  onFirstFrame: (ready: true) => void;
  parts: PcbPart[];
  traces: PcbSegment[];
  drawings: PcbSegment[];
  profilePolygon?: Array<[number,number]>;
  vias: PcbVia[];
  pours: RenderPour[];
  colors?: import("../colorSilk").ColorSilk|null;
  artworks?: import('../Artwork').Artwork[];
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

/// A copper segment drawn as a flat capsule (rectangle + optional round ends) in mm coordinates.
function copperSegmentMm(
  x1: number,
  y1: number,
  x2: number,
  y2: number,
  width: number,
  z: number,
  material: THREE.Material,
  capStart = true,
  capEnd = true,
): THREE.Object3D {
  const length = Math.hypot(x2 - x1, y2 - y1);
  const group = new THREE.Group();

  if (length > 1e-6) {
    const bar = new THREE.Mesh(new THREE.PlaneGeometry(length, width), material);
    bar.position.set((x1 + x2) / 2, (y1 + y2) / 2, z);
    bar.rotation.z = Math.atan2(y2 - y1, x2 - x1);
    group.add(bar);
  }
  const caps: Array<[number, number]> = [];
  if (capStart) caps.push([x1, y1]);
  if (capEnd) caps.push([x2, y2]);
  for (const [cx, cy] of caps) {
    const cap = new THREE.Mesh(new THREE.CircleGeometry(width / 2, 12), material);
    cap.position.set(cx, cy, z);
    group.add(cap);
  }
  return group;
}

/// A copper segment drawn as a flat capsule (rectangle + round ends) on a layer.
function copperSegment(seg: PcbSegment, z: number, material: THREE.Material): THREE.Object3D {
  return copperSegmentMm(
    seg.x1 * MM,
    -seg.y1 * MM,
    seg.x2 * MM,
    -seg.y2 * MM,
    Math.max(seg.width * MM, 0.05),
    z,
    material,
  );
}

function addFlatClippedMesh(
  board: THREE.Group,
  rawGeometry: THREE.BufferGeometry,
  holePolys: THREE.Vector2[][],
  z: number,
  material: THREE.Material,
) {
  const clipped = subtractConvexHolesFromFlatGeometry(rawGeometry, holePolys);
  if (clipped !== rawGeometry) {
    rawGeometry.dispose();
  }
  if (!clipped) return;
  const mesh = new THREE.Mesh(clipped, material);
  mesh.position.z = z;
  board.add(mesh);
}

function addClippedSegmentMm(
  board: THREE.Group,
  x1: number,
  y1: number,
  x2: number,
  y2: number,
  width: number,
  z: number,
  material: THREE.Material,
  holePolys: THREE.Vector2[][],
) {
  const length = Math.hypot(x2 - x1, y2 - y1);
  if (length > 1e-6) {
    const bar = new THREE.PlaneGeometry(length, width);
    bar.rotateZ(Math.atan2(y2 - y1, x2 - x1));
    bar.translate((x1 + x2) / 2, (y1 + y2) / 2, 0);
    addFlatClippedMesh(board, bar, holePolys, z, material);
  }
  for (const [cx, cy] of length > 1e-6 ? [[x1, y1], [x2, y2]] : [[x1, y1]]) {
    const cap = new THREE.CircleGeometry(width / 2, 12);
    cap.translate(cx, cy, 0);
    addFlatClippedMesh(board, cap, holePolys, z, material);
  }
}

import { ink as inkColor } from '../colorSilk';
export function Pcb3dView({ colors, artworks, onFirstFrame, parts, traces, drawings, profilePolygon, vias, pours, silk, mask, visibleLayers, getPartFootprintGeometry, projectId }: Props) {
  const uiText = useText();
  const describeError = useErrorText();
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

    // Studio IBL gives metallic leads, gold pins, and dark epoxy realistic contrast.
    const pmrem = new THREE.PMREMGenerator(renderer);
    const envScene = new RoomEnvironment();
    // Soft studio lights need little angular resolution. Convolution at
    // 256px per cube face stalls software WebGL on first open.
    const envTarget = pmrem.fromScene(envScene, 0.04, 0.1, 100, { size: 64 });
    scene.environment = envTarget.texture;
    scene.environmentIntensity = 0.55;
    envScene.dispose();
    pmrem.dispose();

    scene.add(new THREE.AmbientLight(0xffffff, 0.45));
    const key = new THREE.DirectionalLight(0xffffff, 1.3);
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
    const orbit = { radius: 120, theta: -Math.PI / 2, phi: 0.64 };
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

    let firstFrame = true;
    let raf = 0;
    const draw = () => {
      if (raf) return;
      raf = requestAnimationFrame(() => {
        raf = 0;
        try {
          renderer.render(scene, camera);
          if (firstFrame && scene.getObjectByName('board')) {
            firstFrame = false;
            onFirstFrame(true);
          }
        } catch (error) {
          // Surface animation-frame failures to the panel's error boundary.
          setStatus(() => { throw error; });
        }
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

    renderer.domElement.dataset.pcbThumbnail='true';
    const captureThumbnail=(event:Event)=>{
      renderer.render(scene,camera);
      (event as CustomEvent<(canvas:HTMLCanvasElement)=>void>).detail(renderer.domElement);
    };
    window.addEventListener('pcb-thumbnail',captureThumbnail);
    return () => {
      window.removeEventListener('pcb-thumbnail' ,captureThumbnail);
      clearTimeout(wheelTimer);
      cancelAnimationFrame(raf);
      drawRef.current = () => {};
      observer.disconnect();
      renderer.domElement.removeEventListener('pointerdown', onDown);
      renderer.domElement.removeEventListener('pointermove', onMove);
      renderer.domElement.removeEventListener('pointerup', onUp);
      renderer.domElement.removeEventListener('pointercancel', onUp);
      renderer.domElement.removeEventListener('wheel', onWheel);
      scene.environment = null;
      envTarget.dispose();
      renderer.dispose();
      host.removeChild(renderer.domElement);
      sceneRef.current = null;
    };
  }, [onFirstFrame]);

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

    const boardHoles: BoardDrillHole[] = [];
    for (const part of parts) {
      const geometry = getPartFootprintGeometry(part.footprint);
      if (!geometry) continue;
      for (const pad of geometry.pads) {
        const holeDim = padHoleDimensionsMm(pad, MM);
        if (!holeDim) continue;
        const local = transformFootprintPoint(geometry, part, pad.x + pad.w / 2, pad.y + pad.h / 2);
        const cx = (part.x + local.x) * MM;
        const cy = -(part.y + local.y) * MM;
        const rot = (((part.rotation ?? 0) + (part.flipped ? -(pad.angle ?? 0) : (pad.angle ?? 0))) * Math.PI) / 180;
        boardHoles.push({
          cx,
          cy,
          width: holeDim.width,
          height: holeDim.height,
          rotZ: -rot,
          plated: Boolean(pad.platedThrough),
          kind: pad.platedThrough ? 'pth' : 'npth',
        });
      }
    }
    const { holes, lands } = surfaceVias(vias);
    for (const via of holes) {
      const drillDiameter = (via.drill ?? 3) * MM;
      boardHoles.push({
        cx: via.x * MM,
        cy: -via.y * MM,
        width: drillDiameter,
        height: drillDiameter,
        rotZ: 0,
        plated: true,
        kind: 'via',
      });
    }

    const outline = profilePolygon && profilePolygon.length>=3 ? profilePolygon.map(([x,y])=>new THREE.Vector2(x*MM,-y*MM)) : boardOutline(drawings, parts);
    const shape = new THREE.Shape(outline);
    const substrateHoleCandidates = boardHoles.map((hole) => {
      const padMargin = hole.plated ? 0.016 : 0;
      return sampleHolePolygon(hole.cx, hole.cy, hole.width + padMargin, hole.height + padMargin, hole.rotZ, 20);
    });
    for (const ring of selectSafePolygonHoles(outline, [], substrateHoleCandidates)) {
      shape.holes.push(new THREE.Path(ring));
    }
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
    const allHolePolys = boardHoles.map((hole) => sampleHolePolygon(hole.cx, hole.cy, hole.width, hole.height, hole.rotZ, 20));
    for (const pour of pours) {
      if (!visibleLayers.has(pour.layer) || pour.outline.length < 3) continue;
      // An inner-layer plane is inside the laminate; drawing it on a face put
      // In1/In4 copper on top of the front.
      if (pour.layer !== 'front_copper' && pour.layer !== 'back_copper') continue;
      const back = pour.layer === 'back_copper';
      const base = back ? -BOARD_THICKNESS - POUR_Z : POUR_Z;
      if (pour.regions) {
        for (const region of pour.regions) {
          const regionOutline = region.outline.map(([x, y]) => new THREE.Vector2(x * MM, -y * MM));
          const regionHoles = region.holes.map((ring) => ring.map(([x, y]) => new THREE.Vector2(x * MM, -y * MM)));
          const drillHoles = selectSafePolygonHoles(regionOutline, regionHoles, allHolePolys);
          const regionShape = new THREE.Shape(regionOutline);
          regionShape.holes = [...regionHoles, ...drillHoles].map((ring) => new THREE.Path(ring));
          const acceptedSet = new Set(drillHoles);
          const unpunched = allHolePolys.filter((p) => !acceptedSet.has(p));
          addFlatClippedMesh(board, new THREE.ShapeGeometry(regionShape), unpunched, base, copperMat);
        }
        continue;
      }
      const pourOutline = pour.outline.map(([x, y]) => new THREE.Vector2(x * MM, -y * MM));
      const poly = new THREE.Shape(pourOutline);
      const accepted = selectSafePolygonHoles(pourOutline, [], allHolePolys);
      for (const ring of accepted) {
        poly.holes.push(new THREE.Path(ring));
      }
      const acceptedSet = new Set(accepted);
      const unpunched = allHolePolys.filter((p) => !acceptedSet.has(p));
      addFlatClippedMesh(board, new THREE.ShapeGeometry(poly), unpunched, base, copperMat);

      const cutZ = back ? base - 0.004 : base + 0.004;
      // Board-edge clearance strip, then clearance knock-outs — each confined
      // to this pour's outline so it never paints over a neighbouring pour.
      for (const cut of [...edgeStripKnockouts(pour.outline, pour.edgeClearance), ...pour.knockouts]) {
        const clipped = clipKnockout(pour.outline, cut);
        if (clipped.kind === 'outside') continue;
        if (clipped.kind === 'region') {
          const region = new THREE.Shape(clipped.points.map(([x, y]) => new THREE.Vector2(x * MM, -y * MM)));
          addFlatClippedMesh(board, new THREE.ShapeGeometry(region), allHolePolys, cutZ, substrateMat);
        } else if (cut.kind === 'track') {
          const widthMm = Math.max(cut.width * MM, 0.05);
          addClippedSegmentMm(board, cut.x1 * MM, -cut.y1 * MM, cut.x2 * MM, -cut.y2 * MM, widthMm, cutZ, substrateMat, allHolePolys);
        } else if (cut.kind === 'disc') {
          const disc = new THREE.CircleGeometry(cut.r * MM, 16);
          disc.translate(cut.x * MM, -cut.y * MM, 0);
          addFlatClippedMesh(board, disc, allHolePolys, cutZ, substrateMat);
        } else {
          const rect = new THREE.PlaneGeometry(cut.w * MM, cut.h * MM);
          rect.translate((cut.x + cut.w / 2) * MM, -(cut.y + cut.h / 2) * MM, 0);
          addFlatClippedMesh(board, rect, allHolePolys, cutZ, substrateMat);
        }
      }
      for (const spoke of pour.spokes) {
        const bar = new THREE.PlaneGeometry(spoke.w * MM, spoke.h * MM);
        bar.translate((spoke.x + spoke.w / 2) * MM, -(spoke.y + spoke.h / 2) * MM, 0);
        addFlatClippedMesh(board, bar, allHolePolys, back ? cutZ - 0.002 : cutZ + 0.002, copperMat);
      }
    }

    for (const trace of traces) {
      if (!visibleLayers.has(trace.layer)) continue;
      const back = trace.layer === 'back_copper';
      if (trace.layer !== 'front_copper' && trace.layer !== 'back_copper') continue;
      const z = back ? -BOARD_THICKNESS - COPPER_Z : COPPER_Z;
      const widthMm = Math.max(trace.width * MM, 0.05);
      for (const t of traceChords(trace)) addClippedSegmentMm(board, t.x1 * MM, -t.y1 * MM, t.x2 * MM, -t.y2 * MM, widthMm, z, copperMat, allHolePolys);
    }

    // Solder mask: a sheet over the whole board with a window at every pad, so
    // only the solderable copper is exposed. Slightly translucent, like the real
    // coating, so the copper underneath still reads through it.
    const npthHolePolys = boardHoles
      .filter((hole) => hole.kind === 'npth')
      .map((hole) => sampleHolePolygon(hole.cx, hole.cy, hole.width, hole.height, hole.rotZ, 20));
    const outlineShapeFor = (openings: RenderMask['openings']) => {
      const maskShape = new THREE.Shape(outline);
      const existingOpeningRings: THREE.Vector2[][] = [];
      for (const opening of openings) {
        const hole = new THREE.Path();
        if (opening.kind === 'polygon') {
          const pts = opening.points.map(([x, y]) => new THREE.Vector2(x * MM, -y * MM));
          pts.forEach((pt, i) => { if (i === 0) hole.moveTo(pt.x, pt.y); else hole.lineTo(pt.x, pt.y); });
          hole.closePath();
          existingOpeningRings.push(pts);
        } else if (opening.kind === 'disc') {
          hole.absarc(opening.x * MM, -opening.y * MM, opening.r * MM, 0, Math.PI * 2, false);
          existingOpeningRings.push(sampleHolePolygon(opening.x * MM, -opening.y * MM, opening.r * 2 * MM, opening.r * 2 * MM, 0, 16));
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
          existingOpeningRings.push([
            new THREE.Vector2(x0, y0),
            new THREE.Vector2(x0 + w, y0),
            new THREE.Vector2(x0 + w, y0 - h),
            new THREE.Vector2(x0, y0 - h),
          ]);
        }
        maskShape.holes.push(hole);
      }
      for (const ring of selectSafePolygonHoles(outline, existingOpeningRings, npthHolePolys)) {
        maskShape.holes.push(new THREE.Path(ring));
      }
      return maskShape;
    };
    const regionMaskGeometry = (maskLayer: RenderMask | undefined) => {
      if (!maskLayer?.regions?.length) return new THREE.ShapeGeometry(outlineShapeFor(maskLayer?.openings ?? []));
      const outer = new THREE.Shape(outline);
      const regionOuterRings: THREE.Vector2[][] = [];
      for (const region of maskLayer.regions) {
        const pts = region.outline.map(([x, y]) => new THREE.Vector2(x * MM, -y * MM));
        const hole = new THREE.Path();
        pts.forEach((pt, i) => { if (i === 0) hole.moveTo(pt.x, pt.y); else hole.lineTo(pt.x, pt.y); });
        hole.closePath();
        outer.holes.push(hole);
        regionOuterRings.push(pts);
      }
      for (const ring of selectSafePolygonHoles(outline, regionOuterRings, npthHolePolys)) {
        outer.holes.push(new THREE.Path(ring));
      }
      // Mask islands inside openings are separate positive shapes.
      const islands = maskLayer.regions.flatMap((region) => region.holes.map((ring) => new THREE.Shape(ring.map(([x,y]) => new THREE.Vector2(x*MM,-y*MM)))));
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
    const nonViaHolePolys = boardHoles
      .filter((hole) => hole.kind !== 'via')
      .map((hole) => sampleHolePolygon(hole.cx, hole.cy, hole.width, hole.height, hole.rotZ, 20));
    for (const layer of mask) {
      const back = layer.side === 'back';
      addFlatClippedMesh(board, regionMaskGeometry(layer), nonViaHolePolys, back ? -BOARD_THICKNESS - MASK_Z : MASK_Z, colors ? new THREE.MeshStandardMaterial({color: colors[layer.side].base,side: THREE.DoubleSide}) : maskMat);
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
    const inks = new Map<string,THREE.MeshBasicMaterial>();
    const material = (side:'front'|'back', id:string) => {
      if(!colors) return silkMat;
      const hex=inkColor(colors, side,id);
      if(!inks.has(hex)) inks.set(hex,new THREE.MeshBasicMaterial({color:hex,side:THREE.DoubleSide}));
      return inks.get(hex)!;
    };
    for (const art of artworks ?? []) {
      const points = (ring: [number,number][]) => ring.map(([x,y]) => new THREE.Vector2(x*MM,-y*MM));
      const shapes = art.regions.map(([outline,...holes]) => {
        const shape = new THREE.Shape(points(outline));
        shape.holes = holes.map(hole => new THREE.Path(points(hole)));
        return shape;
      });
      const geometry=new THREE.ShapeGeometry(shapes);
      let paint=material(art.side,art.id);
      if(colors && art.original_color && /^data:image\/(svg\+xml|png|jpeg|webp);base64,/.test(art.source)){
        // SVGs with only a viewBox have no fixed WebGL upload dimensions.
        const canvas = document.createElement('canvas');
        const scale = Math.min(4, 2048 / Math.max(art.width, art.height));
        canvas.width = Math.max(1, Math.ceil(art.width * scale));
        canvas.height = Math.max(1, Math.ceil(art.height * scale));
        const map = new THREE.CanvasTexture(canvas);
        const image = new Image();
        image.onload = () => {
          canvas.getContext('2d')?.drawImage(image, 0, 0, canvas.width, canvas.height);
          map.needsUpdate = true;
          drawRef.current();
        };
        map.addEventListener('dispose', () => { image.onload = null; });
        image.src = art.source;
        map.colorSpace=THREE.SRGBColorSpace;
        paint=new THREE.MeshBasicMaterial({map,transparent:true,side:THREE.DoubleSide});
        const {position,uv}=geometry.attributes;
        const theta=art.rotation*Math.PI/180, cs=Math.cos(theta),sn=Math.sin(theta);
        for(let i=0;i<position.count;i++){
          const dx=position.getX(i)/MM-art.x,dy=-position.getY(i)/MM-art.y;
          uv.setXY(i,.5+(cs*dx+sn*dy)*(art.side==='back'?-1:1)/art.width,.5-(-sn*dx+cs*dy)/art.height);
        }
      }
      const ink = new THREE.Mesh(geometry, paint);
      ink.position.z = art.side === 'back' ? -BOARD_THICKNESS - SILK_Z : SILK_Z;
      board.add(ink);
    }
    for (const stroke of silkStrokes) {
      const z = stroke.side === 'back' ? -BOARD_THICKNESS - SILK_Z : SILK_Z;
      for (const pair of stroke.points.slice(0, -1).map((p, i) => [p, stroke.points[i + 1]])) {
        const seg = { x1: pair[0][0], y1: pair[0][1], x2: pair[1][0], y2: pair[1][1], width: stroke.width } as PcbSegment;
        board.add(copperSegment(seg, z, material(stroke.side,stroke.partId)));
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
        // the side its part sits on (accounting for oppositeSide); a non-plated hole on neither.
        const npth = isNonPlatedHole(pad);
        const holeDim = padHoleDimensionsMm(pad, MM);
        const padBack = back !== Boolean(pad.oppositeSide);
        const padShape = npth ? null : createPadShape(pad, MM, pad.platedThrough ? holeDim : null);
        const faces = npth ? [] : pad.platedThrough ? [PAD_Z, -BOARD_THICKNESS - PAD_Z] : [padBack ? -BOARD_THICKNESS - PAD_Z : PAD_Z];
        if (padShape) {
          for (const z of faces) {
            const mesh = new THREE.Mesh(new THREE.ShapeGeometry(padShape), padMat);
            mesh.position.set(cx, cy, z);
            mesh.rotation.z = -rot;
            board.add(mesh);
          }
        }
        if (pad.platedThrough && holeDim) {
          const barrelRing = sampleHolePolygon(cx, cy, holeDim.width, holeDim.height, -rot, 20);
          board.add(new THREE.Mesh(createHoleBarrelGeometry(barrelRing, -BOARD_THICKNESS - PAD_Z, PAD_Z), padMat));
        }
      }
    }

    // Blind openings stop at the surface in this exterior preview.
    const viaMat = new THREE.MeshStandardMaterial({ color: COLOR.via, roughness: 0.4, metalness: 0.9, side: THREE.DoubleSide });
    for (const via of holes) {
      const d = (via.drill ?? 3) * MM;
      const ring = sampleHolePolygon(via.x * MM, -via.y * MM, d, d, 0, 20);
      board.add(new THREE.Mesh(createHoleBarrelGeometry(ring, -BOARD_THICKNESS - COPPER_Z, COPPER_Z), viaMat));
    }
    for (const { via, face, diameter, drill } of lands) {
      const geometry = drill ? new THREE.RingGeometry(drill * MM / 2, diameter * MM / 2, 16)
        : new THREE.CircleGeometry(diameter * MM / 2, 16);
      const land = new THREE.Mesh(geometry, viaMat);
      land.position.set(via.x * MM, -via.y * MM, face === 'front_copper' ? COPPER_Z : -BOARD_THICKNESS - COPPER_Z);
      board.add(land);
    }

    mergeBoardMeshes(board);
    scene.add(board);
    drawRef.current();

    // Frame the camera on the board the first time it is built.
    const box = new THREE.Box3().setFromObject(board);
    const center = box.getCenter(new THREE.Vector3());
    const extent = box.getSize(new THREE.Vector3());
    const size = Math.max(extent.y, extent.x / Math.max(cameraRef.current?.aspect ?? 1, 0.1));
    if (!framedRef.current && (parts.length || traces.length || profilePolygon?.length)) {
      (host as unknown as { __frameBoard?: (c: THREE.Vector3, s: number) => void }).__frameBoard?.(center, size);
      framedRef.current = true;
    }
    return () => { scene.remove(board); disposeBoard(board); };
  }, [colors, artworks, parts, traces, drawings, profilePolygon, vias, pours, silk, mask, visibleLayers, getPartFootprintGeometry]);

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
    const fallback = packagePreview(parts.length);
    group.add(fallback.mesh);
    const prepared: Array<{ part: PcbPart; geometry: FootprintGeometry; holder: THREE.Group; index: number }> = [];
    parts.forEach((part, index) => {
      const geometry = getPartFootprintGeometry(part.footprint);
      if (!geometry) return;
      const origin = transformFootprintPoint(geometry, part, geometry.originX ?? geometry.width / 2, geometry.originY ?? geometry.height / 2);
      const holder = new THREE.Group();
      holder.position.set((part.x + origin.x) * MM, -(part.y + origin.y) * MM, part.flipped ? -BOARD_THICKNESS : 0);
      holder.rotation.z = -(part.rotation ?? 0) * Math.PI / 180;
      if (part.flipped) holder.scale.set(-1, 1, -1);
      holder.updateMatrixWorld(true);
      fallback.add(index, packageBlocks(geometry, part.footprint, part.refdes), holder.matrixWorld);
      prepared.push({ part, geometry, holder, index });
    });
    drawRef.current();
    let withModel = 0, completed = 0, next = 0;
    // Avoid painting the entire board for each cached component.
    let repaint = 0;
    const scheduleRepaint = () => {
      if (!repaint) repaint = window.setTimeout(() => {
        repaint = 0;
        if (!cancelled) drawRef.current();
      }, 100);
    };
    const report = () => setStatus(completed < prepared.length
      ? uiText('ui.loading_3d_models_0_1_showing_component', completed, prepared.length)
      : withModel < prepared.length
        ? uiText('ui.0_3d_models_1_previews_2_parts', withModel, prepared.length - withModel, parts.length)
        : uiText('ui.showing_0_1_3d_models', withModel, parts.length));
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
        if (meta?.geometry === 'none' || (!meta?.model_id && isNonPopulatedFootprint(part.footprint))) {
          fallback.hide(index);
          withModel++;
          completed++; report();
          scheduleRepaint();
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
          } else if (!cancelled) setModelError(uiText('ui.invalid_official_3d_model_reference'));
        } else {
          loaded = await loadFootprintModel(part.footprint, geometry.model3d);
        }
        // Layer 1b: redistributable AIR-eda 3D models registry (cached on demand).
        if (!loaded && meta?.registry_3d) {
          loaded = await loadRegistryModel(meta.registry_3d);
          if (loaded) {
            sourceRotation = 0;
            sourceBack = false;
          }
        }
        // Layer 2: pure-Rust parametric 3D fallback (matches export_board_3d)
        // whenever no external STEP is locally available yet.
        // A shared R/C land pattern can be classified as a resistor even
        // for capacitors. Prefer the reference-specific preview in that case.
        const wrongPassive = meta?.parametric_family === 'smd_resistor' && /^C\d/i.test(part.refdes);
        if (!loaded && projectId && meta?.parametric_available && !wrongPassive) {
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
          fallback.hide(index);
          withModel++;
          scheduleRepaint();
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
      clearTimeout(repaint);
      scene.remove(group);
      fallback.dispose();
      // Real models share the cache's GPU buffers and materials; do not dispose them.
    };
  }, [parts, getPartFootprintGeometry, projectId, automatic, approved, uiText]);

  return (
    <div className="pcb-3d-host" ref={hostRef}>
      {status ? <div className="pcb-3d-status" role="status">{status}</div> : null}
      {(missing.length > 0 || automatic || modelError) && <div className="pcb-model-download">
        {dismissed ? <button onClick={() => setDismissed(false)}>{uiText('ui.3d_model_settings')}</button> : <>
          {missing.length > 0 && <><strong>{uiText('ui.official_3d_models_for_this_board')}</strong>
            <span>{uiText('ui.0_models', missing.length)} · {(missing.reduce((n, m) => n + m.size, 0) / (1024 * 1024)).toFixed(2)} MiB</span>
            <button onClick={() => setApproved(new Set(missing.map(m => m.sha256)))}>{uiText('ui.download_models_for_this_board')}</button></>}
          <label><input type="checkbox" checked={automatic} onChange={e => {
            setAutomatic(e.target.checked);
            localStorage.setItem('air-eda-auto-official-step', e.target.checked ? 'yes' : 'no');
          }}/> {uiText('ui.automatically_fetch_required_models_from_now_on')}</label>
          {modelError && <span role="alert">{describeError(modelError)}</span>}
          <small><a href={repository} target="_blank" rel="noreferrer">KiCad Library team and contributors</a> · <a href="https://www.kicad.org/libraries/license/" target="_blank" rel="noreferrer">CC BY-SA 4.0</a></small>
          <button onClick={() => setDismissed(true)}>{missing.length ? uiText('ui.skip_for_now') : uiText('ui.close')}</button>
        </>}
      </div>}
    </div>
  );
}
