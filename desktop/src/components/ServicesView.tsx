import { Button, EmptyState, LogConsole, type LogEntry, useToast } from '@gojona/ui';
import { Plus, RefreshCw, ServerCog } from 'lucide-react';
import { useCallback, useEffect, useState } from 'react';
import type { StrataTransport } from '../transport/httpWsTransport.ts';
import type {
  ContainerServiceRuntime,
  ContainerServiceSpec,
  ContainerStatusSnapshot,
} from '../types/protocol.ts';
import { STRATA_METHODS } from '../types/rpc.ts';
import { ContainerScopedHeader } from './ContainerScopedHeader.tsx';
import { ServiceModal } from './ServiceModal.tsx';
import { ServiceRowCard } from './ServiceRowCard.tsx';

export interface ServicesViewProps {
  transport: StrataTransport | null;
  containers: ContainerStatusSnapshot[];
  selectedContainerId?: string;
  onSelectContainer: (id: string | undefined) => void;
  servicesByContainer: Record<string, ContainerServiceRuntime[]>;
  onRefreshServices: (containerId: string) => Promise<void>;
  onStartContainer?: (containerId: string) => Promise<void>;
  runAction: <T>(label: string, fn: () => Promise<T>) => Promise<T | null>;
}

/**
 * Managed container background service view synced with global selected container.
 */
export function ServicesView({
  transport,
  containers,
  selectedContainerId,
  onSelectContainer,
  servicesByContainer,
  onRefreshServices,
  onStartContainer,
  runAction,
}: ServicesViewProps) {
  const { pushToast } = useToast();
  const [specs, setSpecs] = useState<ContainerServiceSpec[]>([]);
  const [modalOpen, setModalOpen] = useState(false);
  const [editingSpec, setEditingSpec] = useState<ContainerServiceSpec | null>(null);
  const [busyId, setBusyId] = useState<string | null>(null);
  const [logServiceId, setLogServiceId] = useState<string | null>(null);
  const [logLines, setLogLines] = useState<string[]>([]);

  const activeContainer =
    containers.find((c) => c.id === selectedContainerId) ?? containers[0] ?? null;
  const activeId = activeContainer?.id ?? '';

  const loadSpecs = useCallback(async () => {
    if (!transport || !activeId) {
      setSpecs([]);
      return;
    }
    try {
      const cfg = await transport.invoke(STRATA_METHODS.CONTAINER_CONFIG_GET, {
        container: activeId,
      });
      setSpecs(cfg.config.services ?? []);
    } catch {
      setSpecs([]);
    }
  }, [activeId, transport]);

  useEffect(() => {
    setLogServiceId(null);
    setLogLines([]);
    void loadSpecs();
  }, [loadSpecs]);

  const loadServiceLogs = useCallback(
    async (serviceId: string) => {
      if (!transport || !activeId) return;
      setLogServiceId(serviceId);
      const res = await runAction('拉取服务日志', () =>
        transport.invoke(STRATA_METHODS.SERVICE_LOGS, {
          container: activeId,
          serviceId,
          limit: 200,
        }),
      );
      if (res) setLogLines(res.lines);
    },
    [activeId, runAction, transport],
  );

  const services = activeId ? (servicesByContainer[activeId] ?? []) : [];
  const logEntries: LogEntry[] = logLines.map((line, idx) => ({
    id: `${logServiceId ?? 'svc'}-${idx}`,
    timestamp: String(idx + 1).padStart(3, '0'),
    level: /error|fail|panic/i.test(line) ? 'error' : /warn/i.test(line) ? 'warn' : 'info',
    message: line,
  }));

  const runServiceAction = async (serviceId: string, label: string, fn: () => Promise<unknown>) => {
    if (!transport || !activeId) return;
    setBusyId(serviceId);
    try {
      await runAction(label, fn);
      await onRefreshServices(activeId);
    } finally {
      setBusyId(null);
    }
  };

  const handleToggleAutoStart = async (svc: ContainerServiceRuntime, next: boolean) => {
    if (!transport || !activeId) return;
    const spec = specs.find((s) => s.id === svc.id);
    if (!spec) return;
    await runServiceAction(svc.id, '更新开机自启', async () => {
      await transport.invoke(STRATA_METHODS.SERVICE_UPSERT, {
        container: activeId,
        spec: { ...spec, autoStart: next },
      });
      await loadSpecs();
      pushToast(`服务 ${svc.name} 已${next ? '开启' : '关闭'}开机自启`, 'success');
    });
  };

  return (
    <div className="flex h-full flex-col gap-4 overflow-y-auto p-5 strata-scroll">
      <ContainerScopedHeader
        title="后台服务"
        subtitle="管理容器内的常驻后台程序，支持开机自启、状态启停与运行日志查看"
        containers={containers}
        activeContainer={activeContainer}
        onSelectContainer={onSelectContainer}
        stoppedDescription="你可以先配置服务项；启动容器后即可随时启停服务或查看日志。"
        onStartContainer={onStartContainer}
        extraActions={
          <>
            <Button
              size="sm"
              variant="secondary"
              onClick={() => void Promise.all([onRefreshServices(activeId), loadSpecs()])}
            >
              <RefreshCw className="size-3.5" />
              刷新
            </Button>
            <Button
              size="sm"
              variant="primary"
              onClick={() => {
                setEditingSpec(null);
                setModalOpen(true);
              }}
            >
              <Plus className="size-3.5" />
              添加服务
            </Button>
          </>
        }
      />

      {!activeContainer ? (
        <EmptyState
          icon={<ServerCog className="size-8" />}
          title="尚未创建容器"
          description="请先创建或导入一个容器，再为它添加后台服务。"
        />
      ) : (
        <>
          {services.length === 0 ? (
            <EmptyState
              icon={<ServerCog className="size-8" />}
              title={`容器 ${activeId} 暂无后台服务`}
              description="点击「添加服务」即可添加需要随容器运行的常驻程序。"
              action={
                <Button
                  size="sm"
                  variant="primary"
                  onClick={() => {
                    setEditingSpec(null);
                    setModalOpen(true);
                  }}
                >
                  添加第一个服务
                </Button>
              }
            />
          ) : (
            <div className="flex flex-col gap-2.5">
              {services.map((svc) => {
                const spec = specs.find((s) => s.id === svc.id);
                return (
                  <ServiceRowCard
                    key={svc.id}
                    service={svc}
                    spec={spec}
                    busy={busyId === svc.id}
                    logActive={logServiceId === svc.id}
                    onToggleAutoStart={(v) => void handleToggleAutoStart(svc, v)}
                    onStart={() =>
                      void runServiceAction(
                        svc.id,
                        `启动 ${svc.name}`,
                        () =>
                          transport?.invoke(STRATA_METHODS.SERVICE_START, {
                            container: activeId,
                            serviceId: svc.id,
                          }) ?? Promise.resolve(),
                      )
                    }
                    onStop={() =>
                      void runServiceAction(
                        svc.id,
                        `停止 ${svc.name}`,
                        () =>
                          transport?.invoke(STRATA_METHODS.SERVICE_STOP, {
                            container: activeId,
                            serviceId: svc.id,
                          }) ?? Promise.resolve(),
                      )
                    }
                    onRestart={() =>
                      void runServiceAction(
                        svc.id,
                        `重启 ${svc.name}`,
                        () =>
                          transport?.invoke(STRATA_METHODS.SERVICE_RESTART, {
                            container: activeId,
                            serviceId: svc.id,
                          }) ?? Promise.resolve(),
                      )
                    }
                    onViewLogs={() => void loadServiceLogs(svc.id)}
                    onEdit={() => {
                      setEditingSpec(
                        spec ?? {
                          id: svc.id,
                          name: svc.name,
                          command: [],
                          env: {},
                          autoStart: svc.autoStart,
                          restartPolicy: 'on-failure',
                          maxRestarts: 5,
                          backoffMs: 3000,
                        },
                      );
                      setModalOpen(true);
                    }}
                    onDelete={() =>
                      void runServiceAction(svc.id, `删除 ${svc.name}`, async () => {
                        await transport?.invoke(STRATA_METHODS.SERVICE_DELETE, {
                          container: activeId,
                          serviceId: svc.id,
                        });
                        await loadSpecs();
                        if (logServiceId === svc.id) setLogServiceId(null);
                      })
                    }
                  />
                );
              })}
            </div>
          )}

          {logServiceId && (
            <LogConsole
              title={`服务日志 · ${activeId}/${logServiceId}`}
              entries={logEntries}
              searchable
              filterable
              maxHeightClassName="max-h-72"
              emptyMessage="暂无日志输出"
            />
          )}

          <ServiceModal
            open={modalOpen}
            containerId={activeId}
            initialSpec={editingSpec}
            busy={busyId !== null}
            onClose={() => setModalOpen(false)}
            onSubmit={async (spec) => {
              if (!transport) return;
              await runServiceAction(spec.id, '保存后台服务', async () => {
                await transport.invoke(STRATA_METHODS.SERVICE_UPSERT, {
                  container: activeId,
                  spec,
                });
                await loadSpecs();
                pushToast(`已保存服务 ${spec.name}`, 'success');
              });
            }}
          />
        </>
      )}
    </div>
  );
}
