import { api, errorMessage } from '../../services/tauri/client'
import type { TextQuery } from '../../services/tauri/search'

export function searchPattern({ query, caseSensitive, wholeWord, regex }: TextQuery) {
  const source = regex ? query : query.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')
  try {
    return new RegExp(wholeWord ? `\\b(?:${source})\\b` : source, caseSensitive ? 'g' : 'gi')
  } catch {
    return null
  }
}

/** Replaces matches line by line, like `git grep` finds them. Regex replacements may use `$1` and `$&`. */
export function replaceText(text: string, query: TextQuery, replacement: string) {
  const pattern = searchPattern(query)
  if (!pattern) return null
  let count = 0
  const next = text.split('\n').map((line) => line.replace(pattern, (...args: unknown[]) => {
    count += 1
    if (!query.regex) return replacement
    const match = args[0] as string
    return match.replace(new RegExp(pattern.source, pattern.flags.replace('g', '')), replacement)
  })).join('\n')
  return { text: next, count }
}

export interface ReplaceOutcome {
  files: number
  replacements: number
  failures: { path: string; message: string }[]
}

export async function replaceInFiles(repositoryId: string, paths: readonly string[], query: TextQuery, replacement: string): Promise<ReplaceOutcome> {
  const outcome: ReplaceOutcome = { files: 0, replacements: 0, failures: [] }
  for (const path of paths) {
    try {
      const preview = await api.previewFile(repositoryId, path)
      if (preview.kind !== 'text' || preview.truncated) {
        outcome.failures.push({ path, message: '512 KB 이하의 텍스트 파일만 바꿀 수 있습니다.' })
        continue
      }
      const replaced = replaceText(preview.text, query, replacement)
      if (!replaced || replaced.count === 0 || replaced.text === preview.text) continue
      await api.saveFile(repositoryId, path, preview.text, replaced.text)
      outcome.files += 1
      outcome.replacements += replaced.count
    } catch (error) {
      outcome.failures.push({ path, message: errorMessage(error) })
    }
  }
  return outcome
}
