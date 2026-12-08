// nuxt.config.js
export default defineNuxtConfig({
  ssr: false, // Important: makes the application 100% client-side

  app: {
    baseURL: '/', // CRUCIAL: forces asset paths to be relative
    buildAssetsDir: 'assets',
  },

  router: {
    options: {
      hashMode: true
    }
  },

  // 👇 THE FIX FOR ELECTRON IS HERE 👇
  experimental: {
    payloadExtraction: false, // Prevents Nuxt from fetching _payload.json
    appManifest: false        // Prevents Nuxt from fetching _builds/meta.json
  },

  compatibilityDate: '2025-07-15',
  devtools: { enabled: true },
  modules: [
    'vuetify-nuxt-module'
  ],
  vuetify: {
    moduleOptions: {}
  }
})