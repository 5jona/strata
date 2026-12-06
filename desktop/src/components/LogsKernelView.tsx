import {
  Badge,
  Button,
  Card,
  copyTextWithFallback,
  LogConsole,
  type LogEntry,
  SegmentedControl,
  Switch,
} from '@gojona/ui';
import { CheckCircle2, Cpu, RefreshCw, XCircle } from 'lucide-react';
import { useCallback, useEffect, useState } from 'react';
import type { StrataTransport } from '../transport/httpWsTransport.ts';
import type { ContainerStatusSnapshot, KernelCapabilitiesResult } from '../types/protocol.ts';
import { STRATA_METHODS } from '../types/rpc.ts';

export interface LogsKernelViewProps {
  transport: StrataTransport | null;
  capabilities: KernelCapabilitiesResult | null;
  containers: ContainerStatusSnapshot[];
}

const KERNEL_CAPS_LIST: ReadonlyArray<{
  key: keyof Omit<KernelCapabilitiesResult, 'kernelRelease'>;
  label: string;
}> = [
  { key: 'pidNs', label: 'PID_NS' },
  { key: 'userNs', label: 'USER_NS' },
  { key: 'ipcNs', label: 'IPC_NS' },
  { key: 'posixMqueue', label: 'POSIX Mqueue' },
  { key: 'idmappedMounts', label: 'ID-Mapped 挂载' },
  { key: 'tmpfsXattr', label: 'Tmpfs xattr' },
  { key: 'containerExemptionPresent', label: 'OEM 安全钩子豁免' },
  { key: 'systemdReady', label: 'systemd 就绪' },
  { key: 'cgroupV2', label: 'cgroup v2' },
  { key: 'netNs', label: 'NET_NS' },
  { key: 'overlayFs', label: 'OverlayFS' },
  { key: 'fuseFs', label: 'FUSE' },
  { key: 'ioUring', label: 'io_uring' },
  { key: 'dockerReady', label: 'Docker 就绪' },
];

/**
 * Runtime log viewer and kernel container capability matrix for daemon and containers.
 */
export function LogsKernelView({ transport, capabilities, containers }: LogsKernelViewProps) {
  const [logSource, setLogSource] = useState<'daemon' | string>('daemon');
  const [lines, setLines] = useState<string[]>([]);
  const [loading, setLoading] = useState(false);
  const [autoScroll, setAutoScroll] = useState(true);

  const loadLogs = useCallback(async () => {
    if (!transport) return;
    setLoading(true);
    try {
      if (logSource === 'daemon') {
        const res = await transport.invoke(STRATA_METHODS.DAEMON_LOGS, { lines: 250 });
        setLines(res.lines);
      } else {
        const res = await transport.invoke(STRATA_METHODS.CONTAINER_LOGS, {
          container: logSource,
          lines: 250,
        });
        setLines(res.lines);
      }
    } catch {
      setLines([]);
    } finally {
      setLoading(false);
    }
  }, [logSource, transport]);

  useEffect(() => {
    void loadLogs();
  }, [loadLogs]);

  const entries: LogEntry[] = lines.map((line, i) => ({
    id: `${logSource}-${i}`,
    timestamp: String(i + 1).padStart(3, '0'),
    level: /\[ERR|ERROR|panic|fail/i.test(line)
      ? 'error'
      : /\[WARN|WARN/i.test(line)
        ? 'warn'
        : 'info',
    message: line,
  }));

  return (
    <div className="flex h-full flex-col gap-4 overflow-y-auto p-5 strata-scroll">
      <div className="flex flex-wrap items-center justify-between gap-3">
        <div>
          <h1 className="text-lg font-semibold text-[var(--text-primary)]">运行日志与内核能力</h1>
          <p className="text-xs text-[var(--text-secondary)]">
            查看后台服务与各容器的实时输出，并检查当前内核容器特性支持状态
          </p>
        </div>
        <div className="flex flex-wrap items-center gap-3">
          <div className="flex items-center gap-1.5 text-xs text-[var(--text-secondary)]">
            <Switch checked={autoScroll} onCheckedChange={setAutoScroll} />
            <span>自动滚动</span>
          </div>
          <Button size="sm" variant="secondary" disabled={loading} onClick={() => void loadLogs()}>
            <RefreshCw className={`size-3.5 ${loading ? 'animate-spin' : ''}`} />
            刷新日志
          </Button>
        </div>
      </div>

      {capabilities && (
        <Card className="flex flex-col gap-2.5 p-3.5">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div className="flex items-center gap-2">
              <Cpu className="size-4 text-[var(--accent)]" />
              <span className="text-xs font-semibold text-[var(--text-primary)]">
                内核容器能力探测
              </span>
            </div>
            <div className="flex flex-wrap items-center gap-1.5">
              <Badge variant="neutral">{capabilities.kernelRelease}</Badge>
              <Badge variant={capabilities.systemdReady ? 'success' : 'accent'}>
                {capabilities.systemdReady ? '完整 Linux 环境' : '轻量兼容模式'}
              </Badge>
            </div>
          </div>
          <div className="flex flex-wrap gap-1.5">
            {KERNEL_CAPS_LIST.map(({ key, label }) => {
              const supported = capabilities[key];
              return (
                <span
                  key={key}
                  className="inline-flex items-center gap-1 rounded-[var(--radius-control)] border border-[var(--border-hairline)] bg-[var(--surface-elevated)] px-2 py-1 text-[11px] text-[var(--text-primary)]"
                >
                  {supported ? (
                    <CheckCircle2 className="size-3 text-[var(--success)]" />
                  ) : (
                    <XCircle className="size-3 text-[var(--text-secondary)] opacity-50" />
                  )}
                  {label}
                </span>
              );
            })}
          </div>
        </Card>
      )}

      <div className="flex items-center justify-between gap-2">
        <SegmentedControl
          size="sm"
          value={logSource}
          onValueChange={setLogSource}
          options={[
            { value: 'daemon', label: '后台日志' },
            ...containers.map((c) => ({ value: c.id, label: `容器 ${c.id}` })),
          ]}
        />
      </div>

      <LogConsole
        title={logSource === 'daemon' ? '后台运行日志' : `容器 ${logSource} 日志`}
        entries={entries}
        searchable
        filterable
        autoScroll={autoScroll}
        onCopy={(text) => copyTextWithFallback(text)}
        maxHeightClassName="max-h-[460px]"
        emptyMessage="暂无日志记录"
      />
    </div>
  );
}
