import { Badge, Button, Card, Input, SettingRow, Switch, useToast } from '@gojona/ui';
import { Cable, Copy, Plus, RefreshCw, Trash2, Wifi } from 'lucide-react';
import { useCallback, useEffect, useState } from 'react';
import type { StrataTransport } from '../transport/httpWsTransport.ts';
import { tauriDeviceBridge } from '../transport/tauriBridge.ts';
import type { DeviceProfile, PortForwardEntry } from '../types/device.ts';
import type { WebStatusResult } from '../types/protocol.ts';
import { STRATA_METHODS } from '../types/rpc.ts';

export interface PortForwardAndApiCardProps {
  device: DeviceProfile | null;
  transport: StrataTransport | null;
  activeContainerSshPort: number;
  webStatus: WebStatusResult | null;
  busy: boolean;
  setBusy: (busy: boolean) => void;
  onRefresh: () => Promise<void>;
  onCopyText: (text: string, label: string) => void;
  runAction: <T>(label: string, fn: () => Promise<T>) => Promise<T | null>;
}

/**
 * Conditional USB/ADB port-forwarding table and simple LAN access toggle.
 */
export function PortForwardAndApiCard({
  device,
  transport,
  activeContainerSshPort,
  webStatus,
  busy,
  setBusy,
  onRefresh,
  onCopyText,
  runAction,
}: PortForwardAndApiCardProps) {
  const { pushToast } = useToast();
  const [forwards, setForwards] = useState<PortForwardEntry[]>([]);
  const [remotePort, setRemotePort] = useState(String(activeContainerSshPort));
  const [localPort, setLocalPort] = useState('');

  useEffect(() => {
    setRemotePort(String(activeContainerSshPort));
  }, [activeContainerSshPort]);

  const serial = device?.serial?.trim() ?? '';
  const loadForwards = useCallback(async () => {
    if (!serial) {
      setForwards([]);
      return;
    }
    try {
      const list = await tauriDeviceBridge.listPortForwards(serial);
      setForwards(list);
    } catch {
      setForwards([]);
    }
  }, [serial]);

  useEffect(() => {
    void loadForwards();
  }, [loadForwards]);

  const handleCreateForward = async () => {
    if (!serial) return;
    const remote = Number(remotePort);
    const local = localPort.trim() ? Number(localPort) : undefined;
    if (!Number.isInteger(remote) || remote < 1 || remote > 65535) {
      pushToast('请输入有效的容器端口 (1-65535)', 'warning');
      return;
    }
    setBusy(true);
    const entry = await runAction('建立端口转发', () =>
      tauriDeviceBridge.forwardDevicePort(serial, remote, local),
    );
    if (entry) {
      setLocalPort('');
      await loadForwards();
      pushToast(`已建立转发 127.0.0.1:${entry.localPort} → 容器:${entry.remotePort}`, 'success');
    }
    setBusy(false);
  };

  return (
    <div className="flex flex-col gap-4">
      {serial && (
        <Card className="flex flex-col gap-3 p-4">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div className="flex items-center gap-2">
              <Cable className="size-4 text-[var(--accent)]" />
              <span className="text-sm font-semibold text-[var(--text-primary)]">端口转发</span>
            </div>
            <Button
              size="icon-sm"
              variant="ghost"
              aria-label="刷新端口转发列表"
              onClick={() => void loadForwards()}
            >
              <RefreshCw className="size-3.5" />
            </Button>
          </div>

          <div className="flex flex-wrap items-center gap-2">
            <Input
              mono
              className="w-32"
              value={remotePort}
              placeholder="容器端口"
              aria-label="容器目标端口"
              onChange={(e) => setRemotePort(e.target.value)}
            />
            <Input
              mono
              className="w-36"
              value={localPort}
              placeholder="本地端口 (自动)"
              aria-label="本地端口"
              onChange={(e) => setLocalPort(e.target.value)}
            />
            <Button
              size="sm"
              variant="secondary"
              onClick={() => setRemotePort(String(activeContainerSshPort))}
            >
              SSH ({activeContainerSshPort})
            </Button>
            <Button
              size="sm"
              variant="primary"
              disabled={busy}
              onClick={() => void handleCreateForward()}
            >
              <Plus className="size-3.5" />
              建立转发
            </Button>
          </div>

          {forwards.length === 0 ? (
            <p className="text-xs text-[var(--text-secondary)]">
              当前无活跃端口转发。使用外部终端或 VS Code 连接时会自动建立所需转发。
            </p>
          ) : (
            <div className="flex flex-col gap-1.5">
              {forwards.map((item) => (
                <div
                  key={`${item.serial}:${item.localPort}:${item.remotePort}`}
                  className="flex flex-wrap items-center justify-between gap-2 rounded-[var(--radius-control)] border border-[var(--border-hairline)] bg-[var(--surface-elevated)] px-3 py-2 text-xs"
                >
                  <div className="flex items-center gap-2 font-mono text-[var(--text-primary)]">
                    <Badge variant="success">127.0.0.1:{item.localPort}</Badge>
                    <span>→</span>
                    <span>{item.remoteSpec}</span>
                  </div>
                  <div className="flex items-center gap-1.5">
                    <Button
                      size="icon-sm"
                      variant="ghost"
                      title="复制本地地址"
                      onClick={() => onCopyText(`127.0.0.1:${item.localPort}`, '转发地址')}
                    >
                      <Copy className="size-3.5" />
                    </Button>
                    <Button
                      size="icon-sm"
                      variant="ghost"
                      disabled={busy}
                      aria-label={`移除转发 ${item.localSpec}`}
                      onClick={async () => {
                        setBusy(true);
                        await runAction('移除端口转发', () =>
                          tauriDeviceBridge.removePortForward(item.serial, item.localPort),
                        );
                        await loadForwards();
                        setBusy(false);
                      }}
                    >
                      <Trash2 className="size-3.5 text-[var(--danger)]" />
                    </Button>
                  </div>
                </div>
              ))}
            </div>
          )}
        </Card>
      )}

      <Card className="flex flex-col gap-3 p-4">
        <div className="flex items-center justify-between gap-2">
          <div className="flex items-center gap-2">
            <Wifi className="size-4 text-[var(--accent)]" />
            <span className="text-sm font-semibold text-[var(--text-primary)]">局域网访问</span>
          </div>
          {webStatus && (
            <Badge variant={webStatus.lanEnabled ? 'warning' : 'success'}>
              {webStatus.lanEnabled ? `已开启 (${webStatus.port})` : '仅本机连接'}
            </Badge>
          )}
        </div>

        <SettingRow
          variant="plain"
          title="允许同一 Wi-Fi 下的设备访问"
          description="关闭时仅通过数据线连接；开启后可在同一局域网下无线连接设备"
          control={
            <Switch
              checked={Boolean(webStatus?.lanEnabled)}
              disabled={busy || !transport}
              onCheckedChange={async (checked) => {
                if (!transport) return;
                setBusy(true);
                await runAction('更新局域网访问设置', () =>
                  transport.invoke(STRATA_METHODS.WEB_CONFIGURE, { lanEnabled: checked }),
                );
                await onRefresh();
                pushToast(checked ? '已开启局域网 Wi-Fi 访问' : '已切换为仅本机数据线访问', 'info');
                setBusy(false);
              }}
            />
          }
        />
      </Card>
    </div>
  );
}
