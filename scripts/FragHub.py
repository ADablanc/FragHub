import asyncio
import socketio
import uvicorn
import multiprocessing
import threading
import traceback
import mzspeclib_converter
import time
from contextlib import asynccontextmanager
from fastapi import FastAPI, BackgroundTasks, HTTPException
from fastapi.responses import FileResponse
from fastapi.middleware.cors import CORSMiddleware
from pydantic import BaseModel, Field, ConfigDict

import sys
import os

# Windows, development mode: the Rust engine uses the RDKit C++ DLLs (installed with mamba
# in ~/rdkit_cpp or in the folder given by RDKIT_PREFIX). Since Python 3.8, PATH is no longer
# used to find the DLLs of a compiled module: the folder has to be given explicitly.
# (In the PyInstaller executable, the DLLs are copied next to the module: nothing to do.)
if sys.platform == 'win32' and not getattr(sys, 'frozen', False):
    _rdkit_bin = os.path.join(os.environ.get('RDKIT_PREFIX') or os.path.join(os.path.expanduser('~'), 'rdkit_cpp'), 'Library', 'bin')
    if os.path.isdir(_rdkit_bin):
        os.add_dll_directory(_rdkit_bin)

import fraghub_rust
import progress_format  # command-line progress bar texts (MB/s, GB/s...)
import database_name  # database name guessed from the file name (command line)
# import perf_log  # PERF_LOG: temporary performance log (see perf_log.py)
import internal_database  # internal molecule database: downloaded from Zenodo if it is not on disk

parameters_dict = {}

if getattr(sys, 'frozen', False):
    BASE_DIR = sys._MEIPASS
else:
    BASE_DIR = os.path.abspath(os.path.join(os.path.dirname(__file__), ".."))


is_cli_mode = "--cli" in sys.argv
is_quiet_mode = "--quiet" in sys.argv

# Command line whose output is redirected (file, "| Tee-Object"...): Python would write in the local Windows
# encoding (cp1252), which lacks the progress bar characters (▶, █): the run stopped on a
# "charmap" error. Redirected output is written in UTF-8; a character that cannot be encoded is replaced.
if is_cli_mode:
    for _stream in (sys.stdout, sys.stderr):
        if _stream is not None and hasattr(_stream, "reconfigure") and not _stream.isatty():
            _stream.reconfigure(encoding="utf-8", errors="replace")
# On Windows (and in the executable), every process of the mzSpecLib conversion re-reads this file
# at startup: the banner and the log redirection must only happen in the main process
# (otherwise the banner is repeated and every process empties fraghub_debug.txt).
is_main_process = multiprocessing.current_process().name == "MainProcess"

# Forced redirection of standard output and error to a file (ONLY when packaged with PyInstaller)
if getattr(sys, 'frozen', False) and not is_cli_mode and is_main_process:
    log_path = os.path.join(os.path.expanduser("~"), "fraghub_debug.txt")
    sys.stdout = open(log_path, 'w')
    sys.stderr = sys.stdout

if not is_quiet_mode and is_main_process:
    print(f"--- Starting FragHub ---")
    print(f"CWD: {os.getcwd()}")
    print(f"sys.argv: {sys.argv}")

# Global variables
loop = None
last_emit_time = 0
EMIT_THROTTLE = 0.05  # 20 ms for maximum smoothness

# Socket.IO and FastAPI configuration
# Longer ping_timeout: the Rust engine sometimes holds the Python lock (GIL) for several tens of seconds,
# which stops the server from answering pings. With the default value (20 s), the interface thought the
# connection was dead, reconnected, and the messages sent during the outage were lost.
sio = socketio.AsyncServer(async_mode='asgi', cors_allowed_origins='*', ping_interval=25, ping_timeout=300)

@asynccontextmanager
async def lifespan(app: FastAPI):
    global loop
    try:
        loop = asyncio.get_running_loop()
    except RuntimeError:
        loop = asyncio.get_event_loop()
    yield

app = FastAPI(lifespan=lifespan)
app.add_middleware(CORSMiddleware, allow_origins=["*"], allow_methods=["*"], allow_headers=["*"])

socket_app = socketio.ASGIApp(sio, other_asgi_app=app)

class FragHubParams(BaseModel):
    input_directory: list
    input_db_names: dict = Field(default_factory=dict)
    output_directory: str
    normalize_intensity: float
    remove_peak_above_precursormz: float
    check_minimum_peak_requiered: float
    check_minimum_peak_requiered_n_peaks: float
    reduce_peak_list: float
    reduce_peak_list_max_peaks: float
    remove_spectrum_under_entropy_score: float
    remove_spectrum_under_entropy_score_value: float
    keep_mz_in_range: float
    keep_mz_in_range_from_mz: float
    keep_mz_in_range_to_mz: float
    check_minimum_of_high_peaks_requiered: float
    check_minimum_of_high_peaks_requiered_intensity_percent: float
    check_minimum_of_high_peaks_requiered_no_peaks: float
    # Default 1.0: a client that does not send them keeps these filters on, as before these settings
    low_resolution_ms2: float = 1.0
    ms2_chemical_crash_test: float = 1.0
    calculate_de_novo: float
    de_novo_ppm_tolerance: float
    csv: float
    msp: float
    json_enabled: float = Field(alias='json')
    mzspeclib_json: float = Field(alias='mzspeclib_json', default=1.0)
    reset_updates: float
    # # Performance log (PERF_LOGS): 1.0 = written, 0.0 = not written (default). Ignored by the Rust engine.
    # write_perf_logs: float = 0.0

    model_config = ConfigDict(populate_by_name=True)

def emit_to_frontend(event, data):
    global loop, last_emit_time

    # Throttling ONLY on progress — all the other events
    # (total_items, prefix, step, completion, deletion…) always go through.
    # Throttling total_items caused lost resets → bar jumping to 100%.
    if event == 'progress':
        current_time = time.time()
        if (current_time - last_emit_time) < EMIT_THROTTLE:
            return
        last_emit_time = current_time

    if loop:
        try:
            asyncio.run_coroutine_threadsafe(sio.emit(event, data), loop)
        except Exception:
            pass

# --- CALLBACKS ---
current_total_items = 0  # <-- New global variable

# State of the current task, sent back with EVERY progress message.
# If a 'total_items' / 'prefix' / 'item_type' message is lost (socket reconnection), the interface
# still finds the right task, its label, its total and its start time.
task_state = {'task': 0, 'total': 0, 'prefix': '', 'item_type': 'items', 'started': 0}

def task_meta():
    return dict(task_state)

def progress_callback(*args):
    global last_emit_time, current_total_items
    if global_stop_flag:
        raise Exception("Process stopped by user.")
    if args:
        # perf_log.on_progress(args[0])  # PERF_LOG
        # When 100% is reached, reset the timer to FORCE the send
        if args[0] >= current_total_items:
            last_emit_time = 0

        message = {'value': args[0], **task_meta()}
        # Writing steps: the engine also sends the bytes written (shown in MB / GB and MB/s / GB/s)
        if len(args) > 1:
            message['bytes'] = args[1]
        emit_to_frontend('progress', message)

def total_items_callback(*args):
    global last_emit_time, current_total_items
    last_emit_time = 0
    if args:
        # perf_log.on_total(args[0])  # PERF_LOG
        current_total_items = args[0]  # <-- Store the maximum
        task_state['task'] += 1
        task_state['total'] = args[0]
        task_state['started'] = time.time() * 1000  # ms, same clock as Date.now() on the interface side
        emit_to_frontend('total_items', task_meta())

def prefix_callback(*args):
    global last_emit_time
    last_emit_time = 0
    if args:
        # perf_log.on_prefix(args[0])  # PERF_LOG
        task_state['prefix'] = args[0]
        emit_to_frontend('prefix', args[0])

def item_type_callback(*args):
    if args:
        # perf_log.on_item_type(args[0])  # PERF_LOG
        task_state['item_type'] = args[0]
        emit_to_frontend('item_type', args[0])

def step_callback(*args):
    if args:
        # perf_log.on_step(args[0])  # PERF_LOG
        emit_to_frontend('step', args[0])

def deletion_callback(*args):
    if args:
        # perf_log.on_deletion(args[0])  # PERF_LOG
        emit_to_frontend('deletion', args[0])

def completion_callback(*args):
    if args:
        # perf_log.on_completion(args[0])  # PERF_LOG
        if len(args) > 1:
            emit_to_frontend('completion', {'message': args[0], 'report_path': args[1]})
        else:
            emit_to_frontend('completion', {'message': args[0], 'report_path': None})

# --- STOP HANDLING ---
global_stop_flag = False
def get_stop_flag(): return global_stop_flag

@app.get("/stop-analysis")
async def stop_analysis():
    global global_stop_flag
    global_stop_flag = True
    # Shared flag of the Rust engine, checked by all its loops: stops in less than a second, and the
    # output folder is restored as it was before the run (src/stop.rs, src/output_guard.rs)
    fraghub_rust.request_stop()
    return {"status": "stopped"}

@app.get("/health")
async def health_check():
    return {"status": "ok"}

@app.get("/report")
async def get_report(path: str):
    if os.path.exists(path):
        return FileResponse(path)
    return {"error": "Report not found"}

# --- INTERNAL DATABASE: download on first start, followed by the startup screen ---
# state: "idle" (not checked yet), "downloading", "ready" or "error". message: text to display.
database_status = {"state": "idle", "percent": 0.0, "message": ""}
database_status_lock = threading.Lock()

def _database_progress(phase, done, total):
    if phase == "download":
        percent = 100.0 * done / total if total else 0.0
        database_status.update(percent=percent, message="Downloading molecule database… %d %% of %.1f GB" % (percent, total / 1e9))
    elif phase == "verify":
        database_status.update(percent=100.0, message="Checking the downloaded database…")
    else:
        database_status.update(percent=100.0, message="Installing the molecule database…")

def _prepare_database():
    """Separate thread: downloads the missing internal database, and records the state for /database-status."""
    try:
        internal_database.ensure_internal_database(BASE_DIR, progress=_database_progress)
        database_status.update(state="ready", message="")
    except internal_database.InternalDatabaseError as e:
        print(str(e), flush=True)   # full message (cause, link to install it by hand) in the console
        database_status.update(state="error", message="Database download failed. Check your connection and restart FragHub.")

@app.get("/database-status")
async def get_database_status():
    """
    State of the internal database. On the first call, starts its download if it is not on disk
    (source code without the database; the installed executable already contains it) and answers at once: the
    startup screen polls this address until "ready" before requesting /init-data.
    """
    with database_status_lock:
        if database_status["state"] == "idle":
            try:
                # Missing, or previous published version (new FragHub version): downloaded with progress
                state = internal_database.local_state(BASE_DIR, internal_database.read_reference(BASE_DIR))
                missing = state in ("absente", "ancienne")
            except internal_database.InternalDatabaseError as e:
                print(str(e), flush=True)
                database_status.update(state="error", message="Database reference file unreadable. Please reinstall FragHub.")
            else:
                if missing:
                    database_status.update(state="downloading", message="Downloading molecule database…" if state == "absente"
                                           else "Updating molecule database to the new version…")
                    threading.Thread(target=_prepare_database, daemon=True).start()
                else:
                    database_status.update(state="ready")
    return dict(database_status)

@app.get("/init-data")
async def init_data():
    if database_status["state"] == "downloading":
        raise HTTPException(status_code=503, detail="Database download in progress.")
    # Internal database missing (source code without the database) or previous published version: downloaded here, in a separate thread so the server
    # keeps answering meanwhile. If it is already there, the call only compares sizes.
    # Already done by /database-status ("ready"): not redone here. Otherwise, an update that has just failed
    # (old database kept) would be retried at once, with its minutes of waiting.
    if database_status["state"] != "ready":
        try:
            await asyncio.to_thread(internal_database.ensure_internal_database, BASE_DIR)
        except internal_database.InternalDatabaseError as e:
            print(str(e), flush=True)
            raise HTTPException(status_code=503, detail=str(e))
    # perf_t0 = time.perf_counter()  # PERF_LOG
    fraghub_rust.load_internal_databases(BASE_DIR)
    # perf_log.record_init(time.perf_counter() - perf_t0)  # PERF_LOG
    return {"status": "loaded"}

# --- EXECUTION ---
def execute_main_safely():
    try:
        # We need to capture the completion data from Rust so it doesn't close the GUI early
        rust_completion_data = None
        def proxy_completion_callback(msg, report_path=""):
            nonlocal rust_completion_data
            rust_completion_data = (msg, report_path)

        # mzSpecLib output: the Rust engine sends the spectra in batches to this object, which writes them
        # with the mzspeclib library (in parallel), during the output writing step
        mzspeclib_sink = None
        if parameters_dict.get("mzspeclib_json", 0.0) == 1.0:
            mzspeclib_sink = mzspeclib_converter.MzSpecLibSink()

        # Direct call of the Rust function
        try:
            fraghub_rust.main_orchestrator(
                parameters_dict,
                progress_callback,
                total_items_callback,
                prefix_callback,
                item_type_callback,
                step_callback,
                proxy_completion_callback,
                deletion_callback,
                get_stop_flag,
                mzspeclib_sink=mzspeclib_sink
            )
        finally:
            if mzspeclib_sink is not None:
                mzspeclib_sink.close(terminate=True)
        
        # If the user clicked stop or there was an early error in Rust
        if rust_completion_data and rust_completion_data[0] == "Process stopped by user":
            if completion_callback:
                completion_callback(rust_completion_data[0], rust_completion_data[1])
            return

        # Once everything is done, send the real end of process to the GUI
        if completion_callback and rust_completion_data:
            completion_callback(rust_completion_data[0], rust_completion_data[1])

    except Exception as e:
        # Handling of the user interruption specified in Rust
        if str(e) == "Process stopped by user.":
            if deletion_callback:
                deletion_callback("\n-- PROCESS INTERRUPTED BY USER --")
            if completion_callback:
                completion_callback("Process stopped by user.")
        else:
            traceback.print_exc()
            if completion_callback:
                completion_callback(f"Error: {str(e)}")

# Performance log (PERF_LOG) disabled: no file is written. Uncomment to re-enable it.
# def execute_main_safely_with_perf_log():  # PERF_LOG
    # # "Write perf logs" switch of the Projects tab: without it, no log is written
    # # (the perf_log.on_* functions do nothing until a run has been started with perf_log.start).
    # if parameters_dict.get("write_perf_logs", 0.0) != 1.0:  # PERF_LOG
        # execute_main_safely()
        # return
    # perf_log.start(parameters_dict)  # PERF_LOG
    # try:  # PERF_LOG
        # execute_main_safely()  # PERF_LOG
    # finally:  # PERF_LOG
        # perf_log.finish()  # PERF_LOG

@app.post("/run-analysis")
async def run_analysis(params: FragHubParams, background_tasks: BackgroundTasks):
    global global_stop_flag
    global_stop_flag = False
    params_data = params.model_dump(by_alias=True)
    for key, value in params_data.items():
        parameters_dict[key] = value
    background_tasks.add_task(execute_main_safely)
    return {"status": "started"}

if __name__ == "__main__":
    multiprocessing.freeze_support()
    
    if is_cli_mode:
        import argparse
        parser = argparse.ArgumentParser(description="FragHub CLI Mode")
        parser.add_argument("--cli", action="store_true", help="Enable CLI mode")
        parser.add_argument("--quiet", action="store_true", help="Silence all progress bars and only print final success and total time")
        parser.add_argument("--input_directory", nargs='+', required=True, help="List of input files/directories")
        parser.add_argument("--output_directory", type=str, required=True, help="Output directory path")
        
        # On/off filters (yes/no)
        parser.add_argument("--normalize_intensity", type=str, choices=['yes', 'no'], default='yes')
        parser.add_argument("--remove_peak_above_precursormz", type=str, choices=['yes', 'no'], default='yes')
        parser.add_argument("--check_minimum_peak_requiered", type=str, choices=['yes', 'no'], default='yes')
        parser.add_argument("--reduce_peak_list", type=str, choices=['yes', 'no'], default='yes')
        parser.add_argument("--remove_spectrum_under_entropy_score", type=str, choices=['yes', 'no'], default='yes')
        parser.add_argument("--keep_mz_in_range", type=str, choices=['yes', 'no'], default='yes')
        parser.add_argument("--check_minimum_of_high_peaks_requiered", type=str, choices=['yes', 'no'], default='yes')
        parser.add_argument("--low_resolution_ms2", type=str, choices=['yes', 'no'], default='yes')
        parser.add_argument("--ms2_chemical_crash_test", type=str, choices=['yes', 'no'], default='yes')
        parser.add_argument("--calculate_de_novo", type=str, choices=['yes', 'no'], default='no')
        parser.add_argument("--csv", type=str, choices=['yes', 'no'], default='yes')
        parser.add_argument("--msp", type=str, choices=['yes', 'no'], default='yes')
        parser.add_argument("--json", type=str, choices=['yes', 'no'], default='yes')
        parser.add_argument("--mzspeclib_json", type=str, choices=['yes', 'no'], default='yes')
        parser.add_argument("--reset_updates", type=str, choices=['yes', 'no'], default='no')
        # parser.add_argument("--write_perf_logs", type=str, choices=['yes', 'no'], default='no',
                            # help="Write a performance log in <output_directory>/PERF_LOGS (default: no, as in the GUI)")
        
        # Numeric values (thresholds, tolerances)
        parser.add_argument("--check_minimum_peak_requiered_n_peaks", type=float, default=3.0)
        parser.add_argument("--reduce_peak_list_max_peaks", type=float, default=500.0)
        parser.add_argument("--remove_spectrum_under_entropy_score_value", type=float, default=0.5)
        parser.add_argument("--keep_mz_in_range_from_mz", type=float, default=50.0)
        parser.add_argument("--keep_mz_in_range_to_mz", type=float, default=2000.0)
        parser.add_argument("--check_minimum_of_high_peaks_requiered_intensity_percent", type=float, default=5.0)
        parser.add_argument("--check_minimum_of_high_peaks_requiered_no_peaks", type=float, default=2.0)
        parser.add_argument("--de_novo_ppm_tolerance", type=float, default=10.0)
        
        args = parser.parse_args()
        
        # Smart path resolution (files and folders)
        resolved_files = []
        for path in args.input_directory:
            if os.path.isfile(path):
                resolved_files.append(os.path.abspath(path))
            elif os.path.isdir(path):
                # Walks all subfolders looking for valid files
                for root, _, files in os.walk(path):
                    for file in files:
                        if file.lower().endswith(('.msp', '.mgf', '.csv', '.json', '.jsonl')):
                            resolved_files.append(os.path.abspath(os.path.join(root, file)))
            else:
                print(f"[WARNING] The specified path does not exist: {path}")

        if not resolved_files:
            print("\n[ERROR] No valid MS file (.msp, .mgf, .csv, .json, .jsonl) found in the specified paths.")
            sys.exit(1)
            
        # Fill parameters_dict with the resolved files and convert yes/no
        args_dict = vars(args)
        
        # Transparent yes/no to 1.0/0.0 conversion for Rust
        yes_no_keys = [
            'normalize_intensity', 'remove_peak_above_precursormz', 'check_minimum_peak_requiered',
            'reduce_peak_list', 'remove_spectrum_under_entropy_score', 'keep_mz_in_range',
            'check_minimum_of_high_peaks_requiered', 'low_resolution_ms2', 'ms2_chemical_crash_test', 'calculate_de_novo', 'csv', 'msp', 'json', 'mzspeclib_json', 'reset_updates'
        ]
        for key in yes_no_keys:
            args_dict[key] = 1.0 if args_dict[key] == 'yes' else 0.0
            
        args_dict['input_directory'] = resolved_files
        # Database name of each file, guessed from its name as in the INPUT tab of the interface
        # ("Unknown" if nothing is recognized). Before, all command-line spectra were "Unknown".
        args_dict['input_db_names'] = {f: database_name.guess_database_name(f) for f in resolved_files}
        parameters_dict.update(args_dict)
        
        if not args.quiet:
            print("\n========================================")
            print("          FragHub CLI Mode Active          ")
            print("========================================\n")
        
        # Internal database missing (source code without the database) or previous version: downloaded from Zenodo before loading
        try:
            internal_database.ensure_internal_database(BASE_DIR)
        except internal_database.InternalDatabaseError as e:
            print(str(e), file=sys.stderr)
            sys.exit(1)

        # Initial loading of the databases
        # perf_t0 = time.perf_counter()  # PERF_LOG
        fraghub_rust.load_internal_databases(BASE_DIR)
        # perf_log.record_init(time.perf_counter() - perf_t0)  # PERF_LOG
        
        global_start_time = time.time()
        
        # Variables for the console progress bar
        cli_total_items = [0]
        cli_current_prefix = [""]
        cli_start_time = [0.0]
        
        cli_item_type = ["items"]

        def cli_progress_callback(*cb_args):
            # if cb_args: perf_log.on_progress(cb_args[0])  # PERF_LOG
            if args.quiet or not cb_args: return
            val = cb_args[0]
            written = cb_args[1] if len(cb_args) > 1 else None  # bytes written (writing steps)
            total = cli_total_items[0]
            start_t = cli_start_time[0]
            if total > 0:
                percent = min(val / total, 1.0)
                bar_length = 30
                filled_length = int(bar_length * percent)
                bar = '█' * filled_length + '░' * (bar_length - filled_length)
                
                # Time and speed calculations
                elapsed = time.time() - start_t
                speed = val / elapsed if elapsed > 0 else 0
                remaining = (total - val) / speed if speed > 0 else 0
                counts, rate = progress_format.progress_texts(val, total, cli_item_type[0], elapsed, written)
                
                def format_time(seconds):
                    if seconds == float('inf') or seconds < 0: return "--:--"
                    m, s = divmod(int(seconds), 60)
                    h, m = divmod(m, 60)
                    if h > 0: return f"{h:02d}:{m:02d}:{s:02d}"
                    return f"{m:02d}:{s:02d}"
                
                # ANSI colors (light blue = running, green = done)
                color = '\033[96m' if val < total else '\033[92m'
                reset = '\033[0m'
                
                stats = f"[{format_time(elapsed)} < {format_time(remaining)}, {rate}]"
                
                # \033[K clears the rest of the line to avoid visual artifacts
                print(f"\r  {color}[{bar}]{reset} {percent*100:.1f}% | {counts} {stats}\033[K", end="", flush=True)
                if val >= total:
                    print() # New line at 100%
                    
        def cli_total_items_callback(*cb_args):
            # if cb_args: perf_log.on_total(cb_args[0])  # PERF_LOG
            if cb_args:
                cli_total_items[0] = cb_args[0]
                cli_start_time[0] = time.time() # Reset the timer at the start of each step
            
        def cli_prefix_callback(*cb_args):
            # if cb_args: perf_log.on_prefix(cb_args[0])  # PERF_LOG
            if args.quiet or not cb_args: return
            prefix = cb_args[0]
            cli_current_prefix[0] = prefix
            # Task arrow and text in white/gray
            print(f"\n\033[1;37m▶ {prefix}\033[0m")
            
        def cli_item_type_callback(*cb_args):
            if cb_args:
                # perf_log.on_item_type(cb_args[0])  # PERF_LOG
                cli_item_type[0] = str(cb_args[0])  # bar unit: bytes (MB/s) or items
            
        def cli_step_callback(*cb_args):
            # if cb_args: perf_log.on_step(cb_args[0])  # PERF_LOG
            if args.quiet or not cb_args: return
            step = cb_args[0]
            # Main step in bold yellow
            print(f"\n\033[1;33m=== {step} ===\033[0m")
            
        def cli_completion_callback(*cb_args):
            # if cb_args: perf_log.on_completion(cb_args[0])  # PERF_LOG
            if args.quiet or not cb_args: return
            msg = cb_args[0]
            # End message in green
            print(f"\n\033[1;32m✔ {msg}\033[0m\n")
            
        def cli_deletion_callback(*cb_args):
            # if cb_args: perf_log.on_deletion(cb_args[0])  # PERF_LOG
            if args.quiet or not cb_args: return
            msg = cb_args[0]
            # Deletion reports in red/orange
            print(f"\033[38;5;208m[REPORT] {msg}\033[0m")
            
        def cli_get_stop_flag():
            return False # No UI interruption in CLI mode (the user will press Ctrl+C)

        with_mzspeclib = parameters_dict.get("mzspeclib_json", 0.0) == 1.0

        # # Performance log only with --write_perf_logs yes (like the switch of the Projects tab).
        # # Otherwise perf_log is not started: its functions do nothing and finish() writes no file.
        # if parameters_dict.get("write_perf_logs", 0.0) == 1.0:  # PERF_LOG
            # perf_log.start(parameters_dict)  # PERF_LOG
        # mzSpecLib output, as in the interface (execute_main_safely): the Rust engine sends the spectra
        # to this object, which writes <output_directory>/mzSpecLib during the output writing step.
        mzspeclib_sink = mzspeclib_converter.MzSpecLibSink() if with_mzspeclib else None
        # Ctrl+C: clean stop by the Rust engine (output folder restored as before the run); a second Ctrl+C
        # quits at once. Before, Ctrl+C was only seen when the engine returned to Python.
        fraghub_rust.install_ctrl_c_handler()
        try:
            # Run the orchestrator synchronously in the main thread
            fraghub_rust.main_orchestrator(
                parameters_dict,
                cli_progress_callback,
                cli_total_items_callback,
                cli_prefix_callback,
                cli_item_type_callback,
                cli_step_callback,
                cli_completion_callback,
                cli_deletion_callback,
                cli_get_stop_flag,
                mzspeclib_sink=mzspeclib_sink
            )
        except Exception as e:
            if str(e) == "Process stopped by user.":
                print("\n[STOP] Processing stopped: the output folder has been restored as it was before the run.")
                # perf_log.finish("Stopped by the user")  # PERF_LOG
                sys.exit(130)
            print(f"\n[ERROR] An error occurred: {e}")
            # perf_log.finish(f"Error: {e}")  # PERF_LOG
            sys.exit(1)
        finally:
            if mzspeclib_sink is not None:
                mzspeclib_sink.close(terminate=True)

        # perf_log.finish()  # PERF_LOG
            
        # Compute and display the total time
        total_time = time.time() - global_start_time
        def format_total(seconds):
            m, s = divmod(int(seconds), 60)
            h, m = divmod(m, 60)
            if h > 0: return f"{h}h {m}m {s}s"
            if m > 0: return f"{m}m {s}s"
            return f"{s}s"
            
        if args.quiet:
            print(f"FragHub processed successfully in {format_total(total_time)}.")
        else:
            print(f"\n\033[1;32m★ All tasks completed successfully in {format_total(total_time)} ★\033[0m\n")
            
        sys.exit(0)
    else:
        # Normal GUI launch (FastAPI / Uvicorn / WebSockets)
        uvicorn.run(socket_app, host="127.0.0.1", port=8000)