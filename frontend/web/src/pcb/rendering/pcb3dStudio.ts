import * as THREE from 'three';
import { EffectComposer } from 'three/examples/jsm/postprocessing/EffectComposer.js';
import { RenderPass } from 'three/examples/jsm/postprocessing/RenderPass.js';
import { GTAOPass } from 'three/examples/jsm/postprocessing/GTAOPass.js';
import { UnrealBloomPass } from 'three/examples/jsm/postprocessing/UnrealBloomPass.js';
import { BokehPass } from 'three/examples/jsm/postprocessing/BokehPass.js';
import { OutputPass } from 'three/examples/jsm/postprocessing/OutputPass.js';

export type RenderMode = 'studio' | 'standard';

export function isSoftwareWebGL(renderer: THREE.WebGLRenderer): boolean {
  try {
    const gl = renderer.getContext();
    const dbg = gl.getExtension('WEBGL_debug_renderer_info');
    if (!dbg) return false;
    const unmasked = String(gl.getParameter(dbg.UNMASKED_RENDERER_WEBGL) ?? '');
    return /swiftshader|llvmpipe|software|mesa offscreen/i.test(unmasked);
  } catch {
    return false;
  }
}

function addLightCard(
  scene: THREE.Scene,
  width: number,
  height: number,
  color: THREE.Color,
  position: [number, number, number],
  lookAt: [number, number, number],
) {
  const geo = new THREE.PlaneGeometry(width, height);
  const mat = new THREE.MeshBasicMaterial({ color, side: THREE.DoubleSide });
  const mesh = new THREE.Mesh(geo, mat);
  mesh.position.set(...position);
  mesh.lookAt(...lookAt);
  scene.add(mesh);
}

/** Generate a dark studio softbox IBL for realistic ENIG gold, metal leads, and glossy solder mask. */
export function createStudioEnvironment(
  renderer: THREE.WebGLRenderer,
  software = isSoftwareWebGL(renderer),
): THREE.WebGLRenderTarget {
  const envScene = new THREE.Scene();
  envScene.background = new THREE.Color(0x050608);

  // Dark matte room shell so reflections stay high-contrast like a product photo.
  const shellGeo = new THREE.BoxGeometry(30, 30, 30);
  const shellMat = new THREE.MeshBasicMaterial({ color: 0x050608, side: THREE.BackSide });
  envScene.add(new THREE.Mesh(shellGeo, shellMat));

  // Warm-white overhead softbox (main broad reflection across solder mask and metal cans).
  addLightCard(envScene, 13, 9, new THREE.Color(1.75, 1.72, 1.66), [2.5, -3.5, 11.5], [0, 0, 0]);
  // Cool back-left rim panel (separates dark epoxy packages and catches IC pins).
  addLightCard(envScene, 12, 6, new THREE.Color(1.35, 1.48, 1.68), [-9, 8.5, 6.5], [0, 0, 0]);
  // Warm right-side highlight strip (grazing glint on beveled edges and copper ridges).
  addLightCard(envScene, 4.5, 10, new THREE.Color(1.35, 1.25, 1.12), [11, 2, 5.5], [0, 0, 0]);
  // Subtle front grazing fill (lifts dark connectors and front-facing silk).
  addLightCard(envScene, 11, 4.5, new THREE.Color(0.75, 0.78, 0.84), [0, -10.5, 3.8], [0, 0, 0]);
  // Subtle underside bounce so bottom-side views still have gentle metallic contrast.
  addLightCard(envScene, 14, 14, new THREE.Color(0.35, 0.38, 0.42), [0, 0, -11], [0, 0, 0]);
  // Narrow overhead specular strip for crisp controlled glints on gold pads and metal cans.
  addLightCard(envScene, 7, 1.1, new THREE.Color(2.2, 2.15, 2.05), [-1.5, 3.0, 12], [0, 0, 0]);

  const pmrem = new THREE.PMREMGenerator(renderer);
  const envTarget = pmrem.fromScene(envScene, 0.035, 0.1, 100, { size: software ? 64 : 128 });
  envScene.traverse((obj) => {
    if (obj instanceof THREE.Mesh) {
      obj.geometry.dispose();
      const mats = Array.isArray(obj.material) ? obj.material : [obj.material];
      for (const m of mats) m.dispose();
    }
  });
  pmrem.dispose();
  return envTarget;
}

export type StudioLights = {
  hemi: THREE.HemisphereLight;
  key: THREE.DirectionalLight;
  fill: THREE.DirectionalLight;
  rim: THREE.DirectionalLight;
  under: THREE.DirectionalLight;
  fitBoard: (box: THREE.Box3) => void;
  updateForCamera: (cameraZ: number, boardMidZ: number, mode: RenderMode) => void;
};

export function createStudioLights(scene: THREE.Scene, software = false): StudioLights {
  const hemi = new THREE.HemisphereLight(0xdce8ff, 0x161a20, 0.22);
  scene.add(hemi);

  const key = new THREE.DirectionalLight(0xfff6e9, 1.55);
  key.position.set(55, -75, 125);
  key.castShadow = true;
  const shadowSize = software ? 1024 : 2048;
  key.shadow.mapSize.set(shadowSize, shadowSize);
  key.shadow.bias = -0.0004;
  key.shadow.normalBias = 0.035;
  key.shadow.radius = 2.5;
  scene.add(key);
  scene.add(key.target);

  const fill = new THREE.DirectionalLight(0xcbe0ff, 0.42);
  fill.position.set(-80, 55, 60);
  scene.add(fill);

  const rim = new THREE.DirectionalLight(0xeef5ff, 0.58);
  rim.position.set(-25, 90, 45);
  scene.add(rim);

  const under = new THREE.DirectionalLight(0xffffff, 0.08);
  under.position.set(-35, 55, -120);
  scene.add(under);

  const center = new THREE.Vector3();
  const size = new THREE.Vector3();

  const fitBoard = (box: THREE.Box3) => {
    if (box.isEmpty()) return;
    box.getCenter(center);
    box.getSize(size);
    const span = Math.max(size.x, size.y, size.z * 2, 20);
    const half = span * 0.72;

    key.target.position.copy(center);
    key.position.set(center.x + span * 0.55, center.y - span * 0.75, center.z + span * 1.25);
    key.shadow.camera.left = -half;
    key.shadow.camera.right = half;
    key.shadow.camera.top = half;
    key.shadow.camera.bottom = -half;
    key.shadow.camera.near = Math.max(1, span * 0.15);
    key.shadow.camera.far = span * 3.8;
    key.shadow.camera.updateProjectionMatrix();
    key.shadow.needsUpdate = true;

    fill.position.set(center.x - span * 0.8, center.y + span * 0.55, center.z + span * 0.6);
    rim.position.set(center.x - span * 0.25, center.y + span * 0.9, center.z + span * 0.45);
    under.position.set(center.x - span * 0.35, center.y + span * 0.55, center.z - span * 1.2);
  };

  const updateForCamera = (cameraZ: number, boardMidZ: number, mode: RenderMode) => {
    if (mode === 'standard') {
      hemi.intensity = 0.65;
      key.intensity = 1.6;
      key.castShadow = false;
      fill.intensity = 0.65;
      rim.intensity = 0.35;
      under.intensity = 1.05;
      return;
    }
    const viewingBack = cameraZ < boardMidZ;
    hemi.intensity = 0.22;
    key.intensity = viewingBack ? 0.35 : 1.55;
    key.castShadow = !viewingBack;
    fill.intensity = 0.42;
    rim.intensity = 0.58;
    under.intensity = viewingBack ? 1.35 : 0.08;
  };

  return { hemi, key, fill, rim, under, fitBoard, updateForCamera };
}

export type StudioComposer = {
  setSize: (width: number, height: number, pixelRatio: number, aspect: number) => void;
  updateSceneBounds: (box: THREE.Box3, boardSize: number) => void;
  configureFrame: (params: {
    dofEnabled: boolean;
    focusDistance: number;
    boardSize: number;
    phi: number;
  }) => void;
  render: () => void;
  dispose: () => void;
};

export function createStudioComposer(
  renderer: THREE.WebGLRenderer,
  scene: THREE.Scene,
  camera: THREE.PerspectiveCamera,
  width: number,
  height: number,
  software = isSoftwareWebGL(renderer),
): StudioComposer | null {
  if (software) return null;

  let renderTarget: THREE.WebGLRenderTarget | null = null;
  let composer: EffectComposer | null = null;
  let gtaoPass: GTAOPass | null = null;
  let bloomPass: UnrealBloomPass | null = null;
  let bokehPass: BokehPass | null = null;

  try {
    const safeW = Math.max(1, Math.floor(width));
    const safeH = Math.max(1, Math.floor(height));
    renderTarget = new THREE.WebGLRenderTarget(safeW, safeH, {
      type: THREE.HalfFloatType,
      samples: renderer.capabilities.isWebGL2 ? 4 : 0,
    });
    composer = new EffectComposer(renderer, renderTarget);
    composer.setPixelRatio(renderer.getPixelRatio());
    composer.setSize(safeW, safeH);

    const renderPass = new RenderPass(scene, camera);
    composer.addPass(renderPass);

    gtaoPass = new GTAOPass(scene, camera, safeW, safeH);
    gtaoPass.output = GTAOPass.OUTPUT.Default;
    gtaoPass.blendIntensity = 0.7;
    gtaoPass.updateGtaoMaterial({
      radius: 2.2,
      distanceExponent: 1.5,
      thickness: 1.6,
      scale: 1.15,
      samples: 16,
    });
    gtaoPass.updatePdMaterial({
      lumaPhi: 10,
      depthPhi: 2,
      normalPhi: 3,
      radius: 4,
      radiusExponent: 2,
      rings: 2,
      samples: 16,
    });
    composer.addPass(gtaoPass);

    bloomPass = new UnrealBloomPass(new THREE.Vector2(safeW, safeH), 0.035, 0.25, 1.9);
    composer.addPass(bloomPass);

    bokehPass = new BokehPass(scene, camera, {
      focus: 120,
      aperture: 0.0002,
      maxblur: 0.01,
    });
    composer.addPass(bokehPass);

    const outputPass = new OutputPass();
    composer.addPass(outputPass);

    const bokehUniforms = bokehPass.uniforms as Record<string, { value: number }>;

    return {
      setSize(w, h, pixelRatio, aspect) {
        const sw = Math.max(1, Math.floor(w));
        const sh = Math.max(1, Math.floor(h));
        composer?.setPixelRatio(pixelRatio);
        composer?.setSize(sw, sh);
        gtaoPass?.setSize(sw, sh);
        bloomPass?.resolution.set(sw, sh);
        if (bokehUniforms['aspect']) bokehUniforms['aspect'].value = aspect;
      },
      updateSceneBounds(box, boardSize) {
        if (!gtaoPass || box.isEmpty()) return;
        const expanded = box.clone().expandByScalar(Math.max(1.0, boardSize * 0.08));
        gtaoPass.setSceneClipBox(expanded);
        gtaoPass.updateGtaoMaterial({
          radius: Math.max(1.0, Math.min(4.0, boardSize * 0.032)),
        });
      },
      configureFrame({ dofEnabled, focusDistance, boardSize, phi }) {
        if (!bokehPass) return;
        bokehPass.enabled = dofEnabled;
        if (bokehUniforms['focus']) bokehUniforms['focus'].value = focusDistance;
        const tiltFactor = Math.min(1.0, Math.max(0.2, Math.sin(phi) / 0.65));
        const aperture = (0.0085 / Math.max(boardSize * 0.48, 8)) * tiltFactor;
        if (bokehUniforms['aperture']) bokehUniforms['aperture'].value = aperture;
        if (bokehUniforms['maxblur']) bokehUniforms['maxblur'].value = 0.01;
      },
      render() {
        composer?.render();
      },
      dispose() {
        gtaoPass?.dispose();
        bloomPass?.dispose();
        bokehPass?.dispose();
        composer?.dispose();
        renderTarget?.dispose();
      },
    };
  } catch {
    gtaoPass?.dispose();
    bloomPass?.dispose();
    bokehPass?.dispose();
    composer?.dispose();
    renderTarget?.dispose();
    return null;
  }
}
