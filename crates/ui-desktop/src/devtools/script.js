const LINES_AT_MOST = 5000;
const REFRESH_MS = 1500;
const byId = (id) => document.getElementById(id);

function make(tag, settings = {}, ...children) {
  const node = document.createElement(tag);
  for (const [name, value] of Object.entries(settings)) {
    if (name === 'class') node.className = value;
    else if (name === 'data') Object.assign(node.dataset, value);
    else node[name] = value;
  }
  node.append(...children);
  return node;
}

const saved = {
  get(name, otherwise) {
    try {
      return localStorage.getItem(`velacord.${name}`) ?? otherwise;
    } catch {
      return otherwise;
    }
  },
  set(name, value) {
    try {
      localStorage.setItem(`velacord.${name}`, value);
    } catch (err) {
      console.info('not saved:', err.message);
    }
  },
};

function asJson(text) {
  try {
    const value = JSON.parse(text);
    return value !== null && typeof value === 'object' ? value : undefined;
  } catch {
    return undefined;
  }
}

function connected(problem) {
  const label = byId('connection');
  label.classList.toggle('lost', problem !== undefined);
  label.textContent = problem === undefined ? 'Connected' : `Disconnected: ${problem}`;
}

async function ask(address, body) {
  const answer = await fetch(address, body === undefined ? {} : { method: 'POST', body });
  const text = await answer.text();
  if (!answer.ok) throw new Error(text || answer.statusText);
  connected();
  return text;
}

function choice(box, picked, onPick) {
  const buttons = [...box.querySelectorAll('button')];
  const pick = (value) => {
    for (const button of buttons) button.setAttribute('aria-pressed', button.dataset.value === value);
    onPick(value);
  };
  for (const button of buttons) button.addEventListener('click', () => pick(button.dataset.value));
  pick(picked);
  return pick;
}

const short = (text) => (text.length > 40 ? `${text.slice(0, 40)}…` : text);

function outline(value, deep = false) {
  if (typeof value === 'string') return JSON.stringify(short(value));
  if (value === null || typeof value !== 'object') return String(value);
  const list = Array.isArray(value);
  if (deep) return list ? `Array(${value.length})` : '{…}';
  const names = Object.keys(value);
  const first = names.slice(0, 5).map((name) => (list ? '' : `${name}: `) + outline(value[name], true));
  if (names.length > first.length) first.push('…');
  return list ? `(${value.length}) [${first.join(', ')}]` : `{${first.join(', ')}}`;
}

function branch(value, name) {
  const label = name === undefined ? [] : [make('span', { class: 'name' }, name), ': '];
  if (value === null || typeof value !== 'object') {
    const kind = { string: 'string', number: 'number' }[typeof value] ?? 'other';
    return make('p', {}, ...label, make('span', { class: kind }, JSON.stringify(value)));
  }
  const node = make('details', {}, make('summary', {}, ...label, make('i', {}, outline(value))));
  node.addEventListener('toggle', () => {
    node.append(make('div', {}, ...Object.entries(value).map(([key, item]) => branch(item, key))));
  }, { once: true });
  return node;
}

function tree(value, open) {
  const top = branch(value);
  top.open = open;
  return make('div', { class: 'value' }, top);
}

const log = byId('log');

const lines = {
  level: 'all',
  last: undefined,
  running: undefined,

  fits(line) {
    const { level } = line.dataset;
    const loud = { all: true, warn: level === 'warn' || level === 'error', error: level === 'error' };
    const wanted = byId('log-filter').value.trim().toLowerCase();
    return loud[this.level] && line.textContent.toLowerCase().includes(wanted);
  },

  filter() {
    for (const line of log.children) line.hidden = !this.fits(line);
  },

  add(text, { kind = '', time = '', level = '' } = {}) {
    const plugin = kind ? null : /^\[([\w.-]+)\] /.exec(text);
    const words = plugin ? text.slice(plugin[0].length) : text;
    const said = make('div', {}, ...(plugin ? [make('span', { class: 'plugin' }, plugin[1])] : []));

    const from = words.search(/[[{]/);
    const value = from < 0 ? undefined : asJson(words.slice(from));
    if (value === undefined) said.append(words);
    else said.append(words.slice(0, from), tree(value, false));

    const line = make('div', { class: `line ${kind}`, data: { level } },
      make('time', {}, time), make('b', {}, level.toUpperCase()), said);
    line.hidden = !this.fits(line);
    log.append(line);
    while (log.childElementCount > LINES_AT_MOST) log.firstElementChild.remove();
    this.follow();
  },

  follow() {
    if (byId('follow').checked) log.scrollTop = log.scrollHeight;
  },

  read(raw) {
    const parts = /^(\S+) \[(\w+)\] ([^]*)$/.exec(raw);
    if (!parts) {
      log.lastElementChild?.lastElementChild.append(`\n${raw}`);
      return;
    }
    const [, time, name, text] = parts;
    this.add(text, { time, level: name.toLowerCase() });
  },

  refresh() {
    this.running ??= this.load()
      .catch((err) => connected(err.message))
      .finally(() => { this.running = undefined; });
    return this.running;
  },

  async load() {
    const all = (await ask('/logs')).split('\n').filter(Boolean);
    const seen = this.last === undefined ? -1 : all.lastIndexOf(this.last);
    for (const raw of all.slice(seen + 1)) this.read(raw);
    this.last = all.at(-1);
  },
};

byId('log-filter').addEventListener('input', () => lines.filter());
byId('log-clear').addEventListener('click', () => log.replaceChildren());
byId('reload').addEventListener('click', async () => {
  try {
    await ask('/plugins/reload-all', '');
    lines.add('Reloaded every plugin', { kind: 'note' });
  } catch (err) {
    lines.add(`Reload failed: ${err.message}`, { level: 'error' });
  }
});

const NOISE = /^\/(science|metrics|applications\/\d+\/branches\/\d+\/builds\/live)\b/;
const sizeOf = (bytes) => (bytes < 1024 ? `${bytes} B` : `${(bytes / 1024).toFixed(1)} kB`);
const tag = (kind, text) => make('span', { class: `tag ${kind}` }, text);
const statusTag = (status) => (status == null
  ? tag('open', '...')
  : tag(status === 429 ? 'code429' : `code${Math.floor(status / 100)}`, String(status)));

const requests = {
  body: byId('requests').querySelector('tbody'),
  all: [],
  text: '',
  clearedUpTo: 0,
  picked: undefined,
  done: new Map(),

  async refresh() {
    try {
      const text = await ask('/http');
      if (text === this.text) return;
      this.text = text;
      this.all = JSON.parse(text);
      this.draw();
      const picked = this.all.find(({ id }) => id === this.picked);
      if (picked?.status != null && !this.done.has(picked.id)) details.open(picked.id);
    } catch (err) {
      connected(err.message);
    }
  },

  async full(id) {
    const known = this.done.get(id);
    if (known) return known;
    const found = JSON.parse(await ask(`/http/${id}`));
    if (found.response) this.done.set(id, found);
    return found;
  },

  draw() {
    const words = byId('net-filter').value.toLowerCase().split(/\s+/).filter((word) => word && word !== '-');
    const fits = ({ method, path, status }) => {
      const text = `${method} ${path} ${status ?? ''}`.toLowerCase();
      return words.every((word) => (word[0] === '-' ? !text.includes(word.slice(1)) : text.includes(word)));
    };
    const fresh = this.all.filter(({ id }) => id > this.clearedUpTo);
    const wanted = byId('hide-noise').checked ? fresh.filter(({ path }) => !NOISE.test(path)) : fresh;
    const shown = wanted.filter(fits);
    const longest = Math.max(1, ...shown.map(({ ms }) => ms ?? 0));

    const hidden = fresh.length - wanted.length;
    byId('hidden-count').textContent = hidden ? `${hidden} hidden` : '';
    byId('no-requests').hidden = shown.length > 0;
    this.body.replaceChildren(...shown.map((entry) => this.row(entry, longest)));
    this.mark();
  },

  row({ id, method, path, status, ms, size, time }, longest) {
    const [, address, query] = /^([^?]*)(.*)$/.exec(path);
    const pace = ms >= 3000 ? 'slower' : ms >= 1000 ? 'slow' : '';
    const bar = make('div', { class: `took-bar ${pace}` }, make('i'), make('span', {}, ms == null ? '' : `${ms} ms`));
    bar.style.setProperty('--share', ms == null ? '0' : `${Math.max(2, (ms / longest) * 100)}%`);
    const cells = [
      [tag(method, method)],
      [address, make('s', {}, query)],
      [statusTag(status)],
      [bar],
      [size == null ? '' : sizeOf(size)],
      [new Date(time).toLocaleTimeString()],
    ].map((content, at) => make('td', { class: at > 3 ? 'right' : '' }, ...content));
    cells[1].title = path;
    return make('tr', { class: status >= 400 ? 'failed' : '', tabIndex: 0, data: { id } }, ...cells);
  },

  mark() {
    for (const row of this.body.children) row.setAttribute('aria-selected', Number(row.dataset.id) === this.picked);
  },
};

const details = {
  box: byId('request'),

  part: (name) => details.box.querySelector(`[data-part=${name}]`),

  async open(id) {
    requests.picked = id;
    requests.mark();
    this.box.hidden = false;
    try {
      const found = await requests.full(id);
      if (requests.picked === id) this.draw(found);
    } catch (err) {
      byId('summary').textContent = `No longer in the log: ${err.message}`;
    }
  },

  close() {
    requests.picked = undefined;
    requests.mark();
    this.box.hidden = true;
  },

  draw({ method, path, time, request, response, request_headers: sent, response_headers: received }) {
    const started = new Date(time).toLocaleString();
    this.box.querySelector('.tag').replaceWith(tag(method, method));
    this.box.querySelector('strong').textContent = path;
    byId('summary').replaceChildren(...(response
      ? [statusTag(response.status), ` ${response.ms} ms · ${sizeOf(response.body.size)} · ${started}`]
      : ['Waiting for the response']));

    this.part('headers').replaceChildren(
      ...this.table('General', [
        ['Request', `${method} ${path}`],
        ['Status', response ? String(response.status) : 'pending'],
        ['Duration', response ? `${response.ms} ms` : ''],
        ['Response size', response ? sizeOf(response.body.size) : ''],
        ['Request size', sizeOf(request.size)],
        ['Started', started],
      ]),
      ...this.headers('Response headers', response ? received : [],
        response ? 'Not captured for this response' : 'Waiting for the response'),
      ...this.headers('Request headers', sent, 'None'),
    );
    this.part('payload').lastElementChild.replaceChildren(this.content(request));
    this.part('response').lastElementChild.replaceChildren(...(response ? [this.content(response.body)] : []));
  },

  headers(title, pairs, otherwise) {
    const sorted = [...(pairs ?? [])]
      .sort(([one], [two]) => one.toLowerCase().localeCompare(two.toLowerCase()));
    return this.table(sorted.length ? `${title} (${sorted.length})` : title, sorted, otherwise);
  },

  table(title, pairs, otherwise) {
    const rows = pairs.flatMap(([name, value]) => [
      make('dt', {}, name),
      make('dd', { class: value === '[redacted]' ? 'secret' : '' }, value),
    ]);
    const nothing = make('dd', { class: 'nothing' }, otherwise ?? '');
    return [make('h3', {}, title), make('dl', {}, ...(rows.length ? rows : [nothing]))];
  },

  content(body) {
    const value = body.truncated || body.text == null ? undefined : asJson(body.text);
    if (value !== undefined) return tree(value, true);
    if (!body.size) return make('pre', {}, '(empty)');
    if (body.text == null) return make('pre', {}, '(not kept: it can carry a credential)');
    const cut = body.truncated ? `\n\n(cut short, ${sizeOf(body.size)} in all)` : '';
    return make('pre', {}, indented(body.text) + cut);
  },
};

function indented(text) {
  const value = asJson(text);
  return value === undefined ? text : JSON.stringify(value, null, 2);
}

function hint(text) {
  byId('hint').textContent = text;
  clearTimeout(hint.timer);
  hint.timer = setTimeout(() => { byId('hint').textContent = ''; }, 3000);
}

async function copy(text, what) {
  try {
    await navigator.clipboard.writeText(text);
    hint(`Copied the ${what}`);
  } catch (err) {
    hint(`Copy failed: ${err.message}`);
  }
}

function copyBody(body, what) {
  if (!body?.size) hint('Nothing to copy');
  else if (body.text == null) hint('That body was not kept');
  else copy(indented(body.text), what);
}

const actions = {
  path: (found) => copy(found.path, 'path'),
  response: ({ response }) => (response ? copyBody(response.body, 'response') : hint('No response yet')),
};

const menu = {
  box: byId('menu'),
  request: undefined,
  open(row, event) {
    this.request = requests.full(Number(row.dataset.id));
    this.request.catch(() => {});
    this.box.hidden = false;
    const at = row.getBoundingClientRect();
    const place = (wanted, most) => `${Math.max(4, Math.min(wanted, most - 4))}px`;
    this.box.style.left = place(event.clientX || at.left + 16, innerWidth - this.box.offsetWidth);
    this.box.style.top = place(event.clientY || at.bottom, innerHeight - this.box.offsetHeight);
    this.box.querySelector('button').focus();
  },
  close() {
    this.box.hidden = true;
  },
  async pick(name) {
    this.close();
    try {
      await actions[name](await this.request);
    } catch {
      hint('That request is no longer in the log');
    }
  },
};

const rowOf = (event) => event.target.closest('tbody tr');
const openRow = (event) => {
  const row = rowOf(event);
  if (row) details.open(Number(row.dataset.id));
};
requests.body.addEventListener('click', openRow);
requests.body.addEventListener('keydown', (event) => {
  if (event.key === 'Enter') openRow(event);
});
requests.body.addEventListener('contextmenu', (event) => {
  const row = rowOf(event);
  if (!row) return;
  event.preventDefault();
  menu.open(row, event);
});
menu.box.addEventListener('click', ({ target }) => {
  if (target.dataset.value) menu.pick(target.dataset.value);
});
document.addEventListener('pointerdown', ({ target }) => {
  if (!menu.box.contains(target)) menu.close();
});
document.addEventListener('keydown', ({ key }) => {
  if (key === 'Escape') menu.close();
});
byId('requests').addEventListener('scroll', () => menu.close());

byId('request-close').addEventListener('click', () => details.close());
for (const button of document.querySelectorAll('.copy')) {
  button.addEventListener('click', async () => {
    const what = button.parentElement.dataset.part;
    try {
      const { request, response } = await requests.full(requests.picked);
      copyBody(what === 'payload' ? request : response?.body, what);
    } catch {
      hint('That request is no longer in the log');
    }
  });
}

byId('net-filter').addEventListener('input', () => requests.draw());
byId('net-clear').addEventListener('click', () => {
  requests.clearedUpTo = Math.max(requests.clearedUpTo, ...requests.all.map(({ id }) => id));
  requests.done.clear();
  details.close();
  requests.draw();
});
byId('hide-noise').checked = saved.get('noise') !== 'shown';
byId('hide-noise').addEventListener('change', ({ target }) => {
  saved.set('noise', target.checked ? 'hidden' : 'shown');
  requests.draw();
});

if (location.search) history.replaceState(null, '', location.pathname);

let panel;
choice(byId('levels'), 'all', (level) => {
  lines.level = level;
  lines.filter();
});
choice(byId('parts'), 'headers', (name) => {
  for (const part of details.box.querySelectorAll('[data-part]')) part.hidden = part.dataset.part !== name;
});
const showPanel = choice(byId('panels'), saved.get('tab') === 'network' ? 'network' : 'console', (name) => {
  panel = name;
  for (const part of document.querySelectorAll('[data-panel]')) part.hidden = part.dataset.panel !== name;
  saved.set('tab', name);
  if (name === 'network') requests.refresh();
  else lines.follow();
});

lines.refresh();
setInterval(() => {
  if (document.hidden) return;
  lines.refresh();
  if (panel === 'network') requests.refresh();
}, REFRESH_MS);
