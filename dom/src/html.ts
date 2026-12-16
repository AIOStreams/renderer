/* Reads and writes well-formed HTML, which an app's own page and what its code writes are. */
import { HTML, SVG, type Element } from './element';
import { Comment, Node, Text } from './tree';

const VOID = new Set(['area', 'base', 'br', 'col', 'embed', 'hr', 'img', 'input', 'link', 'meta', 'source', 'track', 'wbr']);
const RAW = new Set(['script', 'style']);
const ENTITIES: Record<string, string> = { amp: '&', lt: '<', gt: '>', quot: '"', apos: "'", nbsp: ' ' };

function unescape(text: string): string {
  return text.replace(/&(#x?[\da-f]+|\w+);/gi, (all, entity: string) => {
    if (entity[0] !== '#') return ENTITIES[entity] ?? all;
    const isHex = entity[1].toLowerCase() === 'x';
    return String.fromCodePoint(parseInt(entity.slice(isHex ? 2 : 1), isHex ? 16 : 10));
  });
}

const escape = (text: string) => text.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/"/g, '&quot;');

export function toHtml(node: Node): string {
  if (node instanceof Text) return RAW.has(node.parentElement?.localName ?? '') ? node.data : escape(node.data);
  if (node instanceof Comment) return `<!--${node.data}-->`;
  const element = node as Element;
  const attributes = element.attributes.map(({ name, value }) => ` ${name}="${escape(value)}"`).join('');
  const start = `<${element.localName}${attributes}>`;
  return VOID.has(element.localName) ? start : `${start}${element.innerHTML}</${element.localName}>`;
}

const TOKENS = /<!--[\s\S]*?-->|<!doctype[^>]*>|<\/([\w-]+)\s*>|<([\w-]+)((?:\s+[^\s=>/]+(?:\s*=\s*(?:"[^"]*"|'[^']*'|[^\s>]+))?)*)\s*(\/?)>|[^<]+|</gi;
const ATTRIBUTES = /([^\s=>/]+)(?:\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s>]+)))?/g;

export function parseHtml(text: string, into: Node): void {
  const document = into.ownerDocument ?? (into as unknown as NonNullable<Node['ownerDocument']>);
  const open: Node[] = [into];
  const tokens = new RegExp(TOKENS);
  for (let token; (token = tokens.exec(text)); ) {
    const [all, closing, opening, attributes, slash] = token;
    const parent = open[open.length - 1];
    if (closing) {
      const tag = closing.toLowerCase();
      const at = open.map((node) => (node as Element).localName?.toLowerCase()).lastIndexOf(tag);
      if (at > 0) open.length = at;
    } else if (opening) {
      const tag = opening.toLowerCase();
      const parentElement = parent as Element;
      const isSvg = tag === 'svg' || (parentElement.namespaceURI === SVG && parentElement.localName !== 'foreignObject');
      const element = document.createElementNS(isSvg ? SVG : HTML, isSvg ? opening : tag);
      for (const [, name, a, b, c] of attributes.matchAll(ATTRIBUTES)) element.setAttribute(name, unescape(a ?? b ?? c ?? ''));
      if (RAW.has(tag)) {
        const end = text.toLowerCase().indexOf(`</${tag}`, tokens.lastIndex);
        element.append(text.slice(tokens.lastIndex, end));
        tokens.lastIndex = text.indexOf('>', end) + 1;
      } else if (!slash && !VOID.has(tag)) open.push(element);
      parent.appendChild(element);
    } else if (!/^<!/.test(all)) parent.appendChild(document.createTextNode(unescape(all)));
  }
}
