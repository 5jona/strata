import { Badge, Button, Card, EmptyState, Input, StatusBanner } from '@gojona/ui';
import { ArrowUpCircle, Package, RefreshCw, Search, Terminal } from 'lucide-react';
import { useState } from 'react';
import type { InstalledToolItem, ToolManagerKind, ToolsListResult } from '../../types/protocol.ts';
import { InstalledToolGroupCard } from './InstalledToolGroupCard.tsx';
import { groupInstalledToolsByManager } from './toolHelpers.ts';

export interface ToolsInstalledTabProps {
  listResult: ToolsListResult | null;
  updatesChecked: boolean;
  checkingUpdates: boolean;
  containerRunning: boolean;
  busy: boolean;
  onCheckForUpdates: () => void;
  onUpgradeAll: () => void;
  onUpgradeTool: (item: InstalledToolItem) => void;
  onUninstallVersion: (item: InstalledToolItem) => void;
  onUseVersion: (manager: ToolManagerKind, name: string, version: string, scope: 'global') => void;
  onOpenTerminal?: () => void;
  onOpenVersionPicker: (
    mode: 'install' | 'use',
    manager: ToolManagerKind,
    name: string,
    ver?: string,
  ) => void;
}

/** Manager-grouped installed tools list with on-demand update checks and upgrade actions. */
export function ToolsInstalledTab({
  listResult,
  updatesChecked,
  checkingUpdates,
  containerRunning,
  busy,
  onCheckForUpdates,
  onUpgradeAll,
  onUpgradeTool,
  onUninstallVersion,
  onUseVersion,
  onOpenTerminal,
  onOpenVersionPicker,
}: ToolsInstalledTabProps) {
  const [query, setQuery] = useState('');

  const q = query.trim().toLowerCase();
  const filteredItems = (listResult?.items ?? []).filter((item) =>
    q
      ? item.name.toLowerCase().includes(q) ||
        (item.installPath?.toLowerCase().includes(q) ?? false)
      : true,
  );
  const sections = groupInstalledToolsByManager(filteredItems);
  const outdatedCount = sections.reduce(
    (sum, s) => sum + s.entries.filter((e) => e.activeItem.outdated).length,
    0,
  );
  const disabled = busy || !containerRunning;

  return (
    <div className="flex flex-col gap-3">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="relative min-w-[200px] flex-1 max-w-xs">
          <Search className="pointer-events-none absolute top-1/2 left-2.5 size-3.5 -translate-y-1/2 text-[var(--text-secondary)]" />
          <Input
            className="pl-8"
            value={query}
            placeholder="搜索已安装工具或路径…"
            onChange={(e) => setQuery(e.target.value)}
          />
        </div>
        <div className="flex flex-wrap items-center gap-2">
          {updatesChecked && outdatedCount === 0 && <Badge variant="success">已全部最新</Badge>}
          <Button
            size="sm"
            variant="secondary"
            disabled={disabled || checkingUpdates}
            onClick={onCheckForUpdates}
          >
            <RefreshCw className={`size-3.5 ${checkingUpdates ? 'animate-spin' : ''}`} />
            {checkingUpdates ? '检查中…' : '检查更新'}
          </Button>
          {outdatedCount > 0 && (
            <Button size="sm" variant="primary" disabled={disabled} onClick={onUpgradeAll}>
              <ArrowUpCircle className="size-3.5" />
              全部升级 ({outdatedCount})
            </Button>
          )}
        </div>
      </div>

      {listResult?.outdatedWarning && (
        <StatusBanner
          tone="warning"
          title="检查更新提示"
          description={listResult.outdatedWarning}
        />
      )}

      {sections.length === 0 ? (
        <EmptyState
          icon={<Package className="size-8" />}
          title={containerRunning ? '暂无已发现工具' : '容器未运行，暂无法查看已安装工具'}
          description="Strata 不会预装或限制工具；你在终端通过 apt、mise、uv 或官方安装脚本安装工具后，将自动按来源归类展示。"
          {...(onOpenTerminal
            ? {
                action: (
                  <Button size="sm" variant="primary" onClick={onOpenTerminal}>
                    <Terminal className="size-3.5" />
                    打开终端安装工具
                  </Button>
                ),
              }
            : {})}
        />
      ) : (
        <div className="flex flex-col gap-3">
          {sections.map((section) => (
            <Card key={section.manager} className="overflow-hidden p-0">
              <div className="flex items-center justify-between border-b border-[var(--border-hairline)] bg-[var(--surface-subtle)]/50 px-4 py-2">
                <div className="flex items-center gap-2">
                  <span className="text-xs font-semibold uppercase tracking-wide text-[var(--text-primary)]">
                    {section.label}
                  </span>
                  {section.description && (
                    <span className="text-xs text-[var(--text-secondary)]">
                      {section.description}
                    </span>
                  )}
                </div>
                <Badge variant="neutral">{section.entries.length}</Badge>
              </div>
              <div className="divide-y divide-[var(--border-hairline)]">
                {section.entries.map((grp) => (
                  <InstalledToolGroupCard
                    key={grp.key}
                    groupEntry={grp}
                    disabled={disabled}
                    onUpgradeTool={onUpgradeTool}
                    onUninstallVersion={onUninstallVersion}
                    onUseVersion={onUseVersion}
                    onOpenVersionPicker={onOpenVersionPicker}
                  />
                ))}
              </div>
            </Card>
          ))}
        </div>
      )}
    </div>
  );
}
