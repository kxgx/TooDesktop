/**
 * 导览的内容（R042）：每页一小段，第一次打开那一页时自动走一遍，看过就记下，不再自动出。
 * 文字照 D011：大白话、一句话、一眼看懂，指代角色一律写「TA」。
 *
 * 锚点用界面上已有的 class（tests/guided-tour.test.ts 会检查它们还在源码里），不往各页组件里加东西。
 * 一步找不到要高亮的东西（比如那个分区不在这个角色身上）就自动跳过这一步。
 */
export type TourTarget = {
  /** CSS 选择器；只取看得见、能点到（不在 inert 里）的那个。 */
  selector: string
  /** 只要文字里有这一段的那个（找分区按钮用）。 */
  text?: string
  /** 框住所有对得上的（比如一排角色头像），不是只取第一个。 */
  all?: boolean
}
export type TourStep = {
  /** 高亮哪一块；给几个就框住它们一起。 */
  target: TourTarget | TourTarget[]
  /** 旁边那一句话。 */
  say: string
  /** 'click'：要用户亲手点一下高亮的地方才往下走（这一步没有「下一步」按钮）。 */
  act?: 'click'
  /** 说明先试着放在框的左边（框在一列按钮的右端时，放下面会盖住下一行同样的按钮）。 */
  side?: 'left'
  /** 上面要框的东西不在时，改框这个、说这句（同一件事在不同角色身上放的地方不一样）。 */
  instead?: { target: TourTarget | TourTarget[]; say: string }
}
export type Tour = {
  id: string
  /** 「重新看导览」里显示的名字。 */
  name: string
  /** 这一页的根节点：它出现（看得见）了，说明用户来到了这一页。 */
  root: string
  /** 根节点在，但还要再看一眼（比如角色设置不给「新建角色」出导览）。 */
  when?(root: Element): boolean
  steps: TourStep[]
}

const nav = (text: string): TourTarget => ({ selector: '.character-editor-nav button', text })

/** 排在前面的先认：角色设置盖在主页上面，所以它要在主页前面。 */
export const tours: Tour[] = [
  // 创建角色向导（D014 / R057：一页填完）：从角色栏「新建角色」或草稿打开的那份。首次设置里嵌着的那份（.embedded）不出导览，
  // 首次设置每一步本来就一屏一件事（而且首次设置是整窗口，导览层本来也不在那里）。
  {
    id: 'create-character', name: '创建角色', root: '[data-tour="create-character"]',
    when: root => !root.classList.contains('embedded'),
    steps: [
      { target: { selector: '.character-wizard-body .wizard-name' }, act: 'click', say: '先给 TA 起个名字。' },
      { target: { selector: '.character-wizard-body textarea[aria-label="描述"]' }, say: 'TA 是谁、什么样，写得越多越像。' },
      { target: { selector: '.character-wizard-body .wizard-reference' }, say: '有图就传一张，AI 照着画；没有也行。' },
      { target: { selector: '.character-wizard-foot' }, say: '点「开始生成」，剩下的自动做，做完哪里不满意再改。' },
    ],
  },
  {
    id: 'character-settings', name: '角色设置', root: '.character-settings-overlay .character-editor',
    // 旧的「新建角色」编辑器（左边分区按钮有灰掉的）不出导览：新建现在走上面的创建向导。
    when: root => !root.querySelector('.character-editor-nav button:disabled'),
    steps: [
      { target: { selector: '.character-editor-nav' }, say: 'TA 的设置分成这几块，点左边切换。改完自动保存。' },
      { target: nav('人设'), act: 'click', say: '点一下「人设」，这里写 TA 是个什么样的人。' },
      { target: { selector: '.character-editor-content .ai-assist' }, say: '不知道怎么写？在这里说一句你想要的 TA，让 AI 帮你写。' },
      // 记忆（R040）：图零零的记忆面板在「人设」下面；自己的角色有单独的「记忆」分区（类名 R040 保证不改）。
      { target: { selector: '.character-editor-content .tuling-memory-switches' }, say: 'TA 会记住你们聊过的事。不想让 TA 记，在这里关掉。',
        instead: { target: [nav('声音'), nav('记忆')], say: '「声音」给 TA 换声音，也能上传录音；「记忆」里看 TA 记住了什么，能改能关。' } },
    ],
  },
  {
    id: 'home', name: '主页', root: '.character-library .character-bar',
    // 角色设置、创建向导盖在主页上面时，主页这段不出。
    when: root => !root.closest('.character-library')?.querySelector('.character-settings-overlay, .character-wizard'),
    steps: [
      { target: { selector: '.character-bar-list .character-bar-item', all: true }, say: '这里是你的角色。点头像就换成 TA，聊天和悬浮球都会跟着换。' },
      { target: { selector: '.wardrobe-grid' }, act: 'click', say: '这是 TA 的衣橱。点一套衣服看看，只是看，不会改桌面。' },
      { target: { selector: '.wardrobe-desktop-action' }, say: '喜欢这一套，就点「设为桌面」，桌面上的 TA 就换上这身。' },
      { target: { selector: '.character-bar-who' }, say: '想改 TA 的性格和声音，点这里的「人设」「角色设置」。' },
    ],
  },
  {
    id: 'chat', name: '聊天', root: '.tuling-page:not(.tuling-loading)',
    steps: [
      { target: { selector: '.tuling-character-switch' }, say: '点这里换个角色聊天。每个角色的聊天记录分开放。' },
      { target: { selector: '.tuling-composer-box' }, act: 'click', say: '在这里打字，按 Enter 发给 TA。先点一下试试。' },
      { target: { selector: '.tuling-dock' }, say: '想直接说话，点「开始语音聊天」，对着麦克风说就行。' },
      { target: { selector: '.tuling-chat header .tuling-permission:not(.tuling-character-switch)' }, say: 'TA 能不能帮你动电脑（换壁纸、开游戏），在这里选。' },
    ],
  },
  // 「我的壁纸」「演出工作室」：用户 11-21 看过前五段的截图后说「也加」。
  {
    id: 'wallpapers', name: '我的壁纸', root: '.desktop-library',
    steps: [
      { target: { selector: '#workspace-actions .primary' }, say: '点「导入壁纸」，把电脑里的图片、视频加进来，也可以直接拖进窗口。' },
      { target: { selector: '.desktop-collection-toolbar .tabs' }, act: 'click', say: '按类型挑：动态、静态、AI 生成。点一下试试。' },
      { target: { selector: '.desktop-cover-grid .desktop-cover-actions' }, say: '每张壁纸下面：「设为桌面」马上换上，「加入播放列表」排队轮播。',
        instead: { target: { selector: '.desktop-library .empty-state' }, say: '这里还没有壁纸。导入以后，每张下面都能「设为桌面」或「加入播放列表」。' } },
      { target: [{ selector: '.desktop-player .desktop-queue-button' }, { selector: '.desktop-player .desktop-screen-button' }], say: '「播放列表」里排轮播的顺序，「屏幕」选壁纸放在哪块屏幕上。' },
    ],
  },
  {
    id: 'events', name: '演出工作室', root: '.events-page',
    steps: [
      { target: { selector: '#workspace-actions .primary' }, say: '演出能让桌面动起来：放视频、挪图标、开窗口。点「新建演出」做一个。' },
      { target: { selector: '.event-list .event-play' }, side: 'left', say: '点「播放演出」在桌面上演一遍，按 Ctrl + Alt + Esc 随时停下。',
        instead: { target: { selector: '.events-page .empty-state' }, say: '还没有演出。点「新建演出」，选一段视频就能开始。' } },
      { target: { selector: '.event-list .event-secondary-actions' }, side: 'left', say: '「编辑」改时间线，「导出」打成一个包发给别人。' },
      { target: { selector: '.events-toolbar .tabs button[data-view="drafts"]' }, act: 'click', say: '还没改完的放在「草稿」里。点一下看看。' },
    ],
  },
  {
    id: 'generation', name: 'AI 创作', root: '.generation-page',
    steps: [
      { target: { selector: '.generation-project-list' }, say: '这里是你的创作项目，一个项目就是一张画布。' },
      { target: { selector: '.canvas-add' }, say: '点「+」往画布上放东西：图片、视频，或者一个生成框。' },
      { target: { selector: '.generation-stage .canvas-composer' }, say: '在这里写一句想要的画面，也能放上图片当参考，点「生成」就开始。',
        instead: { target: { selector: '.generation-stage' }, say: '把图片连到生成框上，写一句想要的画面，点「生成」，结果会出现在画布上。' } },
    ],
  },
  {
    id: 'settings', name: '设置', root: '.settings-page',
    steps: [
      { target: { selector: '.settings-nav button', text: '运行方式' }, act: 'click', say: '设置分成左边这几页。先点「运行方式」。' },
      { target: { selector: '.settings-content .tuling-way' }, say: '选 TA 怎么运行：本地不花钱，但要先下载模型；自定义在线用你自己的 Key。' },
      { target: { selector: '.tour-replay' }, say: '以后想再看一遍，点右上角这个按钮。' },
    ],
  },
]

export const tourById = (id: string) => tours.find(t => t.id === id)

/**
 * 说明放在哪（CSS 像素）：框的下、上、右、左，哪边放得下放哪边，不压住框；side: 'left' 先试左边。
 * 都放不下（框很大）就放在框里的下沿。frame 是框（已加上留白），view 是窗口大小。
 */
export function placeBubble(frame: { x0: number; y0: number; x1: number; y1: number }, bubble: { w: number; h: number }, view: { w: number; h: number }, side?: 'left') {
  const gap = 12, margin = 12, { x0, y0, x1, y1 } = frame, bw = bubble.w, bh = bubble.h, W = view.w, H = view.h
  const cx = (x0 + x1) / 2 - bw / 2, cy = (y0 + y1) / 2 - bh / 2
  const clampX = (v: number) => Math.max(margin, Math.min(W - bw - margin, v)), clampY = (v: number) => Math.max(margin, Math.min(H - bh - margin, v))
  const left = x0 >= bw + gap + margin && { x: x0 - gap - bw, y: clampY(cy) }
  if (side === 'left' && left) return left
  if (H - y1 >= bh + gap + margin) return { x: clampX(cx), y: y1 + gap }
  if (y0 >= bh + gap + margin) return { x: clampX(cx), y: y0 - gap - bh }
  if (W - x1 >= bw + gap + margin) return { x: x1 + gap, y: clampY(cy) }
  if (left) return left
  return { x: clampX(cx), y: clampY(y1 - bh - gap * 2) }
}

/** 看过哪几段：存在本地（和界面主题一样放在本机浏览器存储里）。 */
const storageKey = 'too-desktop.tours.v1'
export function seenTours(): Set<string> {
  try { const v = JSON.parse(localStorage.getItem(storageKey) || '[]'); return new Set(Array.isArray(v) ? v.filter((x): x is string => typeof x === 'string') : []) } catch { return new Set() }
}
export function markTourSeen(id: string) {
  const seen = seenTours(); seen.add(id)
  try { localStorage.setItem(storageKey, JSON.stringify([...seen])) } catch { /* 存不下就下次再出 */ }
}
export function resetTours() { try { localStorage.removeItem(storageKey) } catch { /* ignore */ } }
