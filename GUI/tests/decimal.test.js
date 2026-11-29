// Lecture des nombres saisis et des messages d'erreur du serveur (app/utils/decimal.js).
import { describe, it, expect } from 'vitest'
import { parseDecimal, serverErrorText } from '~/utils/decimal'

describe('Nombre saisi dans un champ', () => {
  it.each([
    ['12', 12], ['12.5', 12.5], ['12,5', 12.5], ['0.5', 0.5], [',5', 0.5], ['.5', 0.5], ['12.', 12], ['  7 ', 7],
    ['0', 0], ['2000', 2000],
  ])('« %s » lu %s', (text, value) => {
    expect(parseDecimal(text)).toBe(value)
  })

  it.each([
    [''], ['   '], ['abc'], ['1,234,5'], ['1.2.3'], ['-5'], ['12a'], ['1e3'], ['.'], [','], ['NaN'], ['Infinity'],
  ])('« %s » refusé', (text) => {
    expect(parseDecimal(text)).toBeNull()
  })

  it('valeur absente refusée, nombre déjà lu accepté', () => {
    expect(parseDecimal(undefined)).toBeNull()
    expect(parseDecimal(null)).toBeNull()
    expect(parseDecimal(3.5)).toBe(3.5)
  })
})

describe('Message d\'erreur du serveur', () => {
  it('réglage refusé par FastAPI (liste) : champ et message', () => {
    const detail = [
      { type: 'float_type', loc: ['body', 'check_minimum_peak_requiered_n_peaks'], msg: 'Input should be a valid number', input: null },
      { type: 'missing', loc: ['body', 'output_directory'], msg: 'Field required' },
    ]
    expect(serverErrorText(detail)).toBe(
      'check_minimum_peak_requiered_n_peaks: Input should be a valid number ; output_directory: Field required')
  })

  it('texte, objet, rien', () => {
    expect(serverErrorText('Missing input or output directory')).toBe('Missing input or output directory')
    expect(serverErrorText({ a: 1 })).toBe('{"a":1}')
    expect(serverErrorText(undefined)).toBe('unknown error')
  })
})
