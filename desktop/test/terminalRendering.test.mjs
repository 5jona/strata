import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';
import { resolveEffectiveRenderer } from '../src/components/terminal/terminalPrefs.ts';
import { resolveTerminalTheme } from '../src/components/terminal/terminalThemes.ts';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const DESKTOP_ROOT = path.resolve(__dirname, '..');

const ANSI_KEYS = [
  'black',
  'red',
  'green',
  'yellow',
  'blue',
  'magenta',
  'cyan',
  'white',
  'brightBlack',
  'brightRed',
  'brightGreen',
  'brightYellow',
  'brightBlue',
  'brightMagenta',
  'brightCyan',
  'brightWhite',
];

function parseColor(value) {
  if (value.startsWith('#')) {
    const hex = value.slice(1);
    return {
      r: Number.parseInt(hex.slice(0, 2), 16),
      g: Number.parseInt(hex.slice(2, 4), 16),
      b: Number.parseInt(hex.slice(4, 6), 16),
      a: 1,
    };
  }
  const m = value.match(/^rgba?\(\s*(\d+)\s*,\s*(\d+)\s*,\s*(\d+)\s*(?:,\s*([\d.]+)\s*)?\)$/);
  assert.ok(m, `Unexpected color format: ${value}`);
  return {
    r: Number(m[1]),
    g: Number(m[2]),
    b: Number(m[3]),
    a: m[4] === undefined ? 1 : Number(m[4]),
  };
}

function relLuminance({ r, g, b }) {
  const lin = [r, g, b].map((c) => {
    const s = c / 255;
    return s <= 0.03928 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4;
  });
  return 0.2126 * lin[0] + 0.7152 * lin[1] + 0.0722 * lin[2];
}

function contrastRatio(c1, c2) {
  const l1 = relLuminance(c1);
  const l2 = relLuminance(c2);
  return (Math.max(l1, l2) + 0.05) / (Math.min(l1, l2) + 0.05);
}

test('resolveEffectiveRenderer forces DOM over translucent glass and honors opaque prefs', () => {
  assert.equal(resolveEffectiveRenderer({ renderer: 'webgl', translucentGlass: true }), 'dom');
  assert.equal(resolveEffectiveRenderer({ renderer: 'dom', translucentGlass: true }), 'dom');
  assert.equal(resolveEffectiveRenderer({ renderer: 'webgl', translucentGlass: false }), 'webgl');
  assert.equal(resolveEffectiveRenderer({ renderer: 'dom', translucentGlass: false }), 'dom');
});

test('resolveTerminalTheme keeps light-glass RGB background and WCAG AA >= 4.5 contrast', () => {
  const lightGlassRgb = parseColor('#f8faff');
  for (const id of ['auto', 'catppuccin-latte']) {
    const resolved = resolveTerminalTheme(id, 'light', true);
    assert.equal(resolved.theme.background, 'rgba(248, 250, 255, 0)');
    assert.notEqual(resolved.theme.background, 'rgba(0, 0, 0, 0)');

    const fgContrast = contrastRatio(parseColor(resolved.theme.foreground), lightGlassRgb);
    assert.ok(fgContrast >= 4.5, `${id} foreground contrast ${fgContrast.toFixed(2)} < 4.5`);

    for (const key of ANSI_KEYS) {
      const color = resolved.theme[key];
      assert.ok(color, `${id} missing ANSI color ${key}`);
      const ratio = contrastRatio(parseColor(color), lightGlassRgb);
      assert.ok(ratio >= 4.5, `${id} ${key} (${color}) contrast ${ratio.toFixed(2)} < 4.5`);
    }
  }
});

test('resolveTerminalTheme keeps dark-glass RGB alpha=0 and high foreground contrast >= 7.0', () => {
  for (const id of ['catppuccin-mocha', 'tokyo-night', 'one-dark']) {
    const resolved = resolveTerminalTheme(id, 'dark', true);
    assert.notEqual(resolved.theme.background, 'rgba(0, 0, 0, 0)');
    const bg = parseColor(resolved.theme.background);
    assert.equal(bg.a, 0, `${id} background alpha should be 0`);
    assert.ok(bg.r > 0 || bg.g > 0 || bg.b > 0, `${id} background RGB must be non-zero`);

    const fgContrast = contrastRatio(parseColor(resolved.theme.foreground), bg);
    assert.ok(fgContrast >= 7.0, `${id} foreground contrast ${fgContrast.toFixed(2)} < 7.0`);
  }
});

test('terminal.css and useXtermInstance.ts preserve native-glass and ClearType invariants', () => {
  const css = fs.readFileSync(path.join(DESKTOP_ROOT, 'src/styles/terminal.css'), 'utf8');
  assert.match(css, /:root\[data-surface="native-glass"\][\s\S]*backdrop-filter:\s*none;/);
  assert.match(css, /font-display:\s*block;/);
  assert.match(css, /font-kerning:\s*none;/);
  assert.match(css, /text-rendering:\s*optimizeSpeed;/);
  assert.match(css, /font-variant-ligatures:\s*none;/);

  const hook = fs.readFileSync(
    path.join(DESKTOP_ROOT, 'src/components/terminal/useXtermInstance.ts'),
    'utf8',
  );
  assert.match(hook, /resolveEffectiveRenderer/);
  assert.match(hook, /document\.fonts/);
  const allowIdx = hook.indexOf('term.options.allowTransparency = prefs.translucentGlass');
  const attachIdx = hook.indexOf('attachWebgl(');
  const liveAttachIdx = hook.indexOf('attachWebgl(', allowIdx);
  assert.ok(allowIdx !== -1 && attachIdx !== -1 && liveAttachIdx > allowIdx);
});
