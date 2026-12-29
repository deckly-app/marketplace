// The search of the Marketplace website, and a hint when Deckly does not open.
// The pages are complete without it. Nothing is loaded or sent.
'use strict';

const at = id => document.getElementById(id);

// ----- search ----------------------------------------------------------

const cards = [...document.querySelectorAll('.card')].map(card => {
  const by = card.querySelector('.by');
  return {
    card, by,
    publisher: by.textContent,
    name: card.dataset.name.toLowerCase(),
    texts: card.dataset.texts,
    actions: card.dataset.actions.split('\n'),
    systems: card.dataset.systems.split(' '),
  };
});

function search() {
  const query = at('search').value.trim();
  const words = query.toLowerCase().split(/\s+/).filter(Boolean);
  const pressed = document.querySelector('[data-system][aria-pressed=true]');
  const system = pressed.dataset.system;
  // As in Deckly: matches in the name first, the others behind them.
  const first = [], others = [];
  for (const plugin of cards) {
    const found = (!system || plugin.systems.includes(system))
      && words.every(word => plugin.texts.includes(word));
    plugin.card.hidden = !found;
    const named = words.every(word => plugin.name.includes(word));
    (found && !named ? others : first).push(plugin.card);
    const action = !named && plugin.actions.find(action =>
      words.some(word => action.toLowerCase().includes(word)));
    plugin.by.textContent = action ? `Has the action ${action}` : plugin.publisher;
    plugin.by.classList.toggle('match', Boolean(action));
  }
  at('cards').append(...first, ...others);
  const count = cards.filter(plugin => !plugin.card.hidden).length;
  at('count').textContent = count === 1 ? '1 plugin' : `${count} plugins`;
  at('title').textContent = query ? `Results for "${query}"` : at('title').dataset.all;
  at('none').hidden = count > 0;
  // So that going back, and a copied address, show the same.
  const kept = new URLSearchParams();
  if (query) kept.set('q', query);
  if (system) kept.set('system', system);
  history.replaceState(null, '', String(kept) ? `?${kept}` : location.pathname);
}

function press(system) {
  for (const button of document.querySelectorAll('[data-system]')) {
    button.setAttribute('aria-pressed', String(button.dataset.system === system));
  }
}

if (at('tools')) {
  at('title').dataset.all = at('title').textContent;
  const kept = new URLSearchParams(location.search);
  at('search').value = kept.get('q') || '';
  if (['windows', 'macos', 'linux'].includes(kept.get('system'))) press(kept.get('system'));
  at('search').addEventListener('input', search);
  for (const button of document.querySelectorAll('[data-system]')) {
    button.addEventListener('click', () => { press(button.dataset.system); search(); });
  }
  document.addEventListener('keydown', event => {
    if (event.key !== '/' || event.ctrlKey || event.altKey || event.metaKey) return;
    if (event.target === at('search')) return;
    event.preventDefault();
    at('search').focus();
  });
  at('tools').hidden = false;
  if (kept.has('q') || kept.has('system')) search();
}

// ----- opening Deckly --------------------------------------------------

// A page cannot ask whether Deckly is installed. Another program that opens
// takes the focus; if this page keeps it, probably nothing opened.
if (at('open')) {
  at('open').addEventListener('click', () => {
    let left = false;
    const leave = () => { left = true; };
    window.addEventListener('blur', leave, { once: true });
    setTimeout(() => {
      window.removeEventListener('blur', leave);
      if (left || document.hidden) return;
      at('hint').textContent = 'Nothing happened? Deckly may not be installed yet. '
        + 'Press Get Deckly, and then open the plugin again.';
    }, 2000);
  });
}
