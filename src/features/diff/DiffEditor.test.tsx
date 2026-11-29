import { cleanup, render, screen } from '@testing-library/react'
import { afterEach, describe, expect, it } from 'vitest'
import type { GitDiff } from '../../services/tauri/types'
import DiffEditor from './DiffEditor'

const data: GitDiff = {
  before: 'const value = 1;',
  after: 'const value = 2;',
  patch: '',
  binary: false,
  tooLarge: false,
}

afterEach(cleanup)

describe('DiffEditor', () => {
  it('renders both read-only panes and reuses them when file contents refresh', () => {
    const { rerender } = render(<DiffEditor data={data} path="file.ts" mode="split" />)
    const before = screen.getByLabelText('Before changes')
    const after = screen.getByLabelText('After changes')

    expect(before.getAttribute('contenteditable')).toBe('false')
    expect(after.getAttribute('contenteditable')).toBe('false')
    expect(before.textContent).toContain('const value = 1;')
    expect(after.textContent).toContain('const value = 2;')

    rerender(<DiffEditor data={{ ...data, after: 'const value = 3;' }} path="file.ts" mode="split" />)
    expect(screen.getByLabelText('After changes')).toBe(after)
    expect(after.textContent).toContain('const value = 3;')

    rerender(<DiffEditor data={data} path="file.ts" mode="inline" />)
    expect(screen.getByLabelText('Inline code diff').getAttribute('contenteditable')).toBe('false')
  })
})
