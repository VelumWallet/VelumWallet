/**
 * Pre-paint theme / mode / design-style bootstrap.
 *
 * External file (not an inline script) so the packaged CSP can keep
 * script-src 'self' without relying on inline-script hash injection.
 * Reads only the three whitelisted UI preference keys; defaults are the
 * dark brown + copper look, Easy mode. A saved theme is preserved.
 */
(function () {
  "use strict";
  try {
    var th = localStorage.getItem("privacyWallet.theme") || "dark";
    var md = localStorage.getItem("privacyWallet.uiMode") || "easy";
    var st = localStorage.getItem("privacyWallet.style") || "copper";
    if (th !== "light" && th !== "dark") th = "dark";
    if (md !== "easy" && md !== "expert") md = "easy";
    if (st !== "teal" && st !== "copper") st = "copper";
    document.documentElement.setAttribute("data-theme", th);
    document.documentElement.setAttribute("data-mode", md);
    document.documentElement.setAttribute("data-style", st);
    document.documentElement.style.colorScheme = th === "light" ? "light" : "dark";
  } catch (e) {}
})();
