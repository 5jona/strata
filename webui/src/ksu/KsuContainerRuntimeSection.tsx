import { Button, Card, Input, SegmentedControl, SettingRow, Switch } from '@gojona/ui';
import { Save } from 'lucide-react';
import { useId } from 'react';
import { parseSshPort } from '../shared/strataFormat.ts';
import { type ContainerConfig, type InitMode, STRATA_PROTOCOL } from '../types.ts';

export interface KsuContainerRuntimeSectionProps {
  config: ContainerConfig | null;
  hostname: string;
  onHostnameChange: (value: string) => void;
  sshEnabled: boolean;
  onSshEnabledChange: (enabled: boolean) => void;
  sshPort: string;
  onSshPortChange: (value: string) => void;
  sshPortError: string | null;
  defaultUser: string;
  onDefaultUserChange: (value: string) => void;
  defaultUserError: string | null;
  initMode: InitMode;
  onInitModeChange: (mode: InitMode) => void;
  autoStart: boolean;
  onAutoStartChange: (enabled: boolean) => void;
  hostBridge: boolean;
  onHostBridgeChange: (enabled: boolean) => void;
  noatime: boolean;
  onNoatimeChange: (enabled: boolean) => void;
  busy: boolean;
  isDirty: boolean;
  onSave: () => void;
}

/** Container runtime, init mode, user namespace identity, SSH, and storage settings card. */
export function KsuContainerRuntimeSection({
  config,
  hostname,
  onHostnameChange,
  sshEnabled,
  onSshEnabledChange,
  sshPort,
  onSshPortChange,
  sshPortError,
  defaultUser,
  onDefaultUserChange,
  defaultUserError,
  initMode,
  onInitModeChange,
  autoStart,
  onAutoStartChange,
  hostBridge,
  onHostBridgeChange,
  noatime,
  onNoatimeChange,
  busy,
  isDirty,
  onSave,
}: KsuContainerRuntimeSectionProps) {
  const hostnameId = useId();
  const sshPortId = useId();
  const defaultUserId = useId();

  return (
    <Card className="flex flex-col gap-2.5 p-3">
      <div className="flex items-center justify-between gap-2">
        <span className="truncate text-xs font-medium text-[var(--text-primary)]">
          容器基础与运行环境
        </span>
        <Button
          className="shrink-0"
          size="sm"
          variant={isDirty ? 'primary' : 'secondary'}
          disabled={busy || !config || !isDirty}
          onClick={onSave}
        >
          <Save className="size-3.5" />
          {isDirty ? '保存修改' : '已同步'}
        </Button>
      </div>

      <div className="grid grid-cols-1 gap-2 sm:grid-cols-3">
        <div className="flex flex-col gap-1">
          <label htmlFor={hostnameId} className="text-[11px] text-[var(--text-secondary)]">
            主机名
          </label>
          <Input
            id={hostnameId}
            mono
            value={hostname}
            aria-label="容器主机名"
            onChange={(e) => onHostnameChange(e.target.value)}
          />
        </div>
        <div className="flex flex-col gap-1">
          <label htmlFor={defaultUserId} className="text-[11px] text-[var(--text-secondary)]">
            默认登录用户
          </label>
          <Input
            id={defaultUserId}
            mono
            value={defaultUser}
            placeholder={STRATA_PROTOCOL.DEFAULT_CONTAINER_USER}
            aria-label="默认登录用户"
            aria-invalid={defaultUserError !== null}
            onChange={(e) => onDefaultUserChange(e.target.value)}
          />
        </div>
        <div className="flex flex-col gap-1">
          <label htmlFor={sshPortId} className="text-[11px] text-[var(--text-secondary)]">
            SSH 端口
          </label>
          <Input
            id={sshPortId}
            mono
            inputMode="numeric"
            disabled={!sshEnabled}
            value={sshPort}
            aria-label="SSH 端口"
            aria-invalid={sshPortError !== null}
            onChange={(e) => onSshPortChange(e.target.value)}
          />
        </div>
      </div>

      {sshPortError ? (
        <p role="alert" className="text-[11px] text-[var(--danger)]">
          {sshPortError}
        </p>
      ) : null}
      {defaultUserError ? (
        <p role="alert" className="text-[11px] text-[var(--danger)]">
          {defaultUserError}
        </p>
      ) : null}

      <div className="flex flex-col gap-1.5 pt-0.5">
        <div className="flex items-center justify-between gap-2">
          <span className="text-[11px] text-[var(--text-secondary)]">PID 1 初始化模式</span>
          {config ? (
            <span className="font-mono text-[10px] text-[var(--text-secondary)]">
              UID 映射 {config.uidMapStart}–{config.uidMapStart + config.uidMapCount - 1}
            </span>
          ) : null}
        </div>
        <SegmentedControl
          size="sm"
          fullWidth
          value={initMode}
          onValueChange={(v) => onInitModeChange(v === 'lightweight' ? 'lightweight' : 'systemd')}
          options={[
            { value: 'systemd', label: 'systemd (完整系统服务)' },
            { value: 'lightweight', label: 'lightweight (轻量精简)' },
          ]}
        />
      </div>

      <div className="gk-divider" />
      <SettingRow
        variant="plain"
        title="启用 SSH 远程服务"
        description="仅公钥免密登录，自动同步 SSH 端口与授权公钥配置"
        control={
          <Switch
            checked={sshEnabled}
            onCheckedChange={(next) => {
              onSshEnabledChange(next);
              if (next && parseSshPort(sshPort) === null) {
                onSshPortChange(String(STRATA_PROTOCOL.DEFAULT_SSH_PORT));
              }
            }}
            aria-label="启用 SSH 远程服务"
          />
        }
      />

      <div className="gk-divider" />
      <SettingRow
        variant="plain"
        title="开机自启"
        description="后台服务启动时自动挂载并拉起容器"
        control={
          <Switch checked={autoStart} onCheckedChange={onAutoStartChange} aria-label="开机自启" />
        }
      />

      <div className="gk-divider" />
      <SettingRow
        variant="plain"
        title="Android 宿主机桥接 (hostBridge)"
        description="允许容器内通过 host-exec 经由受控 Socket 调用宿主机调试命令"
        control={
          <Switch
            checked={hostBridge}
            onCheckedChange={onHostBridgeChange}
            aria-label="Android 宿主机桥接"
          />
        }
      />

      <div className="gk-divider" />
      <SettingRow
        variant="plain"
        title="减少闪存写入 (noatime)"
        description="挂载镜像时禁用访问时间更新，提升读写性能并延长闪存寿命"
        control={
          <Switch checked={noatime} onCheckedChange={onNoatimeChange} aria-label="减少闪存写入" />
        }
      />
    </Card>
  );
}
