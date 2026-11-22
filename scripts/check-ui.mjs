import { readdirSync, readFileSync } from 'node:fs'
import { join, relative, resolve } from 'node:path'

const root = resolve('apps/desktop/renderer/src')
function files(directory) { return readdirSync(directory, { withFileTypes: true }).flatMap(e => e.isDirectory() ? files(join(directory, e.name)) : [join(directory, e.name)]) }
const sources = files(root).filter(p => /\.(css|tsx)$/.test(p)).map(path => ({ path, name: relative(root, path).replaceAll('\\', '/'), text: readFileSync(path, 'utf8').replace(/\/\*[\s\S]*?\*\//g, '') }))
const errors = []
const defined = new Set(sources.flatMap(s => [...s.text.matchAll(/(--[\w-]+)\s*:/g)].map(m => m[1])))
const literals = /#[\da-f]{3,8}\b|\b(?:rgba?|hsla?|hwb|lab|lch|oklab|oklch|color)\(/ig
const paint = /^(?:color|background(?:-color)?|border(?:-(?:top|right|bottom|left))?(?:-color)?|outline(?:-color)?|fill|stroke|text-shadow|box-shadow|scrollbar-color|accent-color|caret-color)$/
const allowedWords = new Set(['transparent', 'currentcolor', 'inherit', 'initial', 'unset', 'revert', 'revert-layer', 'none', 'solid', 'dashed', 'dotted', 'double', 'hidden', 'inset', 'outset', 'ridge', 'groove', 'important', 'px', 'em', 'rem', 'deg'])
for (const source of sources) {
  const ownsColor = source.name === 'themes.css' || source.name === 'media.css'
  if (!ownsColor && literals.test(source.text)) errors.push(`${source.name}: raw color; use a semantic variable from themes.css`)
  literals.lastIndex = 0
  if (source.name.endsWith('.tsx')) {
    for (const [, key, , value] of source.text.matchAll(/\b(color|background|backgroundColor|borderColor|outlineColor|fill|stroke|boxShadow)\s*:\s*(['"])(.*?)\2/g)) {
      if (!/^(?:var\(--[\w-]+\)|transparent|currentColor|inherit|none)$/.test(value)) errors.push(`${source.name}: inline ${key} must use a semantic variable`)
    }
    for (const [, value] of source.text.matchAll(/\bborder\w*Radius\s*:\s*([^,}\n]+)/g)) if (value.trim() !== '0') errors.push(`${source.name}: inline rounded corners`)
  }
  if (!ownsColor && source.name.endsWith('.css')) {
    for (const [, declarations] of source.text.matchAll(/\{([^{}]*)\}/g)) {
      for (const declaration of declarations.split(';')) {
        const split = declaration.indexOf(':'); if (split < 0) continue
        const property = declaration.slice(0, split).trim(), value = declaration.slice(split + 1).trim()
        // User-approved cozy island-game controls are an isolated rounded UI family.
        // 2026-11-12 redesign: rounded corners come only from the shared --radius-* tokens (themes.css).
        if (!['rps-game.css','wardrobe-hub.css'].includes(source.name) && /border.*radius/.test(property) && !/^0(?:px)?(?:\s+0(?:px)?)*$/.test(value) && !/^(?:var\(--radius-[a-z]+\)|50%|999px)(?:\s+(?:var\(--radius-[a-z]+\)|0))*$/.test(value) ) errors.push(`${source.name}: rounded corners (${property})`)
        if (property === 'box-shadow' && value !== 'none') errors.push(`${source.name}: decorative box shadow`)
        if (paint.test(property)) {
          const rest = value.replace(/var\(--[\w-]+\)/g, '').replace(/\b(?:(?:repeating-)?(?:linear|conic|radial)-gradient|calc)\(/g, '(').replace(/url\([^)]*\)/g, '').replace(/\bdeg\b/g, '')
          const unknown = [...rest.matchAll(/[a-z][a-z-]*/gi)].map(m => m[0].toLowerCase()).filter(word => !allowedWords.has(word))
          if (unknown.length) errors.push(`${source.name}: ${property} has a non-token paint value (${unknown.join(', ')})`)
        }
      }
    }
  }
  for (const [, name] of source.text.matchAll(/var\((--[\w-]+)/g)) if (!defined.has(name)) errors.push(`${source.name}: undefined token ${name}`)
}
if (errors.length) { console.error([...new Set(errors)].join('\n')); process.exit(1) }
console.log(`UI rules passed: ${sources.length} files; semantic colors, square controls, token references.`)
