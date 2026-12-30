// Text, settings, lessons, pages and examples, generated from Markdown by web_content.py.
const response = await fetch('content.json');
if (!response.ok) throw new Error('content.json is missing: build with python build.py');
export const content = await response.json();

/** Look up a text key, filling {name} placeholders. */
export const t = (key, values = {}) =>
  (content.strings[key] ?? key).replace(/\{(\w+)\}/g, (whole, name) => values[name] ?? whole);

export const el = (tag, text = '', props = {}) => Object.assign(document.createElement(tag), { textContent: text, ...props });
