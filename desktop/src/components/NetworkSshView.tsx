import {
  Button,
  Card,
  copyTextWithFallback,
  EmptyState,
  Input,
  SegmentedControl,
  useToast,
} from '@gojona/ui';
import { Code2, Copy, ExternalLink, FileDown, Network } from 'lucide-react';
import { useCallback, useEffect, useState } from 'react';
import { formatSshConfigSnippet, formatVsCodeRemoteUri } from '../lib/format.ts';
import { buildPreviewSshTarget, resolveLaunchSshTarget } from '../lib/sshTarget.ts';
import type { StrataTransport } from '../transport/httpWsTransport.ts';
import { tauriDeviceBridge } from '../transport/tauriBridge.ts';
import type { DeviceProfile } from '../types/device.ts';
import type { ContainerStatusSnapshot, WebStatusResult } from '../types/protocol.ts';
import { STRATA_METHODS } from '../types/rpc.ts';
import { ContainerScopedHeader } from './ContainerScopedHeader.tsx';
import { PortForwardAndApiCard } from './PortForwardAndApiCard.tsx';
import { SshPublicKeysCard } from './SshPublicKeysCard.tsx';

export interface NetworkSshViewProps {
  device: DeviceProfile | null;
  transport: StrataTransport | null;
  containers: ContainerStatusSnapshot[];
  selectedContainerId?: string;
  onSelectContainer: (id: string | undefined) => void;
  webStatus: WebStatusResult | null;
  onRefresh: () => Promise<void>;
  onStartContainer?: (containerId: string) => Promise<void>;
  runAction: <T>(label: string, fn: () => Promise<T>) => Promise<T | null>;
}

/**
 * Remote connection view: SSH public key management, quick terminal/VS Code launcher,
 * ADB port forwarding, and LAN Wi-Fi access switch.
 */
export function NetworkSshView({
  device,
  transport,
  containers,
  selectedContainerId,
  onSelectContainer,
  webStatus,
  onRefresh,
  onStartContainer,
  runAction,
}: NetworkSshViewProps) {
  const { pushToast } = useToast();
  const [sshKeys, setSshKeys] = useState<string[]>([]);
  const [newKey, setNewKey] = useState('');
  const [sshUserMode, setSshUserMode] = useState<'default' | 'root'>('default');
  const [busy, setBusy] = useState(false);

  const activeContainer =
    containers.find((c) => c.id === selectedContainerId) ?? containers[0] ?? null;
  const defaultUser = activeContainer?.defaultUser || 'ubuntu';
  const selectedUser = sshUserMode === 'root' ? 'root' : defaultUser;

  const loadKeys = useCallback(async () => {
    if (!transport || !activeContainer) {
      setSshKeys([]);
      return;
    }
    try {
      const res = await transport.invoke(STRATA_METHODS.CONTAINER_SSH_KEY_LIST, {
        container: activeContainer.id,
      });
      setSshKeys(res.keys);
    } catch {
      setSshKeys([]);
    }
  }, [activeContainer, transport]);

  useEffect(() => {
    void loadKeys();
  }, [loadKeys]);

  const sshTarget = buildPreviewSshTarget(device, activeContainer, undefined, selectedUser);
  const sshConfigText = formatSshConfigSnippet(sshTarget);
  const vscodeUri = formatVsCodeRemoteUri(sshTarget);

  const copyText = (text: string, label: string) => {
    void copyTextWithFallback(text).then((ok) =>
      pushToast(ok ? `已复制 ${label}` : '复制失败', ok ? 'success' : 'warning'),
    );
  };

  const handleLaunchIde = (mode: 'vscode' | 'terminal') => {
    if (!activeContainer) return;
    void runAction(mode === 'vscode' ? '打开 VS Code 远程连接' : '打开外部终端', async () => {
      const { target, forwardedLocalPort } = await resolveLaunchSshTarget(
        device,
        activeContainer,
        undefined,
        selectedUser,
      );
      if (mode === 'vscode') {
        await tauriDeviceBridge.openVsCodeRemote(target);
        pushToast(
          forwardedLocalPort
            ? `已自动转发端口 (${forwardedLocalPort}) 并打开 VS Code`
            : '已打开 VS Code 远程连接',
          'info',
        );
      } else {
        const prog = await tauriDeviceBridge.openNativeTerminal(target);
        pushToast(
          forwardedLocalPort
            ? `已自动转发端口 (${forwardedLocalPort}) 并启动 ${prog}`
            : `已启动外部终端：${prog}`,
          'info',
        );
      }
    });
  };

  const handleWriteLocalSshConfig = () => {
    void runAction('写入本机 ~/.ssh/config', async () => {
      const res = await tauriDeviceBridge.upsertLocalSshConfig(sshTarget);
      pushToast(
        `${res.updatedExisting ? '已更新' : '已写入'} ${res.configPath}，可直接运行 ssh ${res.hostAlias}`,
        'success',
      );
    });
  };

  const handleImportPublicKey = async (publicKey: string) => {
    if (!transport || !activeContainer) return;
    setBusy(true);
    try {
      const res = await runAction('添加 SSH 公钥', () =>
        transport.invoke(STRATA_METHODS.CONTAINER_SSH_KEY_ADD, {
          container: activeContainer.id,
          publicKey: publicKey.trim(),
        }),
      );
      if (res) {
        await loadKeys();
        pushToast('已写入容器授权公钥列表', 'success');
      }
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="flex h-full flex-col gap-4 overflow-y-auto p-5 strata-scroll">
      <ContainerScopedHeader
        title="远程与连接"
        subtitle="配置 SSH 公钥免密登录、快速打开外部终端或 VS Code，并管理端口转发与局域网访问"
        containers={containers}
        activeContainer={activeContainer}
        onSelectContainer={onSelectContainer}
        stoppedDescription="启动容器后即可通过外部终端或 VS Code 连接；你现在仍可预先添加公钥。"
        onStartContainer={onStartContainer}
      />

      {!activeContainer ? (
        <EmptyState
          icon={<Network className="size-8" />}
          title="尚未创建容器"
          description="请先创建或导入容器，之后即可管理 SSH 公钥与远程连接入口。"
        />
      ) : (
        <>
          <SshPublicKeysCard
            containerId={activeContainer.id}
            sshKeys={sshKeys}
            newKey={newKey}
            onNewKeyChange={setNewKey}
            busy={busy}
            canSubmit={Boolean(transport)}
            onAddKey={async () => {
              await handleImportPublicKey(newKey);
              setNewKey('');
            }}
            onImportLocalKey={handleImportPublicKey}
            onRemoveKey={async (line) => {
              if (!transport) return;
              setBusy(true);
              await runAction('移除 SSH 公钥', () =>
                transport.invoke(STRATA_METHODS.CONTAINER_SSH_KEY_REMOVE, {
                  id: activeContainer.id,
                  fingerprintOrKey: line,
                }),
              );
              await loadKeys();
              setBusy(false);
            }}
          />

          <div className="grid grid-cols-1 gap-4 lg:grid-cols-2">
            <Card className="flex flex-col gap-3 p-4">
              <div className="flex flex-wrap items-center justify-between gap-2">
                <span className="text-sm font-semibold text-[var(--text-primary)]">快速连接</span>
                {defaultUser !== 'root' && (
                  <SegmentedControl
                    size="sm"
                    value={sshUserMode}
                    onValueChange={(v) => setSshUserMode(v === 'root' ? 'root' : 'default')}
                    options={[
                      { value: 'default', label: `${defaultUser} (默认)` },
                      { value: 'root', label: 'root' },
                    ]}
                  />
                )}
              </div>
              <p className="text-xs text-[var(--text-secondary)]">
                仅公钥免密连接（{selectedUser} · 端口 {activeContainer.sshPort}）
              </p>
              <div className="flex items-center gap-2">
                <Input mono readOnly value={vscodeUri} />
                <Button size="sm" variant="primary" onClick={() => handleLaunchIde('vscode')}>
                  <Code2 className="size-3.5" />
                  VS Code
                </Button>
              </div>
              <div className="flex flex-wrap items-center gap-2">
                <Button size="sm" variant="secondary" onClick={() => handleLaunchIde('terminal')}>
                  <ExternalLink className="size-3.5" />
                  外部终端
                </Button>
                <Button
                  size="sm"
                  variant="ghost"
                  onClick={() =>
                    copyText(
                      `ssh -p ${sshTarget.port} ${sshTarget.user}@${sshTarget.host}`,
                      'SSH 命令',
                    )
                  }
                >
                  <Copy className="size-3.5" />
                  复制 SSH 命令
                </Button>
              </div>
            </Card>

            <Card className="flex flex-col gap-3 p-4">
              <div className="flex flex-wrap items-center justify-between gap-2">
                <span className="text-sm font-semibold text-[var(--text-primary)]">
                  SSH 配置片段
                </span>
                <div className="flex flex-wrap items-center gap-1.5">
                  <Button size="sm" variant="primary" onClick={handleWriteLocalSshConfig}>
                    <FileDown className="size-3.5" />
                    写入 ~/.ssh/config
                  </Button>
                  <Button
                    size="sm"
                    variant="secondary"
                    onClick={() => copyText(sshConfigText, 'SSH 配置')}
                  >
                    <Copy className="size-3.5" />
                    复制配置
                  </Button>
                </div>
              </div>
              <pre className="overflow-x-auto rounded-[var(--radius-control)] border border-[var(--border-hairline)] bg-[var(--surface-elevated)] p-3 font-mono text-xs text-[var(--text-primary)]">
                {sshConfigText}
              </pre>
            </Card>
          </div>
        </>
      )}

      <PortForwardAndApiCard
        device={device}
        transport={transport}
        activeContainerSshPort={activeContainer?.sshPort ?? 2222}
        webStatus={webStatus}
        busy={busy}
        setBusy={setBusy}
        onRefresh={onRefresh}
        onCopyText={copyText}
        runAction={runAction}
      />
    </div>
  );
}
