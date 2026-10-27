/// <reference types="vitest/config" />
import { fileURLToPath, URL } from 'node:url';
import tailwindcss from '@tailwindcss/vite';
import react from '@vitejs/plugin-react';
import { defineConfig } from 'vite';

// En développement, l'API, le WebSocket et les flux vidéo sont relayés vers
// le backend et MediaMTX (voir docs/developpement.md).
const backend = process.env.VITE_BACKEND_URL ?? 'http://localhost:8081';
const media = process.env.VITE_MEDIA_URL ?? 'http://localhost:8889';
const hls = process.env.VITE_HLS_URL ?? 'http://localhost:8888';
const playback = process.env.VITE_PLAYBACK_URL ?? 'http://localhost:9996';

export default defineConfig({
  plugins: [react(), tailwindcss()],
  resolve: {
    alias: { '@': fileURLToPath(new URL('./src', import.meta.url)) },
  },
  server: {
    proxy: {
      '/api': backend,
      '/ws': { target: backend.replace(/^http/, 'ws'), ws: true },
      '/media/webrtc': { target: media, rewrite: (p) => p.replace(/^\/media\/webrtc/, '') },
      '/media/hls': { target: hls, rewrite: (p) => p.replace(/^\/media\/hls/, '') },
      '/media/playback': { target: playback, rewrite: (p) => p.replace(/^\/media\/playback/, '') },
    },
  },
  build: {
    sourcemap: false,
    chunkSizeWarningLimit: 900,
  },
  test: {
    environment: 'jsdom',
    globals: true,
    setupFiles: ['./tests/setup.ts'],
    css: false,
  },
});
