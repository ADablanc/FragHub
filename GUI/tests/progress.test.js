// Tests of the progress screen (ProgressView.vue): it receives the Python server messages through socket.io
// (FragHub.py, emit_to_frontend) and shows them. The socket is replaced by a fake socket that replays these messages.
import { describe, it, expect, beforeEach, afterEach, vi } from 'vitest'
import { mountSuspended } from '@nuxt/test-utils/runtime'
import { useState } from '#imports'
import { flushPromises } from '@vue/test-utils'
import ActiveProgress from '~/components/ActiveProgress.vue'
import { resetParameters } from './helpers.js'

// Fake socket: keeps the handler of each message (socket.on) so that the test calls them like the server
const fake = vi.hoisted(() => ({ handlers: {}, disconnected: false, url: null }))
vi.mock('socket.io-client', () => ({
  io: (url) => {
    fake.url = url
    return {
      on: (event, handler) => { fake.handlers[event] = handler },
      disconnect: () => { fake.disconnected = true },
    }
  },
}))
const { default: ProgressView } = await import('~/components/ProgressView.vue')

/** Sends a server message, then waits for the display update */
async function emit(wrapper, event, data) {
  fake.handlers[event](data)
  await flushPromises()
  await wrapper.vm.$nextTick()
}

// Messages as FragHub.py sends them: total_items and progress carry the task state
let task = 0
function startTask(total, prefix = 'Parsing MSP spectrums:', itemType = 'spectra') {
  task += 1
  return { task, total, prefix, item_type: itemType, started: Date.now() }
}
const progress = (meta, value) => ({ value, ...meta })

let fetchMock
beforeEach(() => {
  resetParameters()
  useState('isExecuting', () => true).value = true
  fake.handlers = {}
  fake.disconnected = false
  task = 0
  fetchMock = vi.fn(async () => ({ ok: true, json: async () => ({}) }))
  vi.stubGlobal('fetch', fetchMock)
})
afterEach(() => { vi.unstubAllGlobals() })

describe('Progress screen', () => {
  it('connects to the local FragHub server', async () => {
    await mountSuspended(ProgressView)
    expect(fake.url).toBe('http://127.0.0.1:8000')
    for (const e of ['progress', 'total_items', 'prefix', 'item_type', 'step', 'deletion', 'completion']) {
      expect(fake.handlers[e], e).toBeTypeOf('function')
    }
  })

  it('steps, deletions and progress of the current task', async () => {
    const w = await mountSuspended(ProgressView)
    await emit(w, 'step', '-- PARSING MSP TO DICT --')
    const meta = startTask(200)
    await emit(w, 'total_items', meta)
    await emit(w, 'prefix', meta.prefix)
    await emit(w, 'item_type', meta.item_type)
    await emit(w, 'progress', progress(meta, 50))
    const text = w.text()
    expect(text).toContain('-- PARSING MSP TO DICT --')
    expect(text).toContain('Parsing MSP spectrums')          // final ":" removed
    expect(text).not.toContain('spectrums:')
    expect(text).toContain('50 of 200 spectra')
    expect(text).toContain('25.00%')
    await emit(w, 'deletion', 'previously cleaned: 3')
    expect(w.text()).toContain('previously cleaned: 3')
    expect(w.text()).toContain('STOP PROCESS')
  })

  it('finished task: frozen in green, the next one starts from zero', async () => {
    const w = await mountSuspended(ProgressView)
    const first = startTask(10, 'Generating SPLASH IDs for [MSP]:')
    await emit(w, 'total_items', first)
    await emit(w, 'progress', progress(first, 10))
    expect(w.findAll('.finished-progress-zone').length).toBe(1)
    // 100 % sent twice (the server always forces sending the last message): frozen only once
    await emit(w, 'progress', progress(first, 10))
    expect(w.findAll('.finished-progress-zone').length).toBe(1)
    expect(w.find('.finished-progress-zone').text()).toContain('Generating SPLASH IDs for [MSP]')
    expect(w.find('.finished-progress-zone').text()).toContain('10 of 10 spectra')
    const second = startTask(400, 'cleaning spectrums:')
    await emit(w, 'total_items', second)
    await emit(w, 'prefix', second.prefix)
    expect(w.find('.active-progress-zone').text()).toContain('0 of 400 spectra')
    expect(w.find('.active-progress-zone').text()).toContain('0.00%')
  })

  it('next task started before the end of the previous one: the previous one is frozen, only once', async () => {
    const w = await mountSuspended(ProgressView)
    const first = startTask(100)
    await emit(w, 'total_items', first)
    await emit(w, 'progress', progress(first, 40))   // the last progress was filtered by the server
    await emit(w, 'total_items', startTask(5))
    expect(w.findAll('.finished-progress-zone').length).toBe(1)
    expect(w.find('.finished-progress-zone').text()).toContain('100 of 100')
  })

  it('task start message lost (reconnection): the progress is enough to switch task', async () => {
    const w = await mountSuspended(ProgressView)
    const first = startTask(10, 'A:')
    await emit(w, 'total_items', first)
    const second = startTask(300, 'Ontologies:', 'rows')      // its "total_items" never arrives
    await emit(w, 'progress', progress(second, 30))
    expect(w.findAll('.finished-progress-zone').length).toBe(1)
    const active = w.find('.active-progress-zone').text()
    expect(active).toContain('Ontologies')
    expect(active).toContain('30 of 300 rows')
    // "total_items" of this task arriving late: ignored (the bar does not go back to zero)
    await emit(w, 'total_items', second)
    expect(w.find('.active-progress-zone').text()).toContain('30 of 300 rows')
    // Late progress of a task already passed: ignored
    await emit(w, 'progress', progress(first, 2))
    expect(w.find('.active-progress-zone').text()).toContain('30 of 300 rows')
  })

  it('reading a file: progress in MB or GB, speed in MB/s', async () => {
    const w = await mountSuspended(ProgressView)
    const meta = startTask(2_048_000_000, 'loading [ALL_GNPS.json]:', 'bytes')
    await emit(w, 'total_items', meta)
    await emit(w, 'progress', progress(meta, 350_200_000))
    const active = w.find('.active-progress-zone').text()
    expect(active).toContain('0.35 of 2.05 GB')
    expect(active).toMatch(/[\d.,]+ (MB|GB)\/s/)
    expect(active).not.toContain('bytes')
  })

  it('writing the outputs: spectra for the percentage, bytes written and MB/s next to it', async () => {
    const w = await mountSuspended(ProgressView)
    const meta = startTask(5000, 'Writing CSV files:', 'spectra')
    await emit(w, 'total_items', meta)
    await emit(w, 'progress', { ...progress(meta, 1200), bytes: 1_420_000_000 })
    const active = w.find('.active-progress-zone').text()
    expect(active).toContain('1200 of 5000 spectra | 1.42 GB written')
    expect(active).toMatch(/[\d.,]+ (MB|GB)\/s/)
    expect(active).not.toContain('spectra/s')
    // Next task without bytes: back to the display in items
    const next = startTask(10, 'Updating ontologies:', 'spectra')
    await emit(w, 'total_items', next)
    await emit(w, 'progress', progress(next, 4))
    expect(w.find('.active-progress-zone').text()).toContain('spectra/s')
    expect(w.find('.active-progress-zone').text()).not.toContain('written')
  })

  it('progress beyond the total: bar capped at 100 %', async () => {
    const w = await mountSuspended(ProgressView)
    const meta = startTask(4)
    await emit(w, 'total_items', meta)
    await emit(w, 'progress', progress(meta, 9))
    expect(w.text()).not.toMatch(/2\d\d\.\d\d%/)
  })

  it('end of run with report: message, HTML report tab, close button', async () => {
    const w = await mountSuspended(ProgressView)
    const meta = startTask(3)
    await emit(w, 'total_items', meta)
    await emit(w, 'completion', { message: '--- TOTAL TIME: 00:01:02 ---', report_path: 'C:\\output\\report_13_11_2026.html' })
    expect(w.text()).toContain('--- TOTAL TIME: 00:01:02 ---')
    expect(w.text()).toContain('HTML RESULT')
    expect(w.text()).toContain('CLOSE REPORT')
    expect(w.text()).not.toContain('STOP PROCESS')
    // Report tab: served by the Python server, path encoded in the URL
    const tab = w.findAll('.v-tab').find((t) => t.text().includes('HTML RESULT'))
    await tab.trigger('click')
    await flushPromises()
    expect(w.find('iframe').attributes('src'))
      .toBe('http://127.0.0.1:8000/report?path=' + encodeURIComponent('C:\\output\\report_13_11_2026.html'))
    // Closing: back to the settings tabs
    await w.findAll('button').find((b) => b.text().includes('CLOSE REPORT')).trigger('click')
    expect(useState('isExecuting').value).toBe(false)
  })

  it('end without report (stopped, nothing to process): no report tab', async () => {
    const w = await mountSuspended(ProgressView)
    await emit(w, 'completion', { message: 'Process stopped by user', report_path: '' })
    expect(w.text()).toContain('Process stopped by user')
    expect(w.text()).not.toContain('HTML RESULT')
    await emit(w, 'completion', 'Old format: a plain text')
    expect(w.text()).toContain('Old format: a plain text')
    expect(w.text()).not.toContain('HTML RESULT')
  })

  it('STOP button: asks the server to stop, once, and shows it', async () => {
    const w = await mountSuspended(ProgressView)
    await w.findAll('button').find((b) => b.text().includes('STOP PROCESS')).trigger('click')
    await flushPromises()
    expect(fetchMock).toHaveBeenCalledTimes(1)
    expect(fetchMock).toHaveBeenCalledWith('http://127.0.0.1:8000/stop-analysis')
    expect(w.text()).toContain('STOPPING...')
  })

  it('report scrolled up during processing: it no longer scrolls down by itself', async () => {
    const w = await mountSuspended(ProgressView)
    // happy-dom does not compute layout: 200 px high area for 1,000 px of report
    const el = w.find('.v-card-text').element
    let top = 800
    Object.defineProperty(el, 'scrollHeight', { configurable: true, get: () => 1000 })
    Object.defineProperty(el, 'clientHeight', { configurable: true, get: () => 200 })
    Object.defineProperty(el, 'scrollTop', { configurable: true, get: () => top, set: (v) => { top = v } })
    el.scrollTo = vi.fn(({ top: t }) => { top = Math.min(t, 800) })
    const meta = startTask(100)
    await emit(w, 'total_items', meta)

    // At the bottom: the report follows the new lines
    await emit(w, 'progress', progress(meta, 10))
    expect(el.scrollTo).toHaveBeenLastCalledWith({ top: 1000, behavior: 'auto' })
    expect(w.text()).not.toContain('Back to latest')

    // The user scrolls up: no more automatic scrolling, the button appears
    top = 300
    await w.find('.v-card-text').trigger('scroll')
    el.scrollTo.mockClear()
    await emit(w, 'progress', progress(meta, 20))
    await emit(w, 'step', 'A step')
    expect(el.scrollTo).not.toHaveBeenCalled()
    expect(top).toBe(300)
    const back = w.findAll('button').find((b) => b.text().includes('Back to latest'))
    expect(back).toBeTruthy()

    // The button goes back to the bottom and resumes following
    await back.trigger('click')
    await flushPromises()
    expect(top).toBe(800)
    expect(w.text()).not.toContain('Back to latest')
    el.scrollTo.mockClear()
    await emit(w, 'progress', progress(meta, 30))
    expect(el.scrollTo).toHaveBeenCalled()

    // Going back to the bottom by hand also resumes following
    top = 100
    await w.find('.v-card-text').trigger('scroll')
    expect(w.text()).toContain('Back to latest')
    top = 780
    await w.find('.v-card-text').trigger('scroll')
    expect(w.text()).not.toContain('Back to latest')
  })

  it('screen closed: socket disconnected', async () => {
    const w = await mountSuspended(ProgressView)
    w.unmount()
    expect(fake.disconnected).toBe(true)
  })
})

describe('Active progress bar', () => {
  it('step text without the final ":", count, elapsed, remaining and speed', async () => {
    const w = await mountSuspended(ActiveProgress, { props: {
      prefix: 'Removing duplicates:  ', progressPercent: 37.5, counts: '3 of 8 spectra',
      elapsed: '00:00:02.500', eta: '00:00:04', rate: '1.20 spectra/s' } })
    const text = w.text()
    expect(text).toContain('Removing duplicates')
    expect(text).not.toContain('duplicates:')
    expect(text).toContain('37.50%')
    expect(text).toContain('3 of 8 spectra')
    expect(text).toContain('Elapsed: 00:00:02.500')
    expect(text).toContain('ETA: 00:00:04')
    expect(text).toContain('1.20 spectra/s')
  })
})
