import assert from 'node:assert/strict';
import test from 'node:test';
import { createMockStrataTransport } from '../src/plugin/mockStrataBridge.ts';
import {
  isSideveilPermissionError,
  SIDEVEIL_PERMISSION_GUIDE,
} from '../src/plugin/permissionGuide.ts';
import { createStrataClient, invokeStrataRpc } from '../src/plugin/strataRpc.ts';
import {
  getCustomCharDevs,
  getCustomMounts,
  hasKernelDiagMounts,
  toggleCharDev,
  toggleKernelDiagMounts,
} from '../src/shared/passthrough.ts';
import {
  buildBootstrapCommand,
  buildSshCommand,
  buildTaskCommand,
  formatBytes,
  formatContainerError,
  formatMaintenanceToast,
  formatUptime,
  isValidContainerId,
  parseImageSizeGb,
  parseSshPort,
  SERVICE_STATUS_META,
  suggestNextContainerId,
  suggestNextSshPort,
  summarizeSshKey,
  toLogEntries,
} from '../src/shared/strataFormat.ts';
import { KERNEL_DIAG_MOUNTS, STRATA_EVENTS, STRATA_METHODS } from '../src/types.ts';

test('formatters produce stable human-readable output', () => {
  assert.equal(formatBytes(512), '512 B');
  assert.equal(formatBytes(2048), '2.0 KiB');
  assert.equal(formatBytes(5 * 1024 * 1024), '5.0 MiB');
  assert.equal(formatBytes(2 * 1024 * 1024 * 1024), '2.00 GiB');

  assert.equal(formatUptime(0), '未运行');
  assert.equal(formatUptime(42_000), '42秒');
  assert.equal(formatUptime(125_000), '2分 5秒');
  assert.equal(formatUptime(3_660_000), '1小时 1分');
  assert.equal(formatUptime(93_600_000), '1天 2小时');
  assert.equal(SERVICE_STATUS_META['circuit-open'].label, '已熔断（连续失败过多）');
});

test('task command builders and SSH summaries handle shell/python and public keys', () => {
  assert.deepEqual(buildTaskCommand('shell', 'uname -a'), ['/bin/sh', '-c', 'uname -a']);
  assert.deepEqual(buildTaskCommand('python', 'print(1)'), ['/usr/bin/python3', '-c', 'print(1)']);
  assert.deepEqual(buildTaskCommand('shell', '   '), []);

  const key = summarizeSshKey(
    'ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIMockPreviewKeyStrata dev@workstation',
  );
  assert.equal(key.algo, 'ssh-ed25519');
  assert.match(key.label, /^dev@workstation \(/);
});

test('mock Strata transport handles lifecycle, HUD, and streaming tasks', async () => {
  const transport = createMockStrataTransport();
  const list = await transport.invokePlugin(STRATA_METHODS.CONTAINER_LIST);
  assert.equal(Array.isArray(list), true);
  assert.equal(list[0].id, 'main');
  assert.equal(buildSshCommand(list[0]), 'ssh -p 2222 root@127.0.0.1');

  const hud = await transport.invokePlugin(STRATA_METHODS.HUD_SET, {
    enabled: true,
    clickThrough: true,
  });
  assert.equal(hud.enabled, true);
  assert.equal(hud.clickThrough, true);

  const receivedEvents = [];
  const unsub = transport.subscribe('plugin.event', (payload) => {
    receivedEvents.push(payload);
  });

  const started = await transport.invokePlugin(STRATA_METHODS.TASK_RUN, {
    container: 'main',
    command: ['/bin/sh', '-c', 'echo hi'],
  });
  assert.ok(started.taskId.startsWith('task-'));

  await new Promise((resolve) => setTimeout(resolve, 220));
  unsub();

  assert.ok(receivedEvents.some((e) => e.event === 'task.output'));
  assert.ok(receivedEvents.some((e) => e.event === 'task.exit'));

  const logs = await transport.invokePlugin(STRATA_METHODS.TASK_LOGS, {
    taskId: started.taskId,
  });
  assert.equal(logs.summary.running, false);
  assert.equal(logs.summary.exitCode, 0);
  assert.ok(logs.entries.length >= 2);
});

test('passthrough helpers merge/strip kernel diagnostic mounts and char devs without clobbering custom entries', () => {
  const customMount = {
    hostPath: '/data/local/tmp/work',
    containerPath: '/mnt/work',
    readOnly: false,
  };
  assert.equal(hasKernelDiagMounts([customMount]), false);

  const enabled = toggleKernelDiagMounts([customMount], true);
  assert.equal(hasKernelDiagMounts(enabled), true);
  assert.deepEqual(getCustomMounts(enabled), [customMount]);
  assert.equal(KERNEL_DIAG_MOUNTS.length, 3);
  assert.ok(
    KERNEL_DIAG_MOUNTS.some(
      (m) => m.hostPath === '/sys/fs/bpf' && m.containerPath === '/sys/fs/bpf' && m.readOnly,
    ),
  );
  assert.equal(enabled.length, 1 + KERNEL_DIAG_MOUNTS.length);

  // Re-enabling must not duplicate kernel diagnostic mounts.
  const enabledAgain = toggleKernelDiagMounts(enabled, true);
  assert.equal(enabledAgain.length, enabled.length);

  const disabled = toggleKernelDiagMounts(enabled, false);
  assert.equal(hasKernelDiagMounts(disabled), false);
  assert.deepEqual(disabled, [customMount]);

  const devs1 = toggleCharDev(['binder'], 'uinput', true);
  assert.deepEqual(devs1, ['binder', 'uinput']);
  assert.deepEqual(getCustomCharDevs(devs1), ['binder']);
  const devs2 = toggleCharDev(devs1, 'uinput', false);
  assert.deepEqual(devs2, ['binder']);
});

test('mock Strata transport persists hostRuntime, extraCharDevs, and extraMounts in configPatch', async () => {
  const transport = createMockStrataTransport();
  const patched = await transport.invokePlugin(STRATA_METHODS.CONTAINER_CONFIG_PATCH, {
    container: 'main',
    hostRuntime: true,
    extraCharDevs: ['uinput', 'net/tun'],
    extraMounts: [...KERNEL_DIAG_MOUNTS],
  });
  assert.equal(patched.config.hostRuntime, true);
  assert.deepEqual(patched.config.extraCharDevs, ['uinput', 'net/tun']);
  assert.deepEqual(patched.config.extraMounts, [...KERNEL_DIAG_MOUNTS]);

  const fetched = await transport.invokePlugin(STRATA_METHODS.CONTAINER_CONFIG_GET, {
    container: 'main',
  });
  assert.equal(fetched.config.hostRuntime, true);
  assert.deepEqual(fetched.config.extraCharDevs, ['uinput', 'net/tun']);
  assert.deepEqual(fetched.config.extraMounts, [...KERNEL_DIAG_MOUNTS]);
});

test('parseSshPort and formatMaintenanceToast validate ports and format op labels', () => {
  assert.equal(parseSshPort('2222'), 2222);
  assert.equal(parseSshPort(' 1 '), 1);
  assert.equal(parseSshPort('65535'), 65535);
  assert.equal(parseSshPort('0'), null);
  assert.equal(parseSshPort('65536'), null);
  assert.equal(parseSshPort('22abc'), null);
  assert.equal(parseSshPort(''), null);

  assert.deepEqual(
    formatMaintenanceToast({
      container: 'main',
      op: 'backup',
      ok: true,
      summary: '/data/local/tmp/a.img.gz',
    }),
    { title: '后台备份完成', tone: 'success', description: '/data/local/tmp/a.img.gz' },
  );
  assert.deepEqual(
    formatMaintenanceToast({
      container: 'main',
      op: 'fsck',
      ok: false,
      summary: 'e2fsck failed',
      error: 'exit=4',
    }),
    { title: '停机磁盘检查失败', tone: 'danger', description: 'exit=4' },
  );
  assert.deepEqual(
    formatMaintenanceToast({
      container: 'main',
      op: 'custom-op',
      ok: true,
      summary: 'done',
    }),
    { title: '维护任务 (custom-op)完成', tone: 'success', description: 'done' },
  );
});

test('createStrataClient and invokeStrataRpc delegate to typed plugin client cleanly', async () => {
  const calls = [];
  let subscribedEvent = null;
  let subscribedHandler = null;
  let unsubscribed = false;

  const stubBridge = {
    async invokePlugin(method, params, options) {
      calls.push({ method, params, options });
      if (method === STRATA_METHODS.DAEMON_PING) {
        return { pong: true, pid: 1, uptimeMs: 10 };
      }
      return { enabled: true, clickThrough: false, isDark: true, sideveilConnected: true };
    },
    onPluginEvent(event, handler) {
      subscribedEvent = event;
      subscribedHandler = handler;
      return () => {
        unsubscribed = true;
      };
    },
  };

  const client = createStrataClient(stubBridge, { defaultTimeoutMs: 5_000 });
  const ping = await client.invoke(STRATA_METHODS.DAEMON_PING);
  assert.equal(ping.pong, true);

  const hud = await invokeStrataRpc(
    stubBridge,
    STRATA_METHODS.HUD_SET,
    { enabled: true },
    { timeoutMs: 12_000 },
  );
  assert.equal(hud.enabled, true);

  const received = [];
  const unsub = client.onEvent(STRATA_EVENTS.TASK_EXIT, (payload) => {
    received.push(payload);
  });
  assert.equal(subscribedEvent, STRATA_EVENTS.TASK_EXIT);
  subscribedHandler({ taskId: 'task-1', exitCode: 0, timedOut: false, cancelled: false });
  unsub();

  assert.equal(unsubscribed, true);
  assert.equal(received.length, 1);
  assert.deepEqual(calls, [
    { method: STRATA_METHODS.DAEMON_PING, params: undefined, options: { timeoutMs: 5_000 } },
    { method: STRATA_METHODS.HUD_SET, params: { enabled: true }, options: { timeoutMs: 12_000 } },
  ]);
});

test('toLogEntries classifies info, warn, and error log lines accurately', () => {
  const entries = toLogEntries(
    ['[stratad] started', '[stratad] warning: slow loop', '[dropbear] auth failed: denied'],
    'test',
  );
  assert.equal(entries.length, 3);
  assert.equal(entries[0].level, 'info');
  assert.equal(entries[1].level, 'warn');
  assert.equal(entries[2].level, 'error');
});

test('isSideveilPermissionError detects SideVeil capability denial errors accurately', () => {
  assert.equal(isSideveilPermissionError(new Error('RPC -32003: permission denied')), true);
  assert.equal(isSideveilPermissionError({ code: -32003, message: 'unauthorized' }), true);
  assert.equal(isSideveilPermissionError('capability clipboard denied'), true);
  assert.equal(isSideveilPermissionError(new Error('network timeout')), false);
  assert.match(SIDEVEIL_PERMISSION_GUIDE, /SideVeil 控制中心/);
});

test('container fleet helpers validate ids/sizes and suggest unoccupied names/ports', () => {
  assert.equal(isValidContainerId('main'), true);
  assert.equal(isValidContainerId('dev-box_01'), true);
  assert.equal(isValidContainerId('-bad'), false);
  assert.equal(isValidContainerId('bad name'), false);
  assert.equal(isValidContainerId('a'.repeat(33)), false);

  assert.equal(parseImageSizeGb('8'), 8);
  assert.equal(parseImageSizeGb('512'), 512);
  assert.equal(parseImageSizeGb('0'), null);
  assert.equal(parseImageSizeGb('513'), null);
  assert.equal(parseImageSizeGb('4.5'), null);

  assert.equal(suggestNextContainerId([]), 'main');
  assert.equal(suggestNextContainerId([{ id: 'main', sshPort: 2222 }]), 'dev');
  assert.equal(
    suggestNextContainerId([
      { id: 'main', sshPort: 2222 },
      { id: 'dev', sshPort: 2223 },
      { id: 'lab', sshPort: 2224 },
      { id: 'work', sshPort: 2225 },
    ]),
    'c2',
  );

  assert.equal(suggestNextSshPort([]), 2222);
  assert.equal(suggestNextSshPort([{ id: 'main', sshPort: 2222 }]), 2223);
  assert.equal(
    suggestNextSshPort([
      { id: 'main', sshPort: 2222 },
      { id: 'dev', sshPort: 2223 },
    ]),
    2224,
  );

  assert.equal(
    buildBootstrapCommand('dev', 2223),
    'bash scripts/bootstrap-device.sh --container dev --ssh-port 2223',
  );
  assert.equal(buildBootstrapCommand('main'), 'bash scripts/bootstrap-device.sh --container main');

  assert.match(
    formatContainerError('userns helper failed to unshare CLONE_NEWUSER'),
    /CONFIG_USER_NS/,
  );
  assert.match(
    formatContainerError('kernel does not support CONFIG_USER_NS (userNs=false)'),
    /FullHostRuntime/,
  );
  assert.equal(formatContainerError('custom runtime error'), 'custom runtime error');
});
