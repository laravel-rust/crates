// Runs before the first paint so the page never flashes the wrong theme, and keeps
// listening: until a theme is chosen the page follows the system setting, and a choice
// made in another tab is taken up here.
(function () {
  var root = document.documentElement;
  var system = window.matchMedia('(prefers-color-scheme: dark)');

  function chosen() {
    try {
      var stored = localStorage.getItem('observe-theme');
      return stored === 'dark' || stored === 'light' ? stored : null;
    } catch (error) {
      return null;
    }
  }

  function apply() {
    // A choice the browser could not store lasts for the page it was made on.
    if (root.dataset.themeKept === 'page') return;
    root.dataset.theme = chosen() || (system.matches ? 'dark' : 'light');
  }

  apply();
  if (system.addEventListener) system.addEventListener('change', apply);
  else if (system.addListener) system.addListener(apply);
  window.addEventListener('storage', function (event) {
    if (event.key === 'observe-theme' || event.key === null) apply();
  });
})();
