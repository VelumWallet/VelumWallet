/**
 * Hand-authored Velum Wallet brand art (inline SVG).
 * Warm brown / copper — geometric, calm, no stock icons.
 */
(function (root) {
  "use strict";

  function wrap(svgInner, className, viewBox, w, h) {
    return (
      '<svg class="' +
      className +
      '" width="' +
      w +
      '" height="' +
      h +
      '" viewBox="' +
      viewBox +
      '" fill="none" xmlns="http://www.w3.org/2000/svg" aria-hidden="true" focusable="false">' +
      svgInner +
      "</svg>"
    );
  }

  function appMark(size) {
    size = size || 28;
    // App tile mark: Velum Tri-Node Mix — three equal copper coin nodes joined
    // by a light-copper triangle on a warm dark-brown tile. Matches src-tauri/icons.
    return wrap(
      '<rect width="64" height="64" rx="14" fill="#1B1410"/>' +
      '<rect x="0.75" y="0.75" width="62.5" height="62.5" rx="13.25" fill="none" stroke="#3B2B22" stroke-width="1.5"/>' +
      '<path d="M32 17 L47 43 L17 43 Z" fill="none" stroke="#E8B07D" stroke-width="4" stroke-linejoin="round"/>' +
      '<circle cx="32" cy="17" r="6" fill="#C87D4B"/>' +
      '<circle cx="17" cy="43" r="6" fill="#C87D4B"/>' +
      '<circle cx="47" cy="43" r="6" fill="#C87D4B"/>',
      "brand-mark-svg",
      "0 0 64 64",
      size,
      size
    );
  }

  function mixdepthMotif() {
    return wrap(
      '<rect x="4" y="8" width="112" height="32" rx="10" stroke="var(--accent, #C9956C)" stroke-width="1.2" opacity="0.22"/>' +
        '<rect x="16" y="12" width="88" height="24" rx="8" stroke="var(--accent, #C9956C)" stroke-width="1.2" opacity="0.35"/>' +
        '<rect x="28" y="15.5" width="64" height="17" rx="6" stroke="var(--practice, #DCB08A)" stroke-width="1.15" opacity="0.5"/>' +
        '<rect x="40" y="18.5" width="40" height="11" rx="4.5" stroke="var(--ember, #C9956C)" stroke-width="1.05" opacity="0.7"/>' +
        '<circle cx="60" cy="24" r="2.2" fill="var(--ember, #C9956C)"/>',
      "mixdepth-motif-svg",
      "0 0 120 48",
      120,
      48
    );
  }

  function emptyCoins() {
    // Dashed pocket outline + receive arrow — no filled pip that reads as a stray control.
    return wrap(
      '<rect x="18" y="22" width="60" height="36" rx="10" stroke="var(--accent, #C9956C)" stroke-width="1.55" stroke-dasharray="4 3" opacity="0.55" fill="none"/>' +
        '<rect x="28" y="30" width="40" height="20" rx="7" stroke="var(--practice, #DCB08A)" stroke-width="1.25" opacity="0.4" fill="none"/>' +
        '<path d="M48 10 V28" stroke="var(--ember, #C9956C)" stroke-width="1.6" stroke-linecap="round"/>' +
        '<path d="M42 22.5 L48 29 L54 22.5" stroke="var(--ember, #C9956C)" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"/>',
      "empty-art empty-coins-art",
      "0 0 96 72",
      72,
      54
    );
  }

  function emptyOrderbook() {
    return wrap(
      '<rect x="18" y="10" width="76" height="52" rx="8" stroke="var(--accent, #C9956C)" stroke-width="1.5" fill="color-mix(in srgb, var(--accent, #C9956C) 6%, transparent)"/>' +
        '<path d="M30 24 H82" stroke="var(--accent, #C9956C)" stroke-width="2" stroke-linecap="round" opacity="0.85"/>' +
        '<path d="M30 34 H74" stroke="var(--practice, #DCB08A)" stroke-width="1.6" stroke-linecap="round" opacity="0.55"/>' +
        '<path d="M30 44 H66" stroke="var(--muted, #A8987F)" stroke-width="1.4" stroke-linecap="round" opacity="0.45"/>' +
        '<path d="M30 54 H58" stroke="var(--muted, #A8987F)" stroke-width="1.3" stroke-linecap="round" opacity="0.3"/>' +
        '<circle cx="86" cy="18" r="3.2" fill="var(--ember, #C9956C)" opacity="0.9"/>',
      "empty-art empty-orderbook-art",
      "0 0 112 72",
      88,
      56
    );
  }

  function emptyActivity() {
    return wrap(
      '<path d="M18 28 H102" stroke="var(--border, #3A2C21)" stroke-width="1.5" stroke-dasharray="4 4"/>' +
        '<circle cx="28" cy="28" r="5" stroke="var(--accent, #C9956C)" stroke-width="1.4" fill="color-mix(in srgb, var(--accent, #C9956C) 12%, transparent)"/>' +
        '<circle cx="60" cy="28" r="5" stroke="var(--practice, #DCB08A)" stroke-width="1.3" fill="color-mix(in srgb, var(--practice, #DCB08A) 8%, transparent)" opacity="0.7"/>' +
        '<circle cx="92" cy="28" r="5" stroke="var(--ember, #C9956C)" stroke-width="1.2" fill="color-mix(in srgb, var(--ember, #C9956C) 10%, transparent)" opacity="0.55"/>',
      "empty-art empty-activity-art",
      "0 0 120 56",
      96,
      44
    );
  }

  function navIcon(kind) {
    const common =
      ' class="nav-ico-svg" width="18" height="18" viewBox="0 0 20 20" fill="none" xmlns="http://www.w3.org/2000/svg" aria-hidden="true" focusable="false">';
    if (kind === "wallet") {
      return (
        "<svg" +
        common +
        '<rect x="2.5" y="5" width="15" height="11" rx="2.2" stroke="currentColor" stroke-width="1.5"/>' +
        '<path d="M2.5 8.2 H17.5" stroke="currentColor" stroke-width="1.5"/>' +
        '<circle cx="14.2" cy="12.2" r="1.35" fill="currentColor"/></svg>'
      );
    }
    if (kind === "coins") {
      return (
        "<svg" +
        common +
        '<circle cx="10" cy="10" r="6.5" stroke="currentColor" stroke-width="1.5"/>' +
        '<circle cx="10" cy="10" r="3.2" stroke="currentColor" stroke-width="1.35"/>' +
        '<circle cx="10" cy="10" r="1" fill="currentColor"/></svg>'
      );
    }
    if (kind === "orderbook") {
      return (
        "<svg" +
        common +
        '<path d="M4 4.5 H16" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/>' +
        '<path d="M4 8 H14.5" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/>' +
        '<path d="M4 11.5 H13" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/>' +
        '<path d="M4 15 H11" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"/></svg>'
      );
    }
    if (kind === "settings") {
      return (
        "<svg" +
        common +
        '<path d="M10 3.2 L16.2 6.6 V13.4 L10 16.8 L3.8 13.4 V6.6 Z" stroke="currentColor" stroke-width="1.45" stroke-linejoin="round"/>' +
        '<circle cx="10" cy="10" r="2.2" stroke="currentColor" stroke-width="1.35"/></svg>'
      );
    }
    if (kind === "privacy") {
      return (
        "<svg" +
        common +
        '<path d="M10 2.8 L16.5 5.2 V11 C16.5 14.6 13.6 17.7 10 18.8 C6.4 17.7 3.5 14.6 3.5 11 V5.2 L10 2.8 Z" stroke="currentColor" stroke-width="1.45" fill="color-mix(in srgb, currentColor 12%, transparent)"/>' +
        '<circle cx="10" cy="10.5" r="2.1" fill="currentColor"/></svg>'
      );
    }
    if (kind === "mix") {
      return (
        "<svg" +
        common +
        '<circle cx="10" cy="10" r="6.4" stroke="currentColor" stroke-width="1.5"/>' +
        '<circle cx="10" cy="10" r="3.1" stroke="currentColor" stroke-width="1.3"/>' +
        '<path d="M10 5.2 V14.8 M5.2 10 H14.8" stroke="currentColor" stroke-width="1.2" stroke-linecap="round" opacity="0.85"/></svg>'
      );
    }
    if (kind === "receive") {
      return (
        "<svg" +
        common +
        '<path d="M10 4 V13.5" stroke="currentColor" stroke-width="1.55" stroke-linecap="round"/>' +
        '<path d="M6.2 10.2 L10 14.2 L13.8 10.2" stroke="currentColor" stroke-width="1.55" stroke-linecap="round" stroke-linejoin="round"/>' +
        '<path d="M4.5 16.2 H15.5" stroke="currentColor" stroke-width="1.4" stroke-linecap="round"/></svg>'
      );
    }
    if (kind === "send") {
      return (
        "<svg" +
        common +
        '<path d="M10 16 V6.5" stroke="currentColor" stroke-width="1.55" stroke-linecap="round"/>' +
        '<path d="M6.2 9.8 L10 5.8 L13.8 9.8" stroke="currentColor" stroke-width="1.55" stroke-linecap="round" stroke-linejoin="round"/>' +
        '<path d="M4.5 3.8 H15.5" stroke="currentColor" stroke-width="1.4" stroke-linecap="round"/></svg>'
      );
    }
    if (kind === "offer") {
      return (
        "<svg" +
        common +
        '<path d="M10 3.2 L17.2 10 L10 16.8 L2.8 10 Z" stroke="currentColor" stroke-width="1.45" fill="color-mix(in srgb, currentColor 10%, transparent)"/>' +
        '<circle cx="10" cy="10" r="1.7" fill="currentColor"/></svg>'
      );
    }
    return "";
  }


  function makerMark(size) {
    size = size || 22;
    return wrap(
      '<path d="M16 4.5 L26.5 16 L16 27.5 L5.5 16 Z" stroke="var(--accent, #C9956C)" stroke-width="1.55" fill="color-mix(in srgb, var(--accent, #C9956C) 12%, transparent)"/>' +
        '<path d="M16 9.2 L21.8 16 L16 22.8 L10.2 16 Z" stroke="var(--practice, #DCB08A)" stroke-width="1.2" opacity="0.75"/>' +
        '<circle cx="16" cy="16" r="2" fill="var(--ember, #C9956C)"/>',
      "maker-mark-svg",
      "0 0 32 32",
      size,
      size
    );
  }

  function makerMotif() {
    return wrap(
      '<path d="M8 24 L40 8 L72 24" stroke="var(--accent, #C9956C)" stroke-width="1.4" fill="none" opacity="0.35"/>' +
        '<path d="M14 24 L40 12 L66 24" stroke="var(--practice, #DCB08A)" stroke-width="1.25" fill="none" opacity="0.45"/>' +
        '<path d="M22 24 L40 16 L58 24" stroke="var(--ember, #C9956C)" stroke-width="1.2" fill="none" opacity="0.7"/>' +
        '<circle cx="40" cy="16" r="2.1" fill="var(--ember, #C9956C)"/>',
      "maker-motif-svg",
      "0 0 80 32",
      80,
      32
    );
  }

  const BrandArt = {
    appMark: appMark,
    mixdepthMotif: mixdepthMotif,
    emptyCoins: emptyCoins,
    emptyOrderbook: emptyOrderbook,
    emptyActivity: emptyActivity,
    navIcon: navIcon,
    makerMark: makerMark,
    makerMotif: makerMotif,
  };

  if (typeof module !== "undefined" && module.exports) {
    module.exports = BrandArt;
  }
  root.BrandArt = BrandArt;
})(typeof globalThis !== "undefined" ? globalThis : this);
