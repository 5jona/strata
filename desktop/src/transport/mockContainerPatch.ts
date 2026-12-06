import { type ContainerConfig, STRATA_PROTOCOL } from '../types/protocol.ts';
import { StrataRpcError } from '../types/rpc.ts';
import type { MockDeviceDataset } from './mockData.ts';
import { type MockRuntimeContext, requireMockContainer } from './mockHandlers.ts';

export function allocateNextUidMapStart(dataset: MockDeviceDataset): number {
  const count = STRATA_PROTOCOL.DEFAULT_UID_MAP_COUNT;
  const used = new Set(Object.values(dataset.containers).map((c) => c.config.uidMapStart));
  let candidate = STRATA_PROTOCOL.DEFAULT_UID_MAP_START;
  while (used.has(candidate)) {
    candidate += count;
  }
  return candidate;
}

export function cloneMockContainer(
  ctx: MockRuntimeContext,
  sourceId: string,
  targetId: string,
  sshPort?: number,
  hostname?: string,
) {
  const src = requireMockContainer(ctx.dataset, sourceId);
  if (ctx.dataset.containers[targetId]) {
    throw new StrataRpcError(-32026, `容器已存在: ${targetId}`);
  }
  const cloned = structuredClone(src);
  const nextHostname = hostname ?? targetId;
  const nextPort = sshPort ?? src.snapshot.sshPort + 1;
  const uidMapStart = allocateNextUidMapStart(ctx.dataset);
  const imagePath = `/data/local/strata/containers/${targetId}/rootfs.img`;
  Object.assign(cloned.snapshot, {
    id: targetId,
    isDefault: false,
    phase: 'stopped',
    mounted: false,
    hostname: nextHostname,
    sshPort: nextPort,
    uidMapStart,
    imagePath,
  });
  Object.assign(cloned.config, { hostname: nextHostname, imagePath, uidMapStart });
  cloned.config.ssh.port = nextPort;
  ctx.dataset.containers[targetId] = cloned;
  return {
    sourceId,
    targetId,
    imagePath,
    copiedBytes: cloned.snapshot.disk.imageAllocatedBytes,
    virtualBytes: cloned.snapshot.disk.imageVirtualBytes,
  };
}

export function patchMockContainerConfig(dataset: MockDeviceDataset, p: Record<string, unknown>) {
  const rec = requireMockContainer(dataset, p.container as string | undefined);
  for (const k of ['enabled', 'autoStart', 'hostBridge', 'hostRuntime'] as const) {
    if (typeof p[k] === 'boolean') {
      rec.config[k] = p[k];
      rec.snapshot[k] = p[k];
    }
  }
  if (typeof p.hostname === 'string') {
    rec.config.hostname = p.hostname;
    rec.snapshot.hostname = p.hostname;
  }
  if (typeof p.sshEnabled === 'boolean') {
    rec.config.ssh.enabled = p.sshEnabled;
    rec.snapshot.sshEnabled = p.sshEnabled;
  }
  if (typeof p.sshPort === 'number') {
    rec.config.ssh.port = p.sshPort;
    rec.snapshot.sshPort = p.sshPort;
  }
  if (p.initMode === 'systemd' || p.initMode === 'lightweight') {
    rec.config.initMode = p.initMode;
    rec.snapshot.initMode = p.initMode;
  }
  if (typeof p.defaultUser === 'string' && p.defaultUser.trim()) {
    rec.config.defaultUser = p.defaultUser.trim();
    rec.snapshot.defaultUser = p.defaultUser.trim();
  }
  if (typeof p.uidMapStart === 'number') {
    rec.config.uidMapStart = p.uidMapStart;
    rec.snapshot.uidMapStart = p.uidMapStart;
  }
  if (typeof p.uidMapCount === 'number') {
    rec.config.uidMapCount = p.uidMapCount;
    rec.snapshot.uidMapCount = p.uidMapCount;
  }
  if (typeof p.noatime === 'boolean') rec.config.noatime = p.noatime;
  if (Array.isArray(p.extraCharDevs)) rec.config.extraCharDevs = p.extraCharDevs.map(String);
  if (Array.isArray(p.extraMounts))
    rec.config.extraMounts = p.extraMounts as ContainerConfig['extraMounts'];
  return { container: rec.snapshot.id, config: rec.config };
}

export function deleteMockContainer(dataset: MockDeviceDataset, id: string, deleteImage: boolean) {
  if (!dataset.containers[id]) throw new StrataRpcError(-32021, `容器不存在: ${id}`);
  delete dataset.containers[id];
  const remaining = Object.keys(dataset.containers);
  const cleanup = {
    drainedPids: 0,
    unmountedPaths: 0,
    detachedLoops: 0,
    residualMounts: 0,
    residualLoops: 0,
  };
  return {
    container: id,
    imageDeleted: deleteImage,
    cleanup,
    ...(remaining[0] ? { newDefaultContainer: remaining[0] } : {}),
  };
}
