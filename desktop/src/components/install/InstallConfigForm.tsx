import { Badge, Card, Input, Slider, StatusBanner } from '@gojona/ui';
import { HardDrive, Terminal } from 'lucide-react';
import type { InitMode } from '../../types/protocol.ts';
import { OptionTile } from '../OptionTile.tsx';
import { SshKeyAssistant } from '../SshKeyAssistant.tsx';
import { InstallAdvancedSection } from './InstallAdvancedSection.tsx';
import { type InstallSourceMode, parsePublicKeysInput } from './installHelpers.ts';

export interface InstallFormValues {
  containerId: string;
  hostname: string;
  sizeGb: number;
  enableSsh: boolean;
  sshPort: string;
  sshPubKeysRaw: string;
  autoStart: boolean;
  setDefault: boolean;
  hostBridge: boolean;
  noatime: boolean;
  kernelDiagnosticMounts: boolean;
  syncAndroidDns: boolean;
  extraCharDevs: string[];
  initMode: InitMode;
  defaultUser: string;
}

export interface InstallConfigFormProps {
  sourceMode: InstallSourceMode;
  isRawImg: boolean;
  values: InstallFormValues;
  idError: string | null;
  sshPortError: string | null;
  defaultUserError: string | null;
  urlError: string | null;
  onChange: (patch: Partial<InstallFormValues>) => void;
}

/** Multi-card glass container installation form (Basic / SSH & Keys / Collapsible Advanced). */
export function InstallConfigForm({
  sourceMode,
  isRawImg,
  values,
  idError,
  sshPortError,
  defaultUserError,
  urlError,
  onChange,
}: InstallConfigFormProps) {
  const keyCount = parsePublicKeysInput(values.sshPubKeysRaw).length;

  return (
    <div className="flex flex-col gap-4">
      {urlError && <StatusBanner tone="danger" title={urlError} />}

      {/* Step 2: Basic identity & storage */}
      <Card className="strata-glass-section flex flex-col gap-3.5 p-4">
        <div className="flex items-center gap-2">
          <span className="flex size-5 items-center justify-center rounded-full bg-[var(--accent)]/15 font-mono text-[11px] font-semibold text-[var(--accent)]">
            2
          </span>
          <HardDrive className="size-4 text-[var(--accent)]" />
          <span className="text-sm font-semibold text-[var(--text-primary)]">基础信息与存储</span>
        </div>

        <div className="grid grid-cols-1 gap-3.5 sm:grid-cols-2">
          <div className="flex flex-col gap-1.5">
            <span className="text-xs font-medium text-[var(--text-secondary)]">容器名称 (ID)</span>
            <Input
              mono
              value={values.containerId}
              placeholder="例如 ubuntu-noble"
              onChange={(e) => {
                const nextId = e.target.value;
                onChange({ containerId: nextId, hostname: nextId });
              }}
            />
            {idError ? (
              <span className="text-[11px] text-[var(--danger)]">{idError}</span>
            ) : (
              <span className="text-[11px] text-[var(--text-secondary)]">
                同时作为容器主机名与 SSH 默认别名后缀
              </span>
            )}
          </div>

          {sourceMode !== 'clone' && (
            <div className="flex flex-col gap-1.5">
              <span className="text-xs font-medium text-[var(--text-secondary)]">默认登录用户</span>
              <Input
                mono
                value={values.defaultUser}
                placeholder="ubuntu"
                onChange={(e) => onChange({ defaultUser: e.target.value })}
              />
              {defaultUserError ? (
                <span className="text-[11px] text-[var(--danger)]">{defaultUserError}</span>
              ) : (
                <span className="text-[11px] text-[var(--text-secondary)]">
                  自动创建默认用户家目录并配置免密 sudo（终端默认落在 ~）
                </span>
              )}
            </div>
          )}
        </div>

        {sourceMode !== 'clone' && (
          <div className="rounded-[var(--radius-control)] border border-[var(--border-hairline)] bg-[var(--surface-elevated)]/55 p-3">
            <Slider
              className="w-full"
              label="虚拟磁盘容量上限（按需动态稀疏占用）"
              min={8}
              max={512}
              step={4}
              unit=" GiB"
              presets={[
                { label: '16 GiB', value: 16 },
                { label: '32 GiB', value: 32 },
                { label: '64 GiB', value: 64 },
                { label: '128 GiB', value: 128 },
              ]}
              value={values.sizeGb}
              onValueChange={(sizeGb) => onChange({ sizeGb })}
            />
          </div>
        )}

        {isRawImg && sourceMode !== 'clone' && (
          <StatusBanner
            tone="info"
            title="磁盘镜像容量说明"
            description="磁盘镜像文件将按原格式导入，上方滑块仅作为最大空间保护上限。"
          />
        )}
      </Card>

      {/* Step 3: Recommended SSH & local public key assistant */}
      <Card className="strata-glass-section flex flex-col gap-3.5 p-4">
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="flex items-center gap-2">
            <span className="flex size-5 items-center justify-center rounded-full bg-[var(--accent)]/15 font-mono text-[11px] font-semibold text-[var(--accent)]">
              3
            </span>
            <Terminal className="size-4 text-[var(--accent)]" />
            <span className="text-sm font-semibold text-[var(--text-primary)]">
              SSH 远程连接与公钥配置
            </span>
            <Badge variant="success">推荐开启</Badge>
          </div>
          {values.enableSsh && sourceMode !== 'clone' && (
            <Badge variant={keyCount > 0 ? 'accent' : 'warning'}>
              {keyCount > 0 ? `已选 ${keyCount} 条公钥` : '尚未选择公钥'}
            </Badge>
          )}
        </div>

        {sourceMode !== 'clone' && (
          <OptionTile
            icon={<Terminal className="size-4" />}
            title="启用 SSH 远程登录服务"
            badge="免密连接"
            badgeVariant="success"
            description="启用仅公钥认证的 SSH 服务，支持外部终端、VS Code Remote-SSH 与 SFTP 文件传输。"
            checked={values.enableSsh}
            onCheckedChange={(enableSsh) => onChange({ enableSsh })}
          />
        )}

        {(values.enableSsh || sourceMode === 'clone') && (
          <div className="flex flex-col gap-3.5 rounded-[var(--radius-panel)] border border-[var(--border-hairline)] bg-[var(--surface-elevated)]/55 p-3.5">
            <div className="grid grid-cols-1 gap-3 sm:grid-cols-3">
              <div className="flex flex-col gap-1">
                <span className="text-xs font-medium text-[var(--text-secondary)]">
                  SSH 监听端口
                </span>
                <Input
                  mono
                  value={values.sshPort}
                  onChange={(e) => onChange({ sshPort: e.target.value })}
                />
                {sshPortError ? (
                  <span className="text-[11px] text-[var(--danger)]">{sshPortError}</span>
                ) : (
                  <span className="text-[11px] text-[var(--text-secondary)]">
                    自动避开已有容器端口冲突
                  </span>
                )}
              </div>
              <div className="flex items-center sm:col-span-2">
                <p className="text-xs leading-relaxed text-[var(--text-secondary)]">
                  Strata 使用纯公钥免密登录，公钥会自动同步到{' '}
                  <code className="font-mono text-[var(--text-primary)]">
                    /home/{values.defaultUser || 'ubuntu'}/.ssh
                  </code>{' '}
                  与 <code className="font-mono text-[var(--text-primary)]">/root/.ssh</code>。
                </p>
              </div>
            </div>

            {sourceMode !== 'clone' && (
              <div className="border-t border-[var(--border-hairline)] pt-3">
                <SshKeyAssistant
                  mode="install"
                  value={values.sshPubKeysRaw}
                  onChange={(sshPubKeysRaw) => onChange({ sshPubKeysRaw })}
                />
              </div>
            )}
          </div>
        )}
      </Card>

      {/* Step 4: Collapsible advanced runtime options */}
      <InstallAdvancedSection sourceMode={sourceMode} values={values} onChange={onChange} />
    </div>
  );
}
