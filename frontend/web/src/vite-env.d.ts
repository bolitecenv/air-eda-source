/// <reference types="vite/client" />

declare module '*.wasm?url' {
  const url: string;
  export default url;
}

declare module 'occt-import-js' {
  const factory: (options?: { locateFile?: (file: string) => string }) => Promise<{
    ReadStepFile: (data: Uint8Array, params: unknown) => {
      success: boolean;
      meshes: Array<{
        name?: string;
        color?: [number, number, number];
        attributes: { position: { array: number[] }; normal?: { array: number[] } };
        index: { array: number[] };
      }>;
    };
  }>;
  export default factory;
}
