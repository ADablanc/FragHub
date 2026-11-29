// Tests de l'interface (Vitest) : `npm test` dans GUI/, ou `python run_tests.py --gui` à la racine. Voir TESTS.md.
import { defineVitestConfig } from '@nuxt/test-utils/config'

export default defineVitestConfig({
  test: {
    // Environnement Nuxt : composants montés avec Vuetify et les fonctions de Nuxt (useState...), dans un faux
    // navigateur (happy-dom), sans Electron ni serveur Python
    environment: 'nuxt',
    include: ['tests/**/*.test.js'],
    setupFiles: ['tests/setup.js'],
  },
})
