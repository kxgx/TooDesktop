// Click through the running TooDesktop like a person: real mouse and keyboard events (Playwright over CDP), so a
// button that is covered, disabled or off-screen fails the step instead of being "clicked" through an API.
//
//   1. start TooDesktop with   electron . --remote-debugging-port=9334   (pnpm dev passes it when TOO_CDP=1)
//   2. node scripts/click-test.mjs [out-folder] [sections]      sections: desk,chat,wall,gen,events,settings
//
// Every step writes a screenshot and collects console / page errors. Whatever the run changes (an event draft,
// the 我的壁纸 playlist, persona, wake words, theme) is put back at the end. It does not start 正式演出 (that hides
// icons and moves the user's windows) or an H3 generation (minutes of GPU).
import { mkdirSync, writeFileSync } from 'node:fs'
import { chromium } from 'playwright-core'

const out = process.argv[2] || 'click-test-output'; mkdirSync(out, { recursive: true })
const only = process.argv[3] ? process.argv[3].split(',') : null
const port = process.env.TOO_CDP_PORT || '9334'

const browser = await chromium.connectOverCDP(`http://127.0.0.1:${port}`)
let page
for (const p of browser.contexts().flatMap(c => c.pages())) if (await p.evaluate(() => window.too?.surface?.().then(s => s.kind)).catch(() => '') === 'main') page = p
if (!page) { console.log('找不到 TooDesktop 主窗口：请用 --remote-debugging-port 启动'); process.exit(1) }
page.setDefaultTimeout(8000)

const problems = [], results = []
page.on('console', m => { if (m.type() === 'error') problems.push('console: ' + m.text().slice(0, 240)) })
page.on('pageerror', e => problems.push('pageerror: ' + String(e).slice(0, 240)))
let n = 0, failed = 0
const sleep = ms => page.waitForTimeout(ms)
const note = text => results.push('  · ' + text)
async function step(name, fn) {
  const before = problems.length, t0 = Date.now()
  try { await fn(); results.push(`PASS ${name} (${((Date.now() - t0) / 1000).toFixed(1)}s)`) }
  catch (e) {
    failed++; const lines = String(e.message || e).split('\n')
    results.push(`FAIL ${name}: ${lines[0].slice(0, 300)}`)
    // Playwright's call log says why a click could not land (covered by another element, still animating, …).
    for (const why of [...new Set(lines.filter(l => /intercepts pointer|not stable|not visible|not enabled|outside of the viewport/.test(l)).map(l => l.trim().slice(0, 200)))].slice(0, 3)) results.push('  ? ' + why)
  }
  await page.screenshot({ path: `${out}/${String(++n).padStart(2, '0')}-${name.replace(/[^\w一-鿿]+/g, '_').slice(0, 40)}.png` }).catch(() => {})
  for (const p of problems.slice(before)) results.push(`  ! ${p}`)
  console.log(results.slice(-1 - (problems.length - before)).join('\n'))
}
const nav = name => page.locator('.studio-sidebar').getByRole('button', { name, exact: true }).first().click()
const section = name => page.locator('.settings-nav').getByRole('button', { name }).first().click()
const run = name => !only || only.includes(name)
const api = command => page.evaluate(c => window.too.request(c), command)

// What the run may change, to put back afterwards.
const initial = await page.evaluate(async () => {
  const s = (await window.too.request({ type: 'snapshot' })).data, w = s.desktop.profiles.wallpaper
  return { wallpaperList: w.playlists.find(l => l.id === w.selectedPlaylistId), drafts: s.drafts.map(d => d.spec.id) }
})

// Start from a clean screen: close a drawer / dialog an earlier run may have left open.
for (let i = 0; i < 3; i++) { await page.keyboard.press('Escape'); await sleep(200) }

if (run('desk')) {
  await step('打开图零零桌面', async () => {
    note('当前页面：' + (await page.locator('.nav-item.active').innerText().catch(() => '设置')))   // 刚启动时应是图零零桌面
    await nav('桌面'); await page.locator('.character-stage h2').waitFor()
  })
  const rail = page.locator('.wardrobe-rail')
  if (await rail.getByRole('button', { name: '第 1 页装扮' }).isEnabled().catch(() => false)) await rail.getByRole('button', { name: '第 1 页装扮' }).click()
  await step('衣橱点“衬衣”', async () => { await rail.getByText('衬衣', { exact: true }).first().click(); await page.locator('.character-stage h2', { hasText: '衬衣' }).waitFor() })
  await step('衣橱翻页', async () => { await page.getByRole('button', { name: '第 2 页装扮' }).click(); await sleep(400); await page.getByRole('button', { name: '第 1 页装扮' }).click() })
  await step('本套内容 / 衣橱 切换', async () => { await page.getByRole('tab', { name: '本套内容' }).or(page.getByRole('button', { name: '本套内容' })).first().click(); await sleep(500); await page.getByRole('tab', { name: '衣橱' }).or(page.getByRole('button', { name: '衣橱', exact: true })).first().click() })
  await step('搜索装扮', async () => { await page.getByRole('button', { name: /搜索/ }).first().click(); await page.keyboard.type('学园', { delay: 60 }); await page.getByText('晴日学园').first().waitFor(); await page.keyboard.press('Escape') })
  await step('选回“默认皮肤”', async () => { await rail.getByText('默认皮肤', { exact: true }).first().click(); await page.locator('.character-stage h2', { hasText: '默认皮肤' }).waitFor() })
  const apply = async index => {
    const select = page.getByLabel('装扮展示屏幕'), options = await select.locator('option').count()
    if (index >= options - 1) { note('只有一块屏，跳过'); return }   // the last option is 全部屏幕
    await select.selectOption({ index })
    const button = page.getByRole('button', { name: '将本套日常设为桌面' })
    if (await button.isDisabled()) { note('已经在这块屏上'); return }
    await button.click(); note('点下去之后：' + (await page.locator('.wardrobe-set-desktop').innerText()).trim())
    await button.filter({ hasText: '已设为桌面' }).waitFor({ timeout: 40000 })
  }
  await step('设到第二块屏', () => apply(1))
  await step('设回主屏幕', () => apply(0))
  await step('播放条：暂停再继续', async () => { const b = page.getByRole('button', { name: /暂停|播放/ }).first(); await b.click(); await sleep(800); await b.click() })
  await step('播放条：下一个', async () => { await page.getByRole('button', { name: /下一/ }).first().click(); await sleep(1500) })
  await step('播放列表打开再按 Esc 关闭', async () => { await page.getByRole('button', { name: '打开播放列表' }).first().click(); await page.locator('.desktop-queue').waitFor(); await page.keyboard.press('Escape'); await page.locator('.desktop-queue').waitFor({ state: 'detached', timeout: 3000 }) })
  await step('播放列表点旁边关闭', async () => { await page.getByRole('button', { name: '打开播放列表' }).first().click(); await page.locator('.desktop-queue').waitFor(); const box = await page.locator('.character-stage').boundingBox(); await page.mouse.click(box.x + 60, box.y + box.height * 0.6); await page.locator('.desktop-queue').waitFor({ state: 'detached', timeout: 3000 }) })
}

if (run('chat')) {
  await step('进入聊天页', async () => { await nav('聊天'); await page.getByLabel('输入消息').waitFor() })
  await step('打字发送并等到回答', async () => {
    await page.getByLabel('输入消息').click(); await page.keyboard.type('你好呀', { delay: 80 }); await page.keyboard.press('Enter')
    await page.locator('.tuling-bubble.user', { hasText: '你好呀' }).last().waitFor()
    // Watch the answer while it streams: the live bubble must not also appear as a finished bubble.
    // Two assistant bubbles right next to each other with the same text = one answer shown twice (the same answer
    // in an earlier turn, with the user's message in between, is fine).
    const twice = () => page.evaluate(() => {
      const text = el => el?.querySelector('.tuling-bubble.assistant:not(.typing)')?.textContent.trim()
      return [...document.querySelectorAll('.tuling-messages > .tuling-row.assistant')].some(row => {
        const prev = row.previousElementSibling
        return prev?.classList.contains('assistant') && text(prev) && text(prev) === text(row)
      })
    })
    for (let i = 0; i < 600; i++) {
      if (await twice()) throw Error('回答显示了两份')
      if (!(await page.locator('.tuling-bubble.live, .tuling-bubble.typing').count()) && i > 3) break
      await sleep(200)
    }
    await page.waitForFunction(() => !document.querySelector('.tuling-bubble.live, .tuling-bubble.typing') && document.querySelector('.tuling-bubble.assistant'), null, { timeout: 120000 })
    if (await twice()) throw Error('回答结束后显示了两份')
  })
  await step('回答时有字幕和声音', async () => {
    try { await page.locator('.tuling-subtitle').waitFor({ timeout: 20000 }) }
    catch (e) {
      note('当时状态：' + JSON.stringify(await page.evaluate(() => window.too.tuling({ type: 'state' }).then(r => ({ phase: r.state.phase, speech: r.state.speech.length, error: r.state.error, last: r.state.messages.at(-1)?.text.slice(0, 40) })))))
      throw e
    }
  })
  await step('长回答中途打断', async () => {
    await page.getByLabel('输入消息').click(); await page.keyboard.type('给我讲一个很长很长的故事', { delay: 50 }); await page.keyboard.press('Enter')
    await page.getByRole('button', { name: '打断' }).click({ timeout: 60000 }); await page.getByRole('button', { name: '打断' }).waitFor({ state: 'detached', timeout: 15000 })
  })
  await step('Shift+Enter 换行不发送', async () => { const box = page.getByLabel('输入消息'); await box.click(); await page.keyboard.type('第一行'); await page.keyboard.press('Shift+Enter'); await page.keyboard.type('第二行'); if (!(await box.inputValue()).includes('\n')) throw Error('没有换行'); await box.fill('') })
  await step('开始语音聊天', async () => {
    await page.getByRole('button', { name: /开始语音聊天/ }).click(); await sleep(3000)
    const on = await page.getByRole('button', { name: /结束语音聊天/ }).isVisible().catch(() => false), err = await page.locator('.tuling-error').innerText().catch(() => '')
    note(on ? '进入了语音模式' : '提示：' + err.replace(/\n/g, ' '))
    if (on) await page.getByRole('button', { name: /结束语音聊天/ }).click()
    else if (/模型还没有放好/.test(err)) throw Error('模型都在却说没放好')
  })
  await step('对话设置入口', async () => { await page.getByRole('button', { name: '对话设置' }).click(); await page.getByRole('heading', { name: '运行方式' }).first().waitFor() })
}

if (run('wall')) {
  await step('我的壁纸：AI 生成', async () => { await nav('我的壁纸'); await page.getByRole('tab', { name: 'AI 生成' }).click(); await sleep(500); if (!(await page.locator('.desktop-cover').count())) note('还没有 AI 生成的视频（全新安装正常），显示：' + (await page.locator('.empty-state').innerText().catch(() => '')).replace(/\s+/g, ' ')) })
  await step('预览 → 用在… 菜单', async () => {
    if (!(await page.locator('.desktop-cover').count())) { await page.getByRole('tab', { name: '全部' }).click(); await sleep(400) } if (!(await page.locator('.desktop-cover').count())) { note('壁纸库是空的，跳过'); return } await page.locator('.desktop-cover-image').first().click(); await page.getByText('预览视频与素材').click()
    await page.getByRole('button', { name: /用在/ }).click(); await page.getByRole('menuitem', { name: /设为壁纸/ }).waitFor()
    await page.keyboard.press('Escape'); await sleep(300); await page.keyboard.press('Escape')
  })
  await step('加入列表', async () => { const add = page.locator('.desktop-cover').getByRole('button', { name: /加入播放列表/ }).first(); if (!(await add.count())) { note('都已在列表里'); return } await add.click(); await sleep(800) })
}

if (run('gen')) {
  await step('AI 创作页', () => nav('AI 创作'))
  await step('在描述里打字', async () => { const t = page.locator('textarea:visible').first(); await t.click(); const old = await t.inputValue(); await page.keyboard.press('End'); await page.keyboard.type('，她挥手微笑', { delay: 40 }); await sleep(400); await t.fill(old) })
}

if (run('events')) {
  await step('新建演出 → 选视频 → 进编辑器', async () => {
    await nav('演出工作室'); await page.getByRole('button', { name: /新建演出/ }).first().click()
    await page.getByRole('button', { name: /选择视频|换一个视频/ }).click()
    await page.locator('.asset-picker-grid > button').first().click(); await page.getByRole('button', { name: '用这个视频' }).click()
    await page.getByLabel('新作品名称').fill('点击测试演出'); await page.getByRole('button', { name: '创建演出' }).click()
    const label = page.locator('.sequence-video-track').first(); await label.waitFor({ timeout: 15000 })
    const text = (await label.innerText()).split('\n')[0]; note('时间线上的视频：' + text)
    if (/[0-9a-f]{8}-[0-9a-f]{4}-/.test(text)) throw Error('显示的是原始文件名')
  })
  await step('从编辑器回到演出列表', async () => { await nav('演出工作室'); await sleep(1000); if (await page.getByRole('dialog').isVisible().catch(() => false)) note('离开编辑器时弹窗：' + (await page.getByRole('dialog').innerText()).slice(0, 120)) })
}

if (run('settings')) {
  await step('换性格再换回', async () => {
    await nav('设置'); await section(/^角色与记忆/)
    const cards = page.locator('section', { has: page.getByRole('heading', { name: '角色卡' }) }).locator('.tuling-personas button')
    const current = cards.and(page.locator('[aria-pressed=true]')).first(), was = (await current.locator('strong').innerText()).trim()
    const other = cards.filter({ hasNot: page.locator('strong', { hasText: was }) }).first(); await other.click(); await sleep(400)
    const back = cards.filter({ has: page.locator('strong', { hasText: was }) }).first(); await back.click(); await sleep(100)
    if ((await back.getAttribute('aria-pressed')) !== 'true') throw Error('点了 0.1 秒后还没显示选中')
  })
  await step('加唤醒词再删掉', async () => {
    await section(/^语音与设备/)
    await page.getByPlaceholder('新的唤醒词').click(); await page.keyboard.type('小图同学')
    await page.locator('.tuling-words').getByRole('button', { name: '添加', exact: true }).click()
    await page.locator('.tuling-words span', { hasText: '小图同学' }).waitFor()
    await page.getByRole('button', { name: '删除唤醒词 小图同学' }).click()
    await page.locator('.tuling-words span', { hasText: '小图同学' }).waitFor({ state: 'detached' })
  })
  await step('预加载本地模型 关了再开', async () => { const row = page.locator('label', { hasText: '预加载本地模型' }); if (!(await row.count())) { note('在线模式下不显示，跳过'); return } await row.click(); await sleep(800); await row.click(); await sleep(500); if (!(await row.locator('input').isChecked())) throw Error('没恢复成打开') })
  await step('模型页重新检测', async () => { await section(/^模型/); await page.getByRole('button', { name: '重新检测' }).click(); await page.getByText(/已就绪/).first().waitFor() })
  await step('外观：深色再跟随系统', async () => { await section(/^外观/); await page.getByRole('radio', { name: /深色/ }).click(); await sleep(800); await page.screenshot({ path: `${out}/dark.png`, timeout: 15000 }).catch(() => note('深色截图超时（窗口未出新画面），已跳过')); await page.getByRole('radio', { name: /跟随系统/ }).click() })
  await step('复制诊断信息', async () => { await section(/^关于与诊断/); await page.getByRole('button', { name: '复制诊断信息' }).click(); await page.getByText(/诊断信息已复制/).waitFor() })
  await step('任务中心 Esc 关闭', async () => { await page.getByRole('button', { name: /任务中心/ }).first().click(); const title = page.getByRole('heading', { name: '生成任务' }).first(); await title.waitFor(); await page.keyboard.press('Escape'); await sleep(500); if (await title.isVisible().catch(() => false)) throw Error('Esc 关不掉') })
}

// Put back what the run changed.
await page.evaluate(async ({ wallpaperList, drafts }) => {
  const s = (await window.too.request({ type: 'snapshot' })).data
  for (const d of s.drafts) if (!drafts.includes(d.spec.id)) await window.too.request({ type: 'draft.delete', id: d.spec.id })
  await window.too.request({ type: 'desktop.playlist.save', mode: 'wallpaper', playlist: wallpaperList })
}, initial).catch(e => results.push('  ! 还原失败：' + e.message))
await nav('桌面').catch(() => {})

writeFileSync(`${out}/results.txt`, results.join('\n'))
console.log(`\n${results.filter(r => r.startsWith('PASS')).length} 通过，${failed} 失败，${problems.length} 条界面报错`)
await browser.close().catch(() => {})
process.exit(failed ? 1 : 0)
