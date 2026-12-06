/**
 * Multi-device desktop management types shared between Tauri IPC and React UI.
 */

export type DeviceKind = 'adb' | 'lan' | 'ssh' | 'mock';

export type AdbDeviceState =
  | 'device'
  | 'offline'
  | 'unauthorized'
  | 'recovery'
  | 'sideload'
  | string;

export interface AdbDevice {
  serial: string;
  state: AdbDeviceState;
  product?: string;
  model?: string;
  device?: string;
  transportId?: string;
  isWireless: boolean;
}

export interface AdbTunnel {
  serial: string;
  localPort: number;
  remotePort: number;
  baseUrl: string;
  token?: string;
}

export interface PortForwardEntry {
  serial: string;
  localPort: number;
  remotePort: number;
  localSpec: string;
  remoteSpec: string;
}

export interface DeviceProfile {
  id: string;
  label: string;
  kind: DeviceKind;
  serial?: string;
  host: string;
  port: number;
  token?: string;
  sshUser?: string;
  sshPort?: number;
  model?: string;
}

export interface DeviceStoreFile {
  version: number;
  activeDeviceId?: string;
  devices: DeviceProfile[];
}

export interface EndpointProbeResult {
  reachable: boolean;
  authenticated: boolean;
  latencyMs: number;
  version?: string;
  lanEnabled?: boolean;
  error?: string;
}

export type NativeTerminalKind =
  | 'windows-terminal'
  | 'ghostty'
  | 'wezterm'
  | 'alacritty'
  | 'i-term2'
  | 'x-terminal-emulator';

export interface SshTarget {
  user: string;
  host: string;
  port: number;
  remotePath?: string;
  alias?: string;
}

export interface LocalSshPublicKey {
  filename: string;
  path: string;
  algorithm: string;
  comment: string;
  publicKey: string;
  recommended: boolean;
  source?: string;
  sources?: string[];
}

export interface SshConfigUpsertResult {
  configPath: string;
  hostAlias: string;
  updatedExisting: boolean;
}

export type WindowMaterial = 'mica' | 'acrylic' | 'solid';

export interface WindowMaterialCapabilities {
  platform: 'windows' | 'macos' | 'linux' | string;
  nativeGlassSupported: boolean;
  defaultMaterial: WindowMaterial;
  supportedMaterials: WindowMaterial[];
}

export type NavViewId = 'containers' | 'install' | 'terminal' | 'tools' | 'system';

export interface TerminalTabSpec {
  id: string;
  deviceId: string;
  containerId: string;
  title: string;
  sessionId?: string;
}

export interface CachedImageEntry {
  key: string;
  filename: string;
  fileNameOnDisk: string;
  downloadUrl: string;
  sha256: string;
  sizeBytes: number;
  cachedAtMs: number;
  distroId?: string;
  os?: string;
  release?: string;
  arch?: string;
}

export interface ImageCacheSummary {
  cacheDir: string;
  totalBytes: number;
  entries: CachedImageEntry[];
}

export interface ClearImageCacheResult {
  removedEntries: number;
  reclaimedBytes: number;
}

export interface InstallFromCacheRequest {
  pcJobId: string;
  baseUrl: string;
  token: string;
  containerId: string;
  filename: string;
  downloadUrl: string;
  expectedSha256?: string;
  expectedSizeBytes?: number;
  distroId?: string;
  os?: string;
  release?: string;
  arch?: string;
  sizeMb: number;
  hostname?: string;
  enableSsh: boolean;
  sshPort?: number;
  sshPublicKeys: string[];
  autoStart: boolean;
  setDefault: boolean;
  hostBridge: boolean;
  extraCharDevs?: string[];
  kernelDiagnosticMounts: boolean;
  syncAndroidDns: boolean;
  noatime: boolean;
  initMode?: string;
  defaultUser?: string;
}

export interface InstallFromCacheResult {
  cacheHit: boolean;
  entry: CachedImageEntry;
  job: Record<string, unknown>;
}
