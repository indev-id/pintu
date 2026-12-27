// Before the first paint, so the page doesn't flash in the wrong colors.
(function () {
  var t = 'dark';
  try { t = localStorage.getItem('pintu-theme') || t; } catch (e) { /* storage is blocked */ }
  document.documentElement.dataset.theme = t === 'system' ? (matchMedia('(prefers-color-scheme: light)').matches ? 'light' : 'dark') : t;
})();
