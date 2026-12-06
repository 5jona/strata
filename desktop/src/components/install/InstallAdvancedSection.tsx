import { Badge, Card, SegmentedControl } from '@gojona/ui';
import { ChevronDown, ChevronUp, Cpu, Power, SlidersHorizontal, Star } from 'lucide-react';
import { useState } from 'react';
import { OptionTile } from '../OptionTile.tsx';
import type { InstallFormValues } from './InstallConfigForm.tsx';
import type { InstallSourceMode } from './installHelpers.ts';

export interface InstallAdvancedSectionProps {
  sourceMode: InstallSourceMode;
  values: InstallFormValues;
  onChange: (patch: Partial<InstallFormValues>) => void;
}

/** Step 4 collapsible glass card: PID 1 init mode, auto-start, default flag. */
export function InstallAdvancedSection({
  sourceMode,
  values,
  onChange,
}: InstallAdvancedSectionProps) {
  const [advancedOpen, setAdvancedOpen] = useState(false);

  return (
    <Card className="strata-glass-section flex flex-col gap-3 p-4">
      <button
        type="button"
        onClick={() => setAdvancedOpen((v) => !v)}
        className="flex w-full items-center justify-between gap-2 text-left"
      >
        <div className="flex flex-wrap items-center gap-2">
          <span className="flex size-5 items-center justify-center rounded-full bg-[var(--accent)]/15 font-mono text-[11px] font-semibold text-[var(--accent)]">
            4
          </span>
          <SlidersHorizontal className="size-4 text-[var(--accent)]" />
          <span className="text-sm font-semibold text-[var(--text-primary)]">高级运行选项</span>
          <Badge variant="neutral">
            {values.initMode === 'systemd' ? 'systemd' : 'lightweight'}
          </Badge>
          {values.autoStart && <Badge variant="neutral">开机自启</Badge>}
        </div>
        <span className="flex shrink-0 items-center gap-1 text-xs text-[var(--text-secondary)]">
          {advancedOpen ? '收起' : '展开自定义'}
          {advancedOpen ? <ChevronUp className="size-4" /> : <ChevronDown className="size-4" />}
        </span>
      </button>

      {advancedOpen && (
        <div className="flex flex-col gap-3 border-t border-[var(--border-hairline)] pt-3">
          {sourceMode !== 'clone' && (
            <div className="strata-option-tile flex flex-wrap items-center justify-between gap-3 p-3.5">
              <div className="flex items-start gap-2.5">
                <div className="mt-0.5 flex size-8 shrink-0 items-center justify-center rounded-full border border-[var(--accent)]/35 bg-[var(--accent)]/12 text-[var(--accent)]">
                  <Cpu className="size-4" />
                </div>
                <div>
                  <div className="text-xs font-semibold text-[var(--text-primary)]">
                    PID 1 初始化模式
                  </div>
                  <p className="mt-0.5 text-[11px] text-[var(--text-secondary)]">
                    标准发行版推荐使用 systemd 完整托管后台服务；极简根文件系统可切换轻量模式。
                  </p>
                </div>
              </div>
              <SegmentedControl
                size="sm"
                value={values.initMode}
                onValueChange={(v) =>
                  onChange({ initMode: v === 'lightweight' ? 'lightweight' : 'systemd' })
                }
                options={[
                  { value: 'systemd', label: 'systemd（推荐）' },
                  { value: 'lightweight', label: 'lightweight' },
                ]}
              />
            </div>
          )}

          <div className="grid grid-cols-1 gap-2.5 md:grid-cols-2">
            <OptionTile
              icon={<Power className="size-4" />}
              title="开机自动启动"
              description="手机开机后由 stratad 自动拉起该容器并恢复后台服务。"
              checked={values.autoStart}
              onCheckedChange={(autoStart) => onChange({ autoStart })}
            />
            <OptionTile
              icon={<Star className="size-4" />}
              title="设为默认容器"
              description="CLI、终端快捷键与远程连接默认优先指向此容器。"
              checked={values.setDefault}
              onCheckedChange={(setDefault) => onChange({ setDefault })}
            />
          </div>
        </div>
      )}
    </Card>
  );
}
