import { EmptyState } from '@gojona/ui';
import { Box } from 'lucide-react';
import { useEffect, useState } from 'react';
import type { StrataTransport } from '../../transport/httpWsTransport.ts';
import type { ContainerStatusSnapshot } from '../../types/protocol.ts';
import { TaskStreamDrawer } from './TaskStreamDrawer.tsx';
import { ToolsInstalledTab } from './ToolsInstalledTab.tsx';
import { ToolsOverviewBar } from './ToolsOverviewBar.tsx';
import { ToolVersionPickerModal, type VersionPickerTarget } from './ToolVersionPickerModal.tsx';
import { useToolsData } from './useToolsData.ts';

export interface ToolsViewProps {
  transport: StrataTransport | null;
  containers: ContainerStatusSnapshot[];
  selectedContainerId?: string;
  onSelectContainer?: (id: string) => void;
  onRefresh?: () => Promise<void> | void;
  onOpenTerminal?: (containerId: string) => void;
  runAction: <T>(
    label: string,
    action: () => Promise<T>,
    successMessage?: string,
  ) => Promise<T | null>;
}

/** Passive-discovery container tool manager grouped by owning package manager. */
export function ToolsView({
  transport,
  containers,
  selectedContainerId,
  onSelectContainer,
  onRefresh,
  onOpenTerminal,
  runAction,
}: ToolsViewProps) {
  const [internalContainer, setInternalContainer] = useState(containers[0]?.id ?? 'main');
  const selectedContainer = selectedContainerId ?? internalContainer;
  const setSelectedContainer = (id: string) => {
    setInternalContainer(id);
    onSelectContainer?.(id);
  };

  const [pickerTarget, setPickerTarget] = useState<VersionPickerTarget | null>(null);

  useEffect(() => {
    if (
      !selectedContainerId &&
      containers.length > 0 &&
      !containers.some((c) => c.id === selectedContainer)
    ) {
      setInternalContainer(containers[0].id);
    }
  }, [containers, selectedContainer, selectedContainerId]);

  const activeContainerRunning =
    containers.find((c) => c.id === selectedContainer)?.phase === 'running';

  const data = useToolsData(
    transport,
    selectedContainer,
    containers.length,
    activeContainerRunning,
    runAction,
    onRefresh,
  );

  if (containers.length === 0) {
    return (
      <div className="flex h-full items-center justify-center p-6">
        <EmptyState
          icon={<Box className="size-10" />}
          title="暂无可用容器"
          description="请先创建或导入至少一个 Linux 容器，随后即可自动识别并管理已安装工具。"
        />
      </div>
    );
  }

  return (
    <div className="flex h-full flex-col gap-3 overflow-hidden p-5">
      <ToolsOverviewBar
        containers={containers}
        selectedContainer={selectedContainer}
        activeContainerRunning={activeContainerRunning}
        busy={data.busy}
        disabled={!transport}
        onSelectContainer={setSelectedContainer}
        onStartContainer={data.startContainer}
        onRefresh={() => void data.loadOverview()}
      />

      <div className="min-h-0 flex-1 overflow-y-auto pr-1 strata-scroll">
        <ToolsInstalledTab
          listResult={data.listResult}
          updatesChecked={data.updatesChecked}
          checkingUpdates={data.checkingUpdates}
          containerRunning={activeContainerRunning}
          busy={data.busy}
          onCheckForUpdates={() => void data.checkForUpdates()}
          onUpgradeAll={data.upgradeAllTools}
          onUpgradeTool={data.upgradeTool}
          onUninstallVersion={data.uninstallToolVersion}
          onUseVersion={data.switchToolVersion}
          {...(onOpenTerminal ? { onOpenTerminal: () => onOpenTerminal(selectedContainer) } : {})}
          onOpenVersionPicker={(mode, manager, name, ver) =>
            setPickerTarget({ mode, manager, name, ...(ver ? { defaultVersion: ver } : {}) })
          }
        />
      </div>

      <TaskStreamDrawer
        tasks={data.tasks}
        activeTaskId={data.activeTaskId}
        expanded={data.drawerOpen}
        onSelectTask={data.setActiveTaskId}
        onToggleExpand={() => data.setDrawerOpen((v) => !v)}
        onCancel={data.cancelTask}
        onClearFinished={() => data.setTasks((prev) => prev.filter((t) => t.running))}
      />

      <ToolVersionPickerModal
        target={pickerTarget}
        container={selectedContainer}
        transport={transport}
        busy={data.busy}
        onClose={() => setPickerTarget(null)}
        onInstallVersion={(manager, spec, pin) => data.installTools(manager, [spec], pin)}
        onUseVersion={data.switchToolVersion}
      />
    </div>
  );
}
