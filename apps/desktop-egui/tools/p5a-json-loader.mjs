// 作品包互操作工具用的 loader：给仓库里 `import x from '...json'`（没有 import attribute）
// 的旧写法补上 `type: 'json'`，并在 Node 侧按 JSON 模块加载。
//
// Node 22 的 JSON 模块要求 `with { type: 'json' }`；仓库现有 TS 代码（`character-catalog.ts`）
// 早于该要求，而本工具只读、不改 TS 源码，所以用 loader 兼容。
import { readFile } from 'node:fs/promises'

export async function resolve(specifier, context, nextResolve) {
  const result = await nextResolve(specifier, context)
  if (result.url.endsWith('.json')) {
    return { ...result, importAttributes: { type: 'json' } }
  }
  return result
}

export async function load(url, context, nextLoad) {
  if (url.endsWith('.json')) {
    const source = await readFile(new URL(url))
    return { format: 'json', source, shortCircuit: true }
  }
  return nextLoad(url, context)
}
