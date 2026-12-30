// The small Markdown subset documented in docs/ide/README.md. All input is escaped.
const escape = text => text.replace(/[&<>"']/g, c => `&#${c.charCodeAt(0)};`);

const inline = text => text.split(/(`[^`]*`)/).map((part, i) => i % 2
  ? `<code>${escape(part.slice(1, -1))}</code>`
  : escape(part)
    .replace(/\*\*(.+?)\*\*/g, '<strong>$1</strong>')
    .replace(/\[([^\]]+)\]\((https?:\/\/[^\s)]+)\)/g, '<a href="$2" target="_blank" rel="noopener">$1</a>')).join('');

// `\|` is a literal bar inside a cell.
const cells = row => row.trim().replace(/^\||\|$/g, '').split(/(?<!\\)\|/).map(c => c.trim().replace(/\\\|/g, '|'));
const BLOCK = /^(```|#{1,4} |- |\d+\. |\|)/;

export function markdown(source) {
  const lines = source.split('\n'), out = [];
  let i = 0;
  const take = test => { const found = []; while (i < lines.length && test(lines[i])) found.push(lines[i++]); return found; };
  while (i < lines.length) {
    const line = lines[i], heading = line.match(/^(#{1,4}) (.*)/);
    if (!line.trim()) i++;
    else if (line.startsWith('```')) {
      i++;
      out.push(`<pre data-scroll><code>${escape(take(l => !l.startsWith('```')).join('\n'))}</code></pre>`);
      i++;
    } else if (heading) {
      const level = Math.min(heading[1].length + 1, 5);
      out.push(`<h${level}>${inline(heading[2])}</h${level}>`); i++;
    } else if (/^(- |\d+\. )/.test(line)) {
      const tag = line.startsWith('- ') ? 'ul' : 'ol', marker = tag === 'ul' ? /^- / : /^\d+\. /;
      out.push(`<${tag}>${take(l => marker.test(l)).map(l => `<li>${inline(l.replace(marker, ''))}</li>`).join('')}</${tag}>`);
    } else if (line.startsWith('|')) {
      const [head, , ...rows] = take(l => l.startsWith('|'));
      const row = (r, tag) => `<tr>${cells(r).map(c => `<${tag}>${inline(c)}</${tag}>`).join('')}</tr>`;
      out.push(`<div class="table" data-scroll><table><thead>${row(head, 'th')}</thead><tbody>${rows.map(r => row(r, 'td')).join('')}</tbody></table></div>`);
    } else {
      const text = [lines[i++], ...take(l => l.trim() && !BLOCK.test(l))];
      out.push(`<p>${inline(text.join(' '))}</p>`);
    }
  }
  return out.join('');
}
