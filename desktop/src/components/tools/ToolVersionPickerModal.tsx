import { Badge, Button, Card, Input, StatusBanner, Switch } from '@gojona/ui';
import { RefreshCw, X } from 'lucide-react';
import { useCallback, useEffect, useState } from 'react';
import type { StrataTransport } from '../../transport/httpWsTransport.ts';
import type { ToolManagerKind, ToolUseScope, ToolVersionOption } from '../../types/protocol.ts';
import { STRATA_METHODS } from '../../types/rpc.ts';

export interface VersionPickerTarget {
  mode: 'install' | 'use';
  manager: ToolManagerKind;
  name: string;
  defaultVersion?: string;
}

export interface ToolVersionPickerModalProps {
  target: VersionPickerTarget | null;
  container: string;
  transport: StrataTransport | null;
  busy: boolean;
  onClose: () => void;
  onInstallVersion: (manager: ToolManagerKind, spec: string, pin: boolean) => void;
  onUseVersion: (
    manager: ToolManagerKind,
    name: string,
    version: string,
    scope: ToolUseScope,
  ) => void;
}

/** Simplified version picker modal without config-path or scope jargon. */
export function ToolVersionPickerModal({
  target,
  container,
  transport,
  busy,
  onClose,
  onInstallVersion,
  onUseVersion,
}: ToolVersionPickerModalProps) {
  const [versions, setVersions] = useState<ToolVersionOption[]>([]);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const [includePrerelease, setIncludePrerelease] = useState(false);
  const [selectedVersion, setSelectedVersion] = useState('');

  const supportsRemoteVersions = target?.manager === 'mise' || target?.manager === 'uv';

  const fetchVersions = useCallback(async () => {
    if (!target || !transport || !supportsRemoteVersions) return;
    setLoading(true);
    setError(null);
    try {
      const res = await transport.invoke(STRATA_METHODS.TOOLS_VERSIONS, {
        container,
        manager: target.manager,
        name: target.name,
        includePrerelease,
      });
      setVersions(res.versions);
      setSelectedVersion(
        (prev) => prev || res.versions[0]?.version || target.defaultVersion || 'latest',
      );
    } catch (err) {
      setError(err instanceof Error ? err.message : String(err));
    } finally {
      setLoading(false);
    }
  }, [container, includePrerelease, supportsRemoteVersions, target, transport]);

  useEffect(() => {
    if (!target) return;
    setSelectedVersion(target.defaultVersion ?? '');
    setVersions([]);
    setError(null);
  }, [target]);

  useEffect(() => {
    if (!target) return;
    void fetchVersions();
  }, [fetchVersions, target]);

  if (!target) return null;

  const trimmedVer = selectedVersion.trim();
  const handleConfirm = () => {
    if (!trimmedVer) return;
    if (target.mode === 'use') {
      onUseVersion(target.manager, target.name, trimmedVer, 'global');
    } else {
      const spec =
        target.manager === 'mise'
          ? `${target.name}@${trimmedVer}`
          : target.manager === 'uv' && trimmedVer !== 'latest'
            ? `${target.name}==${trimmedVer}`
            : target.name;
      onInstallVersion(target.manager, spec, true);
    }
    onClose();
  };

  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/55 p-4 backdrop-blur-xs"
      role="dialog"
      aria-modal="true"
    >
      <Card className="flex max-h-[84vh] w-full max-w-md flex-col gap-3 overflow-hidden p-5">
        <div className="flex items-center justify-between gap-2">
          <div>
            <h3 className="text-base font-semibold text-[var(--text-primary)]">
              选择版本 · {target.name}
            </h3>
            <p className="text-xs text-[var(--text-secondary)]">
              点选列表中的版本，或手动输入版本号（如 lts、latest）
            </p>
          </div>
          <Button size="icon-sm" variant="ghost" aria-label="关闭" onClick={onClose}>
            <X className="size-4" />
          </Button>
        </div>

        <div className="flex flex-col gap-1.5">
          <div className="flex items-center justify-between gap-2">
            <span className="text-xs font-medium text-[var(--text-secondary)]">版本号</span>
            {supportsRemoteVersions && (
              <div className="flex items-center gap-2">
                <div className="flex items-center gap-1.5 text-xs text-[var(--text-secondary)]">
                  <Switch checked={includePrerelease} onCheckedChange={setIncludePrerelease} />
                  <span>预览版</span>
                </div>
                <Button
                  size="icon-sm"
                  variant="ghost"
                  disabled={loading}
                  onClick={() => void fetchVersions()}
                >
                  <RefreshCw className={`size-3.5 ${loading ? 'animate-spin' : ''}`} />
                </Button>
              </div>
            )}
          </div>
          <Input
            mono
            value={selectedVersion}
            placeholder="例如：3.12.9、lts、latest"
            onChange={(e) => setSelectedVersion(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === 'Enter') handleConfirm();
            }}
          />
        </div>

        {error && (
          <StatusBanner
            tone="warning"
            title="版本列表获取失败，可直接在上方输入版本号"
            description={error}
          />
        )}

        {supportsRemoteVersions && (
          <div className="flex max-h-52 flex-col gap-1 overflow-y-auto rounded-[var(--radius-control)] border border-[var(--border-hairline)] bg-[var(--surface-elevated)] p-2 strata-scroll">
            {loading && versions.length === 0 ? (
              <span className="py-6 text-center text-xs text-[var(--text-secondary)]">
                正在加载可用版本…
              </span>
            ) : versions.length === 0 ? (
              <span className="py-4 text-center text-xs text-[var(--text-secondary)]">
                暂无候选版本，请在上方直接输入
              </span>
            ) : (
              versions.slice(0, 60).map((opt) => {
                const picked = trimmedVer === opt.version;
                return (
                  <button
                    key={opt.version}
                    type="button"
                    onClick={() => setSelectedVersion(opt.version)}
                    className={`flex items-center justify-between rounded-[var(--radius-control)] px-2.5 py-1.5 text-left text-xs transition-colors ${
                      picked
                        ? 'bg-[var(--accent)]/15 text-[var(--accent)]'
                        : 'text-[var(--text-primary)] hover:bg-[var(--surface-card)]'
                    }`}
                  >
                    <span className="font-mono font-medium">{opt.version}</span>
                    <div className="flex items-center gap-1.5">
                      {opt.prerelease && <Badge variant="warning">预览版</Badge>}
                      {opt.installed && <Badge variant="neutral">已安装</Badge>}
                      {opt.active && <Badge variant="success">使用中</Badge>}
                    </div>
                  </button>
                );
              })
            )}
          </div>
        )}

        <div className="flex justify-end gap-2 pt-1">
          <Button size="sm" variant="secondary" onClick={onClose}>
            取消
          </Button>
          <Button
            size="sm"
            variant="primary"
            disabled={busy || !trimmedVer}
            onClick={handleConfirm}
          >
            {target.mode === 'use' ? '切换版本' : '安装此版本'}
          </Button>
        </div>
      </Card>
    </div>
  );
}
