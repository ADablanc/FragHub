// Tests of the main window (app.vue): default settings, tabs, starting a run.
import { describe, it, expect, beforeEach, afterEach, vi } from 'vitest'
import { mountSuspended } from '@nuxt/test-utils/runtime'
import { useState } from '#imports'
import { flushPromises } from '@vue/test-utils'
import { DEFAULTS } from './helpers.js'

vi.mock('socket.io-client', () => ({ io: () => ({ on: () => {}, disconnect: () => {} }) }))
const darkReader = vi.hoisted(() => ({ enable: vi.fn(), disable: vi.fn() }))
vi.mock('darkreader', () => darkReader)
const { default: App } = await import('~/app.vue')

let fetchMock
beforeEach(() => {
  // Settings and state reset: app.vue sets its own default values
  useState('parameters').value = undefined
  useState('isExecuting').value = false
  useState('invalidFields').value = {}
  fetchMock = vi.fn(async () => ({ ok: true, json: async () => ({}) }))
  vi.stubGlobal('fetch', fetchMock)
  vi.spyOn(console, 'error').mockImplementation(() => {})
})
afterEach(() => {
  vi.useRealTimers()
  vi.unstubAllGlobals()
  vi.restoreAllMocks()
})

// Settings cleared in beforeEach (undefined value): the useState of app.vue then sets its default values
const mountApp = () => mountSuspended(App)

/** Click on START, then wait for the 500 ms delay that lets the progress screen connect */
async function start(w) {
  vi.useFakeTimers({ toFake: ['setTimeout'] })
  const calls = fetchMock.mock.calls.length
  await w.findAll('button').find((b) => b.text().includes('START')).trigger('click')
  expect(fetchMock.mock.calls.length).toBe(calls)    // not before the delay
  await vi.advanceTimersByTimeAsync(500)
  vi.useRealTimers()
  await flushPromises()
}

describe('Main window', () => {
  it('six tabs, INPUT open at start', async () => {
    const w = await mountApp()
    const tabs = w.findAll('.v-tab').map((t) => t.text())
    expect(tabs).toEqual(['INPUT', 'OUTPUT', 'Filters', 'De Novo', 'Output settings', 'Projects settings'])
    expect(w.find('.v-tab--selected').text()).toBe('INPUT')
    expect(w.text()).toContain('Select input files')
  })

  it('default settings: those expected by the Python server', async () => {
    await mountApp()
    const p = useState('parameters').value
    for (const [key, value] of Object.entries(DEFAULTS)) expect(p[key], key).toEqual(value)
  })

  it('START: sends all the settings to the server and shows the progress', async () => {
    const w = await mountApp()
    const p = useState('parameters')
    p.value.input_directory = ['/d/a.msp']
    p.value.input_db_names = { '/d/a.msp': 'MoNA' }
    p.value.output_directory = '/output'
    p.value.calculate_de_novo = 1.0
    await start(w)
    expect(useState('isExecuting').value).toBe(true)
    expect(fetchMock).toHaveBeenCalledTimes(1)
    const [url, options] = fetchMock.mock.calls[0]
    expect(url).toBe('http://127.0.0.1:8000/run-analysis')
    expect(options.method).toBe('POST')
    expect(options.headers['Content-Type']).toBe('application/json')
    const sent = JSON.parse(options.body)
    expect(sent).toEqual({ ...DEFAULTS, input_directory: ['/d/a.msp'], input_db_names: { '/d/a.msp': 'MoNA' },
                           output_directory: '/output', calculate_de_novo: 1.0 })
    expect(w.text()).toContain('STOP PROCESS')
  })

  it('run refused by the server: back to the settings, with its message', async () => {
    // Real FastAPI response for an invalid setting (422)
    const detail = [{ type: 'float_type', loc: ['body', 'reduce_peak_list_max_peaks'], msg: 'Input should be a valid number' }]
    fetchMock.mockResolvedValue({ ok: false, status: 422, json: async () => ({ detail }) })
    const w = await mountApp()
    await start(w)
    expect(useState('isExecuting').value).toBe(false)
    expect(w.find('.start-alert').text())
      .toContain('FragHub server refused the run: reduce_peak_list_max_peaks: Input should be a valid number')
    // Next run succeeds: the message disappears
    fetchMock.mockResolvedValue({ ok: true, json: async () => ({}) })
    await start(w)
    useState('isExecuting').value = false
    await flushPromises()
    expect(w.find('.start-alert').exists()).toBe(false)
  })

  it('error response without JSON: HTTP code shown', async () => {
    fetchMock.mockResolvedValue({ ok: false, status: 500, json: async () => { throw new SyntaxError('not json') } })
    const w = await mountApp()
    await start(w)
    expect(useState('isExecuting').value).toBe(false)
    expect(w.find('.start-alert').text()).toContain('HTTP 500')
  })

  it('server unreachable: back to the settings, with a message', async () => {
    fetchMock.mockRejectedValue(new TypeError('Failed to fetch'))
    const w = await mountApp()
    await start(w)
    expect(useState('isExecuting').value).toBe(false)
    expect(w.find('.start-alert').text()).toContain('FragHub server unreachable')
  })

  it('invalid input in a tab: START blocked, field named, nothing sent', async () => {
    const w = await mountApp()
    useState('invalidFields').value = { keep_mz_in_range_to_mz: true }
    await flushPromises()
    const button = w.findAll('button').find((b) => b.text().includes('START'))
    expect(button.attributes('disabled')).toBeDefined()
    expect(w.find('.start-alert').text()).toContain('Invalid value (number expected): keep_mz_in_range_to_mz')
    await button.trigger('click')
    await new Promise((r) => setTimeout(r, 600))
    expect(fetchMock).not.toHaveBeenCalled()
    expect(useState('isExecuting').value).toBe(false)
    // Corrected: START possible again
    useState('invalidFields').value = {}
    await flushPromises()
    expect(button.attributes('disabled')).toBeUndefined()
    expect(w.find('.start-alert').exists()).toBe(false)
  })

  it('dark mode: enabled then disabled', async () => {
    const w = await mountApp()
    await flushPromises()
    expect(darkReader.disable).toHaveBeenCalled()      // light mode at startup
    darkReader.enable.mockClear()
    darkReader.disable.mockClear()
    await w.find('.tabs-bandeau-wrapper input[type="checkbox"]').setValue(true)
    await flushPromises()
    expect(darkReader.enable).toHaveBeenCalledTimes(1)
    await w.find('.tabs-bandeau-wrapper input[type="checkbox"]').setValue(false)
    await flushPromises()
    expect(darkReader.disable).toHaveBeenCalledTimes(1)
  })
})
