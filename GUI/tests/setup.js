// Loaded before each test file (vitest.config.mjs, setupFiles).
import { afterEach } from 'vitest'
import { enableAutoUnmount } from '@vue/test-utils'

// Each component mounted by a test is unmounted at the end of the test: otherwise it stays active and reacts to the shared
// settings (useState) reset by the next test.
enableAutoUnmount(afterEach)
