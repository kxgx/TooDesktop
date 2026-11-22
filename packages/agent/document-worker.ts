import { parentPort, workerData } from 'node:worker_threads'
import { readFile } from 'node:fs/promises'

// No URLs, actions or JavaScript from a PDF are executed. Parsing is bounded and
// isolated from Electron's UI / main event loop; this is not an OS sandbox.
try {
  const { getDocument } = await import('pdfjs-dist/legacy/build/pdf.mjs')
  const loading = getDocument({ data: new Uint8Array(await readFile(workerData.path)), useSystemFonts: false, disableFontFace: true, useWasm: false, verbosity: 0 })
  const document = await loading.promise
  try {
    if (document.numPages > 200) throw new Error('PDF 超过 200 页，请拆分后导入')
    const pages: string[] = []; let length = 0
    for (let page = 1; page <= document.numPages; page++) {
      const content = await (await document.getPage(page)).getTextContent()
      const text = content.items.map(item => 'str' in item ? item.str + (item.hasEOL ? '\n' : ' ') : '').join('')
      length += text.length
      if (length > 300000) throw new Error('PDF 文字超过 30 万字符，请拆分后导入')
      pages.push(text)
    }
    if (!pages.some(page => page.trim())) throw new Error('这份 PDF 没有可提取的文字，扫描件 OCR 尚未接入')
    parentPort!.postMessage({ pages })
  } finally { await loading.destroy() }
} catch (error) {
  const name = error instanceof Error ? error.name : ''
  parentPort!.postMessage({ error: name === 'PasswordException' ? 'PDF 已加密，请先解锁再导入' : error instanceof Error && /超过|没有可提取/.test(error.message) ? error.message : 'PDF 解析失败，请检查文件或复制诊断' })
}
