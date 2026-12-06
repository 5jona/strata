import { SegmentedControl } from '@gojona/ui';
import type { WindowMaterial, WindowMaterialCapabilities } from '../types/device.ts';

export interface WindowMaterialPickerProps {
  material: WindowMaterial;
  capabilities: WindowMaterialCapabilities;
  onSelect: (material: WindowMaterial) => void;
}

/** Compact native window backdrop material switcher shown on Windows & macOS. */
export function WindowMaterialPicker({
  material,
  capabilities,
  onSelect,
}: WindowMaterialPickerProps) {
  if (!capabilities.nativeGlassSupported) return null;
  const platformLabel = capabilities.platform === 'macos' ? 'macOS 原生' : '系统原生';
  return (
    <div className="flex flex-col gap-1">
      <span className="px-0.5 text-[10px] font-medium text-[var(--text-secondary)]">
        窗口材质（{platformLabel}）
      </span>
      <SegmentedControl
        size="sm"
        fullWidth
        value={material}
        onValueChange={(v) => {
          if (v === 'mica' || v === 'acrylic' || v === 'solid') onSelect(v);
        }}
        options={[
          { value: 'acrylic', label: '亚克力' },
          { value: 'mica', label: '云母' },
          { value: 'solid', label: '流光' },
        ]}
      />
    </div>
  );
}
