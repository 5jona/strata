import { useToast } from '@gojona/ui';
import { useCallback, useEffect, useState } from 'react';
import type { StrataTransport } from '../../transport/httpWsTransport.ts';
import type {
  InstalledToolItem,
  ToolManagerKind,
  ToolsListResult,
  ToolsStatusResult,
  ToolUseScope,
} from '../../types/protocol.ts';
import { STRATA_EVENTS, STRATA_METHODS } from '../../types/rpc.ts';
import type { ActiveToolTaskState } from './TaskStreamDrawer.tsx';
import { groupInstalledTools } from './toolHelpers.ts';

export type ToolsRunAction = <T>(
  label: string,
  action: () => Promise<T>,
  successMessage?: string,
) => Promise<T | null>;

/** Internal data, action dispatch, and task-stream hook for `ToolsView`. */
export function useToolsData(
  transport: StrataTransport | null,
  selectedContainer: string,
  containerCount: number,
  activeContainerRunning: boolean,
  runAction: ToolsRunAction,
  onRefresh?: () => Promise<void> | void,
) {
  const { pushToast } = useToast();
  const [busy, setBusy] = useState(false);
  const [checkingUpdates, setCheckingUpdates] = useState(false);
  const [updatesChecked, setUpdatesChecked] = useState(false);
  const [status, setStatus] = useState<ToolsStatusResult | null>(null);
  const [listResult, setListResult] = useState<ToolsListResult | null>(null);
  const [tasks, setTasks] = useState<ActiveToolTaskState[]>([]);
  const [activeTaskId, setActiveTaskId] = useState<string | null>(null);
  const [drawerOpen, setDrawerOpen] = useState(true);

  const loadOverview = useCallback(async () => {
    if (!transport || !selectedContainer || containerCount === 0) return;
    setBusy(true);
    setUpdatesChecked(false);
    try {
      const st = await transport.invoke(STRATA_METHODS.TOOLS_STATUS, {
        container: selectedContainer,
      });
      setStatus(st);
      if (!activeContainerRunning) {
        setListResult(null);
        return;
      }
      const ls = await transport
        .invoke(STRATA_METHODS.TOOLS_LIST, { container: selectedContainer, checkOutdated: false })
        .catch(() => null);
      if (ls) setListResult(ls);
    } finally {
      setBusy(false);
    }
  }, [activeContainerRunning, containerCount, selectedContainer, transport]);

  const checkForUpdates = useCallback(async () => {
    if (!transport || !selectedContainer || !activeContainerRunning) return;
    setCheckingUpdates(true);
    try {
      const ls = await transport.invoke(STRATA_METHODS.TOOLS_LIST, {
        container: selectedContainer,
        checkOutdated: true,
      });
      setListResult(ls);
      setUpdatesChecked(true);
      const count = groupInstalledTools(ls.items).filter((g) => g.activeItem.outdated).length;
      pushToast(
        count > 0 ? `发现 ${count} 项可更新` : '所有工具均已是最新版本',
        count > 0 ? 'info' : 'success',
      );
    } catch (err) {
      pushToast(`检查更新失败：${err instanceof Error ? err.message : String(err)}`, 'danger');
    } finally {
      setCheckingUpdates(false);
    }
  }, [activeContainerRunning, pushToast, selectedContainer, transport]);

  useEffect(() => {
    void loadOverview();
  }, [loadOverview]);

  useEffect(() => {
    if (!transport) return;
    return transport.subscribe((env) => {
      if (env.event === STRATA_EVENTS.TASK_OUTPUT) {
        setTasks((prev) =>
          prev.map((t) =>
            t.taskId === env.payload.taskId ? { ...t, entries: [...t.entries, env.payload] } : t,
          ),
        );
      } else if (env.event === STRATA_EVENTS.TASK_EXIT) {
        setTasks((prev) =>
          prev.map((t) =>
            t.taskId === env.payload.taskId ? { ...t, running: false, exit: env.payload } : t,
          ),
        );
      } else if (
        env.event === STRATA_EVENTS.TOOLS_STATE_CHANGED &&
        env.payload.container === selectedContainer
      ) {
        void loadOverview();
      }
    });
  }, [loadOverview, selectedContainer, transport]);

  const startTask = async (
    label: string,
    fn: (t: StrataTransport) => Promise<{ taskId: string; container: string }>,
  ) => {
    if (!transport) return;
    const res = await runAction(label, () => fn(transport));
    if (!res) return;
    const nextTask: ActiveToolTaskState = {
      taskId: res.taskId,
      container: res.container,
      label,
      running: true,
      entries: [],
    };
    setTasks((prev) => [nextTask, ...prev].slice(0, 8));
    setActiveTaskId(res.taskId);
    setDrawerOpen(true);
  };

  const installTools = (manager: ToolManagerKind, packages: string[], pin: boolean) =>
    void startTask(`安装 ${packages.join(', ')}`, (t) =>
      t.invoke(STRATA_METHODS.TOOLS_INSTALL, {
        container: selectedContainer,
        manager,
        packages,
        pin,
      }),
    );

  const switchToolVersion = (
    manager: ToolManagerKind,
    name: string,
    version: string,
    scope: ToolUseScope,
  ) =>
    void startTask(`切换 ${name} 到 ${version}`, (t) =>
      t.invoke(STRATA_METHODS.TOOLS_USE, {
        container: selectedContainer,
        manager,
        name,
        version,
        scope,
      }),
    );

  const uninstallToolVersion = (item: InstalledToolItem) => {
    const pkgSpec =
      item.manager === 'mise' || item.backend === 'uv-python'
        ? `${item.name}@${item.version}`
        : item.name;
    void startTask(`卸载 ${item.name}`, (t) =>
      t.invoke(STRATA_METHODS.TOOLS_UNINSTALL, {
        container: selectedContainer,
        manager: item.manager,
        packages: [pkgSpec],
      }),
    );
  };

  const upgradeAllTools = () =>
    void startTask('升级全部可更新工具', (t) =>
      t.invoke(STRATA_METHODS.TOOLS_UPGRADE, {
        container: selectedContainer,
        packages: [],
        bump: true,
      }),
    );

  const upgradeTool = (item: InstalledToolItem) =>
    void startTask(`升级 ${item.name}`, (t) =>
      t.invoke(STRATA_METHODS.TOOLS_UPGRADE, {
        container: selectedContainer,
        manager: item.manager,
        packages: [item.name],
        bump: true,
      }),
    );

  const startContainer = () =>
    transport &&
    void runAction(`启动容器 ${selectedContainer}`, async () => {
      await transport.invoke(STRATA_METHODS.CONTAINER_START, { container: selectedContainer });
      pushToast(`容器 ${selectedContainer} 已启动`, 'success');
      await onRefresh?.();
    });

  const cancelTask = (taskId: string) =>
    transport &&
    void runAction('取消任务', () => transport.invoke(STRATA_METHODS.TASK_CANCEL, { taskId }));

  return {
    busy,
    checkingUpdates,
    updatesChecked,
    status,
    listResult,
    tasks,
    setTasks,
    activeTaskId,
    setActiveTaskId,
    drawerOpen,
    setDrawerOpen,
    loadOverview,
    checkForUpdates,
    installTools,
    switchToolVersion,
    uninstallToolVersion,
    upgradeAllTools,
    upgradeTool,
    startContainer,
    cancelTask,
  };
}
