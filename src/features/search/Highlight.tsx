interface Props {
  text: string
  positions: readonly number[]
  offset?: number
}

export function Highlight({ text, positions, offset = 0 }: Props) {
  const marked = new Set(positions.map((position) => position - offset).filter((index) => index >= 0 && index < text.length))
  if (marked.size === 0) return <>{text}</>
  const parts: { text: string; mark: boolean }[] = []
  for (let index = 0; index < text.length; index += 1) {
    const mark = marked.has(index)
    const last = parts.at(-1)
    if (last?.mark === mark) last.text += text[index]
    else parts.push({ text: text[index], mark })
  }
  return <>{parts.map((part, index) => part.mark ? <mark key={index}>{part.text}</mark> : part.text)}</>
}
