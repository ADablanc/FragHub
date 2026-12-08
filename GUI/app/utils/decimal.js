// Reading of the numbers typed in the interface fields (Filters and De Novo tabs).

/**
 * Non-negative decimal number typed by the user: "12", "12.5", "12,5", ",5", "12.".
 * Returns null for anything else (empty field, text, "1,234,5", "1.2.3", negative number): the value is then
 * not sent to the server. Previously, parseFloat read "1,234,5" as 1.234, an empty field or a text
 * gave NaN (sent as null, and the server refused the run), and the de novo tolerance became 0 ppm.
 */
export function parseDecimal(text) {
  const t = String(text ?? '').trim()
  if (!/^(\d+([.,]\d*)?|[.,]\d+)$/.test(t)) return null
  const value = Number(t.replace(',', '.'))
  return Number.isFinite(value) ? value : null
}

/**
 * Error message of the Python server (response of POST /run-analysis) as readable text.
 * FastAPI returns `detail` as text (FragHub error) or as a list (invalid setting:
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
