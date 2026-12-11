// 复用既有来源URI纯实现；不读取选区、设置、文件或浏览器。
const SOURCE_TEMPLATE = 'https://www.google.com.hk/search?q=%s';
/** @param {string} code @param {string} message */
const fault=(code,message)=>Object.assign(new Error(message),{code,effectState:'not_started'});
/** @param {string} text @param {'legacy-v2'|'iri-v3'} mode */
function dataEscape(text, mode) {
  const encoded = encodeURIComponent(text); // 无效 UTF-16 与 Framework EscapeDataString 一样停止，不替换。
  return mode === 'iri-v3' ? encoded.replace(/[!'()*]/g, ch => '%' + ch.charCodeAt(0).toString(16).toUpperCase()) : encoded;
}
/** @param {number} point */
function queryIriCodePoint(point) {
  if (point < 0x10000) return (point >= 0xa0 && point <= 0xd7ff) || (point >= 0xe000 && point <= 0xfdcf) || (point >= 0xfdf0 && point <= 0xffef);
  return point <= 0x10fffd && (point & 0xffff) <= 0xfffd && (point <= 0xdfffd || point >= 0xe1000);
}
/** @param {string} text @param {'legacy-v2'|'iri-v3'} mode */
export function searchUrl(text, mode) {
  if (typeof text !== 'string') throw fault('invalid_input', '需要明确文本。');
  if (mode !== 'legacy-v2' && mode !== 'iri-v3') throw fault('source_uri_mode_required', '需要已核实的来源 URI 模式。');
  const prefix = text.slice(0, 128); // 原 Substring 的 UTF-16 单元，保留拆代理后的失败。
  const encoded = dataEscape(prefix, mode);
  const reserved = ";/?:@&=+$,#[]!'()*%\\";
  let canonicalQuery = '';
  for (const character of prefix) {
    const point = /** @type {number} */ (character.codePointAt(0));
    const preserveEscape = mode === 'legacy-v2'
      ? character === '%' || character === '#'
      : point <= 0x1f || (point >= 0x7f && point <= 0x9f) || reserved.includes(character) || (point > 0x7f && !queryIriCodePoint(point));
    canonicalQuery += preserveEscape ? dataEscape(character, mode) : character;
  }
  const uriSafe = mode === 'legacy-v2' ? ";/?:@&=+$,#!'()*-_.~" : ";/?:@&=+$,#[]!'()*-_.~";
  const canonical = SOURCE_TEMPLATE.replace('%s', canonicalQuery);
  let url = '';
  for (const character of canonical) {
    url += /^[A-Za-z0-9]$/.test(character) || uriSafe.includes(character) ? character : dataEscape(character, mode);
  }
  return { url, encoded, canonical, queryUtf16Units: prefix.length, truncated: text.length > 128 };
}
