import { createWriteStream, existsSync, mkdtempSync, readFileSync, writeFileSync, mkdirSync, rmSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { afterEach, expect, test } from 'vitest'
import yazl from 'yazl'
import { importModelPack, isModelPack } from '../packages/ai/model-pack.ts'

const dirs: string[] = []
afterEach(() => { for (const d of dirs.splice(0)) rmSync(d, { recursive: true, force: true }) })
function temp() { const d = mkdtempSync(join(tmpdir(), 'model-pack-')); dirs.push(d); return d }
function zip(path: string, files: Record<string, string>) {
  const z = new yazl.ZipFile()
  for (const [name, text] of Object.entries(files)) z.addBuffer(Buffer.from(text), name, { compress: false })
  z.end()
  return new Promise<void>(done => z.outputStream.pipe(createWriteStream(path)).on('close', () => done()))
}

test('a model pack puts every model in place and replaces model folders, keeping other chat models', async () => {
  const root = temp(), models = join(root, 'models'), generation = join(root, 'generation'), pack = join(root, 'TooDesktop-Models.zip')
  mkdirSync(join(models, 'asr', 'old-version'), { recursive: true }); writeFileSync(join(models, 'asr', 'old-version', 'x.onnx'), 'old')
  mkdirSync(join(models, 'llm'), { recursive: true }); writeFileSync(join(models, 'llm', 'mine.gguf'), 'mine')
  mkdirSync(join(generation, 'engines', 'eng', 'stale'), { recursive: true })
  await zip(pack, {
    '模型说明.txt': 'readme',
    'data/models/llm/big.gguf': 'big-model', 'data/models/llm/small.gguf': 's',
    'data/models/asr/new-version/encoder.onnx': 'asr',
    'data/models/unknown/x.bin': 'ignored',
    'data/generation/models/vae/v.safetensors': 'vae',
    'data/generation/engines/eng/run.py': 'engine',
    'data/generation/receipts/fl2va-int8.json': '{}',
    'data/generation/receipts/minimax-h3-license.json': '{"accepted":true}',
  })
  expect(await isModelPack(pack)).toBe(true)
  const stages: string[] = []
  const r = await importModelPack(pack, { modelsDir: models, generationRoot: generation }, p => stages.push(p.stage))
  expect(r.kinds.sort()).toEqual(['asr', 'llm'])
  expect(r.generation).toBe(true)
  expect(readFileSync(join(models, 'llm', 'mine.gguf'), 'utf8')).toBe('mine')
  expect(JSON.parse(readFileSync(join(models, 'llm', 'selected.json'), 'utf8')).file).toBe('big.gguf')
  expect(existsSync(join(models, 'asr', 'old-version'))).toBe(false)
  expect(readFileSync(join(models, 'asr', 'new-version', 'encoder.onnx'), 'utf8')).toBe('asr')
  expect(existsSync(join(models, 'unknown'))).toBe(false)
  expect(readFileSync(join(generation, 'models', 'vae', 'v.safetensors'), 'utf8')).toBe('vae')
  expect(readFileSync(join(generation, 'engines', 'eng', 'run.py'), 'utf8')).toBe('engine')
  expect(existsSync(join(generation, 'engines', 'eng', 'stale'))).toBe(false)
  expect(existsSync(join(generation, 'receipts', 'fl2va-int8.json'))).toBe(true)
  expect(existsSync(join(generation, 'receipts', 'minimax-h3-license.json'))).toBe(false)
  expect(stages.at(-1)).toMatch(/导入模型包/)
})

test('other zips are not model packs and are refused', async () => {
  const root = temp(), other = join(root, 'event.zip')
  await zip(other, { 'manifest.json': '{}', 'media.mp4': 'x' })
  expect(await isModelPack(other)).toBe(false)
  await expect(importModelPack(other, { modelsDir: join(root, 'm'), generationRoot: join(root, 'g') }, () => {})).rejects.toThrow('没有可以导入的模型')
  expect(await isModelPack(join(root, 'missing.zip'))).toBe(false)
})
