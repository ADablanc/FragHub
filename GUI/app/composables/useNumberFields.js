// Champs numériques des onglets Filters et De Novo.
import { reactive } from 'vue'
import { useState } from '#imports'
import { parseDecimal } from '~/utils/decimal'

/**
 * Texte affiché dans chaque champ, et lien avec le réglage envoyé au serveur (useState('parameters')).
 * Une saisie valide met le réglage à jour. Une saisie invalide le laisse à sa dernière valeur valide, et le champ est
 * noté dans useState('invalidFields') : il s'affiche en rouge, et le bouton START reste bloqué tant qu'il n'est pas
 * corrigé (app.vue). Avant, la saisie invalide partait au serveur (NaN, ou 0 pour la tolérance de novo).
 */
export function useNumberFields(keys) {
  const parameters = useState('parameters')
  const invalid = useState('invalidFields', () => ({}))
  // Onglet (re)monté : les champs repartent des valeurs valides du réglage, il n'y a donc plus rien d'invalide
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
