const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const test = require('node:test');

// A grayscale or e-ink screen shows a state only when its mark stands 3:1 clear of every surface
// it can sit on (WCAG 1.4.11). A tint of the surface does not.
const SURFACES = ['--surface', '--raised', '--ground'],
  MARKS = ['background', 'background-color', 'border', 'border-color', 'outline', 'box-shadow'],
  STATE = /\[aria-(?:checked|selected|pressed)='true'\]|\[aria-current[\]=]/,
  css = fs.readFileSync(path.join(__dirname, '..', 'ui', 'style.css'), 'utf8').replace(/\/\*[\s\S]*?\*\//g, ''),
  // Every innermost selector and declaration block, inside a media query or not.
  rules = [...css.matchAll(/([^{}]+)\{([^{}]*)\}/g)].map(([, selector, body]) => ({
    selector: selector.trim(),
    decls: Object.fromEntries(
      body
        .split(';')
        .map((d) => [d.slice(0, d.indexOf(':')).trim(), d.slice(d.indexOf(':') + 1).trim()])
        .filter(([property]) => property),
    ),
  })),
  tokens = (selector) => Object.assign({}, ...rules.filter((r) => r.selector === selector).map((r) => r.decls)),
  themes = { light: tokens(':root'), dark: { ...tokens(':root'), ...tokens(":root[data-theme='dark']") } },
  luminance = (hex) => {
    const [r, g, b] = [1, 3, 5]
      .map((i) => parseInt(hex.slice(i, i + 2), 16) / 255)
      .map((c) => (c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4));
    return 0.2126 * r + 0.7152 * g + 0.0722 * b;
  },
  // The contrast of two tokens in one theme, or 1 when either is not a plain hex color.
  contrast = (theme, a, b) => {
    if (![a, b].every((name) => /^#[0-9a-f]{6}$/i.test(theme[name] || ''))) return 1;
    const [hi, lo] = [luminance(theme[a]), luminance(theme[b])].sort((x, y) => y - x);
    return (hi + 0.05) / (lo + 0.05);
  },
  // The weakest contrast of a token against every surface in both themes.
  weakest = (name) => Math.min(...Object.values(themes).flatMap((t) => SURFACES.map((s) => contrast(t, name, s)))),
  named = (value) => [...(value || '').matchAll(/var\((--[\w-]+)\)/g)].map((m) => m[1]),
  // The rules that style a checked, selected, pressed or current element. A rule that only excludes one is left out.
  states = rules.filter((r) => STATE.test(r.selector.replace(/:not\([^()]*\)/g, '')));

test('a selected, current or active choice shows on a screen without color or tints', () => {
  assert.ok(
    states.some((r) => r.selector === ".seg[aria-checked='true']"),
    'the scan reads the segmented control',
  );
  assert.deepEqual(
    states
      .filter((r) => !MARKS.flatMap((property) => named(r.decls[property])).some((name) => weakest(name) >= 3))
      .map((r) => r.selector),
    [],
    'these states stand less than 3:1 clear of the surface around them, which an e-ink screen does not show',
  );
  for (const r of states) {
    const [fill] = named(r.decls.background),
      [text] = named(r.decls.color);
    if (!fill || !text || weakest(fill) < 3) continue;
    for (const [name, theme] of Object.entries(themes))
      assert.ok(contrast(theme, fill, text) >= 4.5, `${r.selector} text on its fill in the ${name} theme`);
  }
});
