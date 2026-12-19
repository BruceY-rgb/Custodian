// Use the same fail-fast build and test sequence locally and in CI.
// Native mode explicitly opts into temporary Trash/restore and loopback tests.
const { spawnSync } = require('node:child_process')
const { resolve } = require('node:path')
const native = process.argv.includes('--native')
if (native && process.platform !== 'darwin')
  throw Error('macOS required for native acceptance')
function run(cmd, ...args) {
  console.log('+', cmd, ...args)
  const result = spawnSync(cmd, args, {
    cwd: resolve(__dirname, '..'),
    stdio: 'inherit',
  })
  if (result.error) throw result.error
  if (result.status !== 0) process.exit(result.status ?? 1)
}
run(process.execPath, process.env.npm_execpath, 'run', 'build')
run(process.execPath, '--test', 'acceptance/model.test.cjs', 'acceptance/docker.test.cjs')
run(process.execPath, '--check', 'acceptance/macos/project_cleanup.js')
run(process.execPath, '--check', 'acceptance/macos/simple_cleanup.js')
run(process.execPath, '--check', 'acceptance/macos/docker_readonly.js')
for (const dir of [
  'crates/engine',
  'crates/platform',
  'crates/scan',
  'crates/baseline',
  'src-tauri',
]) {
  run('cargo', 'test', '--locked', '--manifest-path', dir + '/Cargo.toml')
}
if (native) {
  run('/usr/bin/python3', '-B', 'acceptance/macos/project_cleanup.py', '--simple')
  run(
    '/usr/bin/python3',
    '-B',
    'acceptance/macos/project_cleanup.py',
    '--recommend',
  )
  run(
    '/usr/bin/python3',
    '-B',
    'acceptance/macos/project_cleanup.py',
    '--cancel',
    '--watch',
    '--service',
  )
}
