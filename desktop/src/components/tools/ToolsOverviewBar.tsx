import { Button, Card, StatusBanner } from '@gojona/ui';
import { Play, RefreshCw, Wrench } from 'lucide-react';
import type { ContainerStatusSnapshot } from '../../types/protocol.ts';

export interface ToolsOverviewBarProps {
  containers: ContainerStatusSnapshot[];
  selectedContainer: string;
  activeContainerRunning: boolean;
  busy: boolean;
  disabled: boolean;
  onSelectContainer: (id: string) => void;
  onStartContainer: () => void;
  onRefresh: () => void;
}

/** Compact header bar with container selector pills, stopped-container banner, and refresh. */
export function ToolsOverviewBar({
  containers,
  selectedContainer,
  activeContainerRunning,
  busy,
  disabled,
  onSelectContainer,
  onStartContainer,
  onRefresh,
}: ToolsOverviewBarProps) {
  return (
    <Card className="flex shrink-0 flex-col gap-3 p-4">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex flex-wrap items-center gap-2.5">
          <Wrench className="size-4 text-[var(--accent)]" />
          <h1 className="text-base font-semibold text-[var(--text-primary)]">工具管理</h1>
          <div className="flex items-center gap-1 rounded-[var(--radius-control)] border border-[var(--border-hairline)] bg-[var(--surface-elevated)] p-0.5">
            {containers.map((c) => (
              <Button
                key={c.id}
                size="sm"
                variant={selectedContainer === c.id ? 'pill' : 'ghost'}
                onClick={() => onSelectContainer(c.id)}
              >
                <span
                  className={`size-1.5 rounded-full ${
                    c.phase === 'running' ? 'bg-[var(--success)]' : 'bg-[var(--text-secondary)]/50'
                  }`}
                />
                {c.id}
              </Button>
            ))}
          </div>
        </div>

        <Button size="sm" variant="secondary" disabled={busy || disabled} onClick={onRefresh}>
          <RefreshCw className={`size-3.5 ${busy ? 'animate-spin' : ''}`} />
          刷新
        </Button>
      </div>

      {!activeContainerRunning && (
        <StatusBanner
          tone="warning"
          title={`容器「${selectedContainer}」当前未运行`}
          description="启动容器后即可安装常用工具、查看已装软件或调整镜像源。"
          action={
            <Button
              size="sm"
              variant="primary"
              disabled={busy || disabled}
              onClick={onStartContainer}
            >
              <Play className="size-3.5" />
              一键启动容器
            </Button>
          }
        />
      )}
    </Card>
  );
}
