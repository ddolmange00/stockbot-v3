import { svelte } from '@sveltejs/vite-plugin-svelte';
import { defineConfig } from 'vitest/config';

/** Rust `stock-surface`(plan/UI.md §14) — 127.0.0.1:9120 에만 바인딩한다. */
const SURFACE = 'http://127.0.0.1:9120';

export default defineConfig({
  plugins: [svelte()],
  server: {
    host: '127.0.0.1',
    port: 5173,
    strictPort: true,
    // 개발 빌드의 FIXTURE 모드는 Rust 생산자 골든을 직접 읽는다(운영 번들에는 들어가지 않음).
    fs: { allow: ['.', '../../rust/stock-host/tests/fixtures/legacy/golden', '../../rust/stock-host/tests/fixtures/analysis/golden'] },
    proxy: {
      '/api': { target: SURFACE },
      '/ws': { target: SURFACE, ws: true },
    },
  },
  // preview.proxy 는 지정하지 않으면 server.proxy 를 그대로 쓴다.
  preview: {
    host: '127.0.0.1',
    port: 4173,
    strictPort: true,
  },
  build: {
    target: 'es2022',
    outDir: 'dist',
    assetsDir: 'assets',
    sourcemap: false,
  },
  worker: {
    format: 'es',
  },
  test: {
    include: ['src/**/*.test.ts'],
    environment: 'node',
    // 사유 사전(정적 자산, 부팅 때 받음)을 시험에는 바로 넣는다.
    setupFiles: ['src/lib/registry.setup.ts'],
  },
});
