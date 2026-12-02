import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react'
import { afterEach, expect, it, vi } from 'vitest'
import type { AgentReviewComment } from '../../services/tauri/agent-review'
import type { Repository } from '../../services/tauri/types'
import DiffEditor from '../diff/DiffEditor'
import { FilePreview } from '../files/FilePreview'
import { ReviewWorkspace } from './ReviewWorkspace'

const invoke = vi.hoisted(() => vi.fn())
vi.mock('@tauri-apps/api/core', async (original) => ({ ...await original<typeof import('@tauri-apps/api/core')>(), invoke }))

const base = { name: 'Review fixture', path: '/fixture', rootPath: '/fixture', gitDir: '/fixture/.git', commonGitDir: '/fixture/.git',
  createdAt: 0, lastOpenedAt: 0 }
const before = '  before();\n  first();\n  second();\n  after();\n'
const after = '  before();\n  after();\n'

afterEach(() => {
  cleanup()
  invoke.mockReset()
  vi.restoreAllMocks()
})

function fixture() {
  let saved: AgentReviewComment[] = []
  const loaded = vi.fn()
  vi.spyOn(window, 'requestAnimationFrame').mockReturnValue(0)
  invoke.mockImplementation(async (command, args) => {
    if (command === 'agent_review_load') { loaded(); return saved }
    if (command === 'agent_review_save') { saved = args.comments; return }
    if (command === 'repository_preview_file') return { kind: 'text', text: after, truncated: false }
    if (command === 'git_diff') return { before, after, patch: '', binary: false, tooLarge: false }
    return []
  })
  return { saved: () => saved, loaded }
}

async function add(target: Element, comment: string) {
  fireEvent.contextMenu(target)
  fireEvent.click(await screen.findByRole('button', { name: 'Agent에게 수정 요청' }))
  const textarea = await screen.findByRole('textbox', { name: '수정 요청 내용' })
  expect(document.activeElement).toBe(textarea)
  fireEvent.change(textarea, { target: { value: comment } })
  fireEvent.click(screen.getByRole('button', { name: '의견 추가' }))
}

it('records a draft from the file editor without changing its content', async () => {
  const data = fixture()
  const repo: Repository = { ...base, id: 'review-file' }
  render(<ReviewWorkspace repository={repo} status={null} onNavigate={() => {}} onOpenTerminal={() => {}}>
    <FilePreview repositoryId={repo.id} path="main.ts" onHide={() => {}} />
  </ReviewWorkspace>)
  const content = await screen.findByLabelText('main.ts 내용')
  await waitFor(() => expect(data.loaded).toHaveBeenCalled())
  const line = content.querySelector('.cm-line')!
  await add(line, 'Check the setup call')
  await waitFor(() => expect(data.saved()).toHaveLength(1))
  expect(data.saved()[0]).toMatchObject({ worktreePath: repo.rootPath, source: 'editor', filePath: 'main.ts', startLine: 1,
    endLine: 1, selectedCode: '  before();', comment: 'Check the setup call', status: 'draft' })
  expect(screen.getByRole<HTMLButtonElement>('button', { name: '파일 저장' }).disabled).toBe(true)
})

it('records a native selection spanning two deleted rows with their original line numbers', async () => {
  const data = fixture()
  const repo: Repository = { ...base, id: 'review-delete' }
  const { container } = render(<ReviewWorkspace repository={repo} status={null} onNavigate={() => {}} onOpenTerminal={() => {}}>
    <DiffEditor path="example.ts" data={{ before, after, patch: '', binary: false, tooLarge: false }} mode="inline"
      reviewSource={{ filePath: 'example.ts', source: 'diff', diffType: 'unstaged' }} />
  </ReviewWorkspace>)
  await waitFor(() => expect(data.loaded).toHaveBeenCalled())
  const deleted = container.querySelectorAll('.cm-deletedLine del')
  expect(deleted).toHaveLength(2)
  const selection = document.getSelection()!
  selection.setBaseAndExtent(deleted[0], 0, deleted[1], deleted[1].childNodes.length)
  await add(deleted[0], 'Check callers before removing both methods')
  await waitFor(() => expect(data.saved()).toHaveLength(1))
  expect(data.saved()[0]).toMatchObject({ source: 'diff', diffSide: 'original', diffType: 'unstaged', startLine: 2, endLine: 3,
    selectedCode: '  first();\n  second();' })
})
