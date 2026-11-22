/** Shared conservative estimate; images are charged separately, never as base64 text. */
export function estimateTextTokens(text: string) {
  let ascii = 0, other = 0
  for (const character of text) { if (character.codePointAt(0)! < 128) ascii++; else other++ }
  return Math.ceil(ascii / 2.5 + other * 1.5)
}
export const MAX_MODEL_OUTPUT = 131072
export const MAX_MODEL_CONTEXT = 1048576
// NDJSON/SSE repeats metadata for every token; wire size is not answer size.
export const MAX_MODEL_STREAM_BYTES = 64 * 1024 * 1024
export const MAX_MODEL_CONTENT_BYTES = 2 * 1024 * 1024
export function compactionBudget(contextWindow: number, maxTokens: number) {
  const reserveTokens = Math.min(contextWindow - 2048, maxTokens + 4096)
  return { enabled: true, reserveTokens, keepRecentTokens: Math.max(1024, Math.min(20000, Math.floor((contextWindow - reserveTokens) / 3))) }
}
