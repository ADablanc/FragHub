// Source database name of an input file, guessed from the file name (INPUT tab).
// It is only a suggestion: the name can still be changed in the list, and an unrecognized name gives "Unknown".

/** Names offered in the INPUT tab list */
export const DATABASE_NAMES = ['MoNA', 'GNPS', 'MassBank', 'MSnLib', 'MS-DIAL', 'HMDB', 'NIST', 'Respect', 'Spectraverse']

// A word must start at the beginning of the name or after a character that is not a letter ("ALL_GNPS", "MoNA-export"),
// so that "mona" is not recognized in "monacolin". The rules are tried in order: the first one wins.
const start = '(?:^|[^a-z])'
const end = '(?:[^a-z]|$)'
const RULES = [
  // MSnLib libraries (Zenodo): one file per molecule collection, "20241003_enamdisc_pos_ms2.mgf"
  ['MSnLib', new RegExp(start + '(?:msnlib|enamdisc|enammol|mcebio|mcedrug|mcescaf|mcediv|nihnp|otavapep|targetmol)')],
  // MS-DIAL public libraries: "MSMS-Public_experimentspectra-pos-VS19.msp"
  ['MS-DIAL', new RegExp(start + '(?:msms-public|msdial|ms-dial)')],
  ['Spectraverse', new RegExp(start + 'spectraverse')],
  ['MoNA', new RegExp(start + 'mona' + end)],
  ['GNPS', new RegExp(start + '(?:gnps|ccmslib)')],
  ['MassBank', new RegExp(start + '(?:massbank|msbnk)')],
  ['HMDB', new RegExp(start + 'hmdb')],
  ['NIST', new RegExp(start + 'nist')],
  ['Respect', new RegExp(start + 'respect' + end)],
]

/** Source database guessed from the file name (or full path), "Unknown" if nothing is recognized */
export function guessDatabaseName(path) {
  const name = String(path ?? '').split(/[/\\]/).pop().toLowerCase()
  for (const [database, pattern] of RULES) {
    if (pattern.test(name)) return database
  }
  return 'Unknown'
}
