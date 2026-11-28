// P6 fixture 工具：把 `.json` 作为 ESM default 导出加载。
//
// `packages/core/character-catalog.ts` 用 `import ... from './outfits.json'`（不带
// import attribute），Node 22 的 ESM 会拒绝；这个 loader 只在**手动生成 fixture**的
// 工具脚本里把 JSON 映射成 JS 模块，产品代码与测试都不使用它。
import { readFile } from 'node:fs/promises'

export async function load(url, context, nextLoad) {
  if (url.endsWith('.json')) {
    const text = await readFile(new URL(url), 'utf8')
    return { format: 'module', source: `export default ${text};`, shortCircuit: true }
  }
  return nextLoad(url, context)
}
