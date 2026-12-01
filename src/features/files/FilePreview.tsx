import { File, RefreshCw, X } from 'lucide-react';
import { lazy, Suspense, useEffect, useState } from 'react';
import { IconButton } from '../../components/ui/IconButton';
import { api, errorMessage } from '../../services/tauri/client';
import type { FilePreviewData } from '../../services/tauri/types';
import './files.css';

const FileText = lazy(() => import('./FileText'));

interface Props {
  repositoryId: string;
  path: string | null;
  revision?: number;
  onHide: () => void;
}

export function FilePreview({ repositoryId, path, revision, onHide }: Props) {
  const [refresh, setRefresh] = useState(0);
  const [result, setResult] = useState<{ path: string; data?: FilePreviewData; error?: string }>();
  useEffect(() => {
    if (path === null) return;
    let active = true;
    void api.previewFile(repositoryId, path).then((data) => {
      if (active) setResult({ path, data });
    }).catch((error) => {
      if (active) setResult({ path, error: errorMessage(error) });
    });
    return () => { active = false; };
  }, [repositoryId, path, revision, refresh]);

  const current = result?.path === path ? result : undefined;
  const data = current?.data;
  const name = path?.slice(path.lastIndexOf('/') + 1) ?? '';
  return (
    <section className="file-preview" aria-label="파일 미리보기">
      <header className="file-panel-header" data-workspace-dock-header="editor">
        <File size={15} aria-hidden="true" />
        <h2 className="truncate" title={path ?? undefined}>{path ?? '파일 미리보기'}</h2>
        <div className="file-preview-actions">
          {path && <IconButton label="파일 내용 새로고침" onClick={() => setRefresh((value) => value + 1)}>
            <RefreshCw size={14} aria-hidden="true" />
          </IconButton>}
          <IconButton label="파일 미리보기 닫기" onClick={onHide}><X size={16} aria-hidden="true" /></IconButton>
        </div>
      </header>
      {!path && <p className="file-preview-message">왼쪽에서 볼 파일을 선택하세요.</p>}
      {path && !current && <p className="file-preview-message" role="status">파일을 불러오는 중</p>}
      {current?.error && <p className="file-preview-message" role="alert">{current.error}</p>}
      {data?.kind === 'binary' && <p className="file-preview-message">이 파일 형식은 미리보기를 지원하지 않습니다.</p>}
      {data?.kind === 'tooLarge' && <p className="file-preview-message">이미지가 미리보기 크기 제한을 초과했습니다.</p>}
      {data?.kind === 'image' && <div className="file-preview-image">
        <img src={`data:${data.mime};base64,${data.base64}`} alt={name} />
      </div>}
      {data?.kind === 'text' && path && <>
        {data.truncated && <p className="file-preview-note" role="status">파일 앞부분을 표시하고 있습니다.</p>}
        <Suspense fallback={<p className="file-preview-message" role="status">파일을 여는 중</p>}>
          <FileText path={path} title={name} text={data.text} />
        </Suspense>
      </>}
    </section>
  );
}
