(() => {
  const key = "trend-buddy-theme";
  const modes = ["light", "dark", "system"];
  const system = window.matchMedia("(prefers-color-scheme: dark)");
  const preview = new URL(location.href).searchParams.get("theme");
  let localChoice = "system";
  let override = modes.includes(preview) ? preview : null;

  function preference() {
    if (override) return override;
    try {
      const saved = localStorage.getItem(key);
      return modes.includes(saved) ? saved : localChoice;
    } catch {
      return localChoice;
    }
  }
  function apply() {
    const mode = preference();
    const resolved = mode === "system" ? (system.matches ? "dark" : "light") : mode;
    document.documentElement.dataset.theme = resolved;
    document.documentElement.style.colorScheme = resolved;
    document.querySelectorAll("[data-theme-select]").forEach(select => select.value = mode);
    document.querySelectorAll("[data-theme-toggle]").forEach(toggle => toggle.checked = resolved === "dark");
    window.dispatchEvent(new CustomEvent("trend-buddy-theme-change", {detail:{mode,resolved}}));
  }
  function set(mode) {
    if (!modes.includes(mode)) return;
    localChoice = mode;
    override = null;
    try { localStorage.setItem(key,mode); } catch {}
    const url = new URL(location.href);
    if (url.searchParams.has("theme")) {
      url.searchParams.delete("theme");
      history.replaceState(null,"",url);
    }
    apply();
    if (window.parent !== window) {
      try { window.parent.TrendBuddyTheme?.set(mode); } catch {}
    }
  }
  window.TrendBuddyTheme = {
    get:preference,
    set,
    refresh:apply,
    showInPreview(mode) {
      if (!modes.includes(mode) || mode === preference()) return;
      override = mode;
      apply();
    }
  };
  window.addEventListener("storage",event => {
    if (event.key !== key) return;
    override = null;
    apply();
  });
  system.addEventListener("change",() => { if (preference() === "system") apply(); });
  document.addEventListener("change",event => {
    if (event.target.matches("[data-theme-toggle]")) set(event.target.checked ? "dark" : "light");
    else if (event.target.matches("[data-theme-select]")) set(event.target.value);
  });
  document.addEventListener("DOMContentLoaded",apply);
  apply();
})();
