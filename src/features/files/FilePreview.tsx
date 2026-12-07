import { ask } from '@tauri-apps/plugin-dialog';
import { File, RefreshCw, Save, X } from 'lucide-react';
import { lazy, Suspense, useEffect, useRef, useState } from 'react';
import { IconButton } from '../../components/ui/IconButton';
import { api, errorMessage } from '../../services/tauri/client';
import type { FilePreviewData } from '../../services/tauri/types';
import { lspLanguage } from '../editor/lsp-support';
import type { FilePosition, LspStatus } from '../editor/lsp-support';
import { ReviewActions } from '../agent-review/ReviewWorkspace';
import { diskText, editorText, setFileDraft, useFileDrafts } from './drafts';
import type { FileDraft } from './drafts';
import { LspInstallNotice } from './LspInstallNotice';
import './files.css';

const FileText = lazy(() => import('./FileText'));
const dismissedLspNotices = new Set<string>();

interface Props {
  repositoryId: string;
  path: string | null;
  position?: FilePosition;
  revision?: number;
  onDefinition?: (path: string, position: FilePosition) => void;
  onHide: () => void;
}

export function FilePreview(props: Props) {
  return <FilePane key={JSON.stringify([props.repositoryId, props.path])} {...props} />;
}

function FilePane({ repositoryId, path, position, revision, onDefinition, onHide }: Props) {
  const key = JSON.stringify([repositoryId, path]);
  const draft = useFileDrafts((drafts) => drafts.get(key));
  const [refresh, setRefresh] = useState(0);
  const [result, setResult] = useState<{ data?: FilePreviewData; error?: string }>();
  const [saveError, setSaveError] = useState('');
  const [saved, setSaved] = useState(false);
  const [savedFile, setSavedFile] = useState<{ text: string }>();
  const [lsp, setLsp] = useState<LspStatus | null>(null);
  const [lspAttempt, setLspAttempt] = useState(0);
  const lspTarget = path ? lspLanguage(path) : null;
  const [lspNoticeHidden, setLspNoticeHidden] = useState(() => !!lspTarget && dismissedLspNotices.has(lspTarget.server));
  const discardOnRead = useRef<FileDraft>(undefined);
  const saving = !!draft?.saving;

  useEffect(() => {
    if (path === null || saving) return;
    let active = true;
    void api.previewFile(repositoryId, path).then((data) => {
      if (!active) return;
      setResult({ data });
      if (discardOnRead.current && useFileDrafts.getState().get(key) === discardOnRead.current) {
        setFileDraft(key);
      }
      discardOnRead.current = undefined;
    }).catch((error: unknown) => {
      if (!active) return;
      discardOnRead.current = undefined;
      setResult({ error: errorMessage(error) });
    });
    return () => { active = false; };
  }, [key, repositoryId, path, revision, refresh, saving]);

  const data = result?.data;
  const onDisk = data?.kind === 'text' && !data.truncated ? data.text : undefined;
  const externalChange = draft && result && !saving && draft.original !== onDisk;
  const text = draft?.text ?? (data?.kind === 'text' ? editorText(data.text) : undefined);
  const name = path?.slice(path.lastIndexOf('/') + 1) ?? '';

  function changeText(text: string) {
    const activeDraft = useFileDrafts.getState().get(key);
    const original = activeDraft?.original ?? onDisk;
    if (original === undefined) return;
    setSaved(false);
    setSaveError('');
    if (activeDraft?.saving) setFileDraft(key, { ...activeDraft, text });
    else setFileDraft(key, editorText(original) === text ? undefined : { original, text });
  }

  async function save() {
    const activeDraft = useFileDrafts.getState().get(key);
    if (!path || !activeDraft || activeDraft.saving || externalChange) return;
    const text = diskText(activeDraft.original, activeDraft.text);
    setSaveError('');
    setFileDraft(key, { ...activeDraft, saving: true });
    try {
      await api.saveFile(repositoryId, path, activeDraft.original, text);
      const latest = useFileDrafts.getState().get(key)?.text ?? activeDraft.text;
      setResult({ data: { kind: 'text', text, truncated: false } });
      setFileDraft(key, editorText(text) === latest ? undefined : { original: text, text: latest });
      setSaved(true);
      setSavedFile({ text });
    } catch (error) {
      const latest = useFileDrafts.getState().get(key)?.text ?? activeDraft.text;
      setSaveError(errorMessage(error));
      setFileDraft(key, editorText(activeDraft.original) === latest ? undefined : { original: activeDraft.original, text: latest });
    }
  }

  async function reload() {
    const activeDraft = useFileDrafts.getState().get(key);
    if (activeDraft?.saving) return;
    try {
      if (activeDraft && !await ask('편집 내용을 버리고 디스크에서 파일을 다시 열까요?', {
        title: '파일 새로고침', kind: 'warning', okLabel: '다시 열기', cancelLabel: '편집 계속',
      })) return;
      discardOnRead.current = activeDraft;
      setSaved(false);
      setSaveError('');
      setRefresh((value) => value + 1);
    } catch (error) {
      setSaveError(errorMessage(error));
    }
  }

  return (
    <section className="file-preview" aria-label="파일 미리보기">
      <header className="file-panel-header" data-workspace-dock-header="editor">
        <File size={15} aria-hidden="true" />
        <h2 className="truncate" title={path ?? undefined}>{path ?? '파일 미리보기'}</h2>
        {draft && !saving && <span className="file-dirty-dot" title="저장되지 않은 변경사항"
          aria-label="저장되지 않은 변경사항" role="img" />}
        {saving && <span className="file-save-status" role="status">저장 중</span>}
        {saved && !draft && <span className="file-save-status" role="status">저장됨</span>}
        <div className="file-preview-actions">
          <ReviewActions />
          {lsp?.kind === 'unavailable' && <button type="button" className="file-lsp-status is-unavailable"
            title={lsp.message} aria-label={`언어 서버 다시 연결. ${lsp.message}`}
            onClick={() => setLspAttempt((attempt) => attempt + 1)}>LSP 다시 연결</button>}
          {lsp?.kind === 'missing' && lspNoticeHidden && lspTarget && <button type="button"
            className="file-lsp-status is-unavailable" title={`${lspTarget.name} 언어 서버가 설치되어 있지 않습니다.`}
            onClick={() => { dismissedLspNotices.delete(lspTarget.server); setLspNoticeHidden(false); }}>
            {lsp.installable ? 'LSP 설치' : 'LSP 없음'}
          </button>}
          {(lsp?.kind === 'connecting' || lsp?.kind === 'ready') && <span className="file-lsp-status" role="status"
            data-ready={lsp.kind === 'ready'}
            title={`${lspTarget?.name ?? ''} 언어 서버 ${lsp.kind === 'ready' ? '연결됨' : '연결 중'}`}>
            {lsp.kind === 'ready' ? 'LSP' : 'LSP 연결 중'}
          </span>}
          {(draft || onDisk !== undefined) && <IconButton label="파일 저장" className="file-save-button"
            title={navigator.platform.includes('Mac') ? '파일 저장 (⌘S)' : '파일 저장 (Ctrl+S)'}
            disabled={!draft || saving || !!externalChange} onClick={() => void save()}>
            <Save size={14} aria-hidden="true" />
          </IconButton>}
          {path && <IconButton label="파일 내용 새로고침" disabled={saving} onClick={() => void reload()}>
            <RefreshCw size={14} aria-hidden="true" />
          </IconButton>}
          <IconButton label="파일 미리보기 닫기" onClick={onHide}><X size={16} aria-hidden="true" /></IconButton>
        </div>
      </header>
      {!path && <p className="file-preview-message">왼쪽에서 볼 파일을 선택하세요.</p>}
      {path && !result && !draft && <p className="file-preview-message" role="status">파일을 불러오는 중</p>}
      {!draft && result?.error && <p className="file-preview-message" role="alert">{result.error}</p>}
      {!draft && data?.kind === 'binary' && <p className="file-preview-message">이 파일 형식은 미리보기를 지원하지 않습니다.</p>}
      {!draft && data?.kind === 'tooLarge' && <p className="file-preview-message">이미지가 미리보기 크기 제한을 초과했습니다.</p>}
      {!draft && data?.kind === 'image' && <div className="file-preview-image">
        <img src={`data:${data.mime};base64,${data.base64}`} alt={name} />
      </div>}
      {lsp?.kind === 'missing' && lspTarget && !lspNoticeHidden && <LspInstallNotice target={lspTarget} status={lsp}
        onReady={() => setLspAttempt((attempt) => attempt + 1)}
        onDismiss={() => { dismissedLspNotices.add(lspTarget.server); setLspNoticeHidden(true); }} />}
      {saveError && <p className="file-preview-note" role="alert">{saveError}</p>}
      {externalChange && !saveError && <p className="file-preview-note" role="alert">
        파일이 다른 곳에서 바뀌었습니다. 편집 내용을 복사한 뒤 새로고침하면 디스크의 최신 내용을 열 수 있습니다.
      </p>}
      {text !== undefined && path && <>
        {!draft && data?.kind === 'text' && data.truncated &&
          <p className="file-preview-note" role="status">512 KB를 넘는 파일은 앞부분만 읽기 전용으로 표시합니다.</p>}
        <Suspense fallback={<p className="file-preview-message" role="status">파일을 여는 중</p>}>
          <FileText repositoryId={repositoryId} path={path} title={name} text={text} readOnly={!draft && onDisk === undefined}
            position={position} savedFile={savedFile} lspAttempt={lspAttempt} onLspStatus={setLsp} onDefinition={onDefinition}
            onChange={changeText} onSave={() => void save()} />
        </Suspense>
      </>}
    </section>
  );
}
