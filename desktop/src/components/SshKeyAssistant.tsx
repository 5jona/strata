import { Badge, Button, cn, useToast } from '@gojona/ui';
import {
  Check,
  ChevronDown,
  ChevronUp,
  HelpCircle,
  KeyRound,
  RefreshCw,
  Sparkles,
} from 'lucide-react';
import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { tauriDeviceBridge } from '../transport/tauriBridge.ts';
import type { LocalSshPublicKey } from '../types/device.ts';
import { parsePublicKeysInput } from './install/installHelpers.ts';
import { SshKeyGuide } from './SshKeyGuide.tsx';
import {
  canonicalPubkeyMaterial,
  deduplicateLocalSshKeys,
  resolveKeySources,
} from './sshKeyUtils.ts';

export interface SshKeyAssistantProps {
  /** Mode `'install'` manages multi-line raw keys; `'import-single'` triggers direct add callbacks. */
  mode: 'install' | 'import-single';
  /** Current raw multi-line public key text (install mode). */
  value?: string;
  /** Callback updating multi-line public key text (install mode). */
  onChange?: (nextRaw: string) => void;
  /** Existing keys already authorized on container (import-single mode). */
  existingKeys?: string[];
  /** Callback importing a discovered/generated key directly into container (import-single mode). */
  onImportKey?: (publicKey: string) => Promise<void>;
  disabled?: boolean;
}

/**
 * Local PC `~/.ssh` and Windows WSL public key scanner, one-click Ed25519 key generator,
 * and 3-step SSH usage guide.
 */
export function SshKeyAssistant({
  mode,
  value = '',
  onChange,
  existingKeys = [],
  onImportKey,
  disabled = false,
}: SshKeyAssistantProps) {
  const { pushToast } = useToast();
  const [localKeys, setLocalKeys] = useState<LocalSshPublicKey[]>([]);
  const [scanning, setScanning] = useState(false);
  const [generating, setGenerating] = useState(false);
  const [showManual, setShowManual] = useState(false);
  const [showGuide, setShowGuide] = useState(false);
  const autoSeededRef = useRef(false);

  const selectedSet = useMemo(() => {
    const list =
      mode === 'install' ? parsePublicKeysInput(value) : existingKeys.map((k) => k.trim());
    return new Set(list.map(canonicalPubkeyMaterial).filter(Boolean));
  }, [existingKeys, mode, value]);

  const toggleInstallKey = useCallback(
    (pubKey: string) => {
      if (!onChange) return;
      const targetMaterial = canonicalPubkeyMaterial(pubKey);
      const current = parsePublicKeysInput(value);
      const exists = current.some((k) => canonicalPubkeyMaterial(k) === targetMaterial);
      const next = exists
        ? current.filter((k) => canonicalPubkeyMaterial(k) !== targetMaterial)
        : [...current, pubKey];
      onChange(next.join('\n'));
    },
    [onChange, value],
  );

  const scanLocalKeys = useCallback(
    async (allowAutoSelect: boolean) => {
      setScanning(true);
      try {
        const raw = await tauriDeviceBridge.listLocalSshPubkeys();
        const discovered = deduplicateLocalSshKeys(raw);
        setLocalKeys(discovered);
        if (
          allowAutoSelect &&
          mode === 'install' &&
          !autoSeededRef.current &&
          onChange &&
          !value.trim() &&
          discovered.length > 0
        ) {
          autoSeededRef.current = true;
          const preferred = discovered.find((k) => k.recommended) ?? discovered[0];
          if (preferred) onChange(preferred.publicKey);
        }
      } catch {
        setLocalKeys([]);
      } finally {
        setScanning(false);
      }
    },
    [mode, onChange, value],
  );

  useEffect(() => {
    void scanLocalKeys(true);
  }, [scanLocalKeys]);

  const handleGenerateKey = async () => {
    setGenerating(true);
    try {
      const created = await tauriDeviceBridge.generateLocalEd25519Key('strata-desktop');
      const createdMaterial = canonicalPubkeyMaterial(created.publicKey);
      setLocalKeys((prev) => deduplicateLocalSshKeys([created, ...prev]));
      if (mode === 'install' && onChange) {
        const current = parsePublicKeysInput(value);
        if (!current.some((k) => canonicalPubkeyMaterial(k) === createdMaterial)) {
          onChange([...current, created.publicKey].join('\n'));
        }
        pushToast(`已生成并自动勾选 ${created.filename}`, 'success');
      } else if (mode === 'import-single' && onImportKey) {
        await onImportKey(created.publicKey);
        pushToast(`已生成 ${created.filename} 并写入容器`, 'success');
      }
    } catch (err) {
      pushToast(
        `生成 SSH 密钥失败: ${err instanceof Error ? err.message : String(err)}`,
        'warning',
      );
    } finally {
      setGenerating(false);
    }
  };

  return (
    <div className="flex flex-col gap-2.5">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex items-center gap-1.5">
          <KeyRound className="size-3.5 text-[var(--accent)]" />
          <span className="text-xs font-medium text-[var(--text-primary)]">
            本机与 WSL SSH 公钥
          </span>
          {localKeys.length > 0 && <Badge variant="neutral">发现 {localKeys.length} 个</Badge>}
        </div>
        <div className="flex flex-wrap items-center gap-1.5">
          <Button
            size="sm"
            variant="secondary"
            disabled={disabled || generating}
            onClick={() => void handleGenerateKey()}
          >
            <Sparkles className="size-3.5" />
            {generating ? '生成中…' : '一键生成 Ed25519 密钥'}
          </Button>
          <Button
            size="icon-sm"
            variant="ghost"
            aria-label="重新扫描可用 SSH 公钥"
            disabled={disabled || scanning}
            onClick={() => void scanLocalKeys(false)}
          >
            <RefreshCw className={cn('size-3.5', scanning && 'animate-spin')} />
          </Button>
          <Button size="sm" variant="ghost" onClick={() => setShowGuide((v) => !v)}>
            <HelpCircle className="size-3.5" />
            怎么配/怎么用
            {showGuide ? <ChevronUp className="size-3" /> : <ChevronDown className="size-3" />}
          </Button>
        </div>
      </div>

      {showGuide && <SshKeyGuide />}

      {localKeys.length === 0 ? (
        <div className="rounded-[var(--radius-control)] border border-dashed border-[var(--border-hairline)] bg-[var(--surface-card)]/60 px-3 py-2.5 text-xs text-[var(--text-secondary)]">
          未在本机 <code className="font-mono">~/.ssh/</code> 或已安装的 WSL
          发行版中找到现有公钥。点击上方「一键生成 Ed25519
          密钥」即可自动创建并导入，也可先跳过、装好容器后再补配。
        </div>
      ) : (
        <div className="flex flex-col gap-1.5">
          {localKeys.map((item) => {
            const material = canonicalPubkeyMaterial(item.publicKey);
            const active = selectedSet.has(material);
            const sources = resolveKeySources(item);
            return (
              <button
                key={material || item.path}
                type="button"
                disabled={disabled || (mode === 'import-single' && active)}
                onClick={() => {
                  if (mode === 'install') toggleInstallKey(item.publicKey);
                  else if (onImportKey && !active) void onImportKey(item.publicKey);
                }}
                data-active={active ? 'true' : 'false'}
                className="strata-option-tile flex items-center justify-between gap-2.5 px-3 py-2 text-left disabled:cursor-default disabled:opacity-75"
              >
                <div className="flex min-w-0 items-center gap-2.5">
                  <span
                    className={cn(
                      'flex size-5 shrink-0 items-center justify-center rounded-full border transition-colors',
                      active
                        ? 'border-[var(--accent)] bg-[var(--accent)] text-white'
                        : 'border-[var(--border-hairline)] bg-[var(--surface-card)]',
                    )}
                  >
                    {active && <Check className="size-3" />}
                  </span>
                  <div className="min-w-0">
                    <div className="flex flex-wrap items-center gap-1.5">
                      <span className="truncate font-mono text-xs font-medium text-[var(--text-primary)]">
                        {item.filename}
                      </span>
                      <Badge variant="accent">{item.algorithm}</Badge>
                      {sources.map((src) => (
                        <Badge key={src} variant="neutral">
                          {src}
                        </Badge>
                      ))}
                      {item.recommended && <Badge variant="success">推荐</Badge>}
                    </div>
                    <div className="truncate font-mono text-[11px] text-[var(--text-secondary)]">
                      {item.comment}
                    </div>
                  </div>
                </div>
                <span className="shrink-0 text-[11px] font-medium text-[var(--accent)]">
                  {mode === 'install'
                    ? active
                      ? '已勾选'
                      : '点击勾选'
                    : active
                      ? '已导入'
                      : '一键导入'}
                </span>
              </button>
            );
          })}
        </div>
      )}

      {mode === 'install' && onChange && (
        <div className="flex flex-col gap-1.5">
          <button
            type="button"
            onClick={() => setShowManual((v) => !v)}
            className="flex w-fit items-center gap-1 text-[11px] font-medium text-[var(--text-secondary)] hover:text-[var(--text-primary)]"
          >
            {showManual ? <ChevronUp className="size-3" /> : <ChevronDown className="size-3" />}
            手动粘贴 / 编辑公钥文本（当前共 {parsePublicKeysInput(value).length} 条）
          </button>
          {showManual && (
            <textarea
              rows={3}
              value={value}
              placeholder="每行一条公钥，例如 ssh-ed25519 AAAA... user@pc"
              onChange={(e) => onChange(e.target.value)}
              className="w-full rounded-[var(--radius-control)] border border-[var(--border-hairline)] bg-[var(--surface-card)] p-2.5 font-mono text-xs text-[var(--text-primary)] outline-none focus:border-[var(--accent)]"
            />
          )}
        </div>
      )}
    </div>
  );
}
