import { Badge, Button, Card, Input } from '@gojona/ui';
import { KeyRound, Plus, Trash2 } from 'lucide-react';
import { summarizeSshKey } from '../lib/format.ts';
import { SshKeyAssistant } from './SshKeyAssistant.tsx';

export interface SshPublicKeysCardProps {
  containerId: string;
  sshKeys: string[];
  newKey: string;
  onNewKeyChange: (value: string) => void;
  busy: boolean;
  canSubmit: boolean;
  onAddKey: () => Promise<void>;
  onImportLocalKey: (publicKey: string) => Promise<void>;
  onRemoveKey: (line: string) => Promise<void>;
}

/** Card managing authorized SSH public keys with local `~/.ssh` auto-import & keygen assistant. */
export function SshPublicKeysCard({
  containerId,
  sshKeys,
  newKey,
  onNewKeyChange,
  busy,
  canSubmit,
  onAddKey,
  onImportLocalKey,
  onRemoveKey,
}: SshPublicKeysCardProps) {
  return (
    <Card className="strata-glass-section flex flex-col gap-3.5 p-4">
      <div className="flex items-center justify-between gap-2">
        <div className="flex items-center gap-2">
          <KeyRound className="size-4 text-[var(--accent)]" />
          <span className="text-sm font-semibold text-[var(--text-primary)]">
            SSH 公钥管理 · {containerId}
          </span>
        </div>
        <Badge variant={sshKeys.length > 0 ? 'success' : 'warning'}>
          {sshKeys.length} 条已授权
        </Badge>
      </div>

      {sshKeys.length === 0 ? (
        <p className="text-xs text-[var(--text-secondary)]">
          容器内尚未配置公钥（SSH 服务仅支持公钥免密登录）。可直接从下方导入本机公钥或生成新密钥。
        </p>
      ) : (
        <div className="flex flex-col gap-1.5">
          {sshKeys.map((line) => {
            const info = summarizeSshKey(line);
            return (
              <div
                key={line}
                className="strata-option-tile flex items-center justify-between gap-2 px-3 py-2"
              >
                <span className="truncate font-mono text-xs text-[var(--text-primary)]">
                  {info.label}
                </span>
                <div className="flex shrink-0 items-center gap-1.5">
                  <Badge variant="accent">{info.algo}</Badge>
                  <Button
                    size="icon-sm"
                    variant="ghost"
                    aria-label={`移除公钥 ${info.label}`}
                    disabled={busy}
                    onClick={() => void onRemoveKey(line)}
                  >
                    <Trash2 className="size-3.5 text-[var(--danger)]" />
                  </Button>
                </div>
              </div>
            );
          })}
        </div>
      )}

      <div className="rounded-[var(--radius-panel)] border border-[var(--border-hairline)] bg-[var(--surface-elevated)]/55 p-3">
        <SshKeyAssistant
          mode="import-single"
          existingKeys={sshKeys}
          onImportKey={onImportLocalKey}
          disabled={busy || !canSubmit}
        />
      </div>

      <div className="flex items-center gap-2">
        <Input
          mono
          value={newKey}
          placeholder="或手动粘贴任意 SSH 公钥（如 ssh-ed25519 ...）"
          onChange={(e) => onNewKeyChange(e.target.value)}
        />
        <Button
          size="sm"
          variant="primary"
          disabled={busy || !newKey.trim() || !canSubmit}
          onClick={() => void onAddKey()}
        >
          <Plus className="size-3.5" />
          添加
        </Button>
      </div>
    </Card>
  );
}
