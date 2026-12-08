import occtimportjs from 'occt-import-js';
import occtWasmUrl from 'occt-import-js/dist/occt-import-js.wasm?url';

export type OcctMesh = {
  name?: string;
  color?: [number, number, number];
  /// Colour is usually authored per b-rep face in KiCad's STEP files (dark
  /// plastic body, silver leads, gold plating), so these drive the materials.
  brep_faces?: Array<{ first: number; last: number; color: [number, number, number] | null }>;
  attributes: {
    position: { array: number[] };
    normal?: { array: number[] };
  };
  index: { array: number[] };
};

export type OcctResult = {
  success: boolean;
  meshes: OcctMesh[];
};

const kernel = occtimportjs({ locateFile: () => occtWasmUrl });
// Serialize access to the one WASM heap. Tessellation never blocks the UI thread.
let queue = Promise.resolve();
self.onmessage = (event: MessageEvent<{ id: number; bytes: ArrayBuffer }>) => {
  queue = queue.then(async () => {
    try {
      const result = (await kernel).ReadStepFile(new Uint8Array(event.data.bytes), null) as OcctResult;
      self.postMessage({ id: event.data.id, result });
    } catch (error) {
      self.postMessage({ id: event.data.id, error: String(error) });
    }
  });
};
