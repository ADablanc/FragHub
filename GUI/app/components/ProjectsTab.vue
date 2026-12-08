<template>
  <v-container fluid class="h-100 fill-height position-relative d-flex flex-column justify-center align-center">
    <h1 class="text-red font-weight-bold mb-6 blinking">RESET PROJECT ?</h1>

    <v-switch
        v-model="parameters.reset_updates"
        :true-value="1.0"
        :false-value="0.0"
        :disabled="!isProjectDir"
        :color="parameters.reset_updates === 1.0 ? 'success' : 'error'"
        :label="parameters.reset_updates === 1.0 ? 'YES' : 'NO'"
        inset
        size="x-large"
    ></v-switch>
  </v-container>
</template>

<script setup>
import { computed, watch } from 'vue'
const parameters = useState('parameters')

// The button is clickable only if output_directory contains 'FragHub'
const isProjectDir = computed(() => {
  return parameters.value.output_directory && parameters.value.output_directory.includes('FragHub')
})

// SAFETY NET: reproduces the behaviour of the old PyQt code.
// If the folder is not a valid project, the switch is forced back to NO (0.0).
watch(isProjectDir, (isValid) => {
  if (!isValid) {
    parameters.value.reset_updates = 0.0
  }
}, { immediate: true })
</script>

<style scoped>
.blinking {
  animation: blink 1s linear infinite;
}
@keyframes blink {
  0% { opacity: 1; }
  50% { opacity: 0.3; }
  100% { opacity: 1; }
}

/* Force the label text to be clearly visible */
:deep(.v-switch .v-label) {
  font-size: 1.5rem;
  font-weight: bold;
}
</style>