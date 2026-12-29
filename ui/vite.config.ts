import { defineConfig } from 'vite';
import react from '@vitejs/plugin-react';

// NectarPilot UI build configuration.
// Outputs the production SPA bundle to ui/dist/ (served by nectarpilot-ipc and
// bundled into the Tauri v2 desktop shell in Wave 4). Relative base keeps the
// bundle portable across the loopback HTTP server and Tauri's custom origin.
export default defineConfig({
  base: './',
  plugins: [react()],
  build: {
    outDir: 'dist',
    emptyOutDir: true,
    target: 'es2022',
    sourcemap: false,
    cssCodeSplit: false,
    rollupOptions: {
      output: {
        manualChunks(id) {
          if (!id.includes('node_modules')) return undefined;
          if (id.includes('lucide-react')) return 'icons';
          if (id.includes('react-dom') || id.includes('/react/') || id.includes('scheduler')) {
            return 'react';
          }
          return undefined;
        },
      },
    },
  },
  server: {
    host: '127.0.0.1',
    port: 5173,
    strictPort: true,
  },
  preview: {
    host: '127.0.0.1',
    port: 4173,
    strictPort: true,
  },
});
