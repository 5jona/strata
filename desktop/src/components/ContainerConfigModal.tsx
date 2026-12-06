import { Button, Card, Input, SegmentedControl } from '@gojona/ui';
import { Power, Star, Terminal, X } from 'lucide-react';
import { useEffect, useState } from 'react';
import { parsePortInRange } from '../lib/format.ts';
import {
  type ContainerConfig,
  type ContainerConfigPatchParams,
  type ContainerStatusSnapshot,
  type InitMode,
  STRATA_PROTOCOL,
} from '../types/protocol.ts';
import { validateDefaultUserInput } from './install/installHelpers.ts';
import { OptionTile } from './OptionTile.tsx';

export interface ContainerConfigModalProps {
  open: boolean;
  container: ContainerStatusSnapshot | null;
  config: ContainerConfig | null;
  isDefault: boolean;
  busy: boolean;
  onClose: () => void;
  onSave: (patch: ContainerConfigPatchParams, setAsDefault: boolean) => Promise<void>;
}

/**
 * Modal editor for container settings:
 * hostname, init mode, default user, auto-start, default selection, and SSH.
 */
export function ContainerConfigModal({
  open,
  container,
  config,
  isDefault,
  busy,
  onClose,
  onSave,
}: ContainerConfigModalProps) {
  const [hostname, setHostname] = useState('');
  const [defaultUser, setDefaultUser] = useState<string>(STRATA_PROTOCOL.DEFAULT_CONTAINER_USER);
  const [defaultUserError, setDefaultUserError] = useState<string | null>(null);
  const [initMode, setInitMode] = useState<InitMode>('systemd');
  const [sshEnabled, setSshEnabled] = useState(false);
  const [sshPort, setSshPort] = useState('2222');
  const [sshPortError, setSshPortError] = useState<string | null>(null);
  const [autoStart, setAutoStart] = useState(false);
  const [setDefault, setSetDefault] = useState(false);

  useEffect(() => {
    if (!open || !config) return;
    setHostname(config.hostname);
    setDefaultUser(config.defaultUser);
    setDefaultUserError(null);
    setInitMode(config.initMode);
    setSshEnabled(config.ssh.enabled);
    setSshPort(String(config.ssh.port));
    setSshPortError(null);
    setAutoStart(config.autoStart);
    setSetDefault(isDefault);
  }, [config, isDefault, open]);

  if (!open || !container || !config) return null;

  const handleSave = async () => {
    let parsedPort: number | undefined;
    if (sshEnabled) {
      const port = parsePortInRange(sshPort, 1024, 65535);
      if (port === null) {
        setSshPortError('SSH 端口须为 1024–65535 之间的整数');
        return;
      }
      parsedPort = port;
    }
    const userErr = validateDefaultUserInput(defaultUser);
    if (userErr) {
      setDefaultUserError(userErr);
      return;
    }
    setSshPortError(null);
    setDefaultUserError(null);
    await onSave(
      {
        container: container.id,
        hostname: hostname.trim() || undefined,
        defaultUser: defaultUser.trim(),
        initMode,
        sshEnabled,
        ...(parsedPort !== undefined ? { sshPort: parsedPort } : {}),
        autoStart,
      },
      setDefault && !isDefault,
    );
    onClose();
  };

  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/55 p-4 backdrop-blur-xs"
      role="dialog"
      aria-modal="true"
    >
      <Card className="flex max-h-[88vh] w-full max-w-lg flex-col gap-3 overflow-hidden p-5">
        <div className="flex items-center justify-between gap-2">
          <h3 className="text-base font-semibold text-[var(--text-primary)]">
            容器设置 · {container.id}
          </h3>
          <Button size="icon-sm" variant="ghost" aria-label="关闭" onClick={onClose}>
            <X className="size-4" />
          </Button>
        </div>

        <div className="flex min-h-0 flex-1 flex-col gap-3 overflow-y-auto pr-1 strata-scroll">
          <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-3">
            <div className="flex flex-col gap-1">
              <span className="text-xs text-[var(--text-secondary)]">容器主机名</span>
              <Input mono value={hostname} onChange={(e) => setHostname(e.target.value)} />
            </div>
            <div className="flex flex-col gap-1">
              <span className="text-xs text-[var(--text-secondary)]">默认登录用户</span>
              <Input
                mono
                value={defaultUser}
                aria-invalid={defaultUserError !== null}
                onChange={(e) => {
                  setDefaultUser(e.target.value);
                  if (defaultUserError && !validateDefaultUserInput(e.target.value)) {
                    setDefaultUserError(null);
                  }
                }}
              />
            </div>
            <div className="flex flex-col gap-1">
              <span className="text-xs text-[var(--text-secondary)]">SSH 端口 (1024–65535)</span>
              <Input
                mono
                inputMode="numeric"
                disabled={!sshEnabled}
                value={sshPort}
                aria-invalid={sshPortError !== null}
                onChange={(e) => {
                  setSshPort(e.target.value);
                  if (sshPortError && parsePortInRange(e.target.value, 1024, 65535) !== null) {
                    setSshPortError(null);
                  }
                }}
              />
            </div>
          </div>

          {defaultUserError && (
            <p role="alert" className="text-xs text-[var(--danger)]">
              {defaultUserError}
            </p>
          )}
          {sshPortError && (
            <p role="alert" className="text-xs text-[var(--danger)]">
              {sshPortError}
            </p>
          )}

          <div className="flex flex-col gap-1">
            <div className="flex items-center justify-between gap-2">
              <span className="text-xs text-[var(--text-secondary)]">PID 1 初始化模式</span>
              <span className="font-mono text-[11px] text-[var(--text-secondary)]">
                UID 映射 {config.uidMapStart}–{config.uidMapStart + config.uidMapCount - 1}
              </span>
            </div>
            <SegmentedControl
              size="sm"
              fullWidth
              value={initMode}
              onValueChange={(v) => setInitMode(v === 'lightweight' ? 'lightweight' : 'systemd')}
              options={[
                { value: 'systemd', label: 'systemd (完整系统服务)' },
                { value: 'lightweight', label: 'lightweight (轻量精简)' },
              ]}
            />
          </div>

          <div className="flex flex-col gap-2">
            <OptionTile
              icon={<Terminal className="size-4" />}
              title="启用 SSH 远程连接"
              badge="推荐"
              badgeVariant="success"
              description="开启后可通过外部终端或 VS Code Remote-SSH 远程连接"
              checked={sshEnabled}
              onCheckedChange={(next) => {
                setSshEnabled(next);
                setSshPortError(null);
                if (next && parsePortInRange(sshPort, 1024, 65535) === null) {
                  setSshPort('2222');
                }
              }}
            />
            <OptionTile
              icon={<Power className="size-4" />}
              title="开机自启"
              description="后台启动时自动开启该容器"
              checked={autoStart}
              onCheckedChange={setAutoStart}
            />
            <OptionTile
              icon={<Star className="size-4" />}
              title="设为默认容器"
              description={isDefault ? '当前已为默认容器' : '新终端和快捷操作将优先使用此容器'}
              checked={setDefault}
              disabled={isDefault}
              onCheckedChange={setSetDefault}
            />
          </div>
        </div>

        <div className="flex justify-end gap-2 border-t border-[var(--border-hairline)] pt-3">
          <Button size="sm" variant="secondary" onClick={onClose}>
            取消
          </Button>
          <Button size="sm" variant="primary" disabled={busy} onClick={() => void handleSave()}>
            保存设置
          </Button>
        </div>
      </Card>
    </div>
  );
}
