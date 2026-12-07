import type {
  ToolsListParams,
  ToolsUninstallParams,
  ToolsUpgradeParams,
  ToolsUseParams,
  ToolsVersionsParams,
} from '../types/protocol.ts';
import { StrataRpcError } from '../types/rpc.ts';
import { type MockRuntimeContext, requireMockContainer } from './mockHandlers.ts';
import {
  applyMockToolUse,
  launchMockTask,
  type MockTaskRecord,
  resolveMockVersions,
  splitMockToolSpec,
} from './mockTaskHandlers.ts';

const PROTECTED_PACKAGES = new Set([
  'systemd',
  'openssh-server',
  'openssh-sftp-server',
  'sudo',
  'iproute2',
  'ca-certificates',
  'libc6',
  'bash',
  'host-exec',
  'strata-debug',
]);

export function handleMockToolsRpc(
  ctx: MockRuntimeContext,
  tasks: Map<string, MockTaskRecord>,
  method: string,
  rawParams: unknown,
): unknown {
  const p = (rawParams ?? {}) as Record<string, unknown>;
  switch (method) {
    case 'tools.status': {
      const rec = requireMockContainer(ctx.dataset, p.container as string | undefined);
      rec.tools.status.installedToolCount = rec.tools.items.length;
      rec.tools.status.outdatedToolCount = rec.tools.items.filter((i) => i.outdated).length;
      return rec.tools.status;
    }
    case 'tools.list': {
      const params = p as unknown as ToolsListParams;
      const rec = requireMockContainer(ctx.dataset, params.container);
      const items = params.group
        ? rec.tools.items.filter((i) => i.group === params.group)
        : rec.tools.items;
      return {
        container: rec.snapshot.id,
        miseAvailable: rec.tools.status.mise.installed,
        uvAvailable: rec.tools.status.uv.installed,
        items,
      };
    }
    case 'tools.versions':
      return resolveMockVersions(
        requireMockContainer(ctx.dataset, (p as unknown as ToolsVersionsParams).container),
        p as unknown as ToolsVersionsParams,
      );
    case 'tools.use': {
      const params = p as unknown as ToolsUseParams;
      const rec = requireMockContainer(ctx.dataset, params.container);
      const targetCfg =
        params.configPath ||
        (params.scope === 'home'
          ? '/home/ubuntu/mise.toml'
          : rec.tools.status.miseConfigPath || '/home/ubuntu/.config/mise/config.toml');
      return launchMockTask(
        ctx,
        tasks,
        rec.snapshot.id,
        [params.manager, 'use', `${params.name}@${params.version}`],
        [
          `[tools.use] ${params.name}@${params.version} -> ${targetCfg}`,
          '[tools.use] shims regenerated',
        ],
        'use_completed',
        () => applyMockToolUse(rec, params, targetCfg),
      );
    }
    case 'tools.uninstall': {
      const params = p as unknown as ToolsUninstallParams;
      const rec = requireMockContainer(ctx.dataset, params.container);
      for (const pkg of params.packages) {
        const [base] = splitMockToolSpec(pkg.toLowerCase());
        if (PROTECTED_PACKAGES.has(base))
          throw new StrataRpcError(-32602, `受保护核心包禁止卸载: ${pkg}`);
      }
      return launchMockTask(
        ctx,
        tasks,
        rec.snapshot.id,
        [params.manager, 'uninstall', ...params.packages],
        [`[tools.uninstall] removing ${params.packages.join(', ')}`, '[tools.uninstall] done'],
        'uninstall_completed',
        () => {
          for (const spec of params.packages) {
            const [name, ver] = splitMockToolSpec(spec);
            rec.tools.items = rec.tools.items.filter(
              (i) =>
                !(i.manager === params.manager && i.name === name && (!ver || i.version === ver)),
            );
          }
        },
      );
    }
    case 'tools.upgrade': {
      const params = p as unknown as ToolsUpgradeParams;
      const rec = requireMockContainer(ctx.dataset, params.container);
      const label = params.packages.length ? params.packages.join(', ') : 'all outdated tools';
      return launchMockTask(
        ctx,
        tasks,
        rec.snapshot.id,
        ['tools', 'upgrade', label],
        [`[tools.upgrade] updating ${label}...`, '[tools.upgrade] shims updated'],
        'upgrade_completed',
        () => {
          for (const item of rec.tools.items) {
            if (item.outdated && (!params.packages.length || params.packages.includes(item.name))) {
              item.version = item.latestVersion ?? item.version;
              item.outdated = false;
              item.latestVersion = undefined;
            }
          }
        },
      );
    }
    default:
      return undefined;
  }
}
