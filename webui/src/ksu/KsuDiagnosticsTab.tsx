import { Badge, Button, Card, LogConsole, type LogEntry, SegmentedControl } from '@gojona/ui';
import { CheckCircle2, Cpu, RefreshCw, XCircle } from 'lucide-react';
import { useState } from 'react';
import type { KernelCapabilitiesResult } from '../types.ts';

/** Props accepted by `KsuDiagnosticsTab`. */
export interface KsuDiagnosticsTabProps {
  daemonLogs: readonly LogEntry[];
  containerLogs: readonly LogEntry[];
  capabilities: KernelCapabilitiesResult | null;
  hasContainer?: boolean;
  busy: boolean;
  onRefresh: () => Promise<void>;
  onCopyLog: (text: string) => Promise<boolean>;
}

const CAPABILITY_ITEMS: ReadonlyArray<{
  key: keyof Omit<KernelCapabilitiesResult, 'kernelRelease'>;
  label: string;
  hint: string;
}> = [
  { key: 'pidNs', label: 'PID 命名空间', hint: '独立进程号空间，支持 systemd 作为 PID 1' },
  { key: 'userNs', label: 'User 命名空间', hint: '独立 UID/GID 映射，支持标准 root 与非特权用户' },
  { key: 'ipcNs', label: 'IPC 命名空间', hint: '隔离 POSIX 消息队列与进程间通信' },
  { key: 'posixMqueue', label: 'POSIX 消息队列', hint: '支持容器内独立挂载 /dev/mqueue' },
  { key: 'idmappedMounts', label: 'ID-Mapped 挂载', hint: '无需复制文件即可完成 USER_NS UID 映射' },
  { key: 'tmpfsXattr', label: 'Tmpfs 扩展属性', hint: '支持 /run 与 /tmp 上的能力及安全扩展属性' },
  {
    key: 'containerExemptionPresent',
    label: 'OEM 安全钩子豁免',
    hint: '容器 USER_NS 提权转换免受宿主机误报拦截',
  },
  { key: 'systemdReady', label: 'systemd 就绪', hint: '完整支持 systemd PID 1 与服务单元管理' },
  { key: 'cgroupV2', label: 'cgroup v2 资源控制', hint: '进程组隔离、子树委派与安全排空' },
  { key: 'cgroupPids', label: 'cgroup pids 控制器', hint: '限制容器最大进程数，防 fork 炸弹' },
  { key: 'cgroupBpf', label: 'cgroup BPF', hint: '内核级网络与行为追踪' },
  { key: 'netNs', label: 'Network 命名空间', hint: '独立网络命名空间与用户态 TUN 网络隔离' },
  { key: 'overlayFs', label: 'OverlayFS', hint: '联合分层挂载' },
  { key: 'fuseFs', label: 'FUSE 文件系统', hint: '支持用户态虚拟挂载' },
  { key: 'ioUring', label: 'io_uring', hint: '高吞吐异步 I/O 加速' },
  { key: 'sysvIpc', label: 'SYSVIPC 共享内存', hint: '传统 System V 共享内存与信号量' },
  { key: 'devtmpfs', label: 'devtmpfs 动态设备树', hint: '传统内核动态设备文件系统' },
  { key: 'kvm', label: 'KVM 硬件虚拟化', hint: '嵌套虚拟机加速' },
  { key: 'dockerReady', label: 'Docker 引擎就绪', hint: '直接运行 OCI 容器引擎' },
];

/** Tab 4: daemon/container log inspector and kernel capability matrix. */
export function KsuDiagnosticsTab({
  daemonLogs,
  containerLogs,
  capabilities,
  hasContainer = true,
  busy,
  onRefresh,
  onCopyLog,
}: KsuDiagnosticsTabProps) {
  const [logSource, setLogSource] = useState<'daemon' | 'container'>('daemon');
  const activeSource = hasContainer ? logSource : 'daemon';
  const activeEntries = activeSource === 'daemon' ? daemonLogs : containerLogs;

  return (
    <div className="grid grid-cols-1 gap-3 md:grid-cols-12">
      <div className="flex flex-col gap-3 md:col-span-7">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <SegmentedControl
            value={activeSource}
            onValueChange={(v) => setLogSource(v === 'container' ? 'container' : 'daemon')}
            options={
              hasContainer
                ? [
                    { value: 'daemon', label: '后台服务日志' },
                    { value: 'container', label: '容器运行日志' },
                  ]
                : [{ value: 'daemon', label: '后台服务日志' }]
            }
          />
          <Button size="sm" variant="secondary" disabled={busy} onClick={() => void onRefresh()}>
            <RefreshCw className="size-3.5" />
            刷新日志与内核能力
          </Button>
        </div>

        <LogConsole
          title={activeSource === 'daemon' ? 'Strata 后台服务日志' : '容器启动与服务日志'}
          entries={activeEntries}
          searchable
          filterable
          onCopy={onCopyLog}
          maxHeightClassName="max-h-80"
        />
      </div>

      <div className="flex flex-col gap-3 md:col-span-5">
        <Card className="flex flex-col gap-2.5 p-3">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div className="flex min-w-0 items-center gap-1.5">
              <Cpu className="size-3.5 shrink-0 text-[var(--accent)]" />
              <span className="truncate text-xs font-medium text-[var(--text-primary)]">
                内核容器能力探测
              </span>
            </div>
            {capabilities ? (
              <div className="flex flex-wrap items-center gap-1">
                <Badge className="shrink-0" variant="neutral">
                  {capabilities.kernelRelease}
                </Badge>
                <Badge
                  className="shrink-0"
                  variant={capabilities.systemdReady ? 'success' : 'accent'}
                >
                  {capabilities.systemdReady ? '完整 Linux 环境' : '轻量兼容模式'}
                </Badge>
              </div>
            ) : null}
          </div>

          {capabilities ? (
            <div className="grid grid-cols-1 gap-1.5 sm:grid-cols-2 md:grid-cols-1">
              {CAPABILITY_ITEMS.map(({ key, label, hint }) => {
                const supported = capabilities[key];
                return (
                  <div
                    key={key}
                    className="flex items-center justify-between gap-2 rounded-[var(--radius-control)] border border-[var(--border-hairline)] bg-[var(--surface-elevated)] px-2.5 py-1.5"
                  >
                    <div className="min-w-0">
                      <div className="truncate text-[11px] font-medium text-[var(--text-primary)]">
                        {label}
                      </div>
                      <div className="truncate text-[10px] text-[var(--text-secondary)]">
                        {hint}
                      </div>
                    </div>
                    {supported ? (
                      <CheckCircle2 className="size-3.5 shrink-0 text-[var(--success)]" />
                    ) : (
                      <XCircle className="size-3.5 shrink-0 text-[var(--text-secondary)] opacity-50" />
                    )}
                  </div>
                );
              })}
            </div>
          ) : (
            <p className="text-[11px] text-[var(--text-secondary)]">暂无内核能力探测数据</p>
          )}
        </Card>
      </div>
    </div>
  );
}
