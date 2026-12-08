# -*- coding: utf-8 -*-
"""
Command-line progress bar texts (same layout as the interface,
GUI/app/utils/progress_format.js).

Units sent by the Rust engine with each task (item_type):
- "bytes": reading a file; the progress and the total are bytes, shown in MB or GB and in MB/s or GB/s;
- writing the outputs: the progress counts spectra (exact percentage and remaining time) and comes with a
  second number, the bytes written, shown in MB or GB and in MB/s or GB/s;
- anything else ("spectra", "molecules"...): number of items and items per second, as before.
Decimal units: 1 MB = 1,000,000 bytes, 1 GB = 1,000,000,000 bytes (like the sizes shown by Zenodo).
"""
MB = 1_000_000
GB = 1_000_000_000


def size_unit(total_bytes):
    """Display unit of a size: GB from 1 GB upward, MB otherwise."""
    return "GB" if total_bytes >= GB else "MB"


def format_size(n_bytes, unit=None):
    """Size in the given unit (chosen from the size if missing): "350.2 MB", "1.42 GB"."""
    unit = unit or size_unit(n_bytes)
    return "{:,.2f} GB".format(n_bytes / GB) if unit == "GB" else "{:,.1f} MB".format(n_bytes / MB)


def format_rate(bytes_per_second):
    """Rate: "120.4 MB/s", "1.35 GB/s"."""
    return format_size(bytes_per_second) + "/s"


def progress_texts(current, total, item_type, elapsed, written_bytes=None):
    """
    (amount, speed) of a progress bar: `current` / `total` in the unit of the task, `elapsed` in
    seconds, `written_bytes`: bytes written (writing steps), otherwise None.
    """
    if item_type == "bytes":
        unit = size_unit(total)
        counts = "%s of %s" % (format_size(current, unit)[:-3], format_size(total, unit))
        rate = format_rate(current / elapsed) if elapsed > 0 else format_rate(0)
        return counts, rate
    counts = "%s of %s %s" % (current, total, item_type)
    if written_bytes is not None:
        counts += " | %s written" % format_size(written_bytes)
        rate = format_rate(written_bytes / elapsed) if elapsed > 0 else format_rate(0)
        return counts, rate
    speed = current / elapsed if elapsed > 0 else 0
    return counts, "%.1f %s/s" % (speed, item_type)
