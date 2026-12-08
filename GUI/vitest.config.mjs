// Interface tests (Vitest): `npm test` in GUI/, or `python run_tests.py --gui` at the root. See TESTS.md.
import { defineVitestConfig } from '@nuxt/test-utils/config'

export default defineVitestConfig({
  test: {
    // Nuxt environment: components mounted with Vuetify and the Nuxt functions (useState...), in a fake
    // browser (happy-dom), without Electron or the Python server
    environment: 'nuxt',
    include: ['tests/**/*.test.js'],
    setupFiles: ['tests/setup.js'],
  },
})
