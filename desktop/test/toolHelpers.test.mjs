import assert from 'node:assert/strict';
import test from 'node:test';
import {
  groupInstalledTools,
  groupInstalledToolsByManager,
  isProtectedTool,
  isUserVisibleTool,
} from '../src/components/tools/toolHelpers.ts';

function makeTool(overrides = {}) {
  return {
    id: 'manual:demo-cli',
    name: 'demo-cli',
    manager: 'manual',
    group: 'discovered',
    version: '1.2.3',
    outdated: false,
    active: true,
    installed: true,
    broken: false,
    ...overrides,
  };
}

test('toolHelpers group visible user tools by manager and keep core plumbing hidden', () => {
  const manualCli = makeTool({
    id: 'manual:demo-cli',
    name: 'demo-cli',
    manager: 'manual',
    version: '1.2.3',
  });
  const miseRuntime = makeTool({
    id: 'mise:demo-runtime@2.0.0',
    name: 'demo-runtime',
    manager: 'mise',
    group: 'mise-runtimes',
    version: '2.0.0',
  });
  const miseAlpha = makeTool({
    id: 'mise:alpha-tool@1.0.0',
    name: 'alpha-tool',
    manager: 'mise',
    group: 'cli-dev',
    version: '1.0.0',
  });
  const uvTool = makeTool({
    id: 'uv:demo-py',
    name: 'demo-py',
    manager: 'uv',
    group: 'python-uv',
    version: '0.5.0',
  });
  const aptPkg = makeTool({
    id: 'apt:demo-pkg',
    name: 'demo-pkg',
    manager: 'apt',
    group: 'discovered',
    version: '1.0-1',
  });
  const systemd = makeTool({
    id: 'apt:systemd',
    name: 'systemd',
    manager: 'apt',
    group: 'discovered',
  });
  const sshd = makeTool({
    id: 'apt:openssh-server',
    name: 'openssh-server',
    manager: 'apt',
    group: 'discovered',
  });
  const hostExec = makeTool({
    id: 'system:host-exec',
    name: 'host-exec',
    manager: 'system',
    group: 'core-bridge',
  });
  const strataDebug = makeTool({
    id: 'system:strata-debug',
    name: 'strata-debug',
    manager: 'system',
    group: 'core-bridge',
  });

  assert.equal(isUserVisibleTool(manualCli), true);
  assert.equal(isUserVisibleTool(miseRuntime), true);
  assert.equal(isUserVisibleTool(uvTool), true);
  assert.equal(isUserVisibleTool(aptPkg), true);
  assert.equal(isUserVisibleTool(systemd), false);
  assert.equal(isUserVisibleTool(sshd), false);
  assert.equal(isUserVisibleTool(hostExec), false);
  assert.equal(isUserVisibleTool(strataDebug), false);

  assert.equal(isProtectedTool(manualCli), true);
  assert.equal(isProtectedTool(miseRuntime), false);

  const grouped = groupInstalledTools([
    manualCli,
    miseRuntime,
    miseAlpha,
    uvTool,
    aptPkg,
    systemd,
    sshd,
    hostExec,
    strataDebug,
  ]);
  assert.equal(grouped.length, 5);

  const sections = groupInstalledToolsByManager([
    manualCli,
    miseRuntime,
    miseAlpha,
    uvTool,
    aptPkg,
    systemd,
    sshd,
    hostExec,
    strataDebug,
  ]);
  assert.deepEqual(
    sections.map((s) => s.manager),
    ['mise', 'uv', 'apt', 'manual'],
  );
  assert.deepEqual(
    sections[0].entries.map((e) => e.name),
    ['alpha-tool', 'demo-runtime'],
  );
  assert.equal(sections[3].label, '独立工具');
});
