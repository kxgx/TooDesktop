import type { DesktopItem } from '../contracts/index.ts'
export const sameItem = (a: DesktopItem | null, b: DesktopItem | null) => a?.id === b?.id && a?.kind === b?.kind
