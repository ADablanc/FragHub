// Helpers shared by the interface tests (see TESTS.md, "Interface").
import { useState } from '#imports'

// Default interface settings: those of app.vue (copied here so that the tests do not depend on the order
// in which the components are mounted). tests/test_interface.py checks, on the Python side, that app.vue does give these
// values, and that they are the same as those of the command line.
export const DEFAULTS = {
  input_directory: [],
  output_directory: '',
  normalize_intensity: 1.0,
  remove_peak_above_precursormz: 1.0,
  check_minimum_peak_requiered: 1.0,
  check_minimum_peak_requiered_n_peaks: 3.0,
  reduce_peak_list: 1.0,
  reduce_peak_list_max_peaks: 500.0,
  remove_spectrum_under_entropy_score: 1.0,
  remove_spectrum_under_entropy_score_value: 0.5,
  keep_mz_in_range: 1.0,
  keep_mz_in_range_from_mz: 50.0,
  keep_mz_in_range_to_mz: 2000.0,
  check_minimum_of_high_peaks_requiered: 1.0,
  check_minimum_of_high_peaks_requiered_intensity_percent: 5.0,
  check_minimum_of_high_peaks_requiered_no_peaks: 2.0,
  low_resolution_ms2: 1.0,
  ms2_chemical_crash_test: 1.0,
  calculate_de_novo: 0.0,
  de_novo_ppm_tolerance: 10.0,
  csv: 1.0,
  msp: 1.0,
  json: 1.0,
  mzspeclib_json: 1.0,
  reset_updates: 0.0,
}

/** Resets the shared settings (useState('parameters')) to a known value before each test, and returns them. */
export function resetParameters(values = DEFAULTS) {
  const parameters = useState('parameters', () => ({}))
  parameters.value = JSON.parse(JSON.stringify(values))
  return parameters
}

/** Empty settings: each tab must then set its own default values. */
export function emptyParameters() {
  return resetParameters({ input_directory: [], output_directory: '' })
}
