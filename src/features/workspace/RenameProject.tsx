import * as Dialog from '@radix-ui/react-dialog';
import type { Repository } from '../../services/tauri/types';

interface Props {
  project: Repository | null;
  onClose: () => void;
  onSave: (name: string) => void;
}

export function RenameProject({ project, onClose, onSave }: Props) {
  return (
    <Dialog.Root open={project !== null} onOpenChange={(open) => { if (!open) onClose(); }}>
      <Dialog.Portal>
        <Dialog.Overlay className="workspace-overlay" />
        <Dialog.Content className="workspace-dialog">
          <Dialog.Title>프로젝트 이름 변경</Dialog.Title>
          <Dialog.Description className="muted">{project?.rootPath}</Dialog.Description>
          <form key={project?.id} onSubmit={(event) => {
            event.preventDefault();
            onSave(String(new FormData(event.currentTarget).get('name') ?? '').trim());
          }}>
            <label>프로젝트 이름<input name="name" defaultValue={project?.name} maxLength={100} required /></label>
            <div className="dialog-actions">
              <Dialog.Close asChild><button type="button" className="normal-button">취소</button></Dialog.Close>
              <button type="submit" className="primary-button">변경</button>
            </div>
          </form>
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}
