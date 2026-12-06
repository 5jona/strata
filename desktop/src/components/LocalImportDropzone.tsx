import { Badge, Button, Card, ProgressBar } from '@gojona/ui';
import { FolderUp } from 'lucide-react';
import { useState } from 'react';
import { formatBytes } from '../lib/format.ts';
import { isRawDiskImageFilename } from './install/installHelpers.ts';

export interface LocalImportDropzoneProps {
  selectedFile: File | null;
  uploadProgress: { loaded: number; total: number } | null;
  onSelectFile: (file: File) => void;
  onCancelUpload: () => void;
}

/**
 * Drag-and-drop file selector and streaming upload progress panel for `.tar.*` / `.img` imports.
 */
export function LocalImportDropzone({
  selectedFile,
  uploadProgress,
  onSelectFile,
  onCancelUpload,
}: LocalImportDropzoneProps) {
  const [dragActive, setDragActive] = useState(false);

  const isRaw = selectedFile ? isRawDiskImageFilename(selectedFile.name) : false;
  const uploadPct = uploadProgress
    ? Math.round((uploadProgress.loaded / Math.max(1, uploadProgress.total)) * 100)
    : 0;
  const awaitingServer = uploadProgress !== null && uploadPct >= 100;

  return (
    <Card
      className={`flex flex-col items-center justify-center gap-3 border-2 border-dashed p-7 text-center transition-colors ${
        dragActive
          ? 'border-[var(--accent)] bg-[var(--accent)]/10'
          : 'border-[var(--border-hairline)]'
      }`}
      onDragOver={(e) => {
        e.preventDefault();
        setDragActive(true);
      }}
      onDragLeave={() => setDragActive(false)}
      onDrop={(e) => {
        e.preventDefault();
        setDragActive(false);
        const dropped = e.dataTransfer.files[0];
        if (dropped) onSelectFile(dropped);
      }}
    >
      <FolderUp className="size-9 text-[var(--accent)]" />
      <div className="flex flex-col items-center gap-1">
        <div className="flex flex-wrap items-center justify-center gap-2 text-sm font-medium text-[var(--text-primary)]">
          <span>
            {selectedFile ? selectedFile.name : '拖拽系统压缩包或镜像文件 (.tar.* / .img) 到此处'}
          </span>
          {selectedFile && (
            <Badge variant={isRaw ? 'warning' : 'accent'}>
              {isRaw ? '磁盘镜像' : '系统归档包'}
            </Badge>
          )}
        </div>
        <div className="text-xs text-[var(--text-secondary)]">
          {selectedFile
            ? `文件大小 ${formatBytes(selectedFile.size)}`
            : '支持 .tar.gz / .tar.xz / .tar.zst / .tar / .img / .img.gz 格式，选择后将自动创建容器'}
        </div>
      </div>
      <label className="cursor-pointer">
        <input
          type="file"
          className="hidden"
          accept=".gz,.xz,.zst,.tar,.img,.ext4"
          onChange={(e) => {
            const file = e.target.files?.[0];
            if (file) onSelectFile(file);
          }}
        />
        <span className="inline-flex items-center rounded-[var(--radius-control)] border border-[var(--border-hairline)] bg-[var(--surface-elevated)] px-3 py-1.5 text-xs font-medium text-[var(--text-primary)] hover:border-[var(--accent)]">
          选择本地文件
        </span>
      </label>
      {uploadProgress && (
        <div className="w-full max-w-md">
          <ProgressBar
            value={uploadPct}
            showValue
            label={
              awaitingServer
                ? '文件已上传完成，正在创建并初始化容器（请留意上方进度）…'
                : `上传中 ${formatBytes(uploadProgress.loaded)} / ${formatBytes(uploadProgress.total)}`
            }
          />
          {!awaitingServer && (
            <Button size="sm" variant="danger" className="mt-2" onClick={onCancelUpload}>
              取消上传
            </Button>
          )}
        </div>
      )}
    </Card>
  );
}
