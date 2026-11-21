// Applique le thème avant le premier rendu (évite un flash clair/sombre).
// Fichier séparé : la politique CSP interdit les scripts en ligne.
(function () {
  try {
    // Un style inconnu n'a aucune règle CSS : l'affichage retombe sur le style Classique.
    var style = localStorage.getItem('shd-style') || 'classic';
    // Styles toujours sombres : à garder en phase avec themeStyles (src/hooks/useTheme.tsx).
    var darkOnly = ['geek', 'futuristic', 'space', 'cyberpunk', 'glass', 'synthwave', 'pixel', 'artdeco', 'blueprint', 'volcano', 'bios', 'amber', 'circuit'];
    var pref = localStorage.getItem('shd-theme') || 'system';
    var dark =
      darkOnly.indexOf(style) !== -1 || pref === 'dark' || (pref === 'system' && window.matchMedia('(prefers-color-scheme: dark)').matches);
    document.documentElement.dataset.theme = dark ? 'dark' : 'light';
    document.documentElement.dataset.style = style;
    // Animations de cet appareil (Configuration › Thème) : selon le système, toujours ou réduites.
    var motion = localStorage.getItem('shd-motion');
    document.documentElement.dataset.motion = motion === 'full' || motion === 'reduced' ? motion : 'system';
  } catch (e) {
    document.documentElement.dataset.theme = 'light';
  }
})();
