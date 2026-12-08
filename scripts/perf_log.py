"""FragHub performance log (temporary, to compare optimizations).

For each processing step (the same as the progress bars), it records:
the step and task names, the number of items processed, the duration, the memory used
(at the end and the maximum during the task) and the average number of busy CPU cores.

At the end of each run, three files are written in the PERF_LOGS subfolder of the output folder
(or in the folder given by the FRAGHUB_PERF_DIR environment variable):
- perf_<date>.csv: one line per task (";" separator, opens directly in Excel);
- perf_<date>.txt: the same table in readable form, with the input files, the parameters and the
  deletion messages;
- historique.csv : one line per run, to compare runs with each other.
Warning: the reset_updates option empties the output folder at the start of the run, so also the logs
of previous runs (the log of the current run is written at the end, so it is kept).

To name a run (e.g. "before-msp-optim"), set the FRAGHUB_PERF_LABEL environment variable.

To remove everything later: delete this file and the lines marked "# PERF_LOG" in FragHub.py.
"""
import os
import threading
import time
from datetime import datetime

try:
    import psutil
    _PROC = psutil.Process()
except Exception:  # psutil missing: durations are kept, without memory or CPU
    psutil = None
    _PROC = None

_SAMPLE_PERIOD = 0.5  # seconds between two memory measurements
_MIN_GAP = 0.2  # idle time between two tasks longer than this appears in the log
_lock = threading.Lock()
_state = None  # current run (None = none)
_init = None  # last loading of the internal databases (done at startup, before the run)


def _rss_mb():
    if _PROC is None:
        return None
    try:
        return _PROC.memory_info().rss / (1024 * 1024)
    except Exception:
        return None


def _peak_mb():
    """Peak memory of the process since it started (Windows: peak_wset; elsewhere: None)."""
    if _PROC is None:
        return None
    try:
        peak = getattr(_PROC.memory_info(), "peak_wset", None)
        return peak / (1024 * 1024) if peak else None
    except Exception:
        return None


def _cpu_s():
    if _PROC is None:
        return None
    try:
        t = _PROC.cpu_times()
        return t.user + t.system
    except Exception:
        return None


class _Task:
    def __init__(self, step, total, prefix, item_type):
        self.step = step
        self.prefix = prefix
        self.item_type = item_type
        self.total = total
        self.last_value = None
        self.progress_events = 0
        self.t0 = time.perf_counter()
        self.cpu0 = _cpu_s()
        self.rss_max = _rss_mb()
        self.t1 = None
        self.rss_end = None
        self.cpu1 = None

    def sample(self):
        rss = _rss_mb()
        if rss is not None and (self.rss_max is None or rss > self.rss_max):
            self.rss_max = rss

    def close(self):
        self.sample()
        self.t1 = time.perf_counter()
        self.rss_end = _rss_mb()
        self.cpu1 = _cpu_s()

    @property
    def duration(self):
        return (self.t1 or time.perf_counter()) - self.t0

    @property
    def cores(self):
        if self.cpu0 is None or self.cpu1 is None or self.duration <= 0:
            return None
        return (self.cpu1 - self.cpu0) / self.duration


class _Run:
    def __init__(self, params):
        self.params = dict(params or {})
        self.started_at = datetime.now()
        self.t0 = time.perf_counter()
        self.rss_start = _rss_mb()
        self.step = ""
        self.tasks = []
        self.current = None
        self.last_end = self.t0  # end of the last task (to spot the time spent between two tasks)
        self.deletions = []
        self.status = None  # last end message received (finished, stopped, error…)
        self.stop = threading.Event()
        self.sampler = threading.Thread(target=self._sample_loop, daemon=True)
        self.sampler.start()

    def _sample_loop(self):
        # Measures memory regularly, to catch the peaks between two progress messages
        while not self.stop.wait(_SAMPLE_PERIOD):
            with _lock:
                if self.current is not None:
                    self.current.sample()

    def close_current(self):
        if self.current is not None:
            self.current.close()
            self.last_end = self.current.t1
            self.current = None

    def new_task(self, total=None, prefix=None, item_type=None):
        self.close_current()
        # Time spent outside any task (copies, memory releases…): recorded too
        gap = time.perf_counter() - self.last_end
        if gap >= _MIN_GAP:
            g = _Task(self.step, None, "(between two tasks)", None)
            g.t0 = self.last_end
            g.cpu0 = None
            g.close()
            self.tasks.append(g)
        self.current = _Task(self.step, total, prefix, item_type)
        self.tasks.append(self.current)


# ---------------------------------------------------------------------------
# Functions called from FragHub.py (each one does nothing if no run is in progress)
# ---------------------------------------------------------------------------

def record_init(duration_s):
    """Loading of the internal databases (at application startup, before the run)."""
    global _init
    _init = (duration_s, _rss_mb())


def start(params):
    global _state
    with _lock:
        if _state is not None:
            _state.stop.set()
        _state = _Run(params)


def on_step(name):
    with _lock:
        if _state is None:
            return
        _state.close_current()
        _state.step = str(name)


# Rust announces each task with three messages (number of items, label, unit), in an order
# that varies between modules, and sometimes with a label alone (e.g. "Writing deletion logs...").
# Rule: a message completes the current task as long as it has received no progress and the
# information is still missing; otherwise it opens a new task.

def _fresh(task):
    return task is not None and task.progress_events == 0


def on_total(total):
    with _lock:
        if _state is None:
            return
        c = _state.current
        if _fresh(c) and c.total is None:
            c.total = total
        else:
            _state.new_task(total=total)


def on_prefix(prefix):
    with _lock:
        if _state is None:
            return
        c = _state.current
        if _fresh(c) and c.prefix is None:
            c.prefix = str(prefix)
        else:
            _state.new_task(prefix=str(prefix))


def on_item_type(item_type):
    with _lock:
        if _state is None:
            return
        c = _state.current
        if _fresh(c) and c.item_type is None:
            c.item_type = str(item_type)
        else:
            _state.new_task(item_type=str(item_type))


def on_progress(value):
    with _lock:
        if _state is None or _state.current is None:
            return
        _state.current.progress_events += 1
        _state.current.last_value = value


def on_deletion(message):
    with _lock:
        if _state is None:
            return
        _state.deletions.append(str(message).strip())


def on_completion(message):
    with _lock:
        if _state is None:
            return
        _state.status = str(message).strip()


def _fmt(v, digits=1):
    if v is None:
        return ""
    return f"{v:.{digits}f}"


def _input_files(params):
    files = []
    for p in params.get("input_directory") or []:
        try:
            size = os.path.getsize(p) / (1024 * 1024)
        except OSError:
            size = None
        files.append((p, size))
    return files


def finish(status=None):
    """Writes the log files. Returns the path of the detailed file (or None)."""
    global _state
    with _lock:
        s = _state
        _state = None
        if s is None:
            return None
        s.stop.set()
        s.close_current()
    try:
        return _write(s, status or s.status or "finished (no end message)")
    except Exception as e:  # the log must never make FragHub fail
        print(f"[PERF_LOG] Could not write the log: {e}")
        return None


def _write(s, status):
    # Log folder: <output folder>/PERF_LOGS (or FRAGHUB_PERF_DIR if it is set,
    # or ~/FragHub_perf_logs if the output folder is unknown or cannot be created)
    out_dir = os.environ.get("FRAGHUB_PERF_DIR")
    if not out_dir and s.params.get("output_directory"):
        out_dir = os.path.join(s.params["output_directory"], "PERF_LOGS")
        try:
            os.makedirs(out_dir, exist_ok=True)
        except OSError:
            out_dir = None
    if not out_dir:
        out_dir = os.path.join(os.path.expanduser("~"), "FragHub_perf_logs")
    os.makedirs(out_dir, exist_ok=True)
    label = os.environ.get("FRAGHUB_PERF_LABEL", "").strip()
    stamp = s.started_at.strftime("%Y%m%d-%H%M%S")
    base = f"perf_{stamp}" + (f"_{label}" if label else "")
    total_s = time.perf_counter() - s.t0
    rss_max = max([t.rss_max for t in s.tasks if t.rss_max is not None] or [0]) or None
    peak = _peak_mb()
    files = _input_files(s.params)
    input_mb = sum(sz for _, sz in files if sz)

    # --- Detailed CSV: one line per task ---
    header = ["n", "step", "task", "n_items", "unit", "processed", "start_s", "duration_s",
              "rss_end_mb", "rss_max_mb", "avg_cpu_cores"]
    rows = []
    if _init is not None:
        rows.append(["0", "Startup", "Loading the internal databases (at app launch)", "", "", "",
                     "", _fmt(_init[0], 2), _fmt(_init[1], 0), "", ""])
    for i, t in enumerate(s.tasks, 1):
        rows.append([str(i), t.step, (t.prefix or "").rstrip(":").strip(), "" if t.total is None else str(t.total), t.item_type or "",
                     "" if t.last_value is None else str(t.last_value),
                     _fmt(t.t0 - s.t0, 2), _fmt(t.duration, 2), _fmt(t.rss_end, 0), _fmt(t.rss_max, 0),
                     _fmt(t.cores, 1)])

    def csv_line(values):
        return ";".join('"' + v.replace('"', '""') + '"' if (";" in v or '"' in v) else v for v in values)

    def decimal_comma(row, numeric_cols):
        # Decimal comma in the numeric columns: a French-language Excel then reads real numbers
        return [v.replace(".", ",") if i in numeric_cols else v for i, v in enumerate(row)]

    csv_path = os.path.join(out_dir, base + ".csv")
    with open(csv_path, "w", encoding="utf-8-sig", newline="") as f:  # utf-8-sig: accents shown correctly in Excel
        f.write("\r\n".join(csv_line(r) for r in [header] + [decimal_comma(r, {6, 7, 8, 9, 10}) for r in rows]) + "\r\n")

    # --- Readable text ---
    lines = [
        f"FragHub — performance log",
        f"Date      : {s.started_at:%Y-%m-%d %H:%M:%S}" + (f"   (run \"{label}\")" if label else ""),
        f"Status    : {status}",
        f"Duration  : {total_s:.1f} s",
        f"Memory    : max during the run {_fmt(rss_max, 0)} MB"
        + (f", process peak since it started {_fmt(peak, 0)} MB" if peak else ""),
        f"Input     : {len(files)} file(s), {input_mb:.0f} MB",
    ]
    for p, sz in files:
        lines.append(f"            {os.path.basename(p)} ({_fmt(sz, 0)} MB)")
    lines.append(f"Output    : {s.params.get('output_directory', '')}")
    params = {k: v for k, v in s.params.items() if k not in ("input_directory", "input_db_names", "output_directory")}
    lines.append("Parameters: " + ", ".join(f"{k}={v}" for k, v in sorted(params.items())))
    lines.append("")
    widths = [max(len(r[c]) for r in [header] + rows) for c in range(len(header))]
    widths[2] = min(widths[2], 60)
    for r in [header] + rows:
        cells = [r[c][:widths[c]].ljust(widths[c]) if c in (1, 2, 4) else r[c].rjust(widths[c]) for c in range(len(r))]
        lines.append("  ".join(cells))
    if s.deletions:
        lines.append("")
        lines.append("Deletion messages:")
        lines.extend("  " + d for d in s.deletions)
    txt_path = os.path.join(out_dir, base + ".txt")
    with open(txt_path, "w", encoding="utf-8") as f:
        f.write("\n".join(lines) + "\n")

    # --- History: one line per run ---
    hist_path = os.path.join(out_dir, "historique.csv")
    hist_header = ["date", "label", "status", "total_duration_s", "rss_max_mb", "n_files", "input_mb", "detail"]
    new = not os.path.exists(hist_path)
    with open(hist_path, "a", encoding="utf-8-sig" if new else "utf-8", newline="") as f:
        if new:
            f.write(csv_line(hist_header) + "\r\n")
        f.write(csv_line(decimal_comma([f"{s.started_at:%Y-%m-%d %H:%M:%S}", label, status, _fmt(total_s, 1), _fmt(rss_max, 0),
                             str(len(files)), _fmt(input_mb, 0), base + ".csv"], {3, 4, 6})) + "\r\n")

    print(f"[PERF_LOG] Log written: {txt_path}")
    return txt_path
