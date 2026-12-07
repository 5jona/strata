import { Badge, Button, Card, cn, ProgressBar } from '@gojona/ui';
import {
  Box,
  ChevronDown,
  ChevronUp,
  Code2,
  Copy,
  Download,
  HardDrive,
  Maximize2,
  Play,
  RotateCw,
  Settings,
  Square,
  Star,
  Terminal,
  Trash2,
} from 'lucide-react';
import { formatBytes, formatContainerError, formatUptime, phaseBadgeMeta } from '../lib/format.ts';
import type { ContainerStatusSnapshot } from '../types/protocol.ts';

export interface ContainerCardProps {
  container: ContainerStatusSnapshot;
  isDefault: boolean;
  expanded: boolean;
  busy: boolean;
  onToggleExpand: () => void;
  onStart: () => void;
  onStop: () => void;
  onRestart: () => void;
  onOpenTerminal: () => void;
  onOpenVsCode: () => void;
  onCopySsh: () => void;
  onSetDefault: () => void;
  onResize: () => void;
  onClone: () => void;
  onExport: () => void;
  onConfig: () => void;
  onDelete: () => void;
}

/**
 * Progressive-disclosure container card with essential status badges,
 * 1-click daily actions, and expandable maintenance tray.
 */
export function ContainerCard({
  container,
  isDefault,
  expanded,
  busy,
  onToggleExpand,
  onStart,
  onStop,
  onRestart,
  onOpenTerminal,
  onOpenVsCode,
  onCopySsh,
  onSetDefault,
  onResize,
  onClone,
  onExport,
  onConfig,
  onDelete,
}: ContainerCardProps) {
  const phase = phaseBadgeMeta(container.phase);
  const running = container.phase === 'running';
  const diskRatio =
    container.disk.imageVirtualBytes > 0
      ? Math.min(
          100,
          Math.round((container.disk.imageAllocatedBytes / container.disk.imageVirtualBytes) * 100),
        )
      : 0;

  return (
    <Card className="overflow-hidden border-[var(--border-hairline)] p-0">
      <div className="flex flex-wrap items-center gap-3 px-4 py-3">
        <div className="flex min-w-[220px] flex-1 items-center gap-3">
          <div
            className={cn(
              'flex size-10 shrink-0 items-center justify-center rounded-[var(--radius-control)] border',
              running
                ? 'border-[var(--success)]/35 bg-[var(--success)]/12 text-[var(--success)]'
                : 'border-[var(--border-hairline)] bg-[var(--surface-elevated)] text-[var(--text-secondary)]',
            )}
          >
            <Box className="size-5" />
          </div>
          <div className="min-w-0 flex-1">
            <div className="flex flex-wrap items-center gap-1.5">
              <span className="truncate text-sm font-semibold text-[var(--text-primary)]">
                {container.id}
              </span>
              <Badge variant={phase.variant}>{phase.label}</Badge>
              {isDefault && <Badge variant="accent">默认</Badge>}
              <Badge variant="neutral">
                {container.initMode === 'systemd' ? 'systemd' : '轻量'}
              </Badge>
              {container.autoStart && <Badge variant="neutral">开机自启</Badge>}
              {container.sshEnabled && <Badge variant="success">SSH :{container.sshPort}</Badge>}
            </div>
            <div className="mt-0.5 flex flex-wrap items-center gap-x-3 gap-y-0.5 font-mono text-[11px] text-[var(--text-secondary)]">
              <span>{container.hostname}</span>
              <span>用户 {container.defaultUser}</span>
              <span>UID {container.uidMapStart}</span>
              {running && container.nsPid !== undefined && <span>PID {container.nsPid}</span>}
              {running && <span>运行 {formatUptime(container.uptimeMs)}</span>}
            </div>
          </div>
        </div>

        <div className="w-44 shrink-0">
          <div className="mb-1 flex items-center justify-between text-[11px] text-[var(--text-secondary)]">
            <span className="flex items-center gap-1">
              <HardDrive className="size-3" />
              磁盘占用
            </span>
            <span className="font-mono">
              {formatBytes(container.disk.imageAllocatedBytes)} /{' '}
              {formatBytes(container.disk.imageVirtualBytes)}
            </span>
          </div>
          <ProgressBar
            size="sm"
            value={diskRatio}
            tone={diskRatio > 85 ? 'warning' : 'accent'}
            ariaLabel={`${container.id} 磁盘占用 ${diskRatio}%`}
          />
        </div>

        <div className="flex shrink-0 items-center gap-1.5">
          {running ? (
            <Button size="sm" variant="secondary" disabled={busy} onClick={onStop}>
              <Square className="size-3.5" />
              停止
            </Button>
          ) : (
            <Button size="sm" variant="primary" disabled={busy} onClick={onStart}>
              <Play className="size-3.5" />
              启动
            </Button>
          )}
          <Button
            size="icon-sm"
            variant="secondary"
            disabled={!running}
            title="打开内置终端标签页"
            aria-label={`打开 ${container.id} 终端`}
            onClick={onOpenTerminal}
          >
            <Terminal className="size-3.5" />
          </Button>
          <Button
            size="icon-sm"
            variant="secondary"
            disabled={!running}
            title={
              container.sshEnabled
                ? '在 VS Code Remote-SSH 中打开'
                : '请先在「容器设置」中开启 SSH 服务'
            }
            aria-label={`在 VS Code 中打开 ${container.id}`}
            onClick={onOpenVsCode}
          >
            <Code2 className="size-3.5" />
          </Button>
          {container.sshEnabled && (
            <Button
              size="icon-sm"
              variant="secondary"
              title="复制 SSH 连接命令"
              aria-label={`复制 ${container.id} SSH 命令`}
              onClick={onCopySsh}
            >
              <Copy className="size-3.5" />
            </Button>
          )}
          <Button
            size="icon-sm"
            variant="ghost"
            aria-expanded={expanded}
            aria-label={expanded ? '收起更多操作' : '展开更多操作'}
            onClick={onToggleExpand}
          >
            {expanded ? <ChevronUp className="size-4" /> : <ChevronDown className="size-4" />}
          </Button>
        </div>
      </div>

      {container.lastError && (
        <div className="border-t border-[var(--border-hairline)] bg-[var(--danger)]/8 px-4 py-2 text-xs text-[var(--danger)]">
          {formatContainerError(container.lastError)}
        </div>
      )}

      {expanded && (
        <div className="strata-tray-expand flex flex-wrap items-center justify-between gap-2 border-t border-[var(--border-hairline)] bg-[var(--surface-elevated)]/75 px-4 py-2.5">
          <div className="flex flex-wrap items-center gap-1.5">
            {!isDefault && (
              <Button size="sm" variant="ghost" disabled={busy} onClick={onSetDefault}>
                <Star className="size-3.5" />
                设为默认容器
              </Button>
            )}
            <Button size="sm" variant="ghost" disabled={busy} onClick={onRestart}>
              <RotateCw className="size-3.5" />
              重启
            </Button>
            <Button size="sm" variant="ghost" disabled={busy} onClick={onResize}>
              <Maximize2 className="size-3.5" />
              扩容
            </Button>
            <Button size="sm" variant="ghost" disabled={busy} onClick={onClone}>
              <Copy className="size-3.5" />
              克隆
            </Button>
            <Button size="sm" variant="ghost" disabled={busy} onClick={onExport}>
              <Download className="size-3.5" />
              备份导出 (.tar.gz)
            </Button>
            <Button size="sm" variant="ghost" disabled={busy} onClick={onConfig}>
              <Settings className="size-3.5" />
              容器设置
            </Button>
          </div>
          <Button size="sm" variant="danger" disabled={busy} onClick={onDelete}>
            <Trash2 className="size-3.5" />
            删除
          </Button>
        </div>
      )}
    </Card>
  );
}
