(() => {
  const root = document.documentElement;
  let theme = "dark";
  try {
    const saved = localStorage.getItem("superior-teams.startup-theme");
    if (saved === "dark" || saved === "light") theme = saved;
  } catch {}

  const locale = (navigator.language || "en").toLowerCase().startsWith("pt") ? "pt-BR" : "en";
  root.dataset.theme = theme;
  root.lang = locale;
  root.style.colorScheme = theme;
  root.style.backgroundColor = theme === "light" ? "#F7F7FB" : "#17171B";
  if (location.pathname.endsWith("/auth.html")) {
    document.title = locale === "pt-BR" ? "Entrar com a Microsoft · SuperiorTeams" : "Sign in with Microsoft · SuperiorTeams";
  }
})();
