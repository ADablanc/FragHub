// Reading of typed numbers and of server error messages (app/utils/decimal.js).
import { describe, it, expect } from 'vitest'
import { parseDecimal, serverErrorText } from '~/utils/decimal'

describe('Number typed in a field', () => {
  it.each([
    ['12', 12], ['12.5', 12.5], ['12,5', 12.5], ['0.5', 0.5], [',5', 0.5], ['.5', 0.5], ['12.', 12], ['  7 ', 7],
    ['0', 0], ['2000', 2000],
  ])('"%s" read as %s', (text, value) => {
    expect(parseDecimal(text)).toBe(value)
  })

  it.each([
    [''], ['   '], ['abc'], ['1,234,5'], ['1.2.3'], ['-5'], ['12a'], ['1e3'], ['.'], [','], ['NaN'], ['Infinity'],
  ])('"%s" refused', (text) => {
    expect(parseDecimal(text)).toBeNull()
  })

  it('missing value refused, number already parsed accepted', () => {
    expect(parseDecimal(undefined)).toBeNull()
    expect(parseDecimal(null)).toBeNull()
    expect(parseDecimal(3.5)).toBe(3.5)
  })
})

describe('Server error message', () => {
  it('setting refused by FastAPI (list): field and message', () => {
    const detail = [
      { type: 'float_type', loc: ['body', 'check_minimum_peak_requiered_n_peaks'], msg: 'Input should be a valid number', input: null },
      { type: 'missing', loc: ['body', 'output_directory'], msg: 'Field required' },
    ]
    expect(serverErrorText(detail)).toBe(
      'check_minimum_peak_requiered_n_peaks: Input should be a valid number ; output_directory: Field required')
  })

  it('text, object, nothing', () => {
    expect(serverErrorText('Missing input or output directory')).toBe('Missing input or output directory')
    expect(serverErrorText({ a: 1 })).toBe('{"a":1}')
    expect(serverErrorText(undefined)).toBe('unknown error')
  })
})
