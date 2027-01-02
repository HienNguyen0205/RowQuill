import { expect, it } from 'vitest';
import { viMessages, viPatterns } from './vi-VN';

const files = import.meta.glob('../../**/*.{ts,tsx}', { query: '?raw', import: 'default', eager: true }) as Record<string, string>;
const sources = Object.entries(files).filter(([name]) => !name.includes('.test.') && !name.includes('vi-VN'));
// Names, keys and SQL words that read the same in every language.
const same = new Set(['CSV', 'JSON', 'Markdown', 'SQL INSERT', 'PostgreSQL', 'MySQL', 'SQLite', 'SSH', 'UTF-8', 'English', 'Tiếng Việt', 'ID', 'NULL', 'Esc', 'Enter', 'Shift F5',
  'INNER JOIN', 'LEFT JOIN', 'GROUP BY', 'ORDER BY', 'DESC',
  'RowQuill', 'Windows · macOS · Ubuntu', 'PostgreSQL 16–18 · MySQL 8.4 · SQLite 3']);
const translated = (message: string) => message in viMessages || viPatterns.some(([pattern]) => pattern.test(message));

function problems(find: (text: string) => Iterable<{ index: number; message: string }>) {
  return sources.flatMap(([name, text]) => [...find(text)].map(({ index, message }) =>
    `${name}:${text.slice(0, index).split('\n').length} ${message}`));
}

it('every message passed to t() has a Vietnamese translation', () => {
  expect(problems(function* (text) {
    for (const call of text.matchAll(/\bt\(((?:[^()]|\([^()]*\))*)\)/g)) {
      for (const [, quoted] of call[1].matchAll(/'((?:[^'\\]|\\.)*)'/g)) {
        const message = quoted.replaceAll("\\'", "'");
        if (/^[A-Z{]/.test(message) && !same.has(message) && !translated(message)) yield { index: call.index, message };
      }
    }
  })).toEqual([]);
});

it('the interface has no text that skips translation', () => {
  expect(problems(function* (text) {
    for (const match of text.matchAll(/\b(aria-label|placeholder|title|label|description|alt)=(?:"([^"]+)"|\{`([^`]*)`\})/g)) {
      const [, attribute, plain, template] = match;
      const component = /^[A-Z]/.test([...text.slice(0, match.index).matchAll(/<([A-Za-z]\w*)/g)].at(-1)?.[1] ?? '');
      // RowQuill's own components translate these properties themselves.
      if (plain && component && ['title', 'label', 'description'].includes(attribute) && translated(plain)) continue;
      const words = (plain ?? template.replace(/\$\{(?:[^{}]|\{[^{}]*\})*\}/g, ' ')).match(/[A-Za-z]{2,}/g) ?? [];
      if (words.some(word => !same.has(word))) yield { index: match.index, message: match[0] };
    }
    for (const match of text.matchAll(/(?<![=-])>\s*([A-Z][^<>{}]*)(?=[<{])/g)) {
      const message = match[1].trim();
      if (message.length > 3 && !same.has(message)) yield { index: match.index, message };
    }
    const outside = text.replace(/\bt\((?:[^()]|\([^()]*\))*\)/g, call => call.replace(/[^\n]/g, ' '));
    for (const match of outside.matchAll(/(?:\?|\|\||return)\s*'([A-Z][^']* [^']*[.…])'/g)) yield { index: match.index, message: match[1] };
    for (const match of text.matchAll(/\b(?:setNotice|setError|confirm|notify)\(\s*(['`][A-Z].*)|disabledReason: \(\) => ('[A-Z][^']*')/g)) yield { index: match.index, message: match[1] ?? match[2] };
  })).toEqual([]);
});

it('errors raised by the interface have a Vietnamese translation', () => {
  expect(problems(function* (text) {
    for (const match of text.matchAll(/new Error\('((?:[^'\\]|\\.)*)'\)/g)) if (!translated(match[1])) yield { index: match.index, message: match[1] };
  })).toEqual([]);
});
