import { useToast } from '@gojona/ui';
import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import type { StrataTransport } from '../../transport/httpWsTransport.ts';
import { isTauriRuntime } from '../../transport/tauriBridge.ts';
import type {
  ContainerJobProgressPayload,
  ContainerStatusSnapshot,
  DistroEntry,
  DistroMirror,
} from '../../types/protocol.ts';
import { STRATA_METHODS } from '../../types/rpc.ts';
import type { InstallFormValues } from './InstallConfigForm.tsx';
import {
  buildCloneContainerParams,
  buildCommonInstallFields,
  createInitialInstallForm,
  type InstallSourceMode,
  isRawDiskImageFilename,
  suggestContainerId,
  validateContainerIdInput,
  validateDefaultUserInput,
  validateHttpsUrlInput,
  validateInstallSshPort,
} from './installHelpers.ts';
import { buildCachedInstallRequest, useImageCache } from './useImageCache.ts';

/** Internal workflow hook managing catalog fetch, validation, and create/import/clone submits. */
export function useInstallWorkflow(
  transport: StrataTransport | null,
  containers: ContainerStatusSnapshot[],
  onRefresh: () => Promise<void> | void,
  runAction: <T>(
    label: string,
    action: () => Promise<T>,
    successMessage?: string,
  ) => Promise<T | null>,
) {
  const { pushToast } = useToast();
  const [sourceMode, setSourceMode] = useState<InstallSourceMode>('online');
  const [mirror, setMirror] = useState<DistroMirror>('tuna');
  const [customMirrorUrl, setCustomMirrorUrl] = useState('');
  const [catalog, setCatalog] = useState<DistroEntry[]>([]);
  const [loadingCatalog, setLoadingCatalog] = useState(false);
  const [selectedDistro, setSelectedDistro] = useState<DistroEntry | null>(null);
  const [sourceUrl, setSourceUrl] = useState('');
  const [selectedFile, setSelectedFile] = useState<File | null>(null);
  const [uploadProgress, setUploadProgress] = useState<{ loaded: number; total: number } | null>(
    null,
  );
  const [localDoneJob, setLocalDoneJob] = useState<ContainerJobProgressPayload | null>(null);
  const [cloneSourceId, setCloneSourceId] = useState(containers[0]?.id ?? '');
  const abortRef = useRef<AbortController | null>(null);
  const containersRef = useRef(containers);
  containersRef.current = containers;
  const cache = useImageCache();

  const [form, setForm] = useState<InstallFormValues>(() => createInitialInstallForm(containers));

  useEffect(() => {
    if (containers.length > 0 && !containers.some((c) => c.id === cloneSourceId)) {
      setCloneSourceId(containers[0].id);
    }
  }, [cloneSourceId, containers]);

  const loadCatalog = useCallback(
    async (refresh = false) => {
      if (!transport) return;
      if (mirror === 'custom' && !customMirrorUrl.trim()) return;
      setLoadingCatalog(true);
      try {
        const res = await transport.invoke(STRATA_METHODS.DISTRO_CATALOG, {
          mirror,
          ...(mirror === 'custom' ? { customUrl: customMirrorUrl.trim() } : {}),
          refresh,
        });
        setCatalog(res.entries);
        setSelectedDistro((prev) => {
          const matched = prev ? res.entries.find((e) => e.id === prev.id) : undefined;
          const next = matched ?? res.entries[0] ?? null;
          if (next && !prev) {
            const suggested = suggestContainerId(
              `${next.os}-${next.release}`,
              containersRef.current,
            );
            setForm((f) => ({
              ...f,
              containerId: suggested,
              hostname: suggested,
            }));
          }
          return next;
        });
      } catch (err) {
        pushToast(
          `加载可用系统列表失败: ${err instanceof Error ? err.message : String(err)}`,
          'warning',
        );
      } finally {
        setLoadingCatalog(false);
      }
    },
    [customMirrorUrl, mirror, pushToast, transport],
  );

  useEffect(() => {
    if (mirror !== 'custom') void loadCatalog(false);
  }, [loadCatalog, mirror]);

  const isRawImg =
    (sourceMode === 'local' &&
      selectedFile !== null &&
      isRawDiskImageFilename(selectedFile.name)) ||
    (sourceMode === 'url' && isRawDiskImageFilename(sourceUrl));

  const idError = validateContainerIdInput(form.containerId, containers);
  const sshPortError = validateInstallSshPort(sourceMode, form.enableSsh, form.sshPort, containers);
  const defaultUserError = validateDefaultUserInput(form.defaultUser);
  const urlError = useMemo(() => {
    if (sourceMode === 'url') {
      const err = validateHttpsUrlInput(sourceUrl, '镜像链接');
      if (err) return err;
    }
    if (sourceMode === 'online' && mirror === 'custom') {
      const customErr = validateHttpsUrlInput(customMirrorUrl, '自定义镜像源地址');
      if (customErr) return customErr;
    }
    return null;
  }, [customMirrorUrl, mirror, sourceMode, sourceUrl]);

  const handleSubmitOnlineOrUrl = async () => {
    if (!transport || idError || sshPortError || defaultUserError || urlError) return;
    if (sourceMode === 'online' && !selectedDistro) return;

    const endpoint = transport.getHttpEndpoint?.() ?? null;
    const downloadUrl =
      sourceMode === 'online' ? (selectedDistro?.downloadUrl?.trim() ?? '') : sourceUrl.trim();
    if (isTauriRuntime() && endpoint && downloadUrl) {
      await runAction('从本机缓存创建容器', async () => {
        const res = await cache.runCachedInstall(
          buildCachedInstallRequest({
            endpoint,
            sourceMode,
            downloadUrl,
            selectedDistro,
            form,
          }),
        );
        setLocalDoneJob(res.job as unknown as ContainerJobProgressPayload);
        pushToast(
          res.cacheHit
            ? `命中本机镜像缓存，已完成部署：${form.containerId.trim()}`
            : `已下载并缓存镜像，已完成部署：${form.containerId.trim()}`,
          'success',
        );
        await onRefresh();
      });
      return;
    }

    await runAction('创建容器任务', async () => {
      await transport.invoke(STRATA_METHODS.CONTAINER_CREATE, {
        id: form.containerId.trim(),
        ...(sourceMode === 'online' && selectedDistro
          ? { distroId: selectedDistro.id, mirror }
          : {}),
        ...(sourceMode === 'online' && mirror === 'custom'
          ? { customUrl: customMirrorUrl.trim() }
          : {}),
        ...(sourceMode === 'url' ? { sourceUrl: sourceUrl.trim() } : {}),
        ...buildCommonInstallFields(form),
      });
      pushToast(`已提交安装任务：${form.containerId.trim()}`, 'info');
    });
  };

  const handleSubmitClone = async () => {
    if (!transport || !cloneSourceId || idError || sshPortError) return;
    const cloneParams = buildCloneContainerParams(
      cloneSourceId,
      form.containerId,
      form.hostname,
      form.sshPort,
    );
    const targetId = cloneParams.targetId;
    await runAction('克隆容器', async () => {
      await transport.invoke(STRATA_METHODS.CONTAINER_CLONE, cloneParams);
      if (form.setDefault) {
        await transport.invoke(STRATA_METHODS.CONTAINER_SET_DEFAULT, { id: targetId });
      }
      if (form.autoStart) {
        await transport.invoke(STRATA_METHODS.CONTAINER_START, { container: targetId });
      }
      const now = Date.now();
      setLocalDoneJob({
        jobId: `clone-${now}`,
        container: targetId,
        kind: 'clone',
        state: 'completed',
        stage: 'completed',
        bytesDone: 1,
        bytesTotal: 1,
        percent: 100,
        message: `已从 ${cloneSourceId} 克隆并就绪`,
        startedAtMs: now,
        updatedAtMs: now,
      });
      pushToast(`容器克隆完成：${targetId}`, 'success');
      await onRefresh();
    });
  };

  const handleUploadLocal = async () => {
    if (!transport || !selectedFile || idError || sshPortError || defaultUserError || urlError)
      return;
    const ac = new AbortController();
    abortRef.current = ac;
    setLocalDoneJob(null);
    setUploadProgress({ loaded: 0, total: selectedFile.size });
    try {
      const result = await transport.uploadImage({
        containerId: form.containerId.trim(),
        file: selectedFile,
        ...buildCommonInstallFields(form),
        signal: ac.signal,
        onProgress: (loaded, total) => setUploadProgress({ loaded, total }),
      });
      setLocalDoneJob(result);
      pushToast(`镜像导入完成：${form.containerId.trim()}`, 'success');
      setSelectedFile(null);
      await onRefresh();
    } catch (err) {
      pushToast(err instanceof Error ? err.message : String(err), 'warning');
    } finally {
      abortRef.current = null;
      setUploadProgress(null);
    }
  };

  return {
    sourceMode,
    setSourceMode,
    mirror,
    setMirror,
    customMirrorUrl,
    setCustomMirrorUrl,
    catalog,
    loadingCatalog,
    selectedDistro,
    setSelectedDistro,
    sourceUrl,
    setSourceUrl,
    selectedFile,
    setSelectedFile,
    uploadProgress,
    localDoneJob,
    setLocalDoneJob,
    cloneSourceId,
    setCloneSourceId,
    abortRef,
    form,
    setForm,
    loadCatalog,
    isRawImg,
    idError,
    sshPortError,
    defaultUserError,
    urlError,
    handleSubmitOnlineOrUrl,
    handleSubmitClone,
    handleUploadLocal,
    cache,
  };
}
