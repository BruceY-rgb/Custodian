// The simple interface is the default. The earlier workbench stays reachable
// at #legacy for checks that still depend on it. The tray popover is its own
// native window, so it is told apart by window label rather than by URL.
import { getCurrentWindow } from '@tauri-apps/api/window'
import { native } from './bridge'
// Styles load with the entry. Vite folds the branching dynamic imports below into
// one preload list, which would leave the popover's own stylesheet out.
import './simple/simple.css'
import './simple/design.css'
import './simple/popover.css'

const popover = native ? getCurrentWindow().label === 'popover' : location.hash === '#menubar'
if (location.hash === '#legacy') void import('./main')
else if (popover) void import('./simple/popover')
else void import('./simple/main')
