import { packageBlocks, packagePreview } from './packagePreview';
import { surfaceVias } from './surfaceVias';
import { repository, validStep, type OfficialStep } from './officialStep';
import { useEffect, useRef, useState } from 'react';
import * as THREE from 'three';
import { useErrorText, useText } from '../../common/language';
import type { FootprintGeometry } from '../footprints';
import { transformFootprintPoint } from '../footprints';
import type { PcbLayerId, PcbPart, PcbSegment, PcbVia, RenderMask, RenderPour, RenderSilk } from '../types';
import { fetchBoardModels, loadBoardModel, loadFootprintModel, loadOfficialModel, loadParametricModel, loadRegistryModel, type LoadedModel } from './stepModels';
import { mergeBoardMeshes, disposeBoard } from './mergeBoardMeshes';
import {
  createHoleBarrelGeometry,
  isNonPopulatedFootprint,
  padHoleDimensionsMm,
  sampleHolePolygon,
  selectSafePolygonHoles,
  type BoardDrillHole,
} from './pcb3dGeometry';
import {
  createStudioComposer,
  createStudioEnvironment,
  createStudioLights,
  isSoftwareWebGL,
  type RenderMode,
  type StudioComposer,
  type StudioLights,
} from './pcb3dStudio';
import {
  applySurfaceFaceUvs,
  bakeBoardFaceMaps,
  computeSurfaceBounds,
  createBoardBevelGeometry,
  createFr4EdgeMaterial,
} from './pcb3dSurfaceMaps';
import { createPartTopMarking, createSolderFilletsGroup } from './pcb3dDetails';

type Props = {
  onFirstFrame: (ready: true) => void;
  parts: PcbPart[];
  partValues?: Record<string, string>;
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
const SURFACE_Z = 0.008;
const ARTWORK_Z = 0.022;
const BARREL_Z = 0.024;

const COLOR = {
  bevel: 0x72562d,
  enig: 0xc9a24c,
  via: 0xb89347,
};

function loadInitialRenderMode(): RenderMode {
  try {
    return localStorage.getItem('air-eda-3d-render-mode') === 'standard' ? 'standard' : 'studio';
  } catch {
    return 'studio';
  }
}

function loadInitialDofEnabled(): boolean {
  try {
    return localStorage.getItem('air-eda-3d-dof') !== 'no';
  } catch {
    return true;
  }
}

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

export function Pcb3dView({ colors, artworks, onFirstFrame, parts, partValues, traces, drawings, profilePolygon, vias, pours, silk, mask, visibleLayers, getPartFootprintGeometry, projectId }: Props) {
  const uiText = useText();
  const describeError = useErrorText();
  const hostRef = useRef<HTMLDivElement | null>(null);
  const sceneRef = useRef<THREE.Scene | null>(null);
  const rendererRef = useRef<THREE.WebGLRenderer | null>(null);
  const lightsRef = useRef<StudioLights | null>(null);
  const composerRef = useRef<StudioComposer | null>(null);
  const partsGroupRef = useRef<THREE.Group | null>(null);
  const cameraRef = useRef<THREE.PerspectiveCamera | null>(null);
  const targetRef = useRef(new THREE.Vector3());
  const boardSizeRef = useRef(80);
  const boardBoxRef = useRef(new THREE.Box3());
  const drawRef = useRef<() => void>(() => {});
  const framedRef = useRef(false);
  const gpuCapsRef = useRef<{ maxTextureSize: number; maxAnisotropy: number }>({ maxTextureSize: 2048, maxAnisotropy: 4 });
  const [status, setStatus] = useState<string>('');

  const [renderMode, setRenderMode] = useState<RenderMode>(loadInitialRenderMode);
  const [dofEnabled, setDofEnabled] = useState<boolean>(loadInitialDofEnabled);
  const renderModeRef = useRef<RenderMode>(renderMode);
  const dofEnabledRef = useRef<boolean>(dofEnabled);
  renderModeRef.current = renderMode;
  dofEnabledRef.current = dofEnabled;

  const [missing, setMissing] = useState<OfficialStep[]>([]);
  const [approved, setApproved] = useState<Set<string>>(() => new Set());
  const [automatic, setAutomatic] = useState(() => localStorage.getItem('air-eda-auto-official-step') === 'yes');
  const [dismissed, setDismissed] = useState(false);
  const [modelError, setModelError] = useState('');

  const selectRenderMode = (next: RenderMode) => {
    setRenderMode(next);
    try { localStorage.setItem('air-eda-3d-render-mode', next); } catch {}
  };

  const toggleDof = () => {
    setDofEnabled((prev) => {
      const next = !prev;
      try { localStorage.setItem('air-eda-3d-dof', next ? 'yes' : 'no'); } catch {}
      return next;
    });
  };

  // One-time renderer / scene / camera setup with orbit + zoom controls.
  useEffect(() => {
    const host = hostRef.current;
    if (!host) {
      return;
    }
    const scene = new THREE.Scene();
    scene.background = new THREE.Color(renderModeRef.current === 'studio' ? 0x000000 : 0x0b0f14);
    sceneRef.current = scene;

    const camera = new THREE.PerspectiveCamera(38, 1, 0.5, 5000);
    cameraRef.current = camera;

    const renderer = new THREE.WebGLRenderer({ antialias: true });
    rendererRef.current = renderer;
    const software = isSoftwareWebGL(renderer);
    const restingPixelRatio = Math.min(window.devicePixelRatio, 1.5);
    renderer.setPixelRatio(restingPixelRatio);
    renderer.toneMapping = THREE.ACESFilmicToneMapping;
    renderer.toneMappingExposure = renderModeRef.current === 'studio' ? 0.92 : 1.0;
    renderer.shadowMap.enabled = true;
    renderer.shadowMap.type = THREE.PCFSoftShadowMap;
    gpuCapsRef.current = {
      maxTextureSize: renderer.capabilities.maxTextureSize || 2048,
      maxAnisotropy: Math.min(8, renderer.capabilities.getMaxAnisotropy() || 1),
    };
    host.appendChild(renderer.domElement);

    const envTarget = createStudioEnvironment(renderer, software);
    scene.environment = envTarget.texture;
    scene.environmentIntensity = renderModeRef.current === 'studio' ? 0.65 : 0.55;

    const lights = createStudioLights(scene, software);
    lightsRef.current = lights;

    const initW = host.clientWidth || 800;
    const initH = host.clientHeight || 600;
    const composer = createStudioComposer(renderer, scene, camera, initW, initH, software);
    composerRef.current = composer;

    // Spherical orbit around the board centre — tilted hero angle matching macro studio shots.
    const orbit = { radius: 120, theta: -Math.PI / 2, phi: 0.72 };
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
    let wheelActive = false;
    let lastX = 0;
    let lastY = 0;
    let wheelTimer: ReturnType<typeof setTimeout> | undefined;
    const restoreQuality = () => {
      wheelActive = false;
      renderer.setPixelRatio(restingPixelRatio);
      drawRef.current();
    };
    const onDown = (e: PointerEvent) => {
      dragging = true;
      clearTimeout(wheelTimer);
      wheelActive = false;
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
      wheelActive = true;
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

    const renderFrame = (forceFullQuality = false) => {
      const mode = renderModeRef.current;
      const interacting = !forceFullQuality && (dragging || wheelActive);
      const boardMidZ = -BOARD_THICKNESS / 2;
      lights.updateForCamera(camera.position.z, boardMidZ, mode);
      if (mode === 'studio' && !interacting && composer) {
        const focusDistance = camera.position.distanceTo(targetRef.current);
        composer.configureFrame({
          dofEnabled: dofEnabledRef.current,
          focusDistance,
          boardSize: boardSizeRef.current,
          phi: orbit.phi,
        });
        composer.render();
      } else {
        renderer.render(scene, camera);
      }
    };

    const resize = () => {
      const w = host.clientWidth || 800;
      const h = host.clientHeight || 600;
      renderer.setSize(w, h, false);
      camera.aspect = w / h;
      camera.updateProjectionMatrix();
      composer?.setSize(w, h, renderer.getPixelRatio(), camera.aspect);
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
          renderFrame(false);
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
      orbit.radius = Math.max(20, size * 2.05);
      applyCamera();
    };
    (host as unknown as { __frameBoard?: typeof frameBoard }).__frameBoard = frameBoard;

    renderer.domElement.dataset.pcbThumbnail='true';
    const captureThumbnail=(event:Event)=>{
      renderFrame(true);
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
      composer?.dispose();
      composerRef.current = null;
      lightsRef.current = null;
      rendererRef.current = null;
      scene.environment = null;
      envTarget.dispose();
      renderer.dispose();
      host.removeChild(renderer.domElement);
      sceneRef.current = null;
    };
  }, [onFirstFrame]);

  // Apply render-mode and DoF changes immediately without recreating the WebGL context.
  useEffect(() => {
    const scene = sceneRef.current;
    const renderer = rendererRef.current;
    if (!scene || !renderer) return;
    scene.background = new THREE.Color(renderMode === 'studio' ? 0x000000 : 0x0b0f14);
    scene.environmentIntensity = renderMode === 'studio' ? 0.65 : 0.55;
    renderer.toneMappingExposure = renderMode === 'studio' ? 0.92 : 1.0;
    drawRef.current();
  }, [renderMode, dofEnabled]);

  // Rebuild the board (FR4 substrate, beveled rim, baked PBR surfaces, barrels, solder fillets).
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
    const { holes } = surfaceVias(vias);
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

    const outline = profilePolygon && profilePolygon.length >= 3
      ? profilePolygon.map(([x, y]) => new THREE.Vector2(x * MM, -y * MM))
      : boardOutline(drawings, parts);
    const shape = new THREE.Shape(outline);
    const substrateHoleCandidates = boardHoles.map((hole) => {
      const padMargin = hole.plated ? 0.016 : 0;
      return sampleHolePolygon(hole.cx, hole.cy, hole.width + padMargin, hole.height + padMargin, hole.rotZ, 20);
    });
    const safeSubstrateHoles = selectSafePolygonHoles(outline, [], substrateHoleCandidates);
    for (const ring of safeSubstrateHoles) {
      shape.holes.push(new THREE.Path(ring));
    }
    const substrate = new THREE.Mesh(
      new THREE.ExtrudeGeometry(shape, { depth: BOARD_THICKNESS, bevelEnabled: false }),
      createFr4EdgeMaterial(),
    );
    substrate.position.z = -BOARD_THICKNESS;
    substrate.castShadow = true;
    substrate.receiveShadow = true;
    board.add(substrate);

    // Subtle chamfered outer perimeter bevel catches warm studio rim light.
    const bevelGeo = createBoardBevelGeometry(outline, BOARD_THICKNESS, 0.09, 0.09);
    if (bevelGeo) {
      const bevelMesh = new THREE.Mesh(
        bevelGeo,
        new THREE.MeshStandardMaterial({ color: COLOR.bevel, roughness: 0.65, metalness: 0.06 }),
      );
      bevelMesh.castShadow = false;
      bevelMesh.receiveShadow = true;
      board.add(bevelMesh);
    }

    // Both faces carry their printed silk regardless of the 2D layer toggles.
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

    const bounds = computeSurfaceBounds(outline, gpuCapsRef.current.maxTextureSize);
    const frontMaskLayer = mask.find((m) => m.side === 'front');
    const backMaskLayer = mask.find((m) => m.side === 'back');

    const frontFace = bakeBoardFaceMaps({
      side: 'front',
      bounds,
      outline,
      parts,
      traces,
      vias,
      pours,
      mask: frontMaskLayer,
      silkStrokes,
      artworks,
      boardHoles,
      visibleLayers,
      getPartFootprintGeometry,
      colors,
      mm: MM,
      maxAnisotropy: gpuCapsRef.current.maxAnisotropy,
    });
    const backFace = bakeBoardFaceMaps({
      side: 'back',
      bounds,
      outline,
      parts,
      traces,
      vias,
      pours,
      mask: backMaskLayer,
      silkStrokes,
      artworks,
      boardHoles,
      visibleLayers,
      getPartFootprintGeometry,
      colors,
      mm: MM,
      maxAnisotropy: gpuCapsRef.current.maxAnisotropy,
    });

    // Front face (+Z normal)
    const frontShape = new THREE.Shape(outline);
    const rawHolePolys = boardHoles.map((hole) => sampleHolePolygon(hole.cx, hole.cy, hole.width, hole.height, hole.rotZ, 20));
    const safeFaceHoles = selectSafePolygonHoles(outline, [], rawHolePolys);
    for (const ring of safeFaceHoles) {
      frontShape.holes.push(new THREE.Path(ring));
    }
    const frontGeo = new THREE.ShapeGeometry(frontShape);
    applySurfaceFaceUvs(frontGeo, bounds, 'front');
    const frontMesh = new THREE.Mesh(frontGeo, frontFace.material);
    frontMesh.position.z = SURFACE_Z;
    frontMesh.receiveShadow = true;
    frontMesh.castShadow = false;
    board.add(frontMesh);

    // Back face built mirrored around Y with rotation.y = PI so outward normal is -Z with right-handed tangent space.
    const backOutline = [...outline].reverse().map((p) => new THREE.Vector2(-p.x, p.y));
    const backShape = new THREE.Shape(backOutline);
    const backHoleCandidates = boardHoles.map((hole) =>
      sampleHolePolygon(-hole.cx, hole.cy, hole.width, hole.height, -hole.rotZ, 20).reverse(),
    );
    const safeBackHoles = selectSafePolygonHoles(backOutline, [], backHoleCandidates);
    for (const ring of safeBackHoles) {
      backShape.holes.push(new THREE.Path(ring));
    }
    const backGeo = new THREE.ShapeGeometry(backShape);
    applySurfaceFaceUvs(backGeo, bounds, 'back');
    const backMesh = new THREE.Mesh(backGeo, backFace.material);
    backMesh.rotation.y = Math.PI;
    backMesh.position.z = -BOARD_THICKNESS - SURFACE_Z;
    backMesh.receiveShadow = true;
    backMesh.castShadow = false;
    board.add(backMesh);

    // Full-color image artworks remain crisp, lit decals above the baked surface.
    for (const art of artworks ?? []) {
      if (!(colors && art.original_color && /^data:image\/(svg\+xml|png|jpeg|webp);base64,/.test(art.source))) {
        continue;
      }
      const points = (ring: [number, number][]) => ring.map(([x, y]) => new THREE.Vector2(x * MM, -y * MM));
      const shapes = art.regions.map(([artOutline, ...artHoles]) => {
        const s = new THREE.Shape(points(artOutline));
        s.holes = artHoles.map((hole) => new THREE.Path(points(hole)));
        return s;
      });
      const geometry = new THREE.ShapeGeometry(shapes);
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
      map.colorSpace = THREE.SRGBColorSpace;
      const paint = new THREE.MeshStandardMaterial({
        map,
        transparent: true,
        roughness: 0.72,
        metalness: 0.0,
        side: THREE.DoubleSide,
      });
      const { position, uv } = geometry.attributes;
      const theta = (art.rotation * Math.PI) / 180;
      const cs = Math.cos(theta);
      const sn = Math.sin(theta);
      for (let i = 0; i < position.count; i++) {
        const dx = position.getX(i) / MM - art.x;
        const dy = -position.getY(i) / MM - art.y;
        uv.setXY(i, 0.5 + (cs * dx + sn * dy) * (art.side === 'back' ? -1 : 1) / art.width, 0.5 - (-sn * dx + cs * dy) / art.height);
      }
      const inkMesh = new THREE.Mesh(geometry, paint);
      inkMesh.position.z = art.side === 'back' ? -BOARD_THICKNESS - ARTWORK_Z : ARTWORK_Z;
      inkMesh.receiveShadow = true;
      board.add(inkMesh);
    }

    // ENIG gold plated through-hole and via inner barrels.
    const enigBarrelMat = new THREE.MeshStandardMaterial({
      color: COLOR.enig,
      roughness: 0.24,
      metalness: 0.92,
      side: THREE.DoubleSide,
    });
    const viaBarrelMat = new THREE.MeshStandardMaterial({
      color: COLOR.via,
      roughness: 0.28,
      metalness: 0.92,
      side: THREE.DoubleSide,
    });
    for (const part of parts) {
      const geometry = getPartFootprintGeometry(part.footprint);
      if (!geometry) continue;
      for (const pad of geometry.pads) {
        if (!pad.platedThrough) continue;
        const holeDim = padHoleDimensionsMm(pad, MM);
        if (!holeDim) continue;
        const local = transformFootprintPoint(geometry, part, pad.x + pad.w / 2, pad.y + pad.h / 2);
        const cx = (part.x + local.x) * MM;
        const cy = -(part.y + local.y) * MM;
        const rot = (((part.rotation ?? 0) + (part.flipped ? -(pad.angle ?? 0) : (pad.angle ?? 0))) * Math.PI) / 180;
        const barrelRing = sampleHolePolygon(cx, cy, holeDim.width, holeDim.height, -rot, 20);
        const barrel = new THREE.Mesh(createHoleBarrelGeometry(barrelRing, -BOARD_THICKNESS - BARREL_Z, BARREL_Z), enigBarrelMat);
        barrel.receiveShadow = true;
        board.add(barrel);
      }
    }
    for (const via of holes) {
      const d = (via.drill ?? 3) * MM;
      const ring = sampleHolePolygon(via.x * MM, -via.y * MM, d, d, 0, 20);
      const barrel = new THREE.Mesh(createHoleBarrelGeometry(ring, -BOARD_THICKNESS - BARREL_Z, BARREL_Z), viaBarrelMat);
      barrel.receiveShadow = true;
      board.add(barrel);
    }

    // Procedural shiny tin-silver solder fillets on populated SMD pads.
    const filletsMesh = createSolderFilletsGroup(parts, getPartFootprintGeometry, MM, BOARD_THICKNESS);
    if (filletsMesh) board.add(filletsMesh);

    mergeBoardMeshes(board);
    scene.add(board);

    const box = new THREE.Box3().setFromObject(board);
    boardBoxRef.current.copy(box);
    const center = box.getCenter(new THREE.Vector3());
    const extent = box.getSize(new THREE.Vector3());
    const boardSpan = Math.max(extent.x, extent.y, 10);
    boardSizeRef.current = boardSpan;
    lightsRef.current?.fitBoard(box);
    composerRef.current?.updateSceneBounds(box, boardSpan);

    drawRef.current();

    // Frame the camera on the board the first time it is built.
    const size = Math.max(extent.y, extent.x / Math.max(cameraRef.current?.aspect ?? 1, 0.1));
    if (!framedRef.current && (parts.length || traces.length || profilePolygon?.length)) {
      (host as unknown as { __frameBoard?: (c: THREE.Vector3, s: number) => void }).__frameBoard?.(center, size);
      framedRef.current = true;
    }
    return () => {
      scene.remove(board);
      disposeBoard(board);
    };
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
    const markingDisposers: Array<() => void> = [];
    const markingTextureCache = new Map<string, THREE.CanvasTexture>();
    const combinedBox = boardBoxRef.current.clone();
    const attachTopMarking = (part: PcbPart, geometry: FootprintGeometry, holder: THREE.Group, localBox: THREE.Box3) => {
      const valueText =
        partValues?.[part.componentId] ??
        partValues?.[part.id] ??
        partValues?.[part.refdes] ??
        '';
      const marking = createPartTopMarking(part, geometry, localBox, valueText, MM, markingTextureCache);
      if (marking) {
        holder.add(marking.mesh);
        markingDisposers.push(marking.dispose);
      }
    };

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
          source.add(model);
          source.updateMatrixWorld(true);
          const localBox = new THREE.Box3().setFromObject(source);
          holder.add(source);
          attachTopMarking(part, geometry, holder, localBox);
          group.add(holder);
          const worldBox = new THREE.Box3().setFromObject(holder);
          if (!worldBox.isEmpty()) combinedBox.union(worldBox);
          fallback.hide(index);
          withModel++;
          scheduleRepaint();
        }
        completed++; report();
        if (completed % 12 === 0) await new Promise(resolve => setTimeout(resolve, 0));
      }
    };
    void Promise.all(Array.from({ length: Math.min(6, prepared.length) }, worker)).then(() => {
      if (cancelled) return;
      if (!combinedBox.isEmpty()) {
        composerRef.current?.updateSceneBounds(combinedBox, boardSizeRef.current);
      }
      setMissing([...needed.values()]);
    });
    return () => {
      cancelled = true;
      clearTimeout(repaint);
      for (const dispose of markingDisposers) dispose();
      for (const tex of markingTextureCache.values()) tex.dispose();
      markingTextureCache.clear();
      scene.remove(group);
      fallback.dispose();
      // Real models share the cache's GPU buffers and materials; do not dispose them.
    };
  }, [parts, partValues, getPartFootprintGeometry, projectId, automatic, approved, uiText]);

  return (
    <div className="pcb-3d-host" ref={hostRef}>
      {status ? <div className="pcb-3d-status" role="status">{status}</div> : null}
      <div className="pcb-3d-toolbar" onPointerDown={(e) => e.stopPropagation()}>
        <div className="pcb-3d-mode-group" role="group" aria-label={uiText('ui.3d_mode_studio')}>
          <button
            type="button"
            className={`pcb-3d-btn${renderMode === 'studio' ? ' active' : ''}`}
            aria-pressed={renderMode === 'studio'}
            onClick={() => selectRenderMode('studio')}
          >
            {uiText('ui.3d_mode_studio')}
          </button>
          <button
            type="button"
            className={`pcb-3d-btn${renderMode === 'standard' ? ' active' : ''}`}
            aria-pressed={renderMode === 'standard'}
            onClick={() => selectRenderMode('standard')}
          >
            {uiText('ui.3d_mode_standard')}
          </button>
        </div>
        {renderMode === 'studio' && (
          <button
            type="button"
            className={`pcb-3d-btn pcb-3d-dof-btn${dofEnabled ? ' active' : ''}`}
            aria-pressed={dofEnabled}
            onClick={toggleDof}
          >
            {uiText('ui.3d_dof')}
          </button>
        )}
      </div>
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
