// 从 lucide-react 的 esm 图标源码提取 SVG 几何（path d + circle/line/rect/polyline → path），
// 输出 apps/desktop-egui/assets/icons.json 供 Rust 侧矢量绘制（stroke-width 1.65，round cap/join）。
import { readFileSync, writeFileSync, mkdirSync } from 'node:fs'

const base = 'C:/Users/26959/文档/部署测试/TooDesktop-Rust/node_modules/lucide-react/dist/esm/icons/'
const names = ['CircleHelp', 'Moon', 'Settings2', 'UsersRound', 'MessageCircleHeart', 'Monitor', 'Workflow', 'Clapperboard', 'ListChecks', 'Cloud', 'Mic', 'CircleDot', 'Cpu', 'Sun', 'Info', 'FolderOpen', 'RefreshCw', 'Download', 'Square', 'ArrowUp', 'MessageCircle', 'ChevronDown', 'Trash2']

const toFile = name => name.replace(/([a-z])([A-Z0-9])/g, '$1-$2').toLowerCase() + '.mjs'
const out = {}
for (const name of names) {
  let text = readFileSync(base + toFile(name), 'utf8')
  if (!text.includes('__iconNode')) { // 重导出（如 CircleHelp → circle-question-mark）
    const m = text.match(/from '\.\/(.+?)'/)
    if (m) text = readFileSync(base + m[1], 'utf8')
  }
  const marker = text.indexOf('__iconNode = ')
  const start = text.indexOf('[', marker)
  let depth = 0, end = -1
  for (let i = start; i < text.length; i++) {
    if (text[i] === '[') depth++
    else if (text[i] === ']') { depth--; if (!depth) { end = i; break } }
  }
  const nodes = eval(text.slice(start, end + 1)) // 常量数组字面量：[["path",{d:"…"}],…]
  if (!Array.isArray(nodes)) { console.error('解析失败', name, JSON.stringify(text.slice(start, start + 80))); continue }
  const paths = []
  for (const node of nodes) {
    const tag = node[0]
    const a = node[1] || {}
    if (tag === 'path') paths.push({ d: a.d })
    else if (tag === 'circle') {
      const r = +a.r, cx = +(a.cx ?? 0), cy = +(a.cy ?? 0), k = 0.5522847498307936 * r
      paths.push({ d: `M${cx - r} ${cy}C${cx - r} ${cy - k} ${cx - k} ${cy - r} ${cx} ${cy - r}C${cx + k} ${cy - r} ${cx + r} ${cy - k} ${cx + r} ${cy}C${cx + r} ${cy + k} ${cx + k} ${cy + r} ${cx} ${cy + r}C${cx - k} ${cy + r} ${cx - r} ${cy + k} ${cx - r} ${cy}Z` })
    } else if (tag === 'line') {
      paths.push({ d: `M${a.x1} ${a.y1}L${a.x2} ${a.y2}` })
    } else if (tag === 'rect') {
      const x = +(a.x ?? 0), y = +(a.y ?? 0), w = +a.width, h = +a.height, r = +(a.rx ?? a.ry ?? 0)
      if (r > 0) {
        const k = 0.5522847498307936 * r
        paths.push({ d: `M${x + r} ${y}L${x + w - r} ${y}C${x + w - r + k} ${y} ${x + w} ${y + r - k} ${x + w} ${y + r}L${x + w} ${y + h - r}C${x + w} ${y + h - r + k} ${x + w - r + k} ${y + h} ${x + w - r} ${y + h}L${x + r} ${y + h}C${x + r - k} ${y + h} ${x} ${y + h - r + k} ${x} ${y + h - r}L${x} ${y + r}C${x} ${y + r - k} ${x + r - k} ${y} ${x + r} ${y}Z` })
      } else paths.push({ d: `M${x} ${y}L${x + w} ${y}L${x + w} ${y + h}L${x} ${y + h}Z` })
    } else if (tag === 'polyline' || tag === 'polygon') {
      const nums = (a.points || '').trim().split(/[\s,]+/).map(Number).filter(n => !Number.isNaN(n))
      const pts = []
      for (let i = 0; i + 1 < nums.length; i += 2) pts.push([nums[i], nums[i + 1]])
      if (pts.length) paths.push({ d: 'M' + pts.map(p => p.join(' ')).join('L') + (tag === 'polygon' ? 'Z' : '') })
    } else console.error('unhandled tag', tag, name)
  }
  out[name] = paths
}
mkdirSync('C:/Users/26959/文档/部署测试/TooDesktop-Rust/apps/desktop-egui/assets', { recursive: true })
writeFileSync('C:/Users/26959/文档/部署测试/TooDesktop-Rust/apps/desktop-egui/assets/icons.json', JSON.stringify(out))
console.log('icons.json:', Object.entries(out).map(([k, v]) => `${k}(${v.length})`).join(', '))
