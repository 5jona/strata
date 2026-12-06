import type {
  AdbDevice,
  DeviceStoreFile,
  LocalSshPublicKey,
  PortForwardEntry,
} from '../types/device.ts';

const STORAGE_KEY = 'strata-desktop:devices:v1';

/** Browser-preview mock ADB devices when running `pnpm dev` outside Tauri. */
export const BROWSER_MOCK_ADB_DEVICES: AdbDevice[] = [
  {
    serial: 'emulator-5554',
    state: 'device',
    product: 'demo_tablet',
    model: 'Demo_Tablet',
    device: 'generic_arm64_tab',
    transportId: '1',
    isWireless: false,
  },
  {
    serial: '192.0.2.20:5555',
    state: 'device',
    product: 'demo_phone',
    model: 'Demo_Phone',
    device: 'generic_arm64_phone',
    transportId: '2',
    isWireless: true,
  },
];

export const browserMockForwards: PortForwardEntry[] = [];

export const browserMockLocalSshKeys: LocalSshPublicKey[] = [
  {
    filename: 'id_ed25519.pub',
    path: '~/.ssh/id_ed25519.pub',
    algorithm: 'ED25519',
    comment: 'demo@desktop',
    publicKey: 'ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIMockPreviewKeyForLocalDesktopUi demo@desktop',
    recommended: true,
    source: '本机',
    sources: ['本机'],
  },
];

export function readBrowserStore(): DeviceStoreFile {
  if (typeof window === 'undefined') {
    return { version: 1, devices: [] };
  }
  try {
    const raw = window.localStorage.getItem(STORAGE_KEY);
    if (raw) {
      return JSON.parse(raw) as DeviceStoreFile;
    }
  } catch {
    // Ignore corrupt localStorage
  }
  return {
    version: 1,
    activeDeviceId: 'mock-tablet',
    devices: [
      {
        id: 'mock-tablet',
        label: 'Demo Tablet',
        kind: 'mock',
        serial: 'emulator-5554',
        host: '127.0.0.1',
        port: 7681,
        sshUser: 'ubuntu',
        sshPort: 2222,
        model: 'Demo Tablet',
      },
      {
        id: 'mock-phone',
        label: 'Demo Phone',
        kind: 'mock',
        serial: '192.0.2.20:5555',
        host: '192.0.2.20',
        port: 7681,
        sshUser: 'ubuntu',
        sshPort: 2222,
        model: 'Demo Phone',
      },
    ],
  };
}

export function writeBrowserStore(store: DeviceStoreFile): void {
  if (typeof window === 'undefined') return;
  try {
    window.localStorage.setItem(STORAGE_KEY, JSON.stringify(store));
  } catch {
    // Ignore storage quota errors
  }
}
