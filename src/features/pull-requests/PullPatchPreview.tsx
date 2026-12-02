export function PullPatchPreview({ name, text }: { name: string; text: string }) {
  const lines = text.split('\n')
  return <>
    <pre className="pr-patch" aria-label={name} tabIndex={0}>{lines.slice(0, 3000).map((line, index) => (
      <span key={index}
        data-line={line.startsWith('@@') ? 'hunk' : line.startsWith('+') ? 'add' : line.startsWith('-') ? 'delete' : undefined}>
        {line || ' '}{'\n'}
      </span>
    ))}</pre>
    {lines.length > 3000 && <p className="pr-muted">이 파일의 앞 3,000줄을 표시합니다.</p>}
  </>
}
