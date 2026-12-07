import { X } from 'lucide-react';
import { useState } from 'react';
import { IconButton } from '../../components/ui/IconButton';
import { errorMessage } from '../../services/tauri/client';
import { editorLspApi } from '../../services/tauri/editor-lsp';
import type { LspStatus, LspTarget } from '../editor/lsp-support';

interface Props {
  target: LspTarget;
  status: Extract<LspStatus, { kind: 'missing' }>;
  onReady: () => void;
  onDismiss: () => void;
}

export function LspInstallNotice({ target, status, onReady, onDismiss }: Props) {
  const [installing, setInstalling] = useState(false);
  const [line, setLine] = useState('');
  const [error, setError] = useState('');

  async function install() {
    setInstalling(true);
    setError('');
    setLine('');
    try {
      await editorLspApi.install(target.server, setLine);
      onReady();
    } catch (failure) {
      setError(errorMessage(failure));
    } finally {
      setInstalling(false);
    }
  }

  return (
    <div className="file-lsp-notice" role="region" aria-label={`${target.name} 언어 서버 설치`}>
      <div className="file-lsp-notice-text">
        <p><strong>{target.name}</strong> 언어 서버가 설치되어 있지 않습니다.</p>
        <p className="file-lsp-notice-detail" role="status">
          {installing ? line || '설치하는 중' : status.installable
            ? '설치하면 자동 완성, 정의로 이동, 오류 표시를 사용할 수 있습니다.' : status.note}
        </p>
        {error && <p className="file-lsp-notice-error" role="alert">{error}</p>}
      </div>
      {status.installable
        ? <button type="button" className="primary-button" disabled={installing} onClick={() => void install()}>
          {installing ? '설치 중' : error ? '다시 시도' : '설치'}
        </button>
        : <button type="button" className="normal-button" onClick={onReady}>다시 확인</button>}
      <IconButton label="언어 서버 안내 닫기" disabled={installing} onClick={onDismiss}>
        <X size={14} aria-hidden="true" />
      </IconButton>
    </div>
  );
}
