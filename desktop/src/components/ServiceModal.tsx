import { Button, Card, Input, SettingRow, StatusBanner, Switch } from '@gojona/ui';
import { X } from 'lucide-react';
import { useEffect, useState } from 'react';
import { parseCommandArgv, validateServiceSpec } from '../lib/format.ts';
import type { ContainerServiceSpec } from '../types/protocol.ts';

export interface ServiceModalProps {
  open: boolean;
  containerId: string;
  initialSpec: ContainerServiceSpec | null;
  busy: boolean;
  onClose: () => void;
  onSubmit: (spec: ContainerServiceSpec) => Promise<void>;
}

function deriveServiceId(rawName: string): string {
  const slug = rawName
    .trim()
    .toLowerCase()
    .replace(/[^a-z0-9._-]+/g, '-')
    .replace(/^-+|-+$/g, '')
    .slice(0, 48);
  if (slug && /^[a-z0-9]/.test(slug)) return slug;
  return `svc-${Date.now().toString(36)}`;
}

/**
 * Simplified modal for creating or editing a container background service.
 */
export function ServiceModal({
  open,
  containerId,
  initialSpec,
  busy,
  onClose,
  onSubmit,
}: ServiceModalProps) {
  const [name, setName] = useState('');
  const [command, setCommand] = useState('');
  const [workdir, setWorkdir] = useState('/root');
  const [autoStart, setAutoStart] = useState(true);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    if (!open) return;
    setError(null);
    if (initialSpec) {
      setName(initialSpec.name);
      setCommand(initialSpec.command.join(' '));
      setWorkdir(initialSpec.workdir ?? '/root');
      setAutoStart(initialSpec.autoStart);
    } else {
      setName('');
      setCommand('');
      setWorkdir('/root');
      setAutoStart(true);
    }
  }, [initialSpec, open]);

  if (!open) return null;

  const handleSave = async () => {
    const spec: ContainerServiceSpec = {
      id: initialSpec?.id ?? deriveServiceId(name),
      name: name.trim(),
      command: parseCommandArgv(command),
      ...(workdir.trim() ? { workdir: workdir.trim() } : {}),
      env: initialSpec?.env ?? {},
      autoStart,
      restartPolicy: initialSpec?.restartPolicy ?? 'on-failure',
      maxRestarts: initialSpec?.maxRestarts ?? 5,
      backoffMs: initialSpec?.backoffMs ?? 3000,
    };
    const validationErr = validateServiceSpec(spec);
    if (validationErr) {
      setError(validationErr);
      return;
    }
    await onSubmit(spec);
    onClose();
  };

  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/55 p-4 backdrop-blur-xs"
      role="dialog"
      aria-modal="true"
    >
      <Card className="flex w-full max-w-md flex-col gap-3.5 p-5">
        <div className="flex items-center justify-between gap-2">
          <div>
            <h3 className="text-base font-semibold text-[var(--text-primary)]">
              {initialSpec ? `编辑服务 · ${initialSpec.name}` : `添加后台服务 · ${containerId}`}
            </h3>
            <p className="text-xs text-[var(--text-secondary)]">
              设置后台运行的程序命令，支持随容器启动自动运行
            </p>
          </div>
          <Button size="icon-sm" variant="ghost" aria-label="关闭" onClick={onClose}>
            <X className="size-4" />
          </Button>
        </div>

        {error && <StatusBanner tone="danger" title={error} />}

        <div className="flex flex-col gap-1">
          <span className="text-xs text-[var(--text-secondary)]">服务名称</span>
          <Input
            value={name}
            placeholder="例如：个人博客服务"
            onChange={(e) => setName(e.target.value)}
          />
        </div>

        <div className="flex flex-col gap-1">
          <span className="text-xs text-[var(--text-secondary)]">启动命令</span>
          <Input
            mono
            value={command}
            placeholder="例如：python3 -m http.server 8080"
            onChange={(e) => setCommand(e.target.value)}
          />
        </div>

        <div className="flex flex-col gap-1">
          <span className="text-xs text-[var(--text-secondary)]">工作目录</span>
          <Input mono value={workdir} onChange={(e) => setWorkdir(e.target.value)} />
        </div>

        <SettingRow
          variant="plain"
          title="开机自启"
          description="容器启动后自动运行该服务"
          control={<Switch checked={autoStart} onCheckedChange={setAutoStart} />}
        />

        <div className="flex justify-end gap-2 pt-1">
          <Button size="sm" variant="secondary" onClick={onClose}>
            取消
          </Button>
          <Button size="sm" variant="primary" disabled={busy} onClick={() => void handleSave()}>
            保存服务
          </Button>
        </div>
      </Card>
    </div>
  );
}
