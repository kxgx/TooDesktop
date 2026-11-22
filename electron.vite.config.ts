import { defineConfig } from 'electron-vite'
import react from '@vitejs/plugin-react'
import { resolve } from 'node:path'
import packageInfo from './package.json'

export default defineConfig({
  main: {
    build: { rollupOptions: { external: [/^@earendil-works\//], input: { index: resolve('apps/desktop/main/index.ts'), 'agent-host': resolve('packages/agent/host.ts'), 'document-worker': resolve('packages/agent/document-worker.ts') } } }
  },
  preload: {
    build: { rollupOptions: { input: resolve('apps/desktop/preload/index.ts'), output: { format: 'cjs', entryFileNames: '[name].cjs' } } }
  },
  renderer: {
    define: { __APP_VERSION__: JSON.stringify(packageInfo.version) },
    root: resolve('apps/desktop/renderer'),
    plugins: [react()],
    build: { rollupOptions: { input: resolve('apps/desktop/renderer/index.html') } }
  }
})
