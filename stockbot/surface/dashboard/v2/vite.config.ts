import { fileURLToPath } from 'node:url';
import { dirname, resolve } from 'node:path';
import { defineConfig } from 'vite';
import { svelte } from '@sveltejs/vite-plugin-svelte';
import { viteSingleFile } from 'vite-plugin-singlefile';

const here = dirname(fileURLToPath(import.meta.url));

// deck.gl 은 루트 메타패키지(`deck.gl`) 대신 실제로 쓰는 `@deck.gl/core`·`@deck.gl/layers` 만 의존한다 —
// 루트 엔트리는 react·maplibre·geo-layers·widgets 까지 번들에 끌어온다.
export default defineConfig({
  base: './',
  plugins: [svelte(), viteSingleFile({ removeViteModuleLoader: true })],
  build: {
    // 이 디렉터리에는 다른 템플릿이 함께 있다. emptyOutDir 를 켜면 전부 지워진다.
    outDir: resolve(here, '../templates'),
    emptyOutDir: false,
    cssCodeSplit: false,
    assetsInlineLimit: 100_000_000,
    chunkSizeWarningLimit: 8_000,
    rollupOptions: {
      input: resolve(here, 'v2_desk.html'),
    },
  },
});
