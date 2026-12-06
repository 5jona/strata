import { SegmentedControl } from '@gojona/ui';
import { useState } from 'react';
import type { StrataTransport } from '../transport/httpWsTransport.ts';
import type { DeviceProfile } from '../types/device.ts';
import type {
  ContainerServiceRuntime,
  ContainerStatusSnapshot,
  KernelCapabilitiesResult,
  WebStatusResult,
} from '../types/protocol.ts';
import { LogsKernelView } from './LogsKernelView.tsx';
import { NetworkSshView } from './NetworkSshView.tsx';
import { ServicesView } from './ServicesView.tsx';

export type SystemHubTab = 'services' | 'network' | 'logs';

export interface SystemHubViewProps {
  device: DeviceProfile | null;
  transport: StrataTransport | null;
  containers: ContainerStatusSnapshot[];
  selectedContainerId?: string;
  onSelectContainer: (id: string | undefined) => void;
  servicesByContainer: Record<string, ContainerServiceRuntime[]>;
  onRefreshServices: (containerId: string) => Promise<void>;
  webStatus: WebStatusResult | null;
  capabilities?: KernelCapabilitiesResult | null;
  onRefresh: () => Promise<void>;
  onStartContainer?: (containerId: string) => Promise<void>;
  runAction: <T>(label: string, fn: () => Promise<T>) => Promise<T | null>;
  initialTab?: SystemHubTab;
}

/**
 * Unified hub combining Background Services, Remote Connection, and Runtime Logs
 * under a single 3-tab SegmentedControl.
 */
export function SystemHubView({
  device,
  transport,
  containers,
  selectedContainerId,
  onSelectContainer,
  servicesByContainer,
  onRefreshServices,
  webStatus,
  capabilities = null,
  onRefresh,
  onStartContainer,
  runAction,
  initialTab = 'services',
}: SystemHubViewProps) {
  const [activeTab, setActiveTab] = useState<SystemHubTab>(initialTab);

  return (
    <div className="flex h-full flex-col overflow-hidden">
      <div className="shrink-0 border-b border-[var(--border-hairline)] px-5 pt-4 pb-3">
        <SegmentedControl
          value={activeTab}
          onValueChange={setActiveTab}
          options={[
            { value: 'services', label: '后台服务' },
            { value: 'network', label: '远程与连接' },
            { value: 'logs', label: '运行日志' },
          ]}
        />
      </div>

      <div className="min-h-0 flex-1 overflow-hidden">
        {activeTab === 'services' && (
          <ServicesView
            transport={transport}
            containers={containers}
            selectedContainerId={selectedContainerId}
            onSelectContainer={onSelectContainer}
            servicesByContainer={servicesByContainer}
            onRefreshServices={onRefreshServices}
            onStartContainer={onStartContainer}
            runAction={runAction}
          />
        )}
        {activeTab === 'network' && (
          <NetworkSshView
            device={device}
            transport={transport}
            containers={containers}
            selectedContainerId={selectedContainerId}
            onSelectContainer={onSelectContainer}
            webStatus={webStatus}
            onRefresh={onRefresh}
            onStartContainer={onStartContainer}
            runAction={runAction}
          />
        )}
        {activeTab === 'logs' && (
          <LogsKernelView
            transport={transport}
            capabilities={capabilities}
            containers={containers}
          />
        )}
      </div>
    </div>
  );
}
