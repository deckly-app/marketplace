// The theme: the system's, or the one chosen here. It runs before the page is
// drawn, so that a page never starts in the other theme. The choice stays in
// this browser.
'use strict';

{
  const KEY = 'deckly-theme';
  const root = document.documentElement;
  const known = theme => (theme === 'light' || theme === 'dark' ? theme : 'auto');
  const buttons = () => document.querySelectorAll('[data-choose]');

  const kept = () => {
    // A browser may forbid it to remember anything.
    try { return known(localStorage.getItem(KEY)); } catch { return known(root.dataset.theme); }
  };
  const show = theme => {
    if (theme === 'auto') delete root.dataset.theme;
    else root.dataset.theme = theme;
    for (const button of buttons()) {
      button.setAttribute('aria-pressed', String(button.dataset.choose === theme));
    }
  };

  show(kept());
  document.addEventListener('DOMContentLoaded', () => {
    for (const button of buttons()) {
      button.addEventListener('click', () => {
        const theme = known(button.dataset.choose);
        try { localStorage.setItem(KEY, theme); } catch { /* Only this page, then. */ }
        show(theme);
      });
    }
    for (const group of document.querySelectorAll('.themes')) group.hidden = false;
    show(kept());
  });
  // Also when it is chosen in another tab, or before going back to this page.
  window.addEventListener('storage', () => show(kept()));
  window.addEventListener('pageshow', event => { if (event.persisted) show(kept()); });
}
