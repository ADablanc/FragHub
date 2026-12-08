// src/splitter.rs
use pyo3::prelude::*;
use rayon::prelude::*;
use crate::spectrum::Spectrum;

/// The 12 output libraries: POS / NEG × LC / GC / DI (direct injection) × experimental / in silico.
/// Before: 8 tables (LC / GC) passed one by one to each writing function; DI added on 2026-11-11.
#[derive(Default)]
pub struct Libraries {
    pub pos_lc: Vec<Spectrum>, pub pos_lc_insilico: Vec<Spectrum>,
    pub pos_gc: Vec<Spectrum>, pub pos_gc_insilico: Vec<Spectrum>,
    pub pos_di: Vec<Spectrum>, pub pos_di_insilico: Vec<Spectrum>,
    pub neg_lc: Vec<Spectrum>, pub neg_lc_insilico: Vec<Spectrum>,
    pub neg_gc: Vec<Spectrum>, pub neg_gc_insilico: Vec<Spectrum>,
    pub neg_di: Vec<Spectrum>, pub neg_di_insilico: Vec<Spectrum>,
}

/// The 8 tables written to the output files: DI (direct injection) spectra are written with LC
/// (POS_LC, NEG_LC...: LC first, then DI), there is no DI file. The report, however, keeps LC and DI separate
/// (it reads Libraries). References to the spectra of Libraries: nothing is copied.
pub struct OutputTables<'a> {
    pub pos_lc: Vec<&'a Spectrum>, pub pos_lc_insilico: Vec<&'a Spectrum>,
    pub pos_gc: Vec<&'a Spectrum>, pub pos_gc_insilico: Vec<&'a Spectrum>,
    pub neg_lc: Vec<&'a Spectrum>, pub neg_lc_insilico: Vec<&'a Spectrum>,
    pub neg_gc: Vec<&'a Spectrum>, pub neg_gc_insilico: Vec<&'a Spectrum>,
}

/// Separation of a library.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Separation { Lc, Gc, Di }

impl Libraries {
    fn table(&mut self, pos: bool, sep: Separation, in_silico: bool) -> &mut Vec<Spectrum> {
        match (pos, sep, in_silico) {
            (true, Separation::Lc, false) => &mut self.pos_lc,
            (true, Separation::Lc, true) => &mut self.pos_lc_insilico,
            (true, Separation::Gc, false) => &mut self.pos_gc,
            (true, Separation::Gc, true) => &mut self.pos_gc_insilico,
            (true, Separation::Di, false) => &mut self.pos_di,
            (true, Separation::Di, true) => &mut self.pos_di_insilico,
            (false, Separation::Lc, false) => &mut self.neg_lc,
            (false, Separation::Lc, true) => &mut self.neg_lc_insilico,
            (false, Separation::Gc, false) => &mut self.neg_gc,
            (false, Separation::Gc, true) => &mut self.neg_gc_insilico,
            (false, Separation::Di, false) => &mut self.neg_di,
            (false, Separation::Di, true) => &mut self.neg_di_insilico,
        }
    }

    fn append(&mut self, other: &mut Libraries) {
        for (a, b) in self.tables_mut().into_iter().zip(other.tables_mut()) { a.append(b); }
    }

    fn tables_mut(&mut self) -> [&mut Vec<Spectrum>; 12] {
        [&mut self.pos_lc, &mut self.pos_lc_insilico, &mut self.pos_gc, &mut self.pos_gc_insilico,
         &mut self.pos_di, &mut self.pos_di_insilico, &mut self.neg_lc, &mut self.neg_lc_insilico,
         &mut self.neg_gc, &mut self.neg_gc_insilico, &mut self.neg_di, &mut self.neg_di_insilico]
    }

    /// Tables of the output files: DI written with LC (see OutputTables).
    pub fn output_tables(&self) -> OutputTables<'_> {
        OutputTables {
            pos_lc: self.pos_lc.iter().chain(&self.pos_di).collect(),
            pos_lc_insilico: self.pos_lc_insilico.iter().chain(&self.pos_di_insilico).collect(),
            pos_gc: self.pos_gc.iter().collect(),
            pos_gc_insilico: self.pos_gc_insilico.iter().collect(),
            neg_lc: self.neg_lc.iter().chain(&self.neg_di).collect(),
            neg_lc_insilico: self.neg_lc_insilico.iter().chain(&self.neg_di_insilico).collect(),
            neg_gc: self.neg_gc.iter().collect(),
            neg_gc_insilico: self.neg_gc_insilico.iter().collect(),
        }
    }

    /// All spectra: LC and GC in the former order (POS LC, POS GC, NEG LC, NEG GC, experimental then in
    /// silico), then DI.
    pub fn all_spectra(&self) -> impl Iterator<Item = &Spectrum> {
        self.pos_lc.iter().chain(&self.pos_lc_insilico).chain(&self.pos_gc).chain(&self.pos_gc_insilico)
            .chain(&self.neg_lc).chain(&self.neg_lc_insilico).chain(&self.neg_gc).chain(&self.neg_gc_insilico)
            .chain(&self.pos_di).chain(&self.pos_di_insilico).chain(&self.neg_di).chain(&self.neg_di_insilico)
    }
}

/// Separation of a spectrum: GC first (is_gc_spectrum rule), then DI (direct injection), otherwise LC.
pub fn separation_of(spec: &Spectrum) -> Separation {
    let instr = spec.metadata.get("INSTRUMENTTYPE").map(|s| s.as_str()).unwrap_or("");
    let filename = crate::globals_vars::input_filename(&spec.metadata);
    if crate::globals_vars::is_gc_spectrum(filename, instr) { Separation::Gc }
    else if crate::globals_vars::is_di_spectrum(filename, instr) { Separation::Di }
    else { Separation::Lc }
}

/// Sorts the spectra into the 12 libraries (LC/GC/DI, POS/NEG, IN_SILICO/EXP).
///
/// `par_iter().fold(...).reduce(...)`: each core sorts its batch (`fold`), then the batches are merged
/// (`reduce`); the order of the spectra is kept in each table.
pub fn master_splitter(
    py: Python,
    spectrum_list: Vec<Spectrum>,
    progress_callback: Option<PyObject>,
    total_items_callback: Option<PyObject>,
    prefix_callback: Option<PyObject>,
    item_type_callback: Option<PyObject>,
) -> PyResult<Libraries> {
    if let Some(cb) = &prefix_callback { cb.call1(py, ("Splitting spectra into categories:",))?; }
    if let Some(cb) = &item_type_callback { cb.call1(py, ("spectra",))?; }

    let total_items = spectrum_list.len();
    if let Some(cb) = &total_items_callback { cb.call1(py, (total_items, 0))?; }

    let result = py.allow_threads(|| {
        // The spectra are MOVED into the tables (not copied): before, the full list and its sorted copy
        // existed at the same time. Same order as before in each table (fold then reduce keep the order).
        spectrum_list
            .into_par_iter()
            .fold(Libraries::default, |mut acc, spec| {
                let ionmode = spec.metadata.get("IONMODE").map(|s| s.as_str()).unwrap_or("").to_lowercase();

                // Neither positive nor negative: should no longer happen, check_for_bad_adduct deletes these spectra
                // with a reason (ionmode_missing_or_invalid.csv). Before, they vanished here without a trace.
                if ionmode == "positive" || ionmode == "negative" {
                    let is_pos = ionmode == "positive";
                    let sep = separation_of(&spec);
                    let pred = spec.metadata.get("PREDICTED").map(|s| s.as_str()).unwrap_or("").to_lowercase();
                    acc.table(is_pos, sep, pred == "true").push(spec);
                }
                acc
            })
            .reduce(Libraries::default, |mut a, mut b| {
                // Merge the results of all threads
                a.append(&mut b);
                a
            })
    });

    if let Some(cb) = &progress_callback { cb.call1(py, (total_items,))?; }

    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(ionmode: &str, instr: &str, pred: &str) -> Spectrum {
        let mut s = Spectrum::default();
        for (k, v) in [("IONMODE", ionmode), ("INSTRUMENTTYPE", instr), ("PREDICTED", pred), ("FILENAME", "x.msp")] {
            s.metadata.insert(k.to_string(), v.to_string());
        }
        s
    }

    #[test]
    fn twelve_libraries() {
        let mut libs = Libraries::default();
        for (m, t, p) in [("positive", "LC-ESI-QTOF", "false"), ("positive", "DI-ESI-QTOF", "false"), ("negative", "DI-PTR-TOF", "true"),
                          ("negative", "GC-EI-TOF", "false"), ("positive", "EI-B", "true")] {
            let s = spec(m, t, p);
            let sep = separation_of(&s);
            libs.table(m == "positive", sep, p == "true").push(s);
        }
        assert_eq!((libs.pos_lc.len(), libs.pos_di.len(), libs.neg_di_insilico.len(), libs.neg_gc.len(), libs.pos_gc_insilico.len()), (1, 1, 1, 1, 1));
        assert_eq!(libs.all_spectra().count(), 5);
        // Output files: DI written with LC (LC first), nothing copied
        let out = libs.output_tables();
        assert_eq!((out.pos_lc.len(), out.neg_lc_insilico.len(), out.neg_gc.len(), out.pos_gc_insilico.len()), (2, 1, 1, 1));
        assert_eq!(out.pos_lc[0].metadata["INSTRUMENTTYPE"], "LC-ESI-QTOF");
        assert_eq!(out.pos_lc[1].metadata["INSTRUMENTTYPE"], "DI-ESI-QTOF");
        assert!(std::ptr::eq(out.pos_lc[1], &libs.pos_di[0]));
    }

    #[test]
    fn spectra_sorted_into_libraries_order_kept() {
        let mut list = Vec::new();
        for (i, (m, t, p)) in [("positive", "LC-ESI-QTOF", "false"), ("POSITIVE", "LC-ESI-QTOF", "false"),
                               ("negative", "GC-EI-TOF", "true"), ("", "LC-ESI-QTOF", "false"),
                               ("positive", "LC-ESI-QTOF", "false")].into_iter().enumerate() {
            let mut s = spec(m, t, p);
            s.metadata.insert("NAME".into(), i.to_string());
            list.push(s);
        }
        let libs = crate::loaders::test_support::with_py(|py| master_splitter(py, list, None, None, None, None)).unwrap();
        let names: Vec<&str> = libs.pos_lc.iter().map(|s| s.metadata["NAME"].as_str()).collect();
        assert_eq!(names, vec!["0", "1", "4"]);   // upper-case mode accepted, input order kept
        assert_eq!(libs.neg_gc_insilico.len(), 1);
        assert_eq!(libs.all_spectra().count(), 4);   // no ionization mode: discarded
    }

    #[test]
    fn separation_also_read_from_file_name() {
        let mut s = spec("positive", "ESI-QTOF", "false");
        s.metadata.insert("FILENAME".into(), "MoNA_GC.msp".into());
        assert_eq!(separation_of(&s), Separation::Gc);
        s.metadata.insert("FILENAME".into(), "x.msp".into());
        assert_eq!(separation_of(&s), Separation::Lc);
    }
}
