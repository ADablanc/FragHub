// Lecture des nombres saisis dans les champs de l'interface (onglets Filters et De Novo).

/**
 * Nombre décimal positif ou nul saisi par l'utilisateur : « 12 », « 12.5 », « 12,5 », « ,5 », « 12. ».
 * Renvoie null pour tout le reste (champ vide, texte, « 1,234,5 », « 1.2.3 », nombre négatif) : la valeur n'est
 * alors pas envoyée au serveur. Avant, parseFloat lisait « 1,234,5 » comme 1.234, un champ vide ou un texte
 * donnait NaN (envoyé comme null, et le serveur refusait le run), et la tolérance de novo devenait 0 ppm.
 */
export function parseDecimal(text) {
  const t = String(text ?? '').trim()
  if (!/^(\d+([.,]\d*)?|[.,]\d+)$/.test(t)) return null
  const value = Number(t.replace(',', '.'))
  return Number.isFinite(value) ? value : null
}

/**
 * Message d'erreur du serveur Python (réponse de POST /run-analysis) en texte lisible.
 * FastAPI renvoie `detail` en texte (erreur de FragHub) ou en liste (réglage invalide :
 * [{loc: ['body', 'csv'], msg: 'Input should be a valid number'}]).
 */
export function serverErrorText(detail) {
  if (Array.isArray(detail)) {
    return detail.map((e) => {
      const field = (e.loc || []).filter((part) => part !== 'body').join('.')
      return field ? `${field}: ${e.msg}` : String(e.msg)
    }).join(' ; ')
  }
  if (detail && typeof detail === 'object') return JSON.stringify(detail)
  return detail ? String(detail) : 'unknown error'
}
