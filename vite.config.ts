import react from '@vitejs/plugin-react';
import { configDefaults, defineConfig } from 'vitest/config';

export default defineConfig({
  plugins: [react()],
  clearScreen: false,
  server: { watch: { ignored: ['**/src-tauri/**', '**/.superpowers/**'] } },
  test: { environment: 'jsdom', setupFiles: ['./src/test/setup.ts'], exclude: [...configDefaults.exclude, 'tests/e2e/**', '.superpowers/**'] },
});
