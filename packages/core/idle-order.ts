/**
 * Which idle loop plays next on the chat stage (R045, user 11-21: 「这都是图零零的，都是待机……可以随即展示」): a random
 * one each time, but never the same one three times in a row. Returns the next index and how many times in a row it
 * has now played (1 = a change).
 */
export function nextIdleIndex(count: number, current: number, streak: number, random: () => number = Math.random): { index: number; streak: number } {
  if (count <= 1) return { index: 0, streak: streak + 1 }
  let index = Math.min(count - 1, Math.floor(random() * count))
  // Two in a row already: pick among the others.
  if (index === current && streak >= 2) index = (current + 1 + Math.min(count - 2, Math.floor(random() * (count - 1)))) % count
  return { index, streak: index === current ? streak + 1 : 1 }
}
