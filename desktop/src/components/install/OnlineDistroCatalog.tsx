import { Badge, Button, cn, copyTextWithFallback, Input, StatusBanner, useToast } from '@gojona/ui';
import { Check, Copy, FolderOpen, HardDrive, Search, ShieldCheck, Trash2 } from 'lucide-react';
import { useState } from 'react';
import { formatBytes } from '../../lib/format.ts';
import type { ImageCacheSummary } from '../../types/device.ts';
import type { DistroEntry } from '../../types/protocol.ts';
import type { InstallSourceMode } from './installHelpers.ts';

export interface OnlineDistroCatalogProps {
  catalog: DistroEntry[];
  loadingCatalog: boolean;
  selectedDistro: DistroEntry | null;
  onSelectDistro: (entry: DistroEntry) => void;
  onRefreshCatalog: () => void;
  onSourceModeChange: (mode: InstallSourceMode) => void;
  cacheSummary?: ImageCacheSummary | null;
  clearingCache?: boolean;
  isDistroCached?: (entry: DistroEntry) => boolean;
  onOpenCacheDir?: () => void;
  onClearCache?: () => void;
}

/** Searchable, OS-filterable online ARM64 distro catalog grid with loading and empty states. */
export function OnlineDistroCatalog({
  catalog,
  loadingCatalog,
  selectedDistro,
  onSelectDistro,
  onRefreshCatalog,
  onSourceModeChange,
  cacheSummary = null,
  clearingCache = false,
  isDistroCached,
  onOpenCacheDir,
  onClearCache,
}: OnlineDistroCatalogProps) {
  const { pushToast } = useToast();
  const [osFilter, setOsFilter] = useState('all');
  const [searchQuery, setSearchQuery] = useState('');

  const osFamilies = ['all', 'Ubuntu', 'Debian', 'Alpine', 'Arch'];
  const q = searchQuery.trim().toLowerCase();
  const filteredCatalog = catalog.filter((item) => {
    if (osFilter !== 'all' && !item.os.toLowerCase().includes(osFilter.toLowerCase())) return false;
    if (!q) return true;
    return (
      item.os.toLowerCase().includes(q) ||
      item.release.toLowerCase().includes(q) ||
      item.releaseTitle.toLowerCase().includes(q)
    );
  });

  return (
    <>
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex flex-wrap items-center gap-1">
          {osFamilies.map((family) => (
            <Button
              key={family}
              size="sm"
              variant={osFilter === family ? 'pill' : 'ghost'}
              onClick={() => setOsFilter(family)}
            >
              {family === 'all' ? '全部系统' : family}
            </Button>
          ))}
        </div>
        <div className="relative w-60">
          <Search className="pointer-events-none absolute top-1/2 left-2.5 size-3.5 -translate-y-1/2 text-[var(--text-secondary)]" />
          <Input
            className="pl-8"
            value={searchQuery}
            placeholder="搜索系统名或代号…"
            onChange={(e) => setSearchQuery(e.target.value)}
          />
        </div>
      </div>

      {loadingCatalog && filteredCatalog.length === 0 ? (
        <StatusBanner
          tone="info"
          title="正在加载可用系统列表…"
          description="正在从镜像站获取系统列表，请稍候。"
        />
      ) : filteredCatalog.length === 0 ? (
        catalog.length === 0 ? (
          <StatusBanner
            tone="warning"
            title="暂无可用的在线系统列表"
            description="未能获取到系统列表，请尝试刷新列表、切换镜像源，或使用链接拉取/本地文件导入。"
            action={
              <div className="flex flex-wrap items-center gap-2">
                <Button size="sm" variant="secondary" onClick={onRefreshCatalog}>
                  刷新列表
                </Button>
                <Button size="sm" variant="ghost" onClick={() => onSourceModeChange('url')}>
                  链接拉取
                </Button>
                <Button size="sm" variant="ghost" onClick={() => onSourceModeChange('local')}>
                  本地文件
                </Button>
              </div>
            }
          />
        ) : (
          <StatusBanner
            tone="info"
            title="未找到匹配的系统"
            description="当前系统分类或搜索关键词未匹配到任何条目，可重置筛选查看全部镜像。"
            action={
              <Button
                size="sm"
                variant="secondary"
                onClick={() => {
                  setOsFilter('all');
                  setSearchQuery('');
                }}
              >
                重置筛选
              </Button>
            }
          />
        )
      ) : (
        <div className="flex flex-col gap-2.5">
          <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-2 lg:grid-cols-3">
            {filteredCatalog.map((item) => {
              const selected = selectedDistro?.id === item.id;
              return (
                <button
                  key={item.id}
                  type="button"
                  data-active={selected ? 'true' : 'false'}
                  onClick={() => onSelectDistro(item)}
                  className="strata-option-tile flex flex-col gap-1.5 p-3.5 text-left"
                >
                  <div className="flex items-center justify-between gap-2">
                    <div className="flex min-w-0 items-center gap-2">
                      <span
                        className={cn(
                          'flex size-4 shrink-0 items-center justify-center rounded-full border transition-colors',
                          selected
                            ? 'border-[var(--accent)] bg-[var(--accent)] text-white'
                            : 'border-[var(--border-hairline)] bg-[var(--surface-card)]',
                        )}
                      >
                        {selected && <Check className="size-2.5" />}
                      </span>
                      <span className="truncate text-sm font-semibold text-[var(--text-primary)]">
                        {item.os}
                      </span>
                    </div>
                    <div className="flex shrink-0 items-center gap-1">
                      {isDistroCached?.(item) && <Badge variant="accent">已缓存</Badge>}
                      {(item.id.includes('ubuntu:noble') ||
                        item.id.includes('debian:bookworm')) && (
                        <Badge variant="success">推荐</Badge>
                      )}
                      <Badge variant={selected ? 'accent' : 'neutral'}>{item.arch}</Badge>
                    </div>
                  </div>
                  <div className="pl-6 text-xs text-[var(--text-secondary)]">
                    {item.releaseTitle}
                  </div>
                  <div className="mt-1 flex items-center justify-between pl-6 font-mono text-[11px] text-[var(--text-secondary)]">
                    <span>{item.version}</span>
                    <span>{formatBytes(item.sizeBytes)}</span>
                  </div>
                </button>
              );
            })}
          </div>

          {selectedDistro?.downloadUrl && (
            <div className="flex flex-col gap-1.5 rounded-[var(--radius-control)] border border-[var(--border-hairline)] bg-[var(--surface-elevated)]/55 px-3 py-2.5">
              <div className="flex flex-wrap items-center justify-between gap-2">
                <div className="flex min-w-0 flex-1 items-center gap-2">
                  <span className="shrink-0 text-xs font-medium text-[var(--text-secondary)]">
                    直链下载：
                  </span>
                  <code
                    title={selectedDistro.downloadUrl}
                    className="min-w-0 flex-1 truncate font-mono text-[11px] text-[var(--text-primary)]"
                  >
                    {selectedDistro.downloadUrl}
                  </code>
                </div>
                <div className="flex shrink-0 flex-wrap items-center gap-1.5">
                  <Button
                    size="sm"
                    variant="secondary"
                    onClick={() => {
                      void copyTextWithFallback(selectedDistro.downloadUrl).then((ok) =>
                        pushToast(
                          ok ? '已复制镜像下载链接' : '复制下载链接失败',
                          ok ? 'success' : 'warning',
                        ),
                      );
                    }}
                  >
                    <Copy className="size-3.5" />
                    复制下载链接
                  </Button>
                  {selectedDistro.sha256 && (
                    <Button
                      size="sm"
                      variant="ghost"
                      title={selectedDistro.sha256}
                      onClick={() => {
                        void copyTextWithFallback(selectedDistro.sha256 ?? '').then((ok) =>
                          pushToast(
                            ok ? '已复制 SHA-256 校验值' : '复制 SHA-256 失败',
                            ok ? 'success' : 'warning',
                          ),
                        );
                      }}
                    >
                      <ShieldCheck className="size-3.5" />
                      复制 SHA-256
                    </Button>
                  )}
                </div>
              </div>
              <p className="text-[11px] text-[var(--text-secondary)]">
                桌面端会自动将下载过的系统镜像缓存在本机，重装或给其他容器复用时无需重复下载。
              </p>
            </div>
          )}

          {cacheSummary && (
            <div className="flex flex-wrap items-center justify-between gap-2 rounded-[var(--radius-control)] border border-[var(--border-hairline)] bg-[var(--surface-card)]/45 px-3 py-2 text-xs">
              <div className="flex items-center gap-2 text-[var(--text-secondary)]">
                <HardDrive className="size-3.5 text-[var(--accent)]" />
                <span>
                  本机镜像缓存：{cacheSummary.entries.length} 个文件（共{' '}
                  <span className="font-mono text-[var(--text-primary)]">
                    {formatBytes(cacheSummary.totalBytes)}
                  </span>
                  ）
                </span>
              </div>
              <div className="flex items-center gap-1.5">
                {onOpenCacheDir && (
                  <Button size="sm" variant="ghost" onClick={onOpenCacheDir}>
                    <FolderOpen className="size-3.5" />
                    打开缓存目录
                  </Button>
                )}
                {onClearCache && cacheSummary.entries.length > 0 && (
                  <Button size="sm" variant="ghost" disabled={clearingCache} onClick={onClearCache}>
                    <Trash2 className="size-3.5" />
                    {clearingCache ? '清理中…' : '清理缓存'}
                  </Button>
                )}
              </div>
            </div>
          )}
        </div>
      )}
    </>
  );
}
