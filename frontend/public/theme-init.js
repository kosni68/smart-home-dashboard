// Applique le thème avant le premier rendu (évite un flash clair/sombre).
// Fichier séparé : la politique CSP interdit les scripts en ligne.
(function () {
  try {
    // Un style inconnu n'a aucune règle CSS : l'affichage retombe sur le style Classique.
    var style = localStorage.getItem('shd-style') || 'classic';
    // Styles toujours sombres : à garder en phase avec themeStyles (src/hooks/useTheme.tsx).
    var darkOnly = ['geek', 'futuristic', 'space', 'cyberpunk', 'glass', 'synthwave', 'pixel', 'artdeco', 'blueprint', 'volcano', 'bios', 'amber', 'circuit'];
    var pref = localStorage.getItem('shd-theme') || 'system';
    // Style de nuit, du coucher au lever du soleil (heures gardées par src/lib/sun.ts, à défaut 20 h – 7 h).
    var nightStyle = localStorage.getItem('shd-night-style');
    var night = false;
    if (nightStyle && nightStyle !== 'off') {
      var sun = JSON.parse(localStorage.getItem('shd-sun') || 'null') || {};
      var rise = typeof sun.rise === 'number' ? sun.rise : 420;
      var set = typeof sun.set === 'number' ? sun.set : 1200;
      var now = new Date();
      var minutes = now.getHours() * 60 + now.getMinutes();
      night = minutes < rise || minutes >= set;
      if (night && nightStyle !== 'same') style = nightStyle;
    }
    var dark =
      night || darkOnly.indexOf(style) !== -1 || pref === 'dark' || (pref === 'system' && window.matchMedia('(prefers-color-scheme: dark)').matches);
    document.documentElement.dataset.theme = dark ? 'dark' : 'light';
    document.documentElement.dataset.style = style;
    // Animations de cet appareil (Configuration › Thème) : selon le système, toujours ou réduites.
    var motion = localStorage.getItem('shd-motion');
    document.documentElement.dataset.motion = motion === 'full' || motion === 'reduced' ? motion : 'system';
  } catch (e) {
    document.documentElement.dataset.theme = 'light';
  }
})();
