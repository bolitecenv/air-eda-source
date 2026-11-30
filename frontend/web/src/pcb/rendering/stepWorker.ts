import occtimportjs from 'occt-import-js';
import occtWasmUrl from 'occt-import-js/dist/occt-import-js.wasm?url';
import type { OcctResult } from './stepModels';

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
