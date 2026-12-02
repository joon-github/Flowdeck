export interface FuzzyMatch {
  path: string
  score: number
  positions: number[]
}

const separators = '/\\_-. '

function boundary(text: string, index: number) {
  if (index === 0) return true
  const previous = text[index - 1]
  if (separators.includes(previous)) return true
  const current = text[index]
  return previous === previous.toLowerCase() && current !== current.toLowerCase()
}

function matchFrom(text: string, lower: string, query: string, start: number) {
  const positions: number[] = []
  let score = 0
  for (let index = start; index < text.length && positions.length < query.length; index += 1) {
    if (lower[index] !== query[positions.length]) continue
    score += 1
    if (positions.at(-1) === index - 1) score += 5
    if (boundary(text, index)) score += 8
    positions.push(index)
  }
  if (positions.length !== query.length) return null
  const gaps = positions[positions.length - 1] - positions[0] + 1 - positions.length
  return { score: score - gaps * 0.3, positions }
}

export function fuzzyMatch(path: string, rawQuery: string): FuzzyMatch | null {
  const query = rawQuery.replace(/\s+/g, '').toLowerCase()
  if (!query) return { path, score: 0, positions: [] }
  const lower = path.toLowerCase()
  const name = path.lastIndexOf('/') + 1
  const inName = query.includes('/') ? null : matchFrom(path, lower, query, name)
  const found = inName ?? matchFrom(path, lower, query, 0)
  if (!found) return null
  let score = found.score - path.length * 0.01
  if (inName) score += 20
  if (lower.startsWith(query, name)) score += 15
  if (lower.slice(name) === query || lower.slice(name).split('.')[0] === query) score += 25
  return { path, score, positions: found.positions }
}

export function searchFiles(paths: readonly string[], query: string, limit = 60): FuzzyMatch[] {
  const matches: FuzzyMatch[] = []
  for (const path of paths) {
    const match = fuzzyMatch(path, query)
    if (match) matches.push(match)
  }
  return matches
    .sort((left, right) => right.score - left.score || left.path.length - right.path.length || left.path.localeCompare(right.path))
    .slice(0, limit)
}

export function isQuickOpenShortcut(event: Pick<KeyboardEvent, 'key' | 'metaKey' | 'ctrlKey' | 'altKey' | 'shiftKey' | 'isComposing'>) {
  return event.metaKey && !event.ctrlKey && !event.altKey && !event.shiftKey && !event.isComposing && event.key.toLowerCase() === 'p'
}

export function isTextSearchShortcut(event: Pick<KeyboardEvent, 'key' | 'metaKey' | 'ctrlKey' | 'altKey' | 'shiftKey' | 'isComposing'>) {
  return event.metaKey && event.shiftKey && !event.ctrlKey && !event.altKey && !event.isComposing && event.key.toLowerCase() === 'f'
}
