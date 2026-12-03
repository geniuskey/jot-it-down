import { resolve } from 'node:path';
import { svelte } from '@sveltejs/vite-plugin-svelte';
import { defineConfig } from 'vite';

// 화면(Svelte)만 빌드한다. 데스크톱 앱은 src-tauri, 브라우저 미리보기 서버는 crates/jot-preview.
export default defineConfig({
  root: resolve(import.meta.dirname, 'src/renderer'),
  base: './',
  clearScreen: false,
  resolve: { alias: { '@shared': resolve(import.meta.dirname, 'src/shared') } },
  plugins: [svelte()],
  build: {
    outDir: resolve(import.meta.dirname, 'out/renderer'),
    emptyOutDir: true,
    target: ['es2022', 'chrome120', 'safari16'],
  },
  // tauri dev 가 이 주소를 연다. 원격 확인은 tailnet(.ts.net) 호스트를 허용한다.
  server: { port: 5173, strictPort: true, allowedHosts: ['.ts.net'] },
  preview: { allowedHosts: ['.ts.net'] },
});
