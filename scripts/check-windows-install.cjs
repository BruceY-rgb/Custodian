// The Tauri bundler stamps a copy of the release binary for NSIS before
// packaging it. Only accept identical bytes or that precise marker change.
// See tauri-utils 2.11.0, platform.rs, bundle_type().
const { readFileSync } = require('node:fs')
const { createHash } = require('node:crypto')
const { strict: assert } = require('node:assert')

function verify(build, installed) {
  assert.equal(installed.length, build.length, 'Length changed')
  if (build.equals(installed)) return 'identical'
  const marker = Buffer.from('__TAURI_BUNDLE_TYPE_VAR_UNK')
  const offset = build.indexOf(marker)
  assert.notEqual(offset, -1, 'Missing bundle type marker')
  assert.equal(build.lastIndexOf(marker), offset, 'Ambiguous marker')
  const expected = Buffer.from(build)
  expected.write('__TAURI_BUNDLE_TYPE_VAR_NSS', offset, 'ascii')
  assert.ok(expected.equals(installed), 'Unexpected changes outside the NSIS stamp')
  return 'Tauri UNK -> NSS stamp only'
}

if (require.main === module) {
  const binary = readFileSync(process.argv[3])
  console.log('Installed program verified:', verify(readFileSync(process.argv[2]), binary))
  console.log('Installed SHA-256:', createHash('sha256').update(binary).digest('hex'))
}
module.exports = verify
