import { MetricTile } from '@gojona/ui';
import { Box, HardDrive, PlayCircle } from 'lucide-react';
import { formatBytes } from '../lib/format.ts';
import type { ContainerStatusSnapshot } from '../types/protocol.ts';

export interface ContainersKpiStripProps {
  containers: ContainerStatusSnapshot[];
}

/** Top 3-tile overview strip for the desktop Containers view. */
export function ContainersKpiStrip({ containers }: ContainersKpiStripProps) {
  const totalAllocated = containers.reduce((sum, c) => sum + c.disk.imageAllocatedBytes, 0);
  const runningCount = containers.filter((c) => c.phase === 'running').length;

  return (
    <div className="grid grid-cols-1 gap-3 sm:grid-cols-3">
      <MetricTile
        label="容器数量"
        value={containers.length}
        unit="个"
        icon={<Box className="size-4 text-[var(--accent)]" />}
      />
      <MetricTile
        label="运行中"
        value={runningCount}
        unit="个"
        icon={<PlayCircle className="size-4 text-[var(--accent)]" />}
        statusLabel={runningCount > 0 ? '活跃' : '空闲'}
        statusVariant={runningCount > 0 ? 'success' : 'neutral'}
      />
      <MetricTile
        label="磁盘占用"
        value={formatBytes(totalAllocated)}
        icon={<HardDrive className="size-4 text-[var(--accent)]" />}
      />
    </div>
  );
}
