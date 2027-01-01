export interface JsonNode {
  path: string;
  label: string;
  text: string;
  children?: JsonNode[];
}

export interface JsonDocument {
  tree?: JsonNode;
  pretty?: string;
  issue?: { code: 'syntax' | 'limit' | 'duplicate'; line: number; column: number };
}

const whitespace = /[\x20\t\r\n]*/y;
const token = /"(?:[^"\\\x00-\x1f]|\\(?:["\\/bfnrt]|u[\da-fA-F]{4}))*"|-?(?:0|[1-9]\d*)(?:\.\d+)?(?:[eE][+-]?\d+)?|true|false|null|[{}[\],:]/y;

export function parseJsonDocument(raw: string): JsonDocument {
  let offset = 0;
  let duplicate = -1;
  const formatted: string[] = [];
  function issue(code: NonNullable<JsonDocument['issue']>['code'], at = offset): JsonDocument {
    const lines = raw.slice(0, at).split(/\r\n|\r|\n/);
    return { issue: { code, line: lines.length, column: lines.at(-1)!.length + 1 } };
  }
  if (raw.length > 1048576 || new TextEncoder().encode(raw).byteLength > 1048576) return issue('limit');

  function peek() {
    whitespace.lastIndex = offset;
    whitespace.exec(raw);
    offset = whitespace.lastIndex;
    return raw[offset];
  }

  function read() {
    peek();
    token.lastIndex = offset;
    const match = token.exec(raw);
    if (!match) throw 'syntax';
    offset = token.lastIndex;
    return match[0];
  }

  function expect(character: string) {
    if (peek() !== character) throw 'syntax';
    offset++;
  }

  function value(label: string, path: string, depth: number): JsonNode {
    peek();
    const start = offset;
    const text = read();
    if (text !== '[' && text !== '{') {
      if ('}:],'.includes(text)) {
        offset = start;
        throw 'syntax';
      }
      formatted.push(text);
      return { path, label, text };
    }
    if (depth >= 64) throw 'limit';
    const object = text === '{';
    const end = object ? '}' : ']';
    const keys = new Set<string>();
    const children: JsonNode[] = [];
    const node = { path, label, text, children };
    formatted.push(text);
    if (peek() !== end) {
      while (true) {
        formatted.push('\n', '  '.repeat(depth + 1));
        let key = String(children.length);
        if (object) {
          const keyOffset = offset;
          if (peek() !== '"') throw 'syntax';
          const keyToken = read();
          key = JSON.parse(keyToken) as string;
          if (keys.has(key) && duplicate < 0) duplicate = keyOffset;
          keys.add(key);
          expect(':');
          formatted.push(keyToken, ': ');
        }
        children.push(value(key, path + '/' + key.replaceAll('~', '~0').replaceAll('/', '~1'), depth + 1));
        if (peek() === end) break;
        expect(',');
        formatted.push(',');
      }
      formatted.push('\n', '  '.repeat(depth));
    }
    expect(end);
    formatted.push(end);
    return node;
  }

  try {
    const tree = value('$', '', 0);
    if (peek() !== undefined) return issue('syntax');
    if (duplicate >= 0) return issue('duplicate', duplicate);
    return { tree, pretty: formatted.join('') };
  } catch (error) {
    return issue(error === 'limit' ? 'limit' : 'syntax');
  }
}
