export const defaultMarkerSize = 7

export type ConflictChoice = 'current' | 'incoming' | 'both'

/** One `<<<<<<< … >>>>>>>` region. Line numbers are 1-based; offsets cover the whole region including its last newline. */
export interface ConflictBlock {
  index: number
  from: number
  to: number
  startLine: number
  baseLine: number | null
  separatorLine: number
  endLine: number
  currentLabel: string
  baseLabel: string | null
  incomingLabel: string
  current: string
  base: string | null
  incoming: string
}

type Marker = '<' | '|' | '=' | '>'

function marker(line: string, size: number): { kind: Marker; label: string } | null {
  const text = line.endsWith('\r') ? line.slice(0, -1) : line
  const kind = text[0] as Marker
  if (!'<|=>'.includes(kind) || text.length < size) return null
  for (let index = 0; index < size; index += 1) {
    if (text[index] !== kind) return null
  }
  const rest = text.slice(size)
  if (kind === '=') return rest.trim() === '' ? { kind, label: '' } : null
  if (rest !== '' && !rest.startsWith(' ')) return null
  return { kind, label: rest.trim() }
}

function lines(text: string) {
  const result: { text: string; from: number; to: number }[] = []
  let from = 0
  while (from < text.length) {
    const newline = text.indexOf('\n', from)
    const to = newline === -1 ? text.length : newline + 1
    result.push({ text: text.slice(from, newline === -1 ? to : newline), from, to })
    from = to
  }
  return result
}

/** Finds complete conflict regions; an unterminated or malformed region is left as plain text. */
export function parseConflicts(text: string, size = defaultMarkerSize): ConflictBlock[] {
  const blocks: ConflictBlock[] = []
  const all = lines(text)
  let open: Partial<ConflictBlock> & { section: 'current' | 'base' | 'incoming'; sectionFrom: number } | null = null
  all.forEach((line, index) => {
    const found = marker(line.text, size)
    const number = index + 1
    if (found?.kind === '<') {
      open = { startLine: number, from: line.from, currentLabel: found.label, section: 'current', sectionFrom: line.to, baseLine: null, base: null, baseLabel: null }
      return
    }
    if (!open || !found) return
    if (found.kind === '|' && open.section === 'current') {
      Object.assign(open, { current: text.slice(open.sectionFrom, line.from), baseLine: number, baseLabel: found.label, section: 'base', sectionFrom: line.to })
    } else if (found.kind === '=' && open.section !== 'incoming') {
      const section = text.slice(open.sectionFrom, line.from)
      if (open.section === 'current') open.current = section
      else open.base = section
      Object.assign(open, { separatorLine: number, section: 'incoming', sectionFrom: line.to })
    } else if (found.kind === '>' && open.section === 'incoming') {
      blocks.push({
        index: blocks.length,
        from: open.from!,
        to: line.to,
        startLine: open.startLine!,
        baseLine: open.baseLine ?? null,
        separatorLine: open.separatorLine!,
        endLine: number,
        currentLabel: open.currentLabel ?? '',
        baseLabel: open.baseLabel ?? null,
        incomingLabel: found.label,
        current: open.current ?? '',
        base: open.base ?? null,
        incoming: text.slice(open.sectionFrom, line.from),
      })
      open = null
    }
  })
  return blocks
}

export function replacement(block: ConflictBlock, choice: ConflictChoice, trailing: boolean) {
  const text = choice === 'current' ? block.current
    : choice === 'incoming' ? block.incoming
      : block.current && !block.current.endsWith('\n') ? `${block.current}\n${block.incoming}` : block.current + block.incoming
  return trailing || !text.endsWith('\n') ? text : text.slice(0, -1)
}

/** The text with one region replaced, keeping a missing final newline missing. */
export function accept(text: string, block: ConflictBlock, choice: ConflictChoice) {
  const trailing = block.to < text.length || text.endsWith('\n')
  return text.slice(0, block.from) + replacement(block, choice, trailing) + text.slice(block.to)
}

export function acceptAll(text: string, choice: ConflictChoice, size = defaultMarkerSize) {
  return parseConflicts(text, size).reverse().reduce((result, block) => accept(result, block, choice), text)
}

/** True while any marker-looking line is left, so a half-edited region is never staged. */
export function hasMarkers(text: string, size = defaultMarkerSize) {
  const sizes = size === defaultMarkerSize ? [defaultMarkerSize] : [defaultMarkerSize, size]
  return text.split('\n').some((line) => sizes.some((length) => {
    const found = marker(line, length)
    return found !== null && found.kind !== '='
  }))
}
