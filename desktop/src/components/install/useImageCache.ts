import { useToast } from '@gojona/ui';
import { listen } from '@tauri-apps/api/event';
import { useCallback, useEffect, useState } from 'react';
import { formatBytes } from '../../lib/format.ts';
import { isTauriRuntime, tauriDeviceBridge } from '../../transport/tauriBridge.ts';
import type { ImageCacheSummary, InstallFromCacheRequest } from '../../types/device.ts';
import type { ContainerJobProgressPayload, DistroEntry } from '../../types/protocol.ts';
import type { InstallFormValues } from './InstallConfigForm.tsx';
import { buildCommonInstallFields, type InstallSourceMode } from './installHelpers.ts';

const IMAGE_CACHE_PROGRESS_EVENT = 'strata://image-cache-progress';

/** Manages Desktop PC-side rootfs archive cache summary, actions, and live transfer progress. */
export function useImageCache() {
  const { pushToast } = useToast();
  const [cacheSummary, setCacheSummary] = useState<ImageCacheSummary | null>(null);
  const [clearingCache, setClearingCache] = useState(false);
  const [pcCacheJob, setPcCacheJob] = useState<ContainerJobProgressPayload | null>(null);
  const [installingFromCache, setInstallingFromCache] = useState(false);

  const refreshCacheSummary = useCallback(async () => {
    if (!isTauriRuntime()) return;
    try {
      const next = await tauriDeviceBridge.getImageCacheSummary();
      setCacheSummary(next);
    } catch {
      // Keep UI usable if local cache directory cannot be inspected yet.
    }
  }, []);

  useEffect(() => {
    void refreshCacheSummary();
  }, [refreshCacheSummary]);

  useEffect(() => {
    if (!isTauriRuntime()) return;
    let active = true;
    let unlisten: (() => void) | null = null;
    void listen<ContainerJobProgressPayload>(IMAGE_CACHE_PROGRESS_EVENT, (ev) => {
      if (active) setPcCacheJob(ev.payload);
    }).then((fn) => {
      if (active) unlisten = fn;
      else fn();
    });
    return () => {
      active = false;
      unlisten?.();
    };
  }, []);

  const handleOpenCacheDir = useCallback(async () => {
    if (!isTauriRuntime()) return;
    try {
      await tauriDeviceBridge.openImageCacheDir();
    } catch (err) {
      pushToast(`打开缓存目录失败: ${err instanceof Error ? err.message : String(err)}`, 'warning');
    }
  }, [pushToast]);

  const handleClearCache = useCallback(async () => {
    if (!isTauriRuntime() || clearingCache) return;
    setClearingCache(true);
    try {
      const res = await tauriDeviceBridge.clearImageCache();
      await refreshCacheSummary();
      pushToast(
        res.removedEntries > 0
          ? `已清理 ${res.removedEntries} 个缓存镜像，释放 ${formatBytes(res.reclaimedBytes)}`
          : '本地镜像缓存已是空的',
        'info',
      );
    } catch (err) {
      pushToast(`清理缓存失败: ${err instanceof Error ? err.message : String(err)}`, 'warning');
    } finally {
      setClearingCache(false);
    }
  }, [clearingCache, pushToast, refreshCacheSummary]);

  const isDistroCached = useCallback(
    (entry: DistroEntry): boolean => {
      const items = cacheSummary?.entries;
      if (!items || items.length === 0) return false;
      const sha = entry.sha256.trim().toLowerCase();
      return items.some(
        (c) => (sha && c.sha256.toLowerCase() === sha) || c.downloadUrl === entry.downloadUrl,
      );
    },
    [cacheSummary],
  );

  const runCachedInstall = useCallback(
    async (req: Omit<InstallFromCacheRequest, 'pcJobId'>) => {
      const now = Date.now();
      const pcJobId = `pc-cache-${now}`;
      setInstallingFromCache(true);
      setPcCacheJob({
        jobId: pcJobId,
        container: req.containerId,
        kind: 'create',
        state: 'running',
        stage: '正在检查本机镜像缓存…',
        bytesDone: 0,
        startedAtMs: now,
        updatedAtMs: now,
      });
      try {
        const res = await tauriDeviceBridge.installFromImageCache({ ...req, pcJobId });
        void refreshCacheSummary();
        return res;
      } finally {
        setPcCacheJob(null);
        setInstallingFromCache(false);
      }
    },
    [refreshCacheSummary],
  );

  return {
    cacheSummary,
    clearingCache,
    pcCacheJob,
    installingFromCache,
    refreshCacheSummary,
    handleOpenCacheDir,
    handleClearCache,
    isDistroCached,
    runCachedInstall,
  };
}

export function buildCachedInstallRequest(params: {
  endpoint: { baseUrl: string; token: string };
  sourceMode: InstallSourceMode;
  downloadUrl: string;
  selectedDistro: DistroEntry | null;
  form: InstallFormValues;
}): Omit<InstallFromCacheRequest, 'pcJobId'> {
  const { endpoint, sourceMode, downloadUrl, selectedDistro, form } = params;
  const cid = form.containerId.trim();
  const distroMeta =
    sourceMode === 'online' && selectedDistro
      ? {
          ...(selectedDistro.sha256 ? { expectedSha256: selectedDistro.sha256 } : {}),
          ...(selectedDistro.sizeBytes > 0 ? { expectedSizeBytes: selectedDistro.sizeBytes } : {}),
          distroId: selectedDistro.id,
          os: selectedDistro.os,
          release: selectedDistro.release,
          arch: selectedDistro.arch,
        }
      : {};
  return {
    baseUrl: endpoint.baseUrl,
    token: endpoint.token,
    containerId: cid,
    filename: downloadUrl.split('/').pop() || `${cid}.tar.gz`,
    downloadUrl,
    ...distroMeta,
    ...buildCommonInstallFields(form),
  };
}
