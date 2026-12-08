// Numeric fields of the Filters and De Novo tabs.
import { reactive } from 'vue'
import { useState } from '#imports'
import { parseDecimal } from '~/utils/decimal'

/**
 * Text shown in each field, and link with the setting sent to the server (useState('parameters')).
 * A valid input updates the setting. An invalid input leaves it at its last valid value, and the field is
 * recorded in useState('invalidFields'): it is shown in red, and the START button stays blocked until it is
 * corrected (app.vue). Previously, the invalid input was sent to the server (NaN, or 0 for the de novo tolerance).
 */
export function useNumberFields(keys) {
  const parameters = useState('parameters')
  const invalid = useState('invalidFields', () => ({}))
  // Tab (re)mounted: the fields start again from the valid setting values, so nothing is invalid any more
  const rest = { ...invalid.value }
  keys.forEach((key) => { delete rest[key] })
  invalid.value = rest

  const texts = reactive(Object.fromEntries(keys.map((key) => [key, String(parameters.value[key] ?? '')])))

  const update = (key, text) => {
    texts[key] = text
    const value = parseDecimal(text)
    const next = { ...invalid.value }
    if (value === null) {
      next[key] = true
    } else {
      parameters.value[key] = value
      delete next[key]
    }
    invalid.value = next
  }

  const errorOf = (key) => (invalid.value[key] ? 'Number expected' : '')

  return { texts, update, errorOf }
}
