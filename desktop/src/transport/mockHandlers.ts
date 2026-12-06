import {
  type ContainerJobProgressPayload,
  type ContainerStatusSnapshot,
  type InitMode,
  STRATA_PROTOCOL,
} from '../types/protocol.ts';
import {
  STRATA_EVENTS,
  type StrataDesktopEventMap,
  type StrataDesktopEventName,
  StrataRpcError,
} from '../types/rpc.ts';
import { allocateNextUidMapStart } from './mockContainerPatch.ts';
import type { MockContainerRecord, MockDeviceDataset } from './mockData.ts';

export interface MockRuntimeContext {
  dataset: MockDeviceDataset;
  jobs: Map<string, ContainerJobProgressPayload>;
  emit: <E extends StrataDesktopEventName>(event: E, payload: StrataDesktopEventMap[E]) => void;
  schedule: (delayMs: number, fn: () => void) => void;
}

export function requireMockContainer(dataset: MockDeviceDataset, id?: string): MockContainerRecord {
  const targetId = id ?? Object.keys(dataset.containers)[0] ?? 'main';
  const rec = dataset.containers[targetId];
  if (!rec) throw new StrataRpcError(-32021, `容器不存在: ${targetId}`);
  return rec;
}

export function setMockContainerPhase(
  ctx: MockRuntimeContext,
  id: string | undefined,
  next: 'running' | 'stopped',
): ContainerStatusSnapshot {
  const rec = requireMockContainer(ctx.dataset, id);
  const prev = rec.snapshot.phase;
  rec.snapshot.phase = next;
  rec.snapshot.mounted = next === 'running';
  rec.snapshot.nsPid = next === 'running' ? 19100 : undefined;
  rec.snapshot.uptimeMs = next === 'running' ? 1000 : 0;
  for (const svc of rec.services) {
    if (next === 'stopped') {
      svc.status = 'stopped';
      svc.pid = undefined;
    } else if (svc.autoStart) {
      svc.status = 'running';
      svc.pid = 19200;
    }
  }
  ctx.emit(STRATA_EVENTS.CONTAINER_STATE_CHANGED, {
    container: rec.snapshot.id,
    previous: prev,
    current: next,
    snapshot: structuredClone(rec.snapshot),
  });
  return rec.snapshot;
}

export interface RegisterMockContainerOpts {
  id: string;
  sizeMb: number;
  hostname?: string;
  enableSsh: boolean;
  sshPort?: number;
  sshPublicKeys?: string[];
  autoStart: boolean;
  setDefault: boolean;
  hostBridge: boolean;
  extraCharDevs?: string[];
  kernelDiagnosticMounts: boolean;
  syncAndroidDns: boolean;
  noatime: boolean;
  initMode?: InitMode;
  defaultUser?: string;
}

export function registerNewMockContainer(
  ctx: MockRuntimeContext,
  opts: RegisterMockContainerOpts,
): void {
  const base = structuredClone(requireMockContainer(ctx.dataset));
  if (opts.setDefault) {
    for (const item of Object.values(ctx.dataset.containers)) {
      item.snapshot.isDefault = false;
    }
  }
  const effectivePort = opts.enableSsh ? (opts.sshPort ?? 2224) : 0;
  const hostname = opts.hostname?.trim() || opts.id;
  const initMode: InitMode = opts.initMode ?? 'systemd';
  const defaultUser = opts.defaultUser?.trim() || STRATA_PROTOCOL.DEFAULT_CONTAINER_USER;
  const uidMapStart = allocateNextUidMapStart(ctx.dataset);
  const uidMapCount = STRATA_PROTOCOL.DEFAULT_UID_MAP_COUNT;
  Object.assign(base.snapshot, {
    id: opts.id,
    isDefault: opts.setDefault,
    autoStart: opts.autoStart,
    phase: opts.autoStart ? 'running' : 'stopped',
    mounted: opts.autoStart,
    hostname,
    sshEnabled: opts.enableSsh,
    sshPort: effectivePort,
    hostBridge: opts.hostBridge,
    initMode,
    defaultUser,
    uidMapStart,
    uidMapCount,
    disk: {
      imageExists: true,
      imageAllocatedBytes: 420 * 1024 * 1024,
      imageVirtualBytes: opts.sizeMb * 1024 * 1024,
    },
  });
  Object.assign(base.config, {
    hostname,
    autoStart: opts.autoStart,
    hostBridge: opts.hostBridge,
    syncAndroidDns: opts.syncAndroidDns,
    noatime: opts.noatime,
    initMode,
    defaultUser,
    uidMapStart,
    uidMapCount,
    extraCharDevs: opts.extraCharDevs ?? (opts.hostBridge ? ['uinput'] : []),
    services: [],
    extraMounts: opts.kernelDiagnosticMounts
      ? ['/sys/fs/pstore', '/sys/kernel/tracing', '/sys/fs/bpf'].map((p) => ({
          hostPath: p,
          containerPath: p,
          readOnly: true,
        }))
      : [],
  });
  base.config.ssh.enabled = opts.enableSsh;
  base.config.ssh.port = effectivePort;
  base.services = [];
  base.serviceLogs = {};
  base.sshKeys = opts.enableSsh ? [...(opts.sshPublicKeys ?? [])] : [];
  ctx.dataset.containers[opts.id] = base;
  ctx.emit(STRATA_EVENTS.CONTAINER_STATE_CHANGED, {
    container: opts.id,
    previous: 'stopped',
    current: base.snapshot.phase,
    snapshot: structuredClone(base.snapshot),
  });
}

export function setMockDefaultContainer(ctx: MockRuntimeContext, id: string) {
  const target = requireMockContainer(ctx.dataset, id);
  const prev = Object.values(ctx.dataset.containers).find((c) => c.snapshot.isDefault)?.snapshot.id;
  for (const c of Object.values(ctx.dataset.containers)) {
    c.snapshot.isDefault = c.snapshot.id === target.snapshot.id;
  }
  return {
    defaultContainer: target.snapshot.id,
    ...(prev ? { previousDefaultContainer: prev } : {}),
  };
}

export function startMockCreateJob(ctx: MockRuntimeContext, p: Record<string, unknown>) {
  const id = String(p.id ?? '');
  if (!id || ctx.dataset.containers[id]) {
    throw new StrataRpcError(-32026, `容器 ID 无效或已存在: ${id}`);
  }
  const jobId = `job-${Date.now().toString(36)}`;
  const now = Date.now();
  const job: ContainerJobProgressPayload = {
    jobId,
    container: id,
    kind: 'create',
    state: 'running',
    stage: 'downloading',
    bytesDone: 0,
    bytesTotal: 120 * 1024 * 1024,
    percent: 8,
    message: p.sourceUrl ? '正在从直链下载镜像…' : '正在从镜像站拉取 ARM64 RootFS…',
    startedAtMs: now,
    updatedAtMs: now,
  };
  ctx.jobs.set(jobId, job);
  ctx.emit(STRATA_EVENTS.CONTAINER_JOB_PROGRESS, { ...job });

  const str = (v: unknown) => (typeof v === 'string' ? v : undefined);
  const steps = [
    { delay: 450, stage: 'extracting', percent: 55, message: '正在创建 ext4 稀疏镜像并解压…' },
    { delay: 950, stage: 'provisioning', percent: 85, message: '初始化容器运行环境…' },
    { delay: 1400, stage: 'completed', percent: 100, message: '容器初始化完成' },
  ];
  for (const step of steps) {
    ctx.schedule(step.delay, () => {
      if (job.state === 'cancelled') return;
      Object.assign(job, {
        stage: step.stage,
        percent: step.percent,
        bytesDone: Math.round((job.bytesTotal ?? 100) * (step.percent / 100)),
        message: step.message,
        updatedAtMs: Date.now(),
      });
      if (step.percent === 100) {
        job.state = 'completed';
        registerNewMockContainer(ctx, {
          id,
          sizeMb: Number(p.sizeMb ?? 16384),
          ...(str(p.hostname) ? { hostname: str(p.hostname) } : {}),
          enableSsh: Boolean(p.enableSsh),
          ...(typeof p.sshPort === 'number' ? { sshPort: p.sshPort } : {}),
          sshPublicKeys: Array.isArray(p.sshPublicKeys) ? p.sshPublicKeys.map(String) : [],
          autoStart: Boolean(p.autoStart),
          setDefault: Boolean(p.setDefault),
          hostBridge: p.hostBridge !== false,
          ...(Array.isArray(p.extraCharDevs) ? { extraCharDevs: p.extraCharDevs.map(String) } : {}),
          kernelDiagnosticMounts: Boolean(p.kernelDiagnosticMounts),
          syncAndroidDns: p.syncAndroidDns !== false,
          noatime: p.noatime !== false,
          ...(p.initMode === 'systemd' || p.initMode === 'lightweight'
            ? { initMode: p.initMode }
            : {}),
          ...(str(p.defaultUser) ? { defaultUser: str(p.defaultUser) } : {}),
        });
      }
      ctx.emit(STRATA_EVENTS.CONTAINER_JOB_PROGRESS, { ...job });
    });
  }
  return { jobId, container: id, kind: 'create' as const };
}
