// Tests of the settings tabs: each switch and each field changes the right setting, the one sent to the
// Python server at startup (POST /run-analysis).
import { describe, it, expect, beforeEach, afterEach } from 'vitest'
import { mountSuspended } from '@nuxt/test-utils/runtime'
import InputTab from '~/components/InputTab.vue'
import OutputTab from '~/components/OutputTab.vue'
import FiltersTab from '~/components/FiltersTab.vue'
import DeNovoTab from '~/components/DeNovoTab.vue'
import OutputSettingTab from '~/components/OutputSettingTab.vue'
import ProjectsTab from '~/components/ProjectsTab.vue'
import { useState } from '#imports'
import { DEFAULTS, resetParameters, emptyParameters } from './helpers.js'

let parameters
beforeEach(() => {
  parameters = resetParameters()
  useState('invalidFields', () => ({})).value = {}
})
afterEach(() => { delete window.electronAPI })

/** Electron selection dialogs (electron/preload.cjs), replaced by known answers */
function fakeElectron({ files = [], folder = null } = {}) {
  window.electronAPI = { selectFiles: async () => files, selectFolder: async () => folder }
}

const switches = (w) => w.findAll('input[type="checkbox"]')
const textFields = (w) => w.findAll('input[type="text"]')

// ---------------------------------------------------------------------------------------------------------------
describe('INPUT tab', () => {
  it('no file: prompts to choose files, no list', async () => {
    const w = await mountSuspended(InputTab)
    expect(w.text()).toContain('Select input files')
    expect(w.text()).not.toContain('Selected Files')
  })

  it('files chosen in Electron: full paths added, database guessed from the name, names shown', async () => {
    fakeElectron({ files: ['C:\\data\\MoNA.msp', '/home/axel/GNPS.mgf'] })
    const w = await mountSuspended(InputTab)
    await w.find('button').trigger('click')
    await new Promise((r) => setTimeout(r))
    expect(parameters.value.input_directory).toEqual(['C:\\data\\MoNA.msp', '/home/axel/GNPS.mgf'])
    expect(parameters.value.input_db_names).toEqual({ 'C:\\data\\MoNA.msp': 'MoNA', '/home/axel/GNPS.mgf': 'GNPS' })
    // Only the file name is shown, whether the path is written with "\" or "/"
    expect(w.text()).toContain('Selected Files (2)')
    expect(w.text()).toContain('MoNA.msp')
    expect(w.text()).toContain('GNPS.mgf')
    expect(w.text()).not.toContain('C:\\data')
    expect(w.text()).toContain('Add more files')
  })

  it('second selection: files appended, database name already chosen kept', async () => {
    resetParameters({ ...DEFAULTS, input_directory: ['/d/a.msp'], input_db_names: { '/d/a.msp': 'MoNA' } })
    fakeElectron({ files: ['/d/b.json'] })
    const w = await mountSuspended(InputTab)
    await w.find('button').trigger('click')
    await new Promise((r) => setTimeout(r))
    const p = (await import('#imports')).useState('parameters').value
    expect(p.input_directory).toEqual(['/d/a.msp', '/d/b.json'])
    expect(p.input_db_names).toEqual({ '/d/a.msp': 'MoNA', '/d/b.json': 'Unknown' })
  })

  it('file already chosen: not added a second time, its database name is kept', async () => {
    const p = resetParameters({ ...DEFAULTS, input_directory: ['/d/a.msp'], input_db_names: { '/d/a.msp': 'MoNA' } })
    fakeElectron({ files: ['/d/a.msp', '/d/b.mgf', '/d/b.mgf'] })
    const w = await mountSuspended(InputTab)
    await w.find('button').trigger('click')
    await new Promise((r) => setTimeout(r))
    expect(p.value.input_directory).toEqual(['/d/a.msp', '/d/b.mgf'])
    expect(p.value.input_db_names).toEqual({ '/d/a.msp': 'MoNA', '/d/b.mgf': 'Unknown' })
    expect(w.text()).toContain('Selected Files (2)')
    // Nothing new: list unchanged
    fakeElectron({ files: ['/d/b.mgf'] })
    await w.find('button').trigger('click')
    await new Promise((r) => setTimeout(r))
    expect(p.value.input_directory).toEqual(['/d/a.msp', '/d/b.mgf'])
  })

  it('selection cancelled: nothing changes', async () => {
    fakeElectron({ files: [] })
    const w = await mountSuspended(InputTab)
    await w.find('button').trigger('click')
    await new Promise((r) => setTimeout(r))
    expect(parameters.value.input_directory).toEqual([])
  })

  it('removal of one file then of all', async () => {
    const p = resetParameters({ ...DEFAULTS, input_directory: ['/d/a.msp', '/d/b.mgf', '/d/c.csv'],
                                input_db_names: { '/d/a.msp': 'MoNA', '/d/b.mgf': 'GNPS', '/d/c.csv': 'Unknown' } })
    const w = await mountSuspended(InputTab)
    // "Trash" buttons of each row (after the selection button and "Clear all")
    const deleteButtons = w.findAll('button.v-btn--icon').filter((b) => b.html().includes('mdi-delete') && !b.text())
    expect(deleteButtons.length).toBe(3)
    await deleteButtons[1].trigger('click')
    expect(p.value.input_directory).toEqual(['/d/a.msp', '/d/c.csv'])
    expect(p.value.input_db_names).toEqual({ '/d/a.msp': 'MoNA', '/d/c.csv': 'Unknown' })
    const clearAll = w.findAll('button').find((b) => b.text().includes('Clear all'))
    await clearAll.trigger('click')
    expect(p.value.input_directory).toEqual([])
    expect(p.value.input_db_names).toEqual({})
    expect(w.text()).toContain('Select input files')
  })

  it('database name typed for a file: stored for that file', async () => {
    const p = resetParameters({ ...DEFAULTS, input_directory: ['/d/a.msp'], input_db_names: { '/d/a.msp': 'Unknown' } })
    const w = await mountSuspended(InputTab)
    await w.find('.v-combobox input').setValue('MyDatabase')
    expect(p.value.input_db_names['/d/a.msp']).toBe('MyDatabase')
  })

  it('file picker: only the extensions read by FragHub', async () => {
    const w = await mountSuspended(InputTab)
    expect(w.find('input[type="file"]').attributes('accept')).toBe('.json,.jsonl,.csv,.msp,.mgf')
  })
})

// ---------------------------------------------------------------------------------------------------------------
describe('OUTPUT tab', () => {
  it('folder chosen in Electron: full path stored and shown', async () => {
    fakeElectron({ folder: 'C:\\Users\\Axel\\FragHub_output' })
    const w = await mountSuspended(OutputTab)
    expect(w.text()).toContain('No directory selected')
    await w.find('button').trigger('click')
    await new Promise((r) => setTimeout(r))
    expect(parameters.value.output_directory).toBe('C:\\Users\\Axel\\FragHub_output')
    expect(w.text()).toContain('C:\\Users\\Axel\\FragHub_output')
    expect(w.text()).not.toContain('No directory selected')
  })

  it('no hidden file field (the folder is chosen by Electron)', async () => {
    const w = await mountSuspended(OutputTab)
    expect(w.find('input[type="file"]').exists()).toBe(false)
  })

  it('selection cancelled: previous folder kept', async () => {
    const p = resetParameters({ ...DEFAULTS, output_directory: '/output' })
    fakeElectron({ folder: null })
    const w = await mountSuspended(OutputTab)
    await w.find('button').trigger('click')
    await new Promise((r) => setTimeout(r))
    expect(p.value.output_directory).toBe('/output')
  })
})

// ---------------------------------------------------------------------------------------------------------------
const FILTERS = ['normalize_intensity', 'remove_peak_above_precursormz', 'check_minimum_peak_requiered',
  'reduce_peak_list', 'remove_spectrum_under_entropy_score', 'keep_mz_in_range', 'check_minimum_of_high_peaks_requiered',
  'low_resolution_ms2', 'ms2_chemical_crash_test']
const FILTER_VALUES = ['check_minimum_peak_requiered_n_peaks', 'reduce_peak_list_max_peaks',
  'remove_spectrum_under_entropy_score_value', 'keep_mz_in_range_from_mz', 'keep_mz_in_range_to_mz',
  'check_minimum_of_high_peaks_requiered_intensity_percent', 'check_minimum_of_high_peaks_requiered_no_peaks']

describe('Filters tab', () => {
  it('missing settings: FragHub default values set by the tab', async () => {
    const p = emptyParameters()
    await mountSuspended(FiltersTab)
    for (const key of [...FILTERS, ...FILTER_VALUES]) expect(p.value[key], key).toBe(DEFAULTS[key])
  })

  it('one switch and one field per filter, in order, with the current values', async () => {
    const w = await mountSuspended(FiltersTab)
    for (const name of FILTERS) expect(w.text()).toContain(name)
    expect(switches(w).length).toBe(FILTERS.length)
    expect(textFields(w).map((t) => t.element.value)).toEqual(FILTER_VALUES.map((k) => String(DEFAULTS[k])))
  })

  it('each switch changes only its filter (1 = on, 0 = off)', async () => {
    const w = await mountSuspended(FiltersTab)
    for (const [i, key] of FILTERS.entries()) {
      const before = { ...parameters.value }
      await switches(w)[i].setValue(false)
      expect(parameters.value).toEqual({ ...before, [key]: 0.0 })
      await switches(w)[i].setValue(true)
      expect(parameters.value[key]).toBe(1.0)
    }
  })

  it('each field changes only its value; decimal comma accepted', async () => {
    const w = await mountSuspended(FiltersTab)
    for (const [i, key] of FILTER_VALUES.entries()) {
      const before = { ...parameters.value }
      await textFields(w)[i].setValue('12,5')
      expect(parameters.value).toEqual({ ...before, [key]: 12.5 })
      await textFields(w)[i].setValue('7')
      expect(parameters.value[key]).toBe(7)
    }
  })

  it('invalid input: flagged in red, never sent, setting kept at its last valid value', async () => {
    const w = await mountSuspended(FiltersTab)
    const invalid = useState('invalidFields')
    const field = () => textFields(w)[0]       // check_minimum_peak_requiered_n_peaks
    for (const text of ['', 'abc', '1,234,5', '-3']) {
      await field().setValue(text)
      expect(parameters.value.check_minimum_peak_requiered_n_peaks, text).toBe(3)
      expect(invalid.value).toEqual({ check_minimum_peak_requiered_n_peaks: true })
      expect(field().element.value).toBe(text)               // the typed text stays shown so it can be corrected
      expect(w.text()).toContain('Number expected')
    }
    await field().setValue('4,5')
    expect(parameters.value.check_minimum_peak_requiered_n_peaks).toBe(4.5)
    expect(invalid.value).toEqual({})
    expect(w.text()).not.toContain('Number expected')
  })

  it('tab reopened after an invalid input: fields back to the valid values, nothing blocked any more', async () => {
    let w = await mountSuspended(FiltersTab)
    await textFields(w)[1].setValue('xx')
    expect(useState('invalidFields').value).toEqual({ reduce_peak_list_max_peaks: true })
    w.unmount()
    w = await mountSuspended(FiltersTab)
    expect(textFields(w)[1].element.value).toBe('500')
    expect(useState('invalidFields').value).toEqual({})
  })
})

// ---------------------------------------------------------------------------------------------------------------
describe('De Novo tab', () => {
  it('disabled by default, 10 ppm tolerance', async () => {
    const p = emptyParameters()
    const w = await mountSuspended(DeNovoTab)
    expect(p.value.calculate_de_novo).toBe(0.0)
    expect(p.value.de_novo_ppm_tolerance).toBe(10.0)
    expect(w.find('input[type="text"]').element.value).toBe('10')
  })

  it('switch and tolerance (decimal comma accepted)', async () => {
    const w = await mountSuspended(DeNovoTab)
    await w.find('input[type="checkbox"]').setValue(true)
    expect(parameters.value.calculate_de_novo).toBe(1.0)
    await w.find('input[type="text"]').setValue('2,5')
    expect(parameters.value.de_novo_ppm_tolerance).toBe(2.5)
    await w.find('input[type="checkbox"]').setValue(false)
    expect(parameters.value.calculate_de_novo).toBe(0.0)
  })

  it('invalid tolerance: flagged, the last valid value is kept (previously: 0 ppm)', async () => {
    const w = await mountSuspended(DeNovoTab)
    await w.find('input[type="text"]').setValue('abc')
    expect(parameters.value.de_novo_ppm_tolerance).toBe(10.0)
    expect(useState('invalidFields').value).toEqual({ de_novo_ppm_tolerance: true })
    expect(w.text()).toContain('Number expected')
    await w.find('input[type="text"]').setValue('5')
    expect(parameters.value.de_novo_ppm_tolerance).toBe(5)
    expect(useState('invalidFields').value).toEqual({})
  })
})

// ---------------------------------------------------------------------------------------------------------------
describe('Output settings tab', () => {
  const FORMATS = { CSV: 'csv', MSP: 'msp', JSON: 'json', 'mzSpecLib (JSON)': 'mzspeclib_json' }

  it('the four formats, all written by default', async () => {
    const p = emptyParameters()
    const w = await mountSuspended(OutputSettingTab)
    for (const [label, key] of Object.entries(FORMATS)) {
      expect(w.text()).toContain(label)
      expect(p.value[key], key).toBe(1.0)
    }
  })

  it('each switch changes only its format', async () => {
    const w = await mountSuspended(OutputSettingTab)
    for (const [i, key] of Object.values(FORMATS).entries()) {
      const before = { ...parameters.value }
      await switches(w)[i].setValue(false)
      expect(parameters.value).toEqual({ ...before, [key]: 0.0 })
    }
  })
})

// ---------------------------------------------------------------------------------------------------------------
describe('Projects settings tab', () => {
  it('reset impossible while the output folder is not a FragHub folder', async () => {
    const p = resetParameters({ ...DEFAULTS, output_directory: '/data/output', reset_updates: 1.0 })
    const w = await mountSuspended(ProjectsTab)
    // Value set back to NO, switch disabled
    expect(p.value.reset_updates).toBe(0.0)
    expect(switches(w)[0].attributes('disabled')).toBeDefined()
    expect(w.text()).toContain('NO')
  })

  it('FragHub folder: reset possible; another folder chosen afterwards disables it', async () => {
    const p = resetParameters({ ...DEFAULTS, output_directory: '/data/FragHub_output' })
    const w = await mountSuspended(ProjectsTab)
    expect(switches(w)[0].attributes('disabled')).toBeUndefined()
    await switches(w)[0].setValue(true)
    expect(p.value.reset_updates).toBe(1.0)
    expect(w.text()).toContain('YES')
    p.value.output_directory = '/other/folder'
    await w.vm.$nextTick()
    expect(p.value.reset_updates).toBe(0.0)
  })
})
