// Apply the saved theme before first paint (no dark/light flash).
// A file of its own, not inline, so the Content-Security-Policy can forbid inline scripts.
(function () {
  try {
    var c = localStorage.getItem("claude_telemetry_theme") || "dark";
    var light = c === "light" || (c === "system" && matchMedia("(prefers-color-scheme: light)").matches);
    if (light) document.documentElement.className = "light";
  } catch (e) {}
})();
