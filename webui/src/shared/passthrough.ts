import { type BindMount, KERNEL_DIAG_MOUNTS } from '../types.ts';

/** Metadata describing a quick-toggle character device passthrough option. */
export interface CommonCharDevOption {
  name: string;
  label: string;
  description: string;
}

/** Frequently used Android debugging character devices exposed as quick toggles. */
export const COMMON_DEBUG_CHAR_DEVS: readonly CommonCharDevOption[] = [
  { name: 'uinput', label: 'uinput', description: '虚拟输入设备' },
  { name: 'net/tun', label: 'net/tun', description: '虚拟网络设备' },
];

const COMMON_CHAR_DEV_SET = new Set(COMMON_DEBUG_CHAR_DEVS.map((item) => item.name));

function isSameMountPath(a: BindMount, b: BindMount): boolean {
  return a.hostPath === b.hostPath && a.containerPath === b.containerPath;
}

/** Returns true if a bind mount targets any canonical kernel diagnostic path. */
export function isKernelDiagMount(mount: BindMount): boolean {
  return KERNEL_DIAG_MOUNTS.some((diag) => diag.containerPath === mount.containerPath);
}

/** Returns true when every canonical read-only kernel diagnostic mount is configured. */
export function hasKernelDiagMounts(mounts: readonly BindMount[]): boolean {
  return KERNEL_DIAG_MOUNTS.every((diag) =>
    mounts.some((m) => isSameMountPath(diag, m) && m.readOnly === diag.readOnly),
  );
}

/**
 * Merges or removes the canonical read-only kernel diagnostic mounts without
 * modifying any other user-configured bind mounts.
 */
export function toggleKernelDiagMounts(
  mounts: readonly BindMount[],
  enabled: boolean,
): BindMount[] {
  const custom = mounts.filter((m) => !isKernelDiagMount(m)).map((m) => ({ ...m }));
  if (!enabled) {
    return custom;
  }
  return [...custom, ...KERNEL_DIAG_MOUNTS.map((m) => ({ ...m }))];
}

/** Filters out canonical kernel diagnostic mounts, returning only user-defined bind mounts. */
export function getCustomMounts(mounts: readonly BindMount[]): BindMount[] {
  return mounts.filter((m) => !isKernelDiagMount(m));
}

/** Toggles a character device entry while preserving order and any unknown entries. */
export function toggleCharDev(
  devs: readonly string[],
  devName: string,
  enabled: boolean,
): string[] {
  const normalized = devs.filter((item) => item.trim().length > 0);
  if (enabled) {
    if (normalized.includes(devName)) {
      return [...normalized];
    }
    return [...normalized, devName];
  }
  return normalized.filter((item) => item !== devName);
}

/** Returns character device entries not covered by the built-in quick-toggle presets. */
export function getCustomCharDevs(devs: readonly string[]): string[] {
  return devs.filter((item) => !COMMON_CHAR_DEV_SET.has(item));
}

/** Shallow equality check for string arrays. */
export function stringArrayEqual(a: readonly string[], b: readonly string[]): boolean {
  if (a === b) return true;
  if (a.length !== b.length) return false;
  for (let i = 0; i < a.length; i += 1) {
    if (a[i] !== b[i]) return false;
  }
  return true;
}

/** Shallow equality check for bind-mount arrays. */
export function bindMountsEqual(a: readonly BindMount[], b: readonly BindMount[]): boolean {
  if (a === b) return true;
  if (a.length !== b.length) return false;
  for (let i = 0; i < a.length; i += 1) {
    const left = a[i];
    const right = b[i];
    if (
      left.hostPath !== right.hostPath ||
      left.containerPath !== right.containerPath ||
      Boolean(left.readOnly) !== Boolean(right.readOnly)
    ) {
      return false;
    }
  }
  return true;
}
