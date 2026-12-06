import { tauriDeviceBridge } from '../transport/tauriBridge.ts';
import type { DeviceProfile, SshTarget } from '../types/device.ts';
import type { ContainerStatusSnapshot } from '../types/protocol.ts';

/** Returns true when a container reports a non-loopback LAN IPv4 address. */
export function hasDirectLanIp(container: ContainerStatusSnapshot | null): boolean {
  const ip = container?.primaryIpv4?.trim();
  return Boolean(ip && ip !== '0.0.0.0' && ip !== '127.0.0.1');
}

function resolveSshUser(
  device: DeviceProfile | null,
  container: ContainerStatusSnapshot | null,
  userOverride?: string,
): string {
  const override = userOverride?.trim();
  if (override) return override;
  const containerUser = container?.defaultUser?.trim();
  if (containerUser) return containerUser;
  const deviceUser = device?.sshUser?.trim();
  if (deviceUser) return deviceUser;
  return 'ubuntu';
}

function defaultHomeForUser(user: string): string {
  return user === 'root' ? '/root' : `/home/${user}`;
}

/** Builds a synchronous preview SSH target without establishing an ADB forward tunnel. */
export function buildPreviewSshTarget(
  device: DeviceProfile | null,
  container: ContainerStatusSnapshot | null,
  remotePath?: string,
  userOverride?: string,
): SshTarget {
  const user = resolveSshUser(device, container, userOverride);
  const host = hasDirectLanIp(container)
    ? (container?.primaryIpv4 ?? '127.0.0.1')
    : (device?.host ?? '127.0.0.1');
  return {
    user,
    host,
    port: container?.sshPort ?? device?.sshPort ?? 2222,
    remotePath: remotePath ?? defaultHomeForUser(user),
    alias: `strata-${container?.id ?? 'main'}`,
  };
}

/**
 * Resolves the launch SSH target for VS Code Remote-SSH or an external terminal.
 * When `device.kind === 'adb'` and `device.serial` is set, always establishes
 * `adb forward` for `container.sshPort` and targets `127.0.0.1:<localPort>`.
 */
export async function resolveLaunchSshTarget(
  device: DeviceProfile | null,
  container: ContainerStatusSnapshot,
  remotePath?: string,
  userOverride?: string,
): Promise<{ target: SshTarget; forwardedLocalPort?: number }> {
  const user = resolveSshUser(device, container, userOverride);
  if (device?.kind === 'adb' && device.serial) {
    const forward = await tauriDeviceBridge.forwardDevicePort(device.serial, container.sshPort);
    return {
      forwardedLocalPort: forward.localPort,
      target: {
        user,
        host: '127.0.0.1',
        port: forward.localPort,
        remotePath: remotePath ?? defaultHomeForUser(user),
        alias: `strata-${container.id}`,
      },
    };
  }
  return { target: buildPreviewSshTarget(device, container, remotePath, userOverride) };
}
