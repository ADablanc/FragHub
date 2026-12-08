// Progress bar texts (progress screen). Same layout as the command line
// (scripts/progress_format.py).
//
// Unit sent by the engine with each task (item_type):
// - 'bytes': reading a file; progress and total in bytes, shown in MB or GB, speed in MB/s or GB/s;
// - writing steps: progress in spectra (exact percentage and remaining time), with the bytes written next to it
//   (`bytes` field of the message), shown in MB or GB, speed in MB/s or GB/s;
// - anything else ('spectra', 'molecules'...): number of items and items per second.
// Decimal units: 1 MB = 1,000,000 bytes, 1 GB = 1,000,000,000 bytes (like the Zenodo sizes).

const MB = 1e6
const GB = 1e9

/** Display unit of a size: GB from 1 GB, MB otherwise */
export function sizeUnit(totalBytes) {
  return totalBytes >= GB ? 'GB' : 'MB'
}

const number = (x, decimals) => x.toLocaleString('en-US', { minimumFractionDigits: decimals, maximumFractionDigits: decimals })

/** Size in the given unit (chosen from the size if missing): "350.2 MB", "1.42 GB" */
export function formatSize(bytes, unit = sizeUnit(bytes)) {
  return unit === 'GB' ? `${number(bytes / GB, 2)} GB` : `${number(bytes / MB, 1)} MB`
}

/** Rate: "120.4 MB/s", "1.35 GB/s" */
export function formatRate(bytesPerSecond) {
  return `${formatSize(bytesPerSecond)}/s`
}

/**
 * Texts of a bar: { counts, rate }. `current` / `total` in the task unit, `elapsedSec` in seconds,
 * `writtenBytes`: bytes written (writing steps), otherwise null.
 */
export function progressTexts({ current, total, itemType, elapsedSec, writtenBytes = null }) {
  const perSecond = (x) => (elapsedSec > 0 ? x / elapsedSec : 0)
  if (itemType === 'bytes') {
    const unit = sizeUnit(total)
    const done = formatSize(current, unit).slice(0, -3)
    return { counts: `${done} of ${formatSize(total, unit)}`, rate: formatRate(perSecond(current)) }
  }
  const counts = `${current} of ${total} ${itemType}`
  if (writtenBytes !== null && writtenBytes !== undefined) {
    return { counts: `${counts} | ${formatSize(writtenBytes)} written`, rate: formatRate(perSecond(writtenBytes)) }
  }
  return { counts, rate: `${perSecond(current).toFixed(2)} ${itemType}/s` }
}
