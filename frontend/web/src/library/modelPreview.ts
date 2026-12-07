import * as THREE from 'three';
import { OrbitControls } from 'three/examples/jsm/controls/OrbitControls.js';
import { modelObject } from '../pcb/rendering/stepModels';
import { tessellateStep } from '../pcb/rendering/stepWorkerClient';

export async function drawStep(host: HTMLDivElement, bytes: ArrayBuffer, signal: AbortSignal) {
  const result = await tessellateStep(bytes);
  if (signal.aborted) return;
  if (!result.success || !result.meshes.length) throw new Error('STEPの形状を表示できません。');
  const renderer = new THREE.WebGLRenderer({ antialias: true, alpha: true });
  const object = modelObject(result);
  const sphere = new THREE.Box3().setFromObject(object).getBoundingSphere(new THREE.Sphere());
  const r = Math.max(sphere.radius, 0.01);
  object.position.sub(sphere.center);
  const scene = new THREE.Scene();
  scene.add(object, new THREE.HemisphereLight(0xffffff, 0xb2bcb6, 2.7));
  const light = new THREE.DirectionalLight(0xffffff, 2.5);
  light.position.set(3, 6, 4);
  scene.add(light);
  const camera = new THREE.PerspectiveCamera(36, 1, r / 1000, r * 100);
  camera.up.set(0, 0, 1);
  camera.position
    .set(1, -1.6, 1.2)
    .normalize()
    .multiplyScalar(4 * r);
  const controls = new OrbitControls(camera, renderer.domElement);
  controls.minDistance = r * 0.25;
  controls.maxDistance = r * 20;
  controls.update();
  host.replaceChildren(renderer.domElement);
  const render = () => renderer.render(scene, camera);
  controls.addEventListener('change', render);
  const resize = () => {
    const { clientWidth: w, clientHeight: h } = host;
    if (!w || !h) return;
    renderer.setPixelRatio(Math.min(devicePixelRatio, 2));
    renderer.setSize(w, h);
    camera.aspect = w / h;
    camera.updateProjectionMatrix();
    render();
  };
  const observer = new ResizeObserver(resize);
  observer.observe(host);
  resize();
  signal.addEventListener(
    'abort',
    () => {
      observer.disconnect();
      controls.dispose();
      object.traverse((child) => {
        if (!(child instanceof THREE.Mesh)) return;
        child.geometry.dispose();
        const materials = Array.isArray(child.material) ? child.material : [child.material];
        materials.forEach((material) => material.dispose());
      });
      renderer.dispose();
      renderer.forceContextLoss();
      renderer.domElement.remove();
    },
    { once: true },
  );
}
