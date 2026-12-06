import { Badge, Button, Card, Input, SegmentedControl, StatusBanner } from '@gojona/ui';
import { Copy, FolderUp, Globe, Link2, RefreshCw } from 'lucide-react';
import type { ImageCacheSummary } from '../../types/device.ts';
import type { ContainerStatusSnapshot, DistroEntry, DistroMirror } from '../../types/protocol.ts';
import { LocalImportDropzone } from '../LocalImportDropzone.tsx';
import type { InstallSourceMode } from './installHelpers.ts';
import { OnlineDistroCatalog } from './OnlineDistroCatalog.tsx';

export interface InstallSourceSelectorProps {
  sourceMode: InstallSourceMode;
  onSourceModeChange: (mode: InstallSourceMode) => void;
  mirror: DistroMirror;
  onMirrorChange: (mirror: DistroMirror) => void;
  customMirrorUrl: string;
  onCustomMirrorUrlChange: (url: string) => void;
  catalog: DistroEntry[];
  loadingCatalog: boolean;
  selectedDistro: DistroEntry | null;
  onSelectDistro: (entry: DistroEntry) => void;
  onRefreshCatalog: () => void;
  sourceUrl: string;
  onSourceUrlChange: (url: string) => void;
  selectedFile: File | null;
  uploadProgress: { loaded: number; total: number } | null;
  onSelectFile: (file: File) => void;
  onCancelUpload: () => void;
  containers: ContainerStatusSnapshot[];
  cloneSourceId: string;
  onCloneSourceIdChange: (id: string) => void;
  cacheSummary?: ImageCacheSummary | null;
  clearingCache?: boolean;
  isDistroCached?: (entry: DistroEntry) => boolean;
  onOpenCacheDir?: () => void;
  onClearCache?: () => void;
}

/** Step 1 glass section: unified 4-source container provisioning selector. */
export function InstallSourceSelector({
  sourceMode,
  onSourceModeChange,
  mirror,
  onMirrorChange,
  customMirrorUrl,
  onCustomMirrorUrlChange,
  catalog,
  loadingCatalog,
  selectedDistro,
  onSelectDistro,
  onRefreshCatalog,
  sourceUrl,
  onSourceUrlChange,
  selectedFile,
  uploadProgress,
  onSelectFile,
  onCancelUpload,
  containers,
  cloneSourceId,
  onCloneSourceIdChange,
  cacheSummary,
  clearingCache,
  isDistroCached,
  onOpenCacheDir,
  onClearCache,
}: InstallSourceSelectorProps) {
  return (
    <Card className="strata-glass-section flex flex-col gap-3.5 p-4">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex items-center gap-2">
          <span className="flex size-5 items-center justify-center rounded-full bg-[var(--accent)]/15 font-mono text-[11px] font-semibold text-[var(--accent)]">
            1
          </span>
          <span className="text-sm font-semibold text-[var(--text-primary)]">选择系统来源</span>
          {sourceMode === 'online' && selectedDistro && (
            <Badge variant="accent">
              已选 {selectedDistro.os} {selectedDistro.release}
            </Badge>
          )}
        </div>
        <SegmentedControl
          size="sm"
          value={sourceMode}
          onValueChange={onSourceModeChange}
          options={[
            { value: 'online', label: '在线系统', icon: <Globe className="size-3.5" /> },
            { value: 'url', label: '链接拉取', icon: <Link2 className="size-3.5" /> },
            { value: 'local', label: '本地文件', icon: <FolderUp className="size-3.5" /> },
            { value: 'clone', label: '克隆容器', icon: <Copy className="size-3.5" /> },
          ]}
        />
      </div>

      {sourceMode === 'online' && (
        <div className="flex flex-col gap-3 border-t border-[var(--border-hairline)] pt-3">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div className="flex flex-wrap items-center gap-2">
              <span className="text-xs font-medium text-[var(--text-secondary)]">下载镜像源</span>
              <SegmentedControl
                size="sm"
                value={mirror}
                onValueChange={onMirrorChange}
                options={[
                  { value: 'tuna', label: '清华镜像站（推荐）' },
                  { value: 'official', label: '官方源' },
                  { value: 'custom', label: '自定义' },
                ]}
              />
            </div>
            <Button
              size="sm"
              variant="secondary"
              disabled={loadingCatalog}
              onClick={onRefreshCatalog}
            >
              <RefreshCw className={`size-3.5 ${loadingCatalog ? 'animate-spin' : ''}`} />
              刷新列表
            </Button>
          </div>

          {mirror === 'custom' && (
            <div className="flex items-center gap-2">
              <Input
                mono
                className="flex-1"
                value={customMirrorUrl}
                placeholder="输入镜像站地址，例如 https://mirrors.example.com/lxc-images"
                onChange={(e) => onCustomMirrorUrlChange(e.target.value)}
              />
              <Button
                size="sm"
                variant="primary"
                disabled={loadingCatalog}
                onClick={onRefreshCatalog}
              >
                加载列表
              </Button>
            </div>
          )}

          <OnlineDistroCatalog
            catalog={catalog}
            loadingCatalog={loadingCatalog}
            selectedDistro={selectedDistro}
            onSelectDistro={onSelectDistro}
            onRefreshCatalog={onRefreshCatalog}
            onSourceModeChange={onSourceModeChange}
            cacheSummary={cacheSummary}
            clearingCache={clearingCache}
            isDistroCached={isDistroCached}
            onOpenCacheDir={onOpenCacheDir}
            onClearCache={onClearCache}
          />
        </div>
      )}

      {sourceMode === 'url' && (
        <div className="flex flex-col gap-1.5 border-t border-[var(--border-hairline)] pt-3">
          <span className="text-xs font-medium text-[var(--text-secondary)]">
            系统镜像下载链接 (HTTPS)
          </span>
          <Input
            mono
            value={sourceUrl}
            placeholder="https://example.com/rootfs-arm64.tar.xz（支持 .tar.xz / .tar.gz / .img.gz）"
            onChange={(e) => onSourceUrlChange(e.target.value)}
          />
        </div>
      )}

      {sourceMode === 'local' && (
        <div className="border-t border-[var(--border-hairline)] pt-3">
          <LocalImportDropzone
            selectedFile={selectedFile}
            uploadProgress={uploadProgress}
            onSelectFile={onSelectFile}
            onCancelUpload={onCancelUpload}
          />
        </div>
      )}

      {sourceMode === 'clone' && (
        <div className="flex flex-col gap-3 border-t border-[var(--border-hairline)] pt-3">
          {containers.length === 0 ? (
            <StatusBanner
              tone="info"
              title="暂无可克隆的现有容器"
              description="请先通过在线系统或本地文件创建至少一个容器。"
            />
          ) : (
            <>
              <span className="text-xs font-medium text-[var(--text-secondary)]">
                选择要克隆的源容器
              </span>
              <div className="grid grid-cols-1 gap-2 sm:grid-cols-2 lg:grid-cols-3">
                {containers.map((c) => {
                  const selected = cloneSourceId === c.id;
                  return (
                    <button
                      key={c.id}
                      type="button"
                      data-active={selected ? 'true' : 'false'}
                      onClick={() => onCloneSourceIdChange(c.id)}
                      className="strata-option-tile flex items-center justify-between px-3 py-2.5 text-left"
                    >
                      <div className="min-w-0">
                        <div className="truncate text-xs font-semibold text-[var(--text-primary)]">
                          {c.id}
                        </div>
                        <div className="truncate font-mono text-[11px] text-[var(--text-secondary)]">
                          {c.hostname}
                        </div>
                      </div>
                      <Badge variant={selected ? 'accent' : 'neutral'}>
                        {selected ? '已选' : '克隆源'}
                      </Badge>
                    </button>
                  );
                })}
              </div>
            </>
          )}
        </div>
      )}
    </Card>
  );
}
