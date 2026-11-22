import { createRequire } from 'node:module'
import { realpathSync } from 'node:fs'
const require = createRequire(realpathSync(new URL('../node_modules/electron-builder/package.json', import.meta.url)))
const { getPath7za } = require('app-builder-lib/out/toolsets/7zip')
console.log(await getPath7za())
