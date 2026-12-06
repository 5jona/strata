import { Badge, Button } from '@gojona/ui';
import { ArrowUpCircle, Check, Trash2 } from 'lucide-react';
import { useState } from 'react';
import type { InstalledToolItem, ToolManagerKind } from '../../types/protocol.ts';
import { type GroupedToolEntry, isProtectedTool } from './toolHelpers.ts';

export interface InstalledToolGroupCardProps {
  groupEntry: GroupedToolEntry;
  disabled: boolean;
  onUpgradeTool: (item: InstalledToolItem) => void;
  onUninstallVersion: (item: InstalledToolItem) => void;
  onUseVersion: (manager: ToolManagerKind, name: string, version: string, scope: 'global') => void;
  onOpenVersionPicker: (
    mode: 'install' | 'use',
    manager: ToolManagerKind,
    name: string,
    ver?: string,
  ) => void;
}

/** Compact row displaying tool name, active version, and concise update/version/uninstall actions. */
export function InstalledToolGroupCard({
  groupEntry: grp,
  disabled,
  onUpgradeTool,
  onUninstallVersion,
  onUseVersion,
  onOpenVersionPicker,
}: InstalledToolGroupCardProps) {
  const [confirming, setConfirming] = useState(false);
  const active = grp.activeItem;
  const isUvPython = grp.manager === 'uv' && active.backend === 'uv-python';
  const supportsVersions = grp.manager === 'mise';
  const canUpgrade =
    Boolean(active.outdated) && grp.manager !== 'system' && grp.manager !== 'manual' && !isUvPython;
  const protectedItem = isProtectedTool(active) || isUvPython;
  const showInstallPath = (grp.manager === 'manual' || isUvPython) && Boolean(active.installPath);

  return (
    <div className="flex flex-wrap items-center justify-between gap-2 px-4 py-2.5">
      <div className="flex min-w-0 flex-wrap items-center gap-2">
        <span className="text-sm font-semibold text-[var(--text-primary)]">{grp.name}</span>
        {active.version && active.version !== 'installed' && (
          <Badge variant="neutral">{active.version}</Badge>
        )}
        {showInstallPath && active.installPath && (
          <span
            className="max-w-xs truncate font-mono text-xs text-[var(--text-secondary)]"
            title={active.installPath}
          >
            {active.installPath}
          </span>
        )}
        {active.outdated && active.latestVersion && (
          <Badge variant="warning">可更新 → {active.latestVersion}</Badge>
        )}
        {grp.versions.length > 1 && (
          <div className="flex flex-wrap items-center gap-1">
            {grp.versions.slice(0, 4).map((verItem) =>
              verItem.active ? null : (
                <Button
                  key={verItem.version}
                  size="sm"
                  variant="ghost"
                  disabled={disabled}
                  title={`切换到 ${verItem.version}`}
                  onClick={() => onUseVersion(grp.manager, grp.name, verItem.version, 'global')}
                >
                  <Check className="size-3" />
                  {verItem.version}
                </Button>
              ),
            )}
          </div>
        )}
      </div>

      <div className="flex flex-wrap items-center gap-1.5">
        {supportsVersions && (
          <Button
            size="sm"
            variant="ghost"
            disabled={disabled}
            onClick={() => onOpenVersionPicker('install', grp.manager, grp.name, active.version)}
          >
            换版本
          </Button>
        )}
        {canUpgrade && (
          <Button
            size="sm"
            variant={active.outdated ? 'primary' : 'secondary'}
            disabled={disabled}
            onClick={() => onUpgradeTool(active)}
          >
            <ArrowUpCircle className="size-3.5" />
            更新
          </Button>
        )}
        {!protectedItem &&
          (confirming ? (
            <div className="flex items-center gap-1">
              <Button
                size="sm"
                variant="danger"
                disabled={disabled}
                onClick={() => {
                  setConfirming(false);
                  onUninstallVersion(active);
                }}
              >
                确认卸载
              </Button>
              <Button size="sm" variant="ghost" onClick={() => setConfirming(false)}>
                取消
              </Button>
            </div>
          ) : (
            <Button
              size="icon-sm"
              variant="ghost"
              disabled={disabled}
              title={`卸载 ${grp.name}`}
              aria-label={`卸载 ${grp.name}`}
              onClick={() => setConfirming(true)}
            >
              <Trash2 className="size-3.5 text-[var(--danger)]" />
            </Button>
          ))}
      </div>
    </div>
  );
}
