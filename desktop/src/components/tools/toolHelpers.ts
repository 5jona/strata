import type { InstalledToolItem } from '../../types/protocol.ts';

const INTERNAL_PLUMBING_PACKAGES = new Set([
  'core-bridge',
  'host-exec',
  'strata-debug',
  'openssh-server',
  'openssh-sftp-server',
  'systemd-resolved',
  'language-pack-en',
  'sudo',
  'systemd',
  'iproute2',
  'ca-certificates',
  'libc6',
  'libc-bin',
  'bash',
  'dash',
  'apt',
  'dpkg',
  'coreutils',
  'util-linux',
]);

export function isUserVisibleTool(item: InstalledToolItem): boolean {
  if (item.group === 'core-bridge' || item.manager === 'system') return false;
  return !INTERNAL_PLUMBING_PACKAGES.has(item.name.toLowerCase());
}

export function isProtectedTool(item: InstalledToolItem): boolean {
  return !isUserVisibleTool(item) || item.manager === 'manual';
}

export interface GroupedToolEntry {
  key: string;
  name: string;
  manager: InstalledToolItem['manager'];
  activeItem: InstalledToolItem;
  versions: InstalledToolItem[];
}

export function groupInstalledTools(items: InstalledToolItem[]): GroupedToolEntry[] {
  const map = new Map<string, InstalledToolItem[]>();
  for (const item of items) {
    if (!isUserVisibleTool(item)) continue;
    const key = `${item.manager}:${item.name}`;
    const list = map.get(key);
    if (list) list.push(item);
    else map.set(key, [item]);
  }
  const groups: GroupedToolEntry[] = [];
  for (const [key, versions] of map.entries()) {
    const sorted = [...versions].sort((a, b) => Number(b.active) - Number(a.active));
    const activeItem = sorted[0];
    if (!activeItem) continue;
    groups.push({
      key,
      name: activeItem.name,
      manager: activeItem.manager,
      activeItem,
      versions: sorted,
    });
  }
  return groups;
}

export interface ManagerToolSection {
  manager: InstalledToolItem['manager'];
  label: string;
  description: string;
  entries: GroupedToolEntry[];
}

const MANAGER_ORDER: ReadonlyArray<InstalledToolItem['manager']> = [
  'mise',
  'uv',
  'apt',
  'apk',
  'pacman',
  'dnf',
  'manual',
];

function managerSectionMeta(manager: InstalledToolItem['manager']): {
  label: string;
  description: string;
} {
  switch (manager) {
    case 'mise':
      return { label: 'mise', description: '多版本运行时与 CLI' };
    case 'uv':
      return { label: 'uv', description: 'Python 工具与解释器' };
    case 'apt':
    case 'apk':
    case 'pacman':
    case 'dnf':
      return { label: manager, description: '系统软件包' };
    case 'manual':
      return { label: '独立工具', description: '用户路径发现的可执行文件（只读）' };
    default:
      return { label: manager, description: '' };
  }
}

export function groupInstalledToolsByManager(items: InstalledToolItem[]): ManagerToolSection[] {
  const grouped = groupInstalledTools(items);
  const byManager = new Map<InstalledToolItem['manager'], GroupedToolEntry[]>();
  for (const entry of grouped) {
    const bucket = byManager.get(entry.manager);
    if (bucket) bucket.push(entry);
    else byManager.set(entry.manager, [entry]);
  }
  const rank = (manager: InstalledToolItem['manager']) => {
    const idx = MANAGER_ORDER.indexOf(manager);
    return idx >= 0 ? idx : MANAGER_ORDER.length;
  };
  return Array.from(byManager.entries())
    .sort(([a], [b]) => rank(a) - rank(b) || a.localeCompare(b))
    .map(([manager, entries]) => ({
      manager,
      ...managerSectionMeta(manager),
      entries: [...entries].sort((a, b) => a.name.localeCompare(b.name)),
    }));
}
