import { useState } from 'react'
import { failoverApi } from '../../services/tauri/failover'
import type { AgentQuestion, ApprovalRequest } from '../../services/tauri/failover'
import { providerLabel } from './model'
import { ProviderLabel } from './ProviderIcon'
import './agent-request.css'

interface Props {
  request: ApprovalRequest
  pending: boolean
  showProvider?: boolean
  run: (operation: () => Promise<void>) => void
}

interface Draft { choices: string[]; text: string }
const empty: Draft = { choices: [], text: '' }

function values(question: AgentQuestion, draft: Draft) {
  const text = question.allowText ? draft.text.trim() : ''
  if (!text) return draft.choices
  return question.multiple ? [...new Set([...draft.choices, text])] : [text]
}

function QuestionForm({ request, pending, run }: Props) {
  const { repositoryId, taskId, id } = request
  const questions = request.questions ?? []
  const [drafts, setDrafts] = useState(new Map<string, Draft>())
  const answers = Object.fromEntries(questions.map((question) => [question.id, values(question, drafts.get(question.id) ?? empty)]))
  const canSubmit = questions.every((question) => answers[question.id].length > 0)

  function edit(question: AgentQuestion, draft: Draft) {
    setDrafts((previous) => new Map(previous).set(question.id, draft))
  }

  return (
    <form className="agent-request-questions" onSubmit={(event) => {
      event.preventDefault()
      if (canSubmit && !pending) run(() => failoverApi.answerQuestion(repositoryId, taskId, id, answers))
    }}>
      {questions.map((question) => {
        const draft = drafts.get(question.id) ?? empty
        return (
          <fieldset key={question.id} disabled={pending}>
            <legend>{question.prompt}</legend>
            {question.options.map(({ label, description }) => (
              <label className="agent-request-choice" key={label}>
                <input type={question.multiple ? 'checkbox' : 'radio'} name={`${id}-${question.id}`}
                  checked={draft.choices.includes(label)} onChange={(event) => {
                    const choices = question.multiple
                      ? event.target.checked ? [...draft.choices, label] : draft.choices.filter((choice) => choice !== label)
                      : [label]
                    edit(question, { choices, text: question.multiple ? draft.text : '' })
                  }} />
                <span>{label}{description && <small>{description}</small>}</span>
              </label>
            ))}
            {question.allowText && (
              <input className="agent-request-answer" type={question.secret ? 'password' : 'text'}
                aria-label={question.header || question.prompt} autoComplete="off" maxLength={2000}
                placeholder={question.options.length ? '다른 답변 직접 입력' : '답변 입력'} value={draft.text}
                onChange={(event) => edit(question, { text: event.target.value, choices: question.multiple ? draft.choices : [] })} />
            )}
          </fieldset>
        )
      })}
      <div className="agent-request-actions">
        <button type="button" disabled={pending} onClick={() => run(() =>
          failoverApi.answerApproval(repositoryId, taskId, id, false))}>건너뛰기</button>
        <button type="submit" data-primary disabled={pending || !canSubmit}>응답 보내기</button>
      </div>
    </form>
  )
}

export function AgentRequest({ request, pending, showProvider = true, run }: Props) {
  const { repositoryId, taskId, id } = request
  return (
    <div className="agent-request gw-terminal-approval">
      <strong>{showProvider
        ? <ProviderLabel provider={request.provider}>{providerLabel[request.provider]} · {request.action}</ProviderLabel>
        : request.action}</strong>
      {request.questions?.length ? <QuestionForm request={request} pending={pending} run={run} /> : (
        <>
          <pre>{request.detail}</pre>
          {request.canAllowForSession && request.sessionScope?.length ? (
            <div className="agent-request-scope">
              <span>이 세션에서 허용하면 함께 허용됩니다</span>
              <ul>{request.sessionScope.map((scope) => <li key={scope}>{scope}</li>)}</ul>
            </div>
          ) : null}
          <div className="agent-request-actions">
            <button type="button" disabled={pending} onClick={() => run(() =>
              failoverApi.answerApproval(repositoryId, taskId, id, false))}>거절</button>
            {request.canAllow && (
              <button type="button" data-primary disabled={pending} onClick={() => run(() =>
                failoverApi.answerApproval(repositoryId, taskId, id, true))}>한 번 허용</button>
            )}
            {request.canAllowForSession && (
              <button type="button" disabled={pending} onClick={() => run(() =>
                failoverApi.answerApproval(repositoryId, taskId, id, true, true))}>이 세션에서 허용</button>
            )}
          </div>
        </>
      )}
    </div>
  )
}
