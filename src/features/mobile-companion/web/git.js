(() => {
  'use strict'

  const REPO_KEY = 'flowdeck-mobile-git'
  const PUSH_KEY = 'flowdeck-mobile-git-push'
  const STATUS_MS = 5000
  const MAX_DIFF_LINES = 4000
  const AI_CONSENT = '커밋할 변경 내용이 선택한 Agent의 AI 서비스로 전송될 수 있습니다. 계속할까요?'
  const progressLabels = { merge: '병합', rebase: '리베이스', cherryPick: '체리픽', revert: '되돌리기' }
  const statusLabels = { M: '수정', A: '추가', D: '삭제', R: '이름 변경', C: '복사', U: '충돌', T: '형식 변경', '?': '새 파일' }

  const read = (storage, key) => { try { return storage.getItem(key) } catch { return null } }
  const write = (storage, key, value) => {
    try {
      if (value === null) storage.removeItem(key)
      else storage.setItem(key, value)
    } catch { /* Only this visit keeps it. */ }
  }

  function relativeTime(value) {
    const time = Date.parse(value)
    if (!Number.isFinite(time)) return ''
    const minutes = Math.round((Date.now() - time) / 60000)
    if (minutes < 1) return '방금'
    if (minutes < 60) return `${minutes}분 전`
    const hours = Math.round(minutes / 60)
    if (hours < 24) return `${hours}시간 전`
    const days = Math.round(hours / 24)
    if (days < 30) return `${days}일 전`
    return new Date(time).toLocaleDateString('ko-KR')
  }

  function create({ api, onUnauthorized }) {
    const byId = (id) => document.getElementById(id)
    const view = byId('git-view')
    const title = byId('git-title')
    const subtitle = byId('git-subtitle')
    const backButton = byId('git-back')
    const refreshButton = byId('git-refresh')
    const errorNode = byId('git-error')
    const toastNode = byId('git-toast')
    const repoList = byId('git-repos')
    const repoView = byId('git-repo')
    const branchButton = byId('git-branch')
    const upstreamNode = byId('git-upstream')
    const syncNode = byId('git-sync')
    const progressNode = byId('git-progress')
    const busyNode = byId('git-busy')
    const tabs = [...view.querySelectorAll('.git-tab')]
    const panels = { changes: byId('git-changes-panel'), history: byId('git-history-panel'), stash: byId('git-stash-panel') }
    const commitForm = byId('git-commit')
    const message = byId('git-message')
    const aiButton = byId('git-ai')
    const pushToggle = byId('git-commit-push')
    const commitButton = byId('git-commit-submit')
    const diffSheet = byId('git-diff')
    const diffTitle = byId('git-diff-title')
    const diffMeta = byId('git-diff-meta')
    const diffBody = byId('git-diff-body')
    const diffActions = byId('git-diff-actions')
    const diffBack = byId('git-diff-back')
    const branchSheet = byId('git-branches')
    const branchFilter = byId('git-branch-filter')
    const branchList = byId('git-branch-list')
    const branchForm = byId('git-branch-create')
    const branchName = byId('git-branch-name-input')
    const branchError = byId('git-branch-error')

    let visible = false
    let generation = 0
    let repoId = read(sessionStorage, REPO_KEY)
    let repositories = []
    let state = null
    let tab = 'changes'
    let working = ''
    let pollTimer
    let toastTimer
    let history = null
    let stashes = null
    let branches = []
    let diffStack = []

    pushToggle.checked = read(localStorage, PUSH_KEY) === 'true'

    const element = (tag, className, text) => {
      const node = document.createElement(tag)
      if (className) node.className = className
      if (text !== undefined) node.textContent = text
      return node
    }
    const button = (text, className, onClick, label) => {
      const node = element('button', className, text)
      node.type = 'button'
      if (label) node.setAttribute('aria-label', label)
      node.addEventListener('click', onClick)
      return node
    }

    function setError(text, actions = []) {
      errorNode.hidden = !text
      errorNode.replaceChildren(...(text ? [element('span', '', text), ...actions] : []))
    }

    function toast(text) {
      clearTimeout(toastTimer)
      toastNode.textContent = text
      toastNode.hidden = false
      toastTimer = setTimeout(() => { toastNode.hidden = true }, 2200)
    }

    function handle(reason) {
      if (reason.status === 401) {
        onUnauthorized()
        return
      }
      setError(reason.message)
    }

    const call = (body) => api('/api/git', body)

    function schedule() {
      clearTimeout(pollTimer)
      if (visible && repoId) pollTimer = setTimeout(() => void loadStatus(), STATUS_MS)
    }

    // ── Repository list ──
    async function loadRepositories() {
      const mine = ++generation
      refreshButton.disabled = true
      try {
        const data = await call({ kind: 'repositories' })
        if (mine !== generation) return
        repositories = Array.isArray(data) ? data : []
        setError('')
        renderRepositories()
      } catch (reason) {
        if (mine === generation) handle(reason)
      } finally {
        if (mine === generation) refreshButton.disabled = false
      }
    }

    function renderRepositories() {
      const sorted = [...repositories].sort((a, b) => (b.changes > 0) - (a.changes > 0))
      repoList.replaceChildren(...sorted.map((repo) => {
        const row = button('', 'git-repo-row quiet', () => openRepository(repo.id))
        const info = element('span', 'git-repo-info')
        info.append(element('strong', '', repo.name))
        const meta = element('span', 'meta')
        meta.textContent = repo.error ?? [repo.branch ?? '브랜치 없음', sync(repo)].filter(Boolean).join(' · ')
        info.append(meta)
        row.append(info)
        if (repo.busy) row.append(element('span', 'git-tag', 'Agent 작업 중'))
        if (repo.conflicts) row.append(element('span', 'git-count git-count-danger', `충돌 ${repo.conflicts}`))
        else if (repo.changes) row.append(element('span', 'git-count', String(repo.changes)))
        row.setAttribute('aria-label', `${repo.name} 저장소 열기${repo.changes ? `, 변경 ${repo.changes}개` : ''}`)
        return row
      }))
      if (!repositories.length) repoList.append(element('p', 'empty card-empty', 'PC의 Flowdeck에 추가한 저장소가 없습니다.'))
    }

    const sync = (status) => [status.ahead ? `↑${status.ahead}` : '', status.behind ? `↓${status.behind}` : ''].filter(Boolean).join(' ')

    function renderLevel() {
      const inRepo = Boolean(repoId)
      repoList.hidden = inRepo
      repoView.hidden = !inRepo || !state
      backButton.hidden = !inRepo
      commitForm.hidden = !inRepo || !state || tab !== 'changes' || !changeCount()
      title.textContent = inRepo ? state?.name ?? '저장소' : 'Git'
      subtitle.textContent = inRepo ? '' : '저장소를 골라 변경 사항을 커밋하고 푸시하세요'
    }

    function openRepository(id) {
      repoId = id
      write(sessionStorage, REPO_KEY, id)
      state = null
      history = null
      stashes = null
      tab = 'changes'
      setError('')
      renderTabs()
      renderLevel()
      void loadStatus()
      title.focus({ preventScroll: true })
      window.scrollTo?.(0, 0)
    }

    function closeRepository() {
      clearTimeout(pollTimer)
      repoId = null
      write(sessionStorage, REPO_KEY, null)
      state = null
      setError('')
      renderLevel()
      void loadRepositories()
    }

    // ── Status ──
    async function loadStatus() {
      clearTimeout(pollTimer)
      const id = repoId
      if (!id) return
      const mine = generation
      try {
        const data = await call({ kind: 'status', repositoryId: id })
        if (id !== repoId || mine !== generation) return
        state = data
        renderStatus()
      } catch (reason) {
        if (id !== repoId) return
        if (reason.status === 409 && !state) {
          closeRepository()
          setError(reason.message)
          return
        }
        handle(reason)
      } finally {
        if (id === repoId) schedule()
      }
    }

    const changeCount = () => {
      const status = state?.status
      return status ? status.staged.length + status.unstaged.length + status.untracked.length + status.conflicts.length : 0
    }

    function renderStatus() {
      const status = state.status
      renderLevel()
      byId('git-branch-label').textContent = status.branch ?? (status.head ? `분리된 HEAD · ${status.head.slice(0, 8)}` : '커밋 없음')
      upstreamNode.textContent = status.upstream
        ? `${status.upstream}${sync(status) ? ` · ${sync(status)}` : ' · 최신'}`
        : status.branch ? '원격에 게시되지 않은 브랜치' : ''
      busyNode.hidden = !state.busy
      renderSync(status)
      renderProgress(status)
      tabs.find((item) => item.dataset.tab === 'changes').querySelector('.git-tab-count').textContent = changeCount() ? String(changeCount()) : ''
      if (tab === 'changes') renderChanges(status)
      renderCommit(status)
    }

    function renderSync(status) {
      const remotes = state.remotes ?? []
      const actions = []
      const disabled = Boolean(working)
      actions.push(button(working === 'fetch' ? '가져오는 중…' : '가져오기', 'quiet', () => void fetchRemote()))
      if (status.upstream) {
        actions.push(button(working === 'pull' ? '당겨오는 중…' : `당겨오기${status.behind ? ` ↓${status.behind}` : ''}`, status.behind ? 'primary' : 'quiet', () => void pull('ffOnly')))
        actions.push(button(working === 'push' ? '푸시 중…' : `푸시${status.ahead ? ` ↑${status.ahead}` : ''}`, status.ahead && !status.behind ? 'primary' : 'quiet', () => void push()))
      } else if (status.branch && remotes.length) {
        const remote = remotes.includes('origin') ? 'origin' : remotes[0]
        actions.push(button(working === 'publish' ? '게시 중…' : `${remote}에 게시`, 'primary', () => void operate('publish', { type: 'publish', remote, branch: status.branch }, `${status.branch} 브랜치를 게시했습니다.`)))
      }
      for (const action of actions) action.disabled = disabled || (!remotes.length)
      syncNode.replaceChildren(...actions)
      if (!remotes.length) syncNode.append(element('p', 'meta', '원격 저장소가 없습니다.'))
    }

    function renderProgress(status) {
      const kind = status.inProgress
      progressNode.hidden = !kind
      if (!kind) return
      const conflicts = status.conflicts.length
      const text = element('p', '', `${progressLabels[kind] ?? '작업'} 진행 중${conflicts ? ` · 충돌 ${conflicts}개` : ''}`)
      const hint = element('p', 'meta', conflicts
        ? '충돌을 해결한 파일을 해결됨으로 표시한 뒤 계속하세요. 파일 내용은 PC나 Agent로 고칠 수 있습니다.'
        : '모든 충돌이 해결되었습니다. 계속하면 작업을 마칩니다.')
      const actions = element('div', 'git-progress-actions')
      const resolve = (resolution, done) => operate('resolve', { type: 'resolve', resolution, ...(resolution === 'abort' && { confirmed: true }) }, done)
      const proceed = button('계속', 'primary', () => void resolve('continue', '작업을 계속했습니다.'))
      proceed.disabled = Boolean(conflicts) || Boolean(working)
      actions.append(proceed)
      if (kind === 'rebase' || kind === 'cherryPick') {
        actions.append(button('건너뛰기', 'quiet', () => void resolve('skip', '현재 커밋을 건너뛰었습니다.')))
      }
      actions.append(button('중단', 'quiet danger-text', () => {
        if (window.confirm(`${progressLabels[kind] ?? '작업'}을(를) 중단하고 시작 전 상태로 되돌릴까요?`)) void resolve('abort', '작업을 중단했습니다.')
      }))
      progressNode.replaceChildren(text, hint, actions)
    }

    function fileName(path) {
      const index = path.lastIndexOf('/')
      return index < 0 ? ['', path] : [path.slice(0, index + 1), path.slice(index + 1)]
    }

    function fileRow(file, change) {
      const row = element('div', 'git-file')
      const mark = change === 'untracked' ? '?' : change === 'conflict' ? 'U'
        : change === 'staged' ? file.indexStatus : file.workTreeStatus
      const badge = element('span', 'git-mark', mark)
      badge.dataset.mark = mark
      badge.title = statusLabels[mark] ?? mark
      const [dir, name] = fileName(file.path)
      const open = button('', 'git-file-open quiet', () => void showDiff(file, change))
      open.append(badge, element('span', 'git-file-name', name), element('span', 'git-file-dir', dir))
      open.setAttribute('aria-label', `${file.path} ${statusLabels[mark] ?? ''} 변경 보기`)
      const pathArgs = { path: file.path, ...(file.originalPath && { originalPath: file.originalPath }) }
      const toggle = change === 'staged'
        ? button('−', 'git-file-toggle quiet', () => void operate('file', { type: 'unstage', ...pathArgs }), `${file.path} 스테이징 취소`)
        : change === 'conflict'
          ? button('해결됨', 'git-file-toggle git-file-resolve quiet', () => void operate('file', { type: 'stage', ...pathArgs }, `${name}을(를) 해결됨으로 표시했습니다.`), `${file.path} 해결됨으로 표시`)
          : button('+', 'git-file-toggle quiet', () => void operate('file', { type: 'stage', ...pathArgs }), `${file.path} 스테이징`)
      toggle.disabled = Boolean(working)
      row.append(open, toggle)
      return row
    }

    function section(label, files, change, action) {
      if (!files.length) return null
      const wrap = element('section', 'git-section')
      const heading = element('div', 'section-heading git-section-heading')
      heading.append(element('h2', '', `${label} ${files.length}`))
      if (action) heading.append(action)
      const card = element('div', 'card')
      card.append(...files.map((file) => fileRow(file, change)))
      wrap.append(heading, card)
      return wrap
    }

    function renderChanges(status) {
      const stageAll = status.unstaged.length + status.untracked.length
        ? button('모두 스테이징', 'git-link quiet', () => void operate('file', { type: 'stageAll' })) : null
      const unstageAll = status.staged.length
        ? button('모두 내리기', 'git-link quiet', () => void operate('file', { type: 'unstageAll' })) : null
      for (const action of [stageAll, unstageAll]) if (action) action.disabled = Boolean(working)
      const sections = [
        section('충돌', status.conflicts, 'conflict'),
        section('스테이징됨', status.staged, 'staged', unstageAll),
        section('변경됨', status.unstaged, 'unstaged', stageAll),
        section('새 파일', status.untracked, 'untracked', status.unstaged.length ? null : stageAll),
      ].filter(Boolean)
      if (!sections.length) {
        const empty = element('div', 'card')
        empty.append(element('p', 'empty card-empty', '커밋할 변경 사항이 없습니다.'))
        sections.push(empty)
      }
      panels.changes.replaceChildren(...sections)
    }

    function renderCommit(status) {
      const staged = status.staged.length
      const conflicts = status.conflicts.length
      const total = changeCount()
      commitButton.textContent = working === 'commit' ? '커밋 중…'
        : staged ? `커밋 ${staged}개` : '모든 변경 커밋'
      commitButton.disabled = Boolean(working) || Boolean(conflicts) || !total || !message.value.trim() || !status.branch && !status.isUnborn
      aiButton.disabled = Boolean(working) || Boolean(conflicts) || !total
      message.disabled = Boolean(working === 'commit')
      pushToggle.disabled = Boolean(working)
      byId('git-commit-hint').textContent = conflicts ? '충돌을 먼저 해결하세요.'
        : !status.branch && !status.isUnborn ? '분리된 HEAD에서는 커밋할 수 없습니다. 브랜치로 전환하세요.'
        : !staged ? '스테이징한 파일이 없어 모든 변경을 커밋합니다.' : ''
    }

    // ── Operations ──
    async function operate(kind, operation, done) {
      if (working || !repoId) return false
      const id = repoId
      working = kind
      if (state) renderStatus()
      setError('')
      try {
        await call({ kind: 'operate', repositoryId: id, operation })
        if (id !== repoId) return true
        if (done) toast(done)
        return true
      } catch (reason) {
        if (id === repoId) handle(reason)
        return false
      } finally {
        working = ''
        if (id === repoId) await loadStatus()
      }
    }

    const fetchRemote = () => operate('fetch', { type: 'fetch' }, '원격 저장소에서 가져왔습니다.')
    const push = () => operate('push', { type: 'push' }, '푸시했습니다.')

    async function pull(strategy) {
      const ok = await operate('pull', { type: 'pull', strategy }, '당겨왔습니다.')
      if (ok || strategy !== 'ffOnly' || !repoId) return
      // A branch that moved on both sides cannot fast-forward; let the phone choose how to combine.
      const text = errorNode.textContent
      setError(text, [
        button('병합으로 당겨오기', 'quiet', () => void pull('merge')),
        button('리베이스로 당겨오기', 'quiet', () => void pull('rebase')),
      ])
    }

    async function commit(event) {
      event.preventDefault()
      const status = state?.status
      const text = message.value.trim()
      if (!status || !text || working) return
      const push = pushToggle.checked && Boolean(status.upstream || (state.remotes ?? []).length)
      const ok = await operate('commit', { type: 'commit', message: text, push, all: !status.staged.length },
        push ? '커밋하고 푸시했습니다.' : '커밋했습니다.')
      if (ok) {
        message.value = ''
        resizeMessage()
        history = null
        if (state) renderCommit(state.status)
      }
    }

    async function generateMessage(consent = false) {
      if (working || !state) return
      const id = repoId
      working = 'ai'
      aiButton.textContent = '생성 중…'
      renderCommit(state.status)
      setError('')
      try {
        const result = await call({ kind: 'message', repositoryId: id, scope: state.status.staged.length ? 'staged' : 'all', consent })
        if (id !== repoId) return
        if (result.status === 'completed' && result.message) {
          message.value = result.message
          resizeMessage()
          toast('AI가 커밋 메시지를 만들었습니다. 확인 후 커밋하세요.')
        } else {
          setError(result.message || '커밋 메시지를 만들지 못했습니다.')
        }
      } catch (reason) {
        if (id !== repoId) return
        if (!consent && reason.status === 409 && reason.message.includes('동의')) {
          working = ''
          aiButton.textContent = 'AI'
          if (window.confirm(AI_CONSENT)) await generateMessage(true)
          return
        }
        handle(reason)
      } finally {
        if (working === 'ai') working = ''
        aiButton.textContent = 'AI'
        if (state && id === repoId) renderCommit(state.status)
      }
    }

    function resizeMessage() {
      message.style.height = 'auto'
      message.style.height = `${Math.min(160, Math.max(44, message.scrollHeight))}px`
    }

    // ── Diff sheet ──
    function renderPatch(patch) {
      const lines = patch.split('\n')
      const shown = lines.slice(0, MAX_DIFF_LINES)
      const pre = element('pre', 'git-patch')
      let started = false
      for (const line of shown) {
        if (!started && !line.startsWith('@@')) {
          if (/^(diff |index |--- |\+\+\+ |new file|deleted file|similarity|rename |old mode|new mode)/.test(line)) continue
        }
        if (line.startsWith('@@')) started = true
        const kind = line.startsWith('@@') ? 'hunk' : line.startsWith('+') ? 'add' : line.startsWith('-') ? 'remove' : line.startsWith('\\') ? 'note' : 'context'
        const row = element('span', 'git-line', `${line}\n`)
        row.dataset.kind = kind
        pre.append(row)
      }
      const nodes = [pre]
      if (lines.length > MAX_DIFF_LINES) nodes.push(element('p', 'meta git-diff-note', `${MAX_DIFF_LINES}줄까지만 표시합니다. 나머지는 PC에서 확인하세요.`))
      return nodes
    }

    function openSheet() {
      if (diffSheet.open) return
      if (typeof diffSheet.showModal === 'function') diffSheet.showModal()
      else diffSheet.open = true
    }

    function closeSheet() {
      diffStack = []
      if (typeof diffSheet.close === 'function') diffSheet.close()
      else diffSheet.open = false
    }

    function renderSheet() {
      const current = diffStack.at(-1)
      if (!current) {
        closeSheet()
        return
      }
      diffBack.hidden = diffStack.length < 2
      diffTitle.textContent = current.title
      diffMeta.textContent = current.meta ?? ''
      diffBody.replaceChildren(...current.body)
      diffActions.replaceChildren(...(current.actions ?? []))
      diffActions.hidden = !current.actions?.length
      diffBody.scrollTop = 0
    }

    function diffContent(diff) {
      if (diff.binary) return [element('p', 'empty', '바이너리 파일은 내용을 표시하지 않습니다.')]
      if (diff.tooLarge) return [element('p', 'meta git-diff-note', '변경이 너무 커서 앞부분만 표시합니다.'), ...renderPatch(diff.patch)]
      if (!diff.patch.trim()) return [element('p', 'empty', '표시할 변경 내용이 없습니다.')]
      return renderPatch(diff.patch)
    }

    async function showDiff(file, change) {
      const id = repoId
      const pathArgs = { path: file.path, ...(file.originalPath && { originalPath: file.originalPath }) }
      diffStack = [{ title: file.path, meta: '불러오는 중…', body: [] }]
      renderSheet()
      openSheet()
      try {
        const diff = await call({ kind: 'diff', repositoryId: id, change, ...pathArgs })
        if (id !== repoId || !diffSheet.open) return
        const act = (kind, operation, done) => async () => {
          closeSheet()
          await operate(kind, operation, done)
        }
        const actions = change === 'staged'
          ? [button('스테이징 취소', 'quiet', act('file', { type: 'unstage', ...pathArgs }))]
          : change === 'conflict'
            ? [button('해결됨으로 표시', 'primary', act('file', { type: 'stage', ...pathArgs }, '해결됨으로 표시했습니다.'))]
            : [
                button(change === 'untracked' ? '파일 삭제' : '변경 취소', 'quiet danger-text', () => {
                  const question = change === 'untracked'
                    ? `${file.path} 파일을 삭제할까요? 되돌릴 수 없습니다.`
                    : `${file.path}의 커밋하지 않은 변경을 버릴까요? 되돌릴 수 없습니다.`
                  if (window.confirm(question)) void act('discard', { type: 'discard', path: file.path, confirmed: true }, '변경을 취소했습니다.')()
                }),
                button('스테이징', 'primary', act('file', { type: 'stage', ...pathArgs })),
              ]
        diffStack = [{
          title: file.path,
          meta: { staged: '스테이징된 변경', unstaged: '스테이징 전 변경', untracked: '새 파일', conflict: '충돌' }[change],
          body: diffContent(diff),
          actions,
        }]
        renderSheet()
      } catch (reason) {
        closeSheet()
        handle(reason)
      }
    }

    // ── History ──
    async function loadHistory() {
      const id = repoId
      panels.history.replaceChildren(element('p', 'empty', '히스토리를 불러오는 중…'))
      try {
        const data = await call({ kind: 'history', repositoryId: id })
        if (id !== repoId) return
        history = Array.isArray(data) ? data : []
        renderHistory()
      } catch (reason) {
        if (id === repoId) handle(reason)
      }
    }

    function renderHistory() {
      const card = element('div', 'card')
      if (!history.length) card.append(element('p', 'empty card-empty', '아직 커밋이 없습니다.'))
      for (const item of history) {
        const [subject] = item.message.split('\n')
        const row = button('', 'git-commit-row quiet', () => void showCommit(item))
        const top = element('span', 'git-commit-subject', subject)
        const meta = element('span', 'meta', `${item.hash.slice(0, 7)} · ${item.author} · ${relativeTime(item.date)}`)
        row.append(top, meta)
        const refs = item.refs.filter((ref) => ref && ref !== 'HEAD')
        if (refs.length) {
          const chips = element('span', 'git-refs')
          chips.append(...refs.slice(0, 4).map((ref) => element('span', 'git-ref', ref.replace(/^HEAD -> /, ''))))
          row.append(chips)
        }
        card.append(row)
      }
      panels.history.replaceChildren(card)
    }

    async function showCommit(item) {
      const id = repoId
      const [subject, ...rest] = item.message.split('\n')
      diffStack = [{ title: subject, meta: `${item.hash.slice(0, 7)} · ${item.author} · ${relativeTime(item.date)}`, body: [element('p', 'meta', '파일을 불러오는 중…')] }]
      renderSheet()
      openSheet()
      try {
        const files = await call({ kind: 'commit', repositoryId: id, hash: item.hash })
        if (id !== repoId || !diffSheet.open) return
        const body = []
        const description = rest.join('\n').trim()
        if (description) body.push(element('p', 'git-commit-body', description))
        const list = element('div', 'card')
        list.append(...files.map((file) => {
          const [dir, name] = fileName(file.path)
          const row = button('', 'git-file-open quiet', () => void showCommitFile(item, file))
          const badge = element('span', 'git-mark', file.status)
          badge.dataset.mark = file.status
          row.append(badge, element('span', 'git-file-name', name), element('span', 'git-file-dir', dir))
          return row
        }))
        if (!files.length) list.append(element('p', 'empty card-empty', '바뀐 파일이 없습니다.'))
        body.push(list)
        diffStack[0].body = body
        diffStack[0].meta = `${diffStack[0].meta} · 파일 ${files.length}개`
        renderSheet()
      } catch (reason) {
        closeSheet()
        handle(reason)
      }
    }

    async function showCommitFile(item, file) {
      const id = repoId
      diffStack.push({ title: file.path, meta: '불러오는 중…', body: [] })
      renderSheet()
      try {
        const diff = await call({ kind: 'commitDiff', repositoryId: id, hash: item.hash, path: file.path, ...(file.originalPath && { originalPath: file.originalPath }) })
        if (id !== repoId || !diffSheet.open) return
        Object.assign(diffStack.at(-1), { meta: `${item.hash.slice(0, 7)}의 변경`, body: diffContent(diff) })
        renderSheet()
      } catch (reason) {
        diffStack.pop()
        renderSheet()
        handle(reason)
      }
    }

    // ── Stash ──
    async function loadStashes() {
      const id = repoId
      try {
        const data = await call({ kind: 'stashes', repositoryId: id })
        if (id !== repoId) return
        stashes = Array.isArray(data) ? data : []
        renderStashes()
      } catch (reason) {
        if (id === repoId) handle(reason)
      }
    }

    function renderStashes() {
      const form = element('form', 'card git-stash-form')
      const input = element('input')
      input.type = 'text'
      input.placeholder = '설명 (선택)'
      input.setAttribute('aria-label', '스태시 설명')
      input.maxLength = 200
      const untracked = element('label', 'git-check')
      const box = element('input')
      box.type = 'checkbox'
      untracked.append(box, document.createTextNode(' 새 파일 포함'))
      const save = element('button', 'primary', '변경 임시 저장')
      save.type = 'submit'
      save.disabled = Boolean(working) || !changeCount()
      form.append(input, untracked, save)
      form.addEventListener('submit', async (event) => {
        event.preventDefault()
        if (await stash({ type: 'create', message: input.value.trim() || null, includeUntracked: box.checked }, '변경을 임시 저장했습니다.')) input.value = ''
      })
      const list = element('div', 'card')
      for (const entry of stashes) {
        const row = element('div', 'git-stash')
        const info = element('div', 'git-stash-info')
        info.append(element('strong', '', entry.message || entry.selector), element('span', 'meta', entry.selector))
        const actions = element('div', 'git-stash-actions')
        const target = { selector: entry.selector, hash: entry.hash }
        actions.append(
          button('적용', 'quiet', () => void stash({ type: 'apply', ...target }, '스태시를 적용했습니다.'), `${entry.selector} 적용`),
          button('꺼내기', 'quiet', () => void stash({ type: 'pop', ...target }, '스태시를 꺼냈습니다.'), `${entry.selector} 꺼내기`),
          button('삭제', 'quiet danger-text', () => {
            if (window.confirm(`${entry.message || entry.selector} 스태시를 삭제할까요? 되돌릴 수 없습니다.`)) {
              void stash({ type: 'drop', ...target, confirmed: true }, '스태시를 삭제했습니다.')
            }
          }, `${entry.selector} 삭제`),
        )
        for (const action of actions.children) action.disabled = Boolean(working)
        row.append(info, actions)
        list.append(row)
      }
      if (!stashes.length) list.append(element('p', 'empty card-empty', '임시 저장한 변경이 없습니다.'))
      panels.stash.replaceChildren(form, list)
    }

    async function stash(action, done) {
      if (working || !repoId) return false
      const id = repoId
      working = 'stash'
      renderStashes()
      setError('')
      try {
        await call({ kind: 'stash', repositoryId: id, action })
        if (id === repoId) toast(done)
        return true
      } catch (reason) {
        if (id === repoId) handle(reason)
        return false
      } finally {
        working = ''
        if (id === repoId) {
          await loadStatus()
          await loadStashes()
        }
      }
    }

    // ── Tabs ──
    function renderTabs() {
      for (const item of tabs) {
        const selected = item.dataset.tab === tab
        item.setAttribute('aria-selected', String(selected))
        item.tabIndex = selected ? 0 : -1
      }
      for (const [name, panel] of Object.entries(panels)) panel.hidden = name !== tab
    }

    function selectTab(next) {
      tab = next
      renderTabs()
      renderLevel()
      if (next === 'history') void loadHistory()
      if (next === 'stash') {
        if (stashes) renderStashes()
        void loadStashes()
      }
      if (next === 'changes' && state) renderChanges(state.status)
    }

    // ── Branches ──
    async function openBranches() {
      if (!repoId) return
      const id = repoId
      branchFilter.value = ''
      branchName.value = ''
      branchError.hidden = true
      branchList.replaceChildren(element('p', 'meta', '브랜치를 불러오는 중…'))
      if (typeof branchSheet.showModal === 'function') branchSheet.showModal()
      else branchSheet.open = true
      try {
        const data = await call({ kind: 'branches', repositoryId: id })
        if (id !== repoId) return
        branches = Array.isArray(data) ? data : []
        renderBranches()
      } catch (reason) {
        branchError.hidden = false
        branchError.textContent = reason.message
      }
    }

    function closeBranches() {
      if (typeof branchSheet.close === 'function') branchSheet.close()
      else branchSheet.open = false
    }

    function renderBranches() {
      const query = branchFilter.value.trim().toLowerCase()
      const matches = branches.filter((branch) => branch.name.toLowerCase().includes(query) && !branch.name.endsWith('/HEAD'))
      const group = (label, list) => {
        if (!list.length) return null
        const wrap = element('section', 'git-branch-group')
        wrap.append(element('h3', 'action-sheet-title', label))
        wrap.append(...list.map((branch) => {
          const row = element('div', 'git-branch-row')
          const pick = button('', 'git-branch-pick quiet', async () => {
            if (branch.current) return closeBranches()
            closeBranches()
            await operate('switch', { type: 'switchBranch', name: branch.name, remote: branch.remote }, `${branch.name}(으)로 전환했습니다.`)
            history = null
          })
          pick.append(element('span', 'git-branch-check', branch.current ? '✓' : ''), element('span', '', branch.name))
          pick.setAttribute('aria-label', branch.current ? `${branch.name} (현재 브랜치)` : `${branch.name}(으)로 전환`)
          row.append(pick)
          const into = state?.status?.branch
          if (!branch.current && into) {
            row.append(button('병합', 'quiet git-branch-merge', async () => {
              if (!window.confirm(`${branch.name}을(를) 현재 브랜치(${into})에 병합할까요? 충돌이 나면 Git 화면에서 해결하거나 병합을 중단할 수 있습니다.`)) return
              closeBranches()
              if (await operate('merge', { type: 'merge', reference: branch.name, confirmed: true }, `${branch.name}을(를) ${into}에 병합했습니다.`)) history = null
            }, `${branch.name}을(를) ${into}에 병합`))
          }
          if (!branch.remote && !branch.current) {
            row.append(button('삭제', 'quiet danger-text git-branch-delete', async () => {
              if (!window.confirm(`${branch.name} 브랜치를 삭제할까요? 병합되지 않은 커밋은 Git이 삭제를 거부합니다.`)) return
              closeBranches()
              await operate('branch', { type: 'deleteBranch', name: branch.name, confirmed: true }, `${branch.name} 브랜치를 삭제했습니다.`)
            }, `${branch.name} 브랜치 삭제`))
          }
          return row
        }))
        return wrap
      }
      const groups = [
        group('로컬 브랜치', matches.filter((branch) => !branch.remote)),
        group('원격 브랜치', matches.filter((branch) => branch.remote)),
      ].filter(Boolean)
      branchList.replaceChildren(...(groups.length ? groups : [element('p', 'meta', '일치하는 브랜치가 없습니다.')]))
    }

    async function createBranch(event) {
      event.preventDefault()
      const name = branchName.value.trim()
      if (!name) return
      closeBranches()
      if (await operate('branch', { type: 'createBranch', name }, `${name} 브랜치를 만들고 전환했습니다.`)) history = null
    }

    // ── Events ──
    backButton.addEventListener('click', closeRepository)
    refreshButton.addEventListener('click', () => {
      setError('')
      if (repoId) {
        void loadStatus()
        if (tab === 'history') void loadHistory()
        if (tab === 'stash') void loadStashes()
      } else void loadRepositories()
    })
    branchButton.addEventListener('click', () => void openBranches())
    branchFilter.addEventListener('input', renderBranches)
    branchForm.addEventListener('submit', (event) => void createBranch(event))
    byId('git-branches-close').addEventListener('click', closeBranches)
    for (const item of tabs) item.addEventListener('click', () => selectTab(item.dataset.tab))
    commitForm.addEventListener('submit', (event) => void commit(event))
    message.addEventListener('input', () => {
      resizeMessage()
      if (state) renderCommit(state.status)
    })
    aiButton.addEventListener('click', () => void generateMessage())
    pushToggle.addEventListener('change', () => write(localStorage, PUSH_KEY, String(pushToggle.checked)))
    byId('git-diff-close').addEventListener('click', closeSheet)
    diffBack.addEventListener('click', () => {
      diffStack.pop()
      renderSheet()
    })
    for (const sheet of [diffSheet, branchSheet]) {
      sheet.addEventListener('click', (event) => {
        if (event.target !== sheet) return
        const box = sheet.getBoundingClientRect()
        if (event.clientX < box.left || event.clientX > box.right || event.clientY < box.top || event.clientY > box.bottom) {
          if (sheet === diffSheet) closeSheet()
          else closeBranches()
        }
      })
    }
    diffSheet.addEventListener('close', () => { diffStack = [] })

    renderTabs()

    return {
      show() {
        if (visible) return
        visible = true
        renderLevel()
        if (repoId) void loadStatus()
        else void loadRepositories()
      },
      hide() {
        visible = false
        clearTimeout(pollTimer)
      },
      reset() {
        visible = false
        generation += 1
        clearTimeout(pollTimer)
        repoId = null
        write(sessionStorage, REPO_KEY, null)
        state = null
        repositories = []
        working = ''
        message.value = ''
        repoList.replaceChildren()
        setError('')
        if (diffSheet.open) closeSheet()
        if (branchSheet.open) closeBranches()
        renderLevel()
      },
    }
  }

  window.FlowdeckGit = { create }
})()
