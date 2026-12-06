import { invoke } from '@tauri-apps/api/core';
import pkg from '../../package.json' with { type: 'json' };
import type {
  AdbDevice,
  AdbTunnel,
  ClearImageCacheResult,
  DeviceProfile,
  DeviceStoreFile,
  EndpointProbeResult,
  ImageCacheSummary,
  InstallFromCacheRequest,
  InstallFromCacheResult,
  LocalSshPublicKey,
  NativeTerminalKind,
  PortForwardEntry,
  SshConfigUpsertResult,
  SshTarget,
  WindowMaterial,
  WindowMaterialCapabilities,
} from '../types/device.ts';
import {
  BROWSER_MOCK_ADB_DEVICES,
  browserMockForwards,
  browserMockLocalSshKeys,
  readBrowserStore,
  writeBrowserStore,
} from './tauriBridgeMock.ts';

declare global {
  interface Window {
    __TAURI_INTERNALS__?: unknown;
  }
}

/** Returns `true` when running inside the native Tauri v2 webview host. */
export function isTauriRuntime(): boolean {
  return typeof window !== 'undefined' && window.__TAURI_INTERNALS__ !== undefined;
}

/**
 * Facade over Tauri v2 IPC commands with automatic browser-preview fallback.
 */
export const tauriDeviceBridge = {
  async listAdbDevices(): Promise<AdbDevice[]> {
    if (isTauriRuntime()) return invoke<AdbDevice[]>('list_adb_devices');
    return [...BROWSER_MOCK_ADB_DEVICES];
  },

  async connectAdbDevice(serial: string, remotePort = 7681): Promise<AdbTunnel> {
    if (isTauriRuntime()) return invoke<AdbTunnel>('connect_adb_device', { serial, remotePort });
    const localPort = serial.includes('192.0.2.20') ? 17682 : 17681;
    return {
      serial,
      localPort,
      remotePort,
      baseUrl: `http://127.0.0.1:${localPort}`,
      token: 'mock-adb-bearer-token-preview',
    };
  },

  async disconnectDevice(serial: string): Promise<boolean> {
    if (isTauriRuntime()) return invoke<boolean>('disconnect_device', { serial });
    return true;
  },

  async forwardDevicePort(
    serial: string,
    remotePort: number,
    localPort?: number,
  ): Promise<PortForwardEntry> {
    if (isTauriRuntime()) {
      return invoke<PortForwardEntry>('forward_device_port', {
        serial,
        remotePort,
        localPort: localPort ?? null,
      });
    }
    const existing = browserMockForwards.find(
      (f) =>
        f.serial === serial &&
        f.remotePort === remotePort &&
        (!localPort || f.localPort === localPort),
    );
    if (existing) return { ...existing };
    const assignedLocal = localPort && localPort > 0 ? localPort : 20000 + remotePort;
    const entry: PortForwardEntry = {
      serial,
      localPort: assignedLocal,
      remotePort,
      localSpec: `tcp:${assignedLocal}`,
      remoteSpec: `tcp:${remotePort}`,
    };
    browserMockForwards.push(entry);
    return { ...entry };
  },

  async listPortForwards(serial?: string): Promise<PortForwardEntry[]> {
    if (isTauriRuntime()) {
      return invoke<PortForwardEntry[]>('list_port_forwards', { serial: serial ?? null });
    }
    return browserMockForwards.filter((f) => !serial || f.serial === serial).map((f) => ({ ...f }));
  },

  async removePortForward(serial: string, localPort: number): Promise<boolean> {
    if (isTauriRuntime()) return invoke<boolean>('remove_port_forward', { serial, localPort });
    const idx = browserMockForwards.findIndex(
      (f) => f.serial === serial && f.localPort === localPort,
    );
    if (idx >= 0) {
      browserMockForwards.splice(idx, 1);
      return true;
    }
    return false;
  },

  async loadSavedDevices(): Promise<DeviceStoreFile> {
    if (isTauriRuntime()) return invoke<DeviceStoreFile>('load_saved_devices');
    return readBrowserStore();
  },

  async saveDeviceProfile(profile: DeviceProfile): Promise<DeviceStoreFile> {
    if (isTauriRuntime()) return invoke<DeviceStoreFile>('save_device_profile', { profile });
    const store = readBrowserStore();
    const idx = store.devices.findIndex((d) => d.id === profile.id);
    if (idx >= 0) store.devices[idx] = profile;
    else store.devices.push(profile);
    writeBrowserStore(store);
    return store;
  },

  async deleteDeviceProfile(id: string): Promise<DeviceStoreFile> {
    if (isTauriRuntime()) return invoke<DeviceStoreFile>('delete_device_profile', { id });
    const store = readBrowserStore();
    store.devices = store.devices.filter((d) => d.id !== id);
    if (store.activeDeviceId === id) store.activeDeviceId = store.devices[0]?.id;
    writeBrowserStore(store);
    return store;
  },

  async probeEndpoint(host: string, port: number, token?: string): Promise<EndpointProbeResult> {
    if (isTauriRuntime()) {
      return invoke<EndpointProbeResult>('probe_device_endpoint', {
        host,
        port,
        token: token ?? null,
      });
    }
    return {
      reachable: true,
      authenticated: Boolean(token?.trim()),
      latencyMs: 6,
      version: `${pkg.version}-preview`,
      lanEnabled: host !== '127.0.0.1',
    };
  },

  async openNativeTerminal(target: SshTarget, preferred?: NativeTerminalKind): Promise<string> {
    if (isTauriRuntime()) {
      return invoke<string>('open_native_terminal', { target, preferred: preferred ?? null });
    }
    return `ssh -p ${target.port} ${target.user}@${target.host}`;
  },

  async openVsCodeRemote(target: SshTarget): Promise<string> {
    if (isTauriRuntime()) return invoke<string>('open_vscode_remote', { target });
    const path = target.remotePath ?? '/root';
    const uri = `vscode://vscode-remote/ssh-remote+${target.user}@${target.host}:${target.port}${path}`;
    if (typeof window !== 'undefined') window.open(uri, '_self');
    return uri;
  },

  async listLocalSshPubkeys(): Promise<LocalSshPublicKey[]> {
    if (isTauriRuntime()) return invoke<LocalSshPublicKey[]>('list_local_ssh_pubkeys');
    return browserMockLocalSshKeys.map((k) => ({ ...k }));
  },

  async generateLocalEd25519Key(comment?: string): Promise<LocalSshPublicKey> {
    if (isTauriRuntime()) {
      return invoke<LocalSshPublicKey>('generate_local_ed25519_key', { comment: comment ?? null });
    }
    const created: LocalSshPublicKey = {
      filename: 'id_ed25519_strata.pub',
      path: '~/.ssh/id_ed25519_strata.pub',
      algorithm: 'ED25519',
      comment: comment || 'strata-desktop',
      publicKey: `ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIGeneratedPreviewKey${Date.now().toString(36)} ${comment || 'strata-desktop'}`,
      recommended: true,
      source: '本机',
      sources: ['本机'],
    };
    browserMockLocalSshKeys.unshift(created);
    return { ...created };
  },

  async upsertLocalSshConfig(target: SshTarget, alias?: string): Promise<SshConfigUpsertResult> {
    if (isTauriRuntime()) {
      return invoke<SshConfigUpsertResult>('upsert_local_ssh_config', {
        target,
        alias: alias ?? null,
      });
    }
    return {
      configPath: '~/.ssh/config',
      hostAlias: alias || target.alias || 'strata-container',
      updatedExisting: false,
    };
  },

  async getWindowMaterialCapabilities(): Promise<WindowMaterialCapabilities> {
    if (isTauriRuntime()) {
      return invoke<WindowMaterialCapabilities>('get_window_material_capabilities');
    }
    return {
      platform: 'browser',
      nativeGlassSupported: false,
      defaultMaterial: 'solid',
      supportedMaterials: ['solid'],
    };
  },

  async setWindowMaterial(
    material: WindowMaterial,
    resolvedScheme?: 'light' | 'dark' | 'system',
  ): Promise<WindowMaterial> {
    if (isTauriRuntime()) {
      return invoke<WindowMaterial>('set_window_material', {
        material,
        resolvedScheme: resolvedScheme ?? null,
      });
    }
    return 'solid';
  },

  async getImageCacheSummary(): Promise<ImageCacheSummary> {
    if (isTauriRuntime()) return invoke<ImageCacheSummary>('get_image_cache_summary');
    return { cacheDir: '', totalBytes: 0, entries: [] };
  },

  async clearImageCache(): Promise<ClearImageCacheResult> {
    if (isTauriRuntime()) return invoke<ClearImageCacheResult>('clear_image_cache');
    return { removedEntries: 0, reclaimedBytes: 0 };
  },

  async openImageCacheDir(): Promise<string> {
    if (isTauriRuntime()) return invoke<string>('open_image_cache_dir');
    return '';
  },

  async cancelImageCacheJob(pcJobId: string): Promise<boolean> {
    if (isTauriRuntime()) return invoke<boolean>('cancel_image_cache_job', { pcJobId });
    return false;
  },

  async installFromImageCache(req: InstallFromCacheRequest): Promise<InstallFromCacheResult> {
    if (!isTauriRuntime()) {
      throw new Error('本机镜像缓存仅在桌面客户端可用');
    }
    return invoke<InstallFromCacheResult>('install_from_image_cache', { req });
  },
};
