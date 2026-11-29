// Chargé avant chaque fichier de test (vitest.config.mjs, setupFiles).
import { afterEach } from 'vitest'
import { enableAutoUnmount } from '@vue/test-utils'

// Chaque composant monté par un test est démonté à la fin du test : sinon il reste actif et réagit aux réglages
// partagés (useState) remis à zéro par le test suivant.
enableAutoUnmount(afterEach)
