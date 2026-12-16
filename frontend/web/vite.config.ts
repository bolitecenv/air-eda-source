/// <reference types="vitest" />
import { readFileSync } from 'node:fs';
import { defineConfig } from 'vite';
import react from '@vitejs/plugin-react';

export default defineConfig(({ mode }) => ({
  plugins: [react(), {
    name: 'oss-entry',
    generateBundle() {
      for (const fileName of ['LICENSE-MIT', 'LICENSE-APACHE', 'LICENSE-BRAND', 'NOTICE',
        'ATTRIBUTION.md', 'THIRD-PARTY-LICENSES.txt']) {
        this.emitFile({ type: 'asset', fileName, source: readFileSync(new URL('../../' + fileName, import.meta.url)) });
      }
    },
    transformIndexHtml: {
      order: 'pre',
      handler: (html) => mode === 'oss' ? html.replace('/src/main.tsx', '/src/local/main.tsx') : html,
    },
  }],
  publicDir: 'public',
  build: { outDir: mode === 'oss' ? 'dist-oss' : 'dist' },
  // Discover lazy 3D dependencies at startup instead of reloading the editor
  // when its first STEP worker starts.
  optimizeDeps: {
    // The dev scanner reads entry files before the HTML transform runs.
    entries: mode === 'oss' ? ['src/local/main.tsx'] : undefined,
    include: ['three', 'three/examples/jsm/utils/BufferGeometryUtils.js', 'occt-import-js'],
  },
  // Every worker is created with { type: 'module' }.
  worker: { format: 'es' },
  test: {
    // Unit tests live beside the code. `e2e/` is Playwright's and is driven by
    // `npm run test:e2e`; picking its specs up here would start a browser run
    // inside the unit suite.
    include: ['src/**/*.test.ts'],
  },
  server: {
    // Keep the API on loopback and expose only this development proxy to the
    // local network. This lets another device open the editor through the
    // host machine's LAN address without making :8080 directly reachable.
    host: mode === 'oss' ? '127.0.0.1' : '0.0.0.0',
    port: mode === 'oss' ? 5174 : 5173,
    proxy: {
      '/api': {
        target: process.env.AIR_EDA_DEV_API_BASE ?? (mode === 'oss' ? 'http://127.0.0.1:18080' : 'http://127.0.0.1:8080'),
        changeOrigin: true,
      },
      '/health': {
        target: process.env.AIR_EDA_DEV_API_BASE ?? (mode === 'oss' ? 'http://127.0.0.1:18080' : 'http://127.0.0.1:8080'),
        changeOrigin: true,
      },
    },
  },
}));
