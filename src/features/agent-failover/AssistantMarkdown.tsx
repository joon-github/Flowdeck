import { writeText } from '@tauri-apps/plugin-clipboard-manager'
import { Check, Copy } from 'lucide-react'
import { memo, useRef, useState } from 'react'
import type { ReactNode } from 'react'
import Markdown from 'react-markdown'
import type { Components } from 'react-markdown'
import remarkGfm from 'remark-gfm'

function CodeBlock({ children }: { children: ReactNode }) {
  const code = useRef<HTMLPreElement>(null)
  const [copyState, setCopyState] = useState<'idle' | 'copied' | 'failed'>('idle')

  async function copy() {
    if (!code.current) return
    try {
      await writeText((code.current.textContent ?? '').replace(/\n$/, ''))
      setCopyState('copied')
    } catch {
      setCopyState('failed')
    }
  }

  return (
    <div className="gw-terminal-code-block">
      <button type="button" aria-label="코드 복사"
        title={copyState === 'copied' ? '복사됨' : '코드 복사'} onClick={() => void copy()}>
        {copyState === 'copied' ? <Check size={14} aria-hidden="true" /> : <Copy size={14} aria-hidden="true" />}
      </button>
      <pre ref={code}>{children}</pre>
      {copyState === 'failed' && <small role="status">코드를 복사하지 못했습니다.</small>}
    </div>
  )
}

const components: Components = {
  a: ({ href, children }) => href && /^https?:\/\//i.test(href)
    ? <a href={href} target="_blank" rel="noopener noreferrer">{children}</a>
    : <>{children}</>,
  img: ({ alt }) => alt ? <span>{alt}</span> : null,
  pre: ({ children }) => <CodeBlock>{children}</CodeBlock>,
  table: ({ children }) => <div className="gw-terminal-markdown-table"><table>{children}</table></div>,
}

export const AssistantMarkdown = memo(function AssistantMarkdown({ text }: { text: string }) {
  return (
    <div className="gw-terminal-markdown">
      <Markdown components={components} remarkPlugins={[remarkGfm]} skipHtml>{text}</Markdown>
    </div>
  )
})
