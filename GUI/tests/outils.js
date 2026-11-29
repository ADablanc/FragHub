// Outils communs aux tests de l'interface (voir TESTS.md, « Interface »).
import { useState } from '#imports'

// Réglages par défaut de l'interface : ceux de app.vue (copiés ici pour que les tests ne dépendent pas de l'ordre
// dans lequel les composants sont montés). tests/test_interface.py vérifie, côté Python, que app.vue donne bien ces
// valeurs, et qu'elles sont les mêmes que celles de la ligne de commande.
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
  write_perf_logs: 0.0,
}

/** Remet les réglages partagés (useState('parameters')) à une valeur connue avant chaque test, et les renvoie. */
export function resetParameters(values = DEFAULTS) {
  const parameters = useState('parameters', () => ({}))
  parameters.value = JSON.parse(JSON.stringify(values))
  return parameters
}

/** Réglages vides : chaque onglet doit alors poser ses propres valeurs par défaut. */
export function emptyParameters() {
  return resetParameters({ input_directory: [], output_directory: '' })
}
