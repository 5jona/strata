import { Badge, cn, Switch } from '@gojona/ui';
import type { ReactNode } from 'react';

export interface OptionTileProps {
  icon: ReactNode;
  title: string;
  description: string;
  badge?: string;
  badgeVariant?: 'accent' | 'success' | 'warning' | 'neutral';
  checked: boolean;
  disabled?: boolean;
  onCheckedChange: (checked: boolean) => void;
  className?: string;
}

/**
 * Distinct frosted-glass toggle tile with icon capsule, active border glow, and switch.
 * Replaces flat plain SettingRows so interactive options stand out clearly.
 */
export function OptionTile({
  icon,
  title,
  description,
  badge,
  badgeVariant = 'accent',
  checked,
  disabled = false,
  onCheckedChange,
  className,
}: OptionTileProps) {
  return (
    <div
      data-active={checked ? 'true' : 'false'}
      className={cn(
        'strata-option-tile flex items-start justify-between gap-3 p-3.5',
        disabled && 'opacity-55',
        className,
      )}
    >
      <div className="flex min-w-0 items-start gap-2.5">
        <div
          className={cn(
            'mt-0.5 flex size-8 shrink-0 items-center justify-center rounded-full border transition-colors',
            checked
              ? 'border-[var(--accent)]/40 bg-[var(--accent)]/15 text-[var(--accent)]'
              : 'border-[var(--border-hairline)] bg-[var(--surface-elevated)] text-[var(--text-secondary)]',
          )}
        >
          {icon}
        </div>
        <div className="min-w-0 flex-1">
          <div className="flex flex-wrap items-center gap-1.5">
            <span className="text-xs font-semibold text-[var(--text-primary)]">{title}</span>
            {badge && <Badge variant={badgeVariant}>{badge}</Badge>}
          </div>
          <p className="mt-0.5 text-[11px] leading-relaxed text-[var(--text-secondary)]">
            {description}
          </p>
        </div>
      </div>
      <div className="shrink-0 pt-0.5">
        <Switch checked={checked} disabled={disabled} onCheckedChange={onCheckedChange} />
      </div>
    </div>
  );
}
