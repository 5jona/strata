import { Badge, Button, StatusBanner } from '@gojona/ui';
import { ArrowLeft, Copy, Download, FolderUp, Link2 } from 'lucide-react';
import { useMemo } from 'react';
import type { StrataTransport } from '../transport/httpWsTransport.ts';
import type {
  ContainerJobProgressPayload,
  ContainerStatusSnapshot,
  KernelCapabilitiesResult,
} from '../types/protocol.ts';
import { InstallConfigForm } from './install/InstallConfigForm.tsx';
import { InstallSourceSelector } from './install/InstallSourceSelector.tsx';
import { parsePublicKeysInput, suggestContainerId } from './install/installHelpers.ts';
import { useInstallWorkflow } from './install/useInstallWorkflow.ts';
import { ProvisionJobsBanner } from './ProvisionJobsBanner.tsx';

export interface InstallViewProps {
  transport: StrataTransport | null;
  capabilities?: KernelCapabilitiesResult | null;
  containers?: ContainerStatusSnapshot[];
  activeJobs: ContainerJobProgressPayload[];
  onDismissJob?: (jobId: string) => void;
  onRefresh: () => Promise<void> | void;
  onBackToContainers?: () => void;
  onOpenTerminal?: (containerId: string) => void;
  onOpenTools?: (containerId: string) => void;
  runAction: <T>(
    label: string,
    action: () => Promise<T>,
    successMessage?: string,
  ) => Promise<T | null>;
}

/** Unified 4-source container provisioning screen with step cards & sticky glass action footer. */
export function InstallView({
  transport,
  capabilities,
  containers = [],
  activeJobs,
  onDismissJob,
  onRefresh,
  onBackToContainers,
  onOpenTerminal,
  onOpenTools,
  runAction,
}: InstallViewProps) {
  const wf = useInstallWorkflow(transport, containers, onRefresh, runAction);

  const combinedJobs = useMemo(() => {
    const out: ContainerJobProgressPayload[] = [];
    if (wf.cache.pcCacheJob) out.push(wf.cache.pcCacheJob);
    if (wf.localDoneJob && !activeJobs.some((j) => j.jobId === wf.localDoneJob?.jobId)) {
      out.push(wf.localDoneJob);
    }
    return [...out, ...activeJobs];
  }, [activeJobs, wf.cache.pcCacheJob, wf.localDoneJob]);

  const commonInvalid = Boolean(
    !transport ||
      wf.idError ||
      wf.sshPortError ||
      wf.defaultUserError ||
      wf.urlError ||
      wf.cache.installingFromCache,
  );
  const keyCount = parsePublicKeysInput(wf.form.sshPubKeysRaw).length;

  const sourceLabel =
    wf.sourceMode === 'online'
      ? wf.selectedDistro
        ? `${wf.selectedDistro.os} ${wf.selectedDistro.release}`
        : '未选择系统'
      : wf.sourceMode === 'url'
        ? 'HTTPS 链接拉取'
        : wf.sourceMode === 'local'
          ? (wf.selectedFile?.name ?? '未选择文件')
          : wf.cloneSourceId
            ? `克隆 ${wf.cloneSourceId}`
            : '未选择源容器';

  const submitAction =
    wf.sourceMode === 'online' ? (
      <Button
        variant="primary"
        disabled={commonInvalid || !wf.selectedDistro}
        onClick={() => void wf.handleSubmitOnlineOrUrl()}
      >
        <Download className="size-4" />
        开始安装
      </Button>
    ) : wf.sourceMode === 'url' ? (
      <Button
        variant="primary"
        disabled={commonInvalid}
        onClick={() => void wf.handleSubmitOnlineOrUrl()}
      >
        <Link2 className="size-4" />
        从链接创建
      </Button>
    ) : wf.sourceMode === 'local' ? (
      <Button
        variant="primary"
        disabled={commonInvalid || !wf.selectedFile || wf.uploadProgress !== null}
        onClick={() => void wf.handleUploadLocal()}
      >
        <FolderUp className="size-4" />
        上传并创建
      </Button>
    ) : (
      <Button
        variant="primary"
        disabled={
          !transport || !wf.cloneSourceId || Boolean(wf.idError) || Boolean(wf.sshPortError)
        }
        onClick={() => void wf.handleSubmitClone()}
      >
        <Copy className="size-4" />
        开始克隆
      </Button>
    );

  return (
    <div className="flex h-full flex-col overflow-hidden">
      <div className="flex min-h-0 flex-1 flex-col gap-4 overflow-y-auto p-5 pb-6 strata-scroll">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <div className="flex items-center gap-3">
            {onBackToContainers && (
              <Button size="sm" variant="ghost" onClick={onBackToContainers}>
                <ArrowLeft className="size-3.5" />
                返回容器列表
              </Button>
            )}
            <div>
              <h1 className="text-lg font-semibold text-[var(--text-primary)]">安装与导入容器</h1>
              <p className="text-xs text-[var(--text-secondary)]">
                标准 Linux 容器环境（支持 systemd、sudo 与 SSH 远程连接）
              </p>
            </div>
          </div>
        </div>

        {capabilities && !capabilities.userNs && (
          <StatusBanner
            tone="warning"
            title="目标设备内核未启用 CONFIG_USER_NS"
            description="标准隔离（USER_NS + systemd）需要开启 CONFIG_USER_NS 的内核。创建完成后若启动失败，请刷新支持 USER_NS 的内核，或在 KernelSU WebUI 容器配置中开启宿主机直通并切换为 lightweight 模式。"
          />
        )}

        <ProvisionJobsBanner
          transport={transport}
          jobs={combinedJobs}
          onRetryJob={() => {
            if (wf.sourceMode === 'local' && wf.selectedFile) void wf.handleUploadLocal();
            else if (wf.sourceMode === 'clone') void wf.handleSubmitClone();
            else void wf.handleSubmitOnlineOrUrl();
          }}
          onDismissJob={(jobId) => {
            if (wf.localDoneJob?.jobId === jobId) wf.setLocalDoneJob(null);
            else onDismissJob?.(jobId);
          }}
          {...(onOpenTerminal ? { onOpenTerminal } : {})}
          {...(onOpenTools ? { onOpenTools } : {})}
          {...(onBackToContainers ? { onBackToContainers } : {})}
        />

        <InstallSourceSelector
          sourceMode={wf.sourceMode}
          onSourceModeChange={wf.setSourceMode}
          mirror={wf.mirror}
          onMirrorChange={wf.setMirror}
          customMirrorUrl={wf.customMirrorUrl}
          onCustomMirrorUrlChange={wf.setCustomMirrorUrl}
          catalog={wf.catalog}
          loadingCatalog={wf.loadingCatalog}
          selectedDistro={wf.selectedDistro}
          onSelectDistro={(item) => {
            wf.setSelectedDistro(item);
            const suggested = suggestContainerId(`${item.os}-${item.release}`, containers);
            wf.setForm((f) => ({
              ...f,
              containerId: suggested,
              hostname: suggested,
            }));
          }}
          onRefreshCatalog={() => void wf.loadCatalog(true)}
          sourceUrl={wf.sourceUrl}
          onSourceUrlChange={wf.setSourceUrl}
          selectedFile={wf.selectedFile}
          uploadProgress={wf.uploadProgress}
          onSelectFile={(file) => {
            wf.setSelectedFile(file);
            const rawBase = file.name.replace(/\.(tar\.(gz|xz|zst)|tar|img(\.gz)?|ext4)$/i, '');
            const suggested = suggestContainerId(rawBase, containers);
            wf.setForm((f) => ({
              ...f,
              containerId: suggested,
              hostname: suggested,
            }));
          }}
          onCancelUpload={() => wf.abortRef.current?.abort()}
          containers={containers}
          cloneSourceId={wf.cloneSourceId}
          onCloneSourceIdChange={wf.setCloneSourceId}
          cacheSummary={wf.cache.cacheSummary}
          clearingCache={wf.cache.clearingCache}
          isDistroCached={wf.cache.isDistroCached}
          onOpenCacheDir={() => void wf.cache.handleOpenCacheDir()}
          onClearCache={() => void wf.cache.handleClearCache()}
        />

        <InstallConfigForm
          sourceMode={wf.sourceMode}
          isRawImg={wf.isRawImg}
          values={wf.form}
          idError={wf.idError}
          sshPortError={wf.sshPortError}
          defaultUserError={wf.defaultUserError}
          urlError={wf.urlError}
          onChange={(patch) => wf.setForm((prev) => ({ ...prev, ...patch }))}
        />
      </div>

      {/* Sticky glass confirmation bar */}
      <div className="strata-sticky-footer flex flex-wrap items-center justify-between gap-3 px-5 py-3">
        <div className="flex flex-wrap items-center gap-1.5 text-xs">
          <Badge variant="accent">{sourceLabel}</Badge>
          {wf.sourceMode !== 'clone' && <Badge variant="neutral">{wf.form.sizeGb} GiB</Badge>}
          <Badge variant="neutral">{wf.form.initMode}</Badge>
          {wf.form.enableSsh || wf.sourceMode === 'clone' ? (
            <Badge variant="success">
              SSH :{wf.form.sshPort}
              {wf.sourceMode !== 'clone' ? ` · ${keyCount} 公钥` : ''}
            </Badge>
          ) : (
            <Badge variant="warning">SSH 未启用</Badge>
          )}
        </div>
        {submitAction}
      </div>
    </div>
  );
}
