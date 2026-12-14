import { defineConfig } from 'vite'

import { readFileSync } from 'node:fs'
import { resolve } from 'node:path'

export default defineConfig({
  plugins: [
    {
      name: 'custodian-prototype-styles',
      resolveId(id) {
        if (id === 'virtual:custodian-prototype.css')
          return '\0custodian-prototype.css'
      },
      load(id) {
        if (id !== '\0custodian-prototype.css') return
        const path = resolve(
          'docs/features/session-inspector/custodian-demo.html',
        )
        this.addWatchFile(path)
        const css = readFileSync(path, 'utf8').match(
          /<style>([\s\S]*?)<\/style>/,
        )
        if (!css) throw new Error('Missing Custodian prototype stylesheet')
        return css[1]
      },
    },
  ],
  clearScreen: false,
  server: {
    host: '127.0.0.1',
    port: 1420,
    strictPort: true,
    watch: { ignored: ['**/src-tauri/**', '**/crates/**'] },
  },
  build: { target: ['es2022', 'safari15.4'] },
})
