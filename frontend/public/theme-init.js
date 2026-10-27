// Applique le thème avant le premier rendu (évite un flash clair/sombre).
// Fichier séparé : la politique CSP interdit les scripts en ligne.
(function () {
  try {
    var pref = localStorage.getItem('shd-theme') || 'system';
    var dark = pref === 'dark' || (pref === 'system' && window.matchMedia('(prefers-color-scheme: dark)').matches);
    document.documentElement.dataset.theme = dark ? 'dark' : 'light';
  } catch (e) {
    document.documentElement.dataset.theme = 'light';
  }
})();
