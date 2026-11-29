// Tests de la fenêtre principale (app.vue) : réglages par défaut, onglets, lancement d'un run.
import { describe, it, expect, beforeEach, afterEach, vi } from 'vitest'
import { mountSuspended } from '@nuxt/test-utils/runtime'
import { useState } from '#imports'
import { flushPromises } from '@vue/test-utils'
import { DEFAULTS } from './outils.js'

vi.mock('socket.io-client', () => ({ io: () => ({ on: () => {}, disconnect: () => {} }) }))
const darkReader = vi.hoisted(() => ({ enable: vi.fn(), disable: vi.fn() }))
vi.mock('darkreader', () => darkReader)
const { default: App } = await import('~/app.vue')

let fetchMock
beforeEach(() => {
  // Réglages et état remis à zéro : app.vue pose lui-même ses valeurs par défaut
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

// Réglages effacés dans beforeEach (valeur undefined) : useState de app.vue pose alors ses valeurs par défaut
const mountApp = () => mountSuspended(App)

/** Clic sur START, puis attente du délai de 500 ms qui laisse l'écran de progression se connecter */
async function start(w) {
  vi.useFakeTimers({ toFake: ['setTimeout'] })
  const calls = fetchMock.mock.calls.length
  await w.findAll('button').find((b) => b.text().includes('START')).trigger('click')
  expect(fetchMock.mock.calls.length).toBe(calls)    // pas avant le délai
  await vi.advanceTimersByTimeAsync(500)
  vi.useRealTimers()
  await flushPromises()
}

describe('Fenêtre principale', () => {
  it('six onglets, INPUT ouvert au départ', async () => {
    const w = await mountApp()
    const tabs = w.findAll('.v-tab').map((t) => t.text())
    expect(tabs).toEqual(['INPUT', 'OUTPUT', 'Filters', 'De Novo', 'Output settings', 'Projects settings'])
    expect(w.find('.v-tab--selected').text()).toBe('INPUT')
    expect(w.text()).toContain('Select input files')
  })

  it('réglages par défaut : ceux attendus par le serveur Python', async () => {
    await mountApp()
    const p = useState('parameters').value
    for (const [key, value] of Object.entries(DEFAULTS)) expect(p[key], key).toEqual(value)
  })

  it('START : envoie tous les réglages au serveur et affiche la progression', async () => {
    const w = await mountApp()
    const p = useState('parameters')
    p.value.input_directory = ['/d/a.msp']
    p.value.input_db_names = { '/d/a.msp': 'MoNA' }
    p.value.output_directory = '/sortie'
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
                           output_directory: '/sortie', calculate_de_novo: 1.0 })
    expect(w.text()).toContain('STOP PROCESS')
  })

  it('run refusé par le serveur : retour aux réglages, avec son message', async () => {
    // Réponse réelle de FastAPI pour un réglage invalide (422)
    const detail = [{ type: 'float_type', loc: ['body', 'reduce_peak_list_max_peaks'], msg: 'Input should be a valid number' }]
    fetchMock.mockResolvedValue({ ok: false, status: 422, json: async () => ({ detail }) })
    const w = await mountApp()
    await start(w)
    expect(useState('isExecuting').value).toBe(false)
    expect(w.find('.start-alert').text())
      .toContain('FragHub server refused the run: reduce_peak_list_max_peaks: Input should be a valid number')
    // Lancement suivant réussi : le message disparaît
    fetchMock.mockResolvedValue({ ok: true, json: async () => ({}) })
    await start(w)
    useState('isExecuting').value = false
    await flushPromises()
    expect(w.find('.start-alert').exists()).toBe(false)
  })

  it('réponse d\'erreur sans JSON : code HTTP affiché', async () => {
    fetchMock.mockResolvedValue({ ok: false, status: 500, json: async () => { throw new SyntaxError('not json') } })
    const w = await mountApp()
    await start(w)
    expect(useState('isExecuting').value).toBe(false)
    expect(w.find('.start-alert').text()).toContain('HTTP 500')
  })

  it('serveur injoignable : retour aux réglages, avec un message', async () => {
    fetchMock.mockRejectedValue(new TypeError('Failed to fetch'))
    const w = await mountApp()
    await start(w)
    expect(useState('isExecuting').value).toBe(false)
    expect(w.find('.start-alert').text()).toContain('FragHub server unreachable')
  })

  it('saisie invalide dans un onglet : START bloqué, champ nommé, rien envoyé', async () => {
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
    // Corrigé : START de nouveau possible
    useState('invalidFields').value = {}
    await flushPromises()
    expect(button.attributes('disabled')).toBeUndefined()
    expect(w.find('.start-alert').exists()).toBe(false)
  })

  it('mode sombre : activé puis désactivé', async () => {
    const w = await mountApp()
    await flushPromises()
    expect(darkReader.disable).toHaveBeenCalled()      // mode clair au démarrage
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
