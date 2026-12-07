import { Button } from '@gojona/ui';
import { RotateCcw, Save } from 'lucide-react';
import { useEffect, useMemo, useState } from 'react';
import { bindMountsEqual, stringArrayEqual } from '../shared/passthrough.ts';
import { isValidDefaultUser, parseSshPort } from '../shared/strataFormat.ts';
import {
  type BindMount,
  type ContainerConfig,
  type ContainerConfigPatchParams,
  type InitMode,
  STRATA_PROTOCOL,
} from '../types.ts';
import { DebugPassthroughCard } from './DebugPassthroughCard.tsx';
import { KsuContainerRuntimeSection } from './KsuContainerRuntimeSection.tsx';
import { SshKeysCard } from './SshKeysCard.tsx';

/** Props accepted by `KsuConfigTab`. */
export interface KsuConfigTabProps {
  config: ContainerConfig | null;
  userNsSupported?: boolean;
  sshKeys: readonly string[];
  busy: boolean;
  onSaveConfig: (patch: ContainerConfigPatchParams) => Promise<boolean>;
  onAddSshKey: (publicKey: string) => Promise<boolean>;
  onRemoveSshKey: (fingerprintOrKey: string) => Promise<boolean>;
}

/** Tab 3: container runtime settings, debug passthrough, and SSH key management. */
export function KsuConfigTab({
  config,
  userNsSupported,
  sshKeys,
  busy,
  onSaveConfig,
  onAddSshKey,
  onRemoveSshKey,
}: KsuConfigTabProps) {
  const [hostname, setHostname] = useState(config?.hostname ?? '');
  const [sshEnabled, setSshEnabled] = useState(config?.ssh.enabled ?? false);
  const [sshPort, setSshPort] = useState(
    String(config?.ssh.port ?? STRATA_PROTOCOL.DEFAULT_SSH_PORT),
  );
  const [sshPortError, setSshPortError] = useState<string | null>(null);
  const [defaultUser, setDefaultUser] = useState<string>(
    config?.defaultUser ?? STRATA_PROTOCOL.DEFAULT_CONTAINER_USER,
  );
  const [defaultUserError, setDefaultUserError] = useState<string | null>(null);
  const [initMode, setInitMode] = useState<InitMode>(config?.initMode ?? 'systemd');
  const [autoStart, setAutoStart] = useState(config?.autoStart ?? true);
  const [hostBridge, setHostBridge] = useState(config?.hostBridge ?? true);
  const [noatime, setNoatime] = useState(config?.noatime ?? true);
  const [hostRuntime, setHostRuntime] = useState(config?.hostRuntime ?? false);
  const [extraCharDevs, setExtraCharDevs] = useState<string[]>(config?.extraCharDevs ?? []);
  const [extraMounts, setExtraMounts] = useState<BindMount[]>(config?.extraMounts ?? []);

  useEffect(() => {
    if (!config) return;
    setHostname(config.hostname);
    setSshEnabled(config.ssh.enabled);
    setSshPort(String(config.ssh.port));
    setSshPortError(null);
    setDefaultUser(config.defaultUser);
    setDefaultUserError(null);
    setInitMode(config.initMode);
    setAutoStart(config.autoStart);
    setHostBridge(config.hostBridge);
    setNoatime(config.noatime);
    setHostRuntime(config.hostRuntime);
    setExtraCharDevs(config.extraCharDevs ?? []);
    setExtraMounts(config.extraMounts ?? []);
  }, [config]);

  const isDirty = useMemo(() => {
    if (!config) return false;
    return (
      hostname.trim() !== config.hostname ||
      sshEnabled !== config.ssh.enabled ||
      (sshEnabled && sshPort.trim() !== String(config.ssh.port)) ||
      defaultUser.trim() !== config.defaultUser ||
      initMode !== config.initMode ||
      autoStart !== config.autoStart ||
      hostBridge !== config.hostBridge ||
      noatime !== config.noatime ||
      hostRuntime !== config.hostRuntime ||
      !stringArrayEqual(extraCharDevs, config.extraCharDevs ?? []) ||
      !bindMountsEqual(extraMounts, config.extraMounts ?? [])
    );
  }, [
    autoStart,
    config,
    defaultUser,
    extraCharDevs,
    extraMounts,
    hostBridge,
    hostRuntime,
    hostname,
    initMode,
    noatime,
    sshEnabled,
    sshPort,
  ]);

  const handleReset = () => {
    if (!config) return;
    setHostname(config.hostname);
    setSshEnabled(config.ssh.enabled);
    setSshPort(String(config.ssh.port));
    setSshPortError(null);
    setDefaultUser(config.defaultUser);
    setDefaultUserError(null);
    setInitMode(config.initMode);
    setAutoStart(config.autoStart);
    setHostBridge(config.hostBridge);
    setNoatime(config.noatime);
    setHostRuntime(config.hostRuntime);
    setExtraCharDevs(config.extraCharDevs ?? []);
    setExtraMounts(config.extraMounts ?? []);
  };

  const handleSave = async () => {
    let parsedPort: number | undefined;
    if (sshEnabled) {
      const port = parseSshPort(sshPort);
      if (port === null) {
        setSshPortError('SSH 端口需为 1–65535 之间的有效整数');
        return;
      }
      parsedPort = port;
    }
    const cleanUser = defaultUser.trim();
    if (!isValidDefaultUser(cleanUser)) {
      setDefaultUserError('默认用户须符合 POSIX 用户名格式（小写字母或 _ 开头，1–32 位）');
      return;
    }
    setSshPortError(null);
    setDefaultUserError(null);
    await onSaveConfig({
      hostname: hostname.trim() || undefined,
      sshEnabled,
      ...(parsedPort !== undefined ? { sshPort: parsedPort } : {}),
      defaultUser: cleanUser,
      initMode,
      autoStart,
      hostBridge,
      noatime,
      hostRuntime,
      extraCharDevs,
      extraMounts,
    });
  };

  return (
    <div className="flex flex-col gap-3">
      {isDirty ? (
        <div className="sticky top-2 z-20 flex flex-wrap items-center justify-between gap-2 rounded-[var(--radius-control)] border border-[color-mix(in_oklab,var(--accent)_45%,transparent)] bg-[var(--surface-card)] px-3 py-2 shadow-sm backdrop-blur-md">
          <div className="flex items-center gap-2">
            <span className="size-2 shrink-0 rounded-full bg-[var(--warning)]" />
            <span className="text-xs font-medium text-[var(--text-primary)]">
              有未保存修改 · 保存后重启容器生效
            </span>
          </div>
          <div className="flex items-center gap-1.5">
            <Button size="sm" variant="ghost" disabled={busy} onClick={handleReset}>
              <RotateCcw className="size-3.5" />
              还原
            </Button>
            <Button
              size="sm"
              variant="primary"
              disabled={busy || !config}
              onClick={() => void handleSave()}
            >
              <Save className="size-3.5" />
              保存配置
            </Button>
          </div>
        </div>
      ) : null}

      <div className="grid grid-cols-1 gap-3 md:grid-cols-12">
        <div className="flex flex-col gap-3 md:col-span-6">
          <KsuContainerRuntimeSection
            config={config}
            hostname={hostname}
            onHostnameChange={setHostname}
            sshEnabled={sshEnabled}
            onSshEnabledChange={(next) => {
              setSshEnabled(next);
              setSshPortError(null);
            }}
            sshPort={sshPort}
            onSshPortChange={(val) => {
              setSshPort(val);
              if (sshPortError && parseSshPort(val) !== null) {
                setSshPortError(null);
              }
            }}
            sshPortError={sshPortError}
            defaultUser={defaultUser}
            onDefaultUserChange={(val) => {
              setDefaultUser(val);
              if (defaultUserError && isValidDefaultUser(val.trim())) {
                setDefaultUserError(null);
              }
            }}
            defaultUserError={defaultUserError}
            initMode={initMode}
            onInitModeChange={setInitMode}
            autoStart={autoStart}
            onAutoStartChange={setAutoStart}
            hostBridge={hostBridge}
            onHostBridgeChange={setHostBridge}
            noatime={noatime}
            onNoatimeChange={setNoatime}
            busy={busy}
            isDirty={isDirty}
            onSave={() => void handleSave()}
          />

          <DebugPassthroughCard
            hostRuntime={hostRuntime}
            onHostRuntimeChange={setHostRuntime}
            userNsSupported={userNsSupported}
            onEnableCompatMode={() => {
              setHostRuntime(true);
              setInitMode('lightweight');
            }}
            extraCharDevs={extraCharDevs}
            onExtraCharDevsChange={setExtraCharDevs}
            extraMounts={extraMounts}
            onExtraMountsChange={setExtraMounts}
            disabled={busy || !config}
            hasUnsavedChanges={isDirty}
            onSave={() => void handleSave()}
          />
        </div>

        <div className="flex flex-col gap-3 md:col-span-6">
          <SshKeysCard
            sshKeys={sshKeys}
            busy={busy}
            onAddSshKey={onAddSshKey}
            onRemoveSshKey={onRemoveSshKey}
          />
        </div>
      </div>
    </div>
  );
}
