import type {
  InstalledToolItem,
  ToolGroupKind,
  ToolInstallSource,
  ToolManagerKind,
  ToolsStatusResult,
} from '../types/protocol.ts';

const MB = 1024 * 1024;

const toolItem = (
  id: string,
  name: string,
  manager: ToolManagerKind,
  group: ToolGroupKind,
  version: string,
  installPath: string,
  source: ToolInstallSource,
  extra?: Partial<InstalledToolItem>,
): InstalledToolItem => ({
  id,
  name,
  manager,
  group,
  version,
  installPath,
  source,
  outdated: false,
  active: true,
  installed: true,
  broken: false,
  ...extra,
});

const mgr = (version: string, binPath: string, source: ToolInstallSource) => ({
  installed: true,
  version,
  binPath,
  source,
});

export interface MockToolsState {
  status: ToolsStatusResult;
  items: InstalledToolItem[];
}

export function createInitialToolsState(container: string, running: boolean): MockToolsState {
  const configPaths = ['/home/ubuntu/.config/mise/config.toml', '/etc/strata/mise/config.toml'];

  return {
    status: {
      container,
      layoutSchemaVersion: 2,
      layoutCompliant: running,
      homeDir: '/home/ubuntu',
      miseConfigPath: configPaths[0] ?? '/home/ubuntu/.config/mise/config.toml',
      miseDataDir: '/root/.local/share/mise',
      miseConfigPaths: configPaths,
      legacyStrataMiseDetected: true,
      systemPkgManager: 'apt',
      mise: mgr('2026.11.0 linux-arm64', '/root/.local/bin/mise', 'user-installed'),
      uv: mgr('uv 0.9.12', '/root/.local/bin/uv', 'user-installed'),
      apt: mgr('apt 2.8.3 (arm64)', '/usr/bin/apt-get', 'system'),
      hostExec: mgr('1.0', '/usr/local/bin/host-exec', 'strata-managed'),
      strataDebug: mgr('0.2.0', '/usr/local/bin/strata-debug', 'strata-managed'),
      installedToolCount: running ? 8 : 0,
      outdatedToolCount: 1,
      cacheBytes: 142 * MB,
      installsBytes: 386 * MB,
    },
    items: [
      toolItem(
        'system:host-exec',
        'host-exec',
        'system',
        'core-bridge',
        '1.0',
        '/usr/local/bin/host-exec',
        'strata-managed',
      ),
      toolItem(
        'apt:openssh-server',
        'openssh-server',
        'apt',
        'core-bridge',
        '9.6p1-3ubuntu13',
        '/usr/sbin/sshd',
        'system',
      ),
      toolItem('apt:sudo', 'sudo', 'apt', 'core-bridge', '1.9.15p5', '/usr/bin/sudo', 'system'),
      toolItem(
        'mise:python@3.12.9',
        'python',
        'mise',
        'mise-runtimes',
        '3.12.9',
        '/root/.local/share/mise/installs/python/3.12.9',
        'user-installed',
        {
          requestedVersion: '3.12',
          backend: 'core:python',
          sourcePath: '/root/.config/mise/config.toml',
        },
      ),
      toolItem(
        'mise:python@3.11.11',
        'python',
        'mise',
        'mise-runtimes',
        '3.11.11',
        '/root/.local/share/mise/installs/python/3.11.11',
        'user-installed',
        {
          backend: 'core:python',
          active: false,
        },
      ),
      toolItem(
        'mise:node@22.12.0',
        'node',
        'mise',
        'mise-runtimes',
        '22.12.0',
        '/root/.local/share/mise/installs/node/22.12.0',
        'user-installed',
        {
          requestedVersion: '22',
          latestVersion: '22.14.0',
          outdated: true,
          backend: 'core:node',
          sourcePath: '/root/.config/mise/config.toml',
        },
      ),
      toolItem(
        'uv:ruff',
        'ruff',
        'uv',
        'python-uv',
        '0.9.4',
        '/root/.local/share/uv/tools/ruff',
        'user-installed',
      ),
      toolItem(
        'manual:custom-cli',
        'custom-cli',
        'manual',
        'discovered',
        'binary',
        '/root/.local/bin/custom-cli',
        'user-installed',
      ),
    ],
  };
}
