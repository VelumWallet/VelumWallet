/**
 * In-app right-click context menus for Coins rows, pocket headers, and
 * activity / History rows (Req 4).
 *
 * Pure render + keyboard/position helpers — no Tauri IPC, no inline
 * handlers (CSP script-src 'self'). attachContextMenus() is the only
 * DOM-touching part; it uses addEventListener only and reports the
 * chosen action through a callback the coordinator supplies, so all
 * existing click handlers and preview gating stay in app.js.
 *
 * Menu item shape: { action, label, disabled?, danger?, separator?,
 * hint?, data? } where data is a flat map rendered as data-* attributes
 * (escaped). Copy / explorer items also carry data-copy /
 * data-open-txid so the existing copy/txid binders keep working.
 */
(function (root) {
  "use strict";

  function esc(s) {
    return String(s == null ? "" : s)
      .replace(/&/g, "&amp;")
      .replace(/</g, "&lt;")
      .replace(/>/g, "&gt;")
      .replace(/"/g, "&quot;")
      .replace(/'/g, "&#39;");
  }

  function isValidTxid(txid) {
    return /^[0-9a-fA-F]{64}$/.test(String(txid == null ? "" : txid));
  }

  function txidOf(utxo) {
    return String(utxo || "").split(":")[0];
  }

  /**
   * Actions for one coin row. ctx: { mode, mixdepth }. Frozen coins get
   * Unfreeze instead of Freeze; unconfirmed coins cannot be mixed/sent
   * yet, so those items render disabled with a plain reason.
   */
  function menuItemsForCoin(coin, ctx) {
    coin = coin || {};
    ctx = ctx || {};
    var md = ctx.mixdepth != null ? ctx.mixdepth : coin.mixdepth;
    var utxo = String(coin.utxo || "");
    var txid = txidOf(utxo);
    var unconfirmed = Number(coin.confirmations) === 0;
    var frozen = !!coin.frozen;
    var waitHint = unconfirmed ? "Waiting for 1 confirmation" : null;
    var items = [
      { action: "mix-from-pocket", label: "Mix from this pocket",
        disabled: unconfirmed || frozen, hint: frozen ? "Coin is frozen" : waitHint,
        data: { mixdepth: md, utxo: utxo } },
      { action: "send-this-coin", label: "Send this coin",
        disabled: unconfirmed || frozen, hint: frozen ? "Coin is frozen" : waitHint,
        data: { mixdepth: md, utxo: utxo } },
      { action: "send-from-pocket", label: "Send from this pocket",
        data: { mixdepth: md } },
      { separator: true },
      frozen
        ? { action: "unfreeze-coin", label: "Unfreeze", data: { utxo: utxo, mixdepth: md } }
        : { action: "freeze-coin", label: "Freeze", data: { utxo: utxo, mixdepth: md } },
      { separator: true },
      { action: "copy-address", label: "Copy address",
        disabled: !coin.address, data: { copy: coin.address || "", mixdepth: md } },
      { action: "copy-txid", label: "Copy TXID",
        disabled: !txid, data: { copy: txid, txid: txid } },
      { action: "open-txid-explorer", label: "Open TXID in explorer",
        disabled: !isValidTxid(txid), data: { "open-txid": txid, txid: txid } },
      { separator: true },
      { action: "view-coin-details", label: "View details",
        data: { utxo: utxo, mixdepth: md } },
    ];
    if (coin.is_fidelity_bond) {
      items.forEach(function (item) {
        if (["mix-from-pocket", "send-this-coin", "freeze-coin", "unfreeze-coin"].includes(item.action)) {
          item.disabled = true;
          item.hint = "Fidelity bond — manage it in the Maker tab";
        }
      });
    }
    return items;
  }

  /** Actions for a pocket / mixdepth header. */
  function menuItemsForPocket(pocket, ctx) {
    pocket = pocket || {};
    ctx = ctx || {};
    var md = pocket.mixdepth != null ? pocket.mixdepth : ctx.mixdepth;
    var empty = !(Number(pocket.spendable_sats) > 0) && !(Number(pocket.total_sats) > 0);
    return [
      { action: "mix-pocket", label: "Mix this pocket", disabled: empty,
        hint: empty ? "Pocket is empty" : null, data: { mixdepth: md } },
      { action: "send-pocket", label: "Send from this pocket", disabled: empty,
        hint: empty ? "Pocket is empty" : null, data: { mixdepth: md } },
      { separator: true },
      { action: "receive-pocket", label: "Receive to this pocket", data: { mixdepth: md } },
      { action: "new-address", label: "New address", data: { mixdepth: md } },
    ];
  }

  /** Actions for an activity / History row. */
  function menuItemsForActivity(item, ctx) {
    item = item || {};
    ctx = ctx || {};
    var txid = String(item.txid || "");
    var amount = item.amount_sats != null ? String(Math.abs(Number(item.amount_sats) || 0)) : "";
    var address = Array.isArray(item.addresses) && item.addresses.length
      ? String(item.addresses[0]) : String(item.address || "");
    var items = [
      { action: "view-activity-details", label: "View details",
        data: { txid: txid } },
      { separator: true },
      { action: "copy-txid", label: "Copy TXID", disabled: !txid,
        data: { copy: txid, txid: txid } },
      { action: "open-txid-explorer", label: "Open in explorer",
        disabled: !isValidTxid(txid), data: { "open-txid": txid, txid: txid } },
      { action: "copy-amount", label: "Copy amount", disabled: !amount,
        data: { copy: amount, "amount-sats": amount } },
    ];
    if (address) {
      items.push({ action: "copy-address", label: "Copy address",
        data: { copy: address } });
    }
    return items;
  }

  function dataAttrs(data) {
    var out = "";
    if (!data) return out;
    Object.keys(data).forEach(function (k) {
      if (data[k] == null) return;
      out += " data-" + esc(k) + '="' + esc(data[k]) + '"';
    });
    return out;
  }

  /**
   * Render a menu. opts: { id, label, x, y } — x/y are already-clamped
   * viewport coordinates (see clampMenuPosition); when given they are
   * emitted as left/top so the coordinator only positions, never builds
   * markup. The first enabled item carries data-menu-autofocus.
   */
  function renderContextMenu(items, opts) {
    opts = opts || {};
    var list = Array.isArray(items) ? items : [];
    var style = "";
    if (opts.x != null && opts.y != null) {
      style = ' style="left:' + Math.round(Number(opts.x) || 0) + "px;top:" +
        Math.round(Number(opts.y) || 0) + 'px"';
    }
    var html = '<div class="context-menu" role="menu" id="' +
      esc(opts.id || "context-menu") + '"' +
      (opts.label ? ' aria-label="' + esc(opts.label) + '"' : "") + style + ">";
    var focused = false;
    list.forEach(function (item) {
      if (!item) return;
      if (item.separator) {
        html += '<div class="context-menu-separator" role="separator"></div>';
        return;
      }
      var autofocus = !focused && !item.disabled;
      if (autofocus) focused = true;
      html += '<button type="button" class="context-menu-item' +
        (item.danger ? " is-danger" : "") + '" role="menuitem" tabindex="-1"' +
        ' data-action="' + esc(item.action || "") + '"' +
        dataAttrs(item.data) +
        (item.disabled ? ' disabled aria-disabled="true"' : "") +
        (autofocus ? " data-menu-autofocus" : "") + ">" +
        '<span class="context-menu-label">' + esc(item.label || "") + "</span>" +
        (item.hint
          ? '<span class="context-menu-hint">' + esc(item.hint) + "</span>"
          : "") +
        "</button>";
    });
    html += "</div>";
    return { html: html, itemCount: list.filter(function (i) { return i && !i.separator; }).length };
  }

  /**
   * Keep a menu inside the window: flips left/up when it would overflow
   * the right/bottom edge, then clamps to the margin. Pure math.
   */
  function clampMenuPosition(pos) {
    pos = pos || {};
    var margin = pos.margin != null ? Number(pos.margin) : 8;
    var vw = Number(pos.viewportWidth) || 0;
    var vh = Number(pos.viewportHeight) || 0;
    var mw = Number(pos.menuWidth) || 0;
    var mh = Number(pos.menuHeight) || 0;
    var x = Number(pos.x) || 0;
    var y = Number(pos.y) || 0;
    if (vw > 0 && x + mw > vw - margin) x = x - mw;
    if (vh > 0 && y + mh > vh - margin) y = y - mh;
    if (x < margin) x = margin;
    if (y < margin) y = margin;
    if (vw > 0 && x + mw > vw - margin) x = Math.max(margin, vw - margin - mw);
    if (vh > 0 && y + mh > vh - margin) y = Math.max(margin, vh - margin - mh);
    return { x: Math.round(x), y: Math.round(y) };
  }

  /** True for Shift+F10 / Menu key on a focused row (keyboard open). */
  function isContextMenuKey(eventLike) {
    if (!eventLike) return false;
    var key = String(eventLike.key || "");
    if (key === "ContextMenu" || key === "Menu") return true;
    return key === "F10" && !!eventLike.shiftKey;
  }

  /**
   * Keyboard navigation inside an open menu. items is the rendered item
   * list (separators/disabled skipped). Returns { index, action } where
   * action is "focus" | "activate" | "close" | "none".
   */
  function menuKeyAction(items, currentIndex, key) {
    var list = (Array.isArray(items) ? items : [])
      .map(function (item, i) { return { item: item, i: i }; })
      .filter(function (e) { return e.item && !e.item.separator && !e.item.disabled; });
    if (key === "Escape" || key === "Tab") {
      return { index: currentIndex, action: "close" };
    }
    if (!list.length) return { index: -1, action: "none" };
    var pos = list.findIndex(function (e) { return e.i === currentIndex; });
    if (key === "Enter" || key === " " || key === "Spacebar") {
      return pos >= 0
        ? { index: currentIndex, action: "activate" }
        : { index: list[0].i, action: "focus" };
    }
    if (key === "Home") return { index: list[0].i, action: "focus" };
    if (key === "End") return { index: list[list.length - 1].i, action: "focus" };
    if (key === "ArrowDown") {
      var next = pos < 0 ? 0 : (pos + 1) % list.length;
      return { index: list[next].i, action: "focus" };
    }
    if (key === "ArrowUp") {
      var prev = pos < 0 ? list.length - 1 : (pos - 1 + list.length) % list.length;
      return { index: list[prev].i, action: "focus" };
    }
    return { index: currentIndex, action: "none" };
  }

  /**
   * Wire context menus under a root element. Rows opt in with
   * data-context-menu="coin|pocket|activity" plus the data-* payload
   * the item builders need; a visible fallback button uses
   * data-action="open-context-menu" inside the row. opts:
   *   itemsFor(kind, dataset, rowEl) -> items (defaults to builders)
   *   onAction(action, dataset, rowEl) — chosen menu action
   *   onClose() — menu closed (outside click, scroll, Esc, view change
   *               is the coordinator calling the returned close())
   * Returns { close, detach }.
   */
  var activeMenuClose = null; // single shared manager: only one menu open across roots
  function closeActiveContextMenu() { if (activeMenuClose) { var c = activeMenuClose; activeMenuClose = null; c(false); } }
  function attachContextMenus(rootEl, opts) {
    opts = opts || {};
    var doc = rootEl && rootEl.ownerDocument
      ? rootEl.ownerDocument
      : (typeof document !== "undefined" ? document : null);
    if (!rootEl || !doc || typeof rootEl.addEventListener !== "function") {
      return { close: function () {}, detach: function () {} };
    }
    var menuEl = null;
    var triggerEl = null;
    var currentItems = [];

    function datasetOf(el) {
      var out = {};
      if (!el || !el.attributes) return out;
      for (var i = 0; i < el.attributes.length; i++) {
        var a = el.attributes[i];
        if (a.name.indexOf("data-") === 0) out[a.name.slice(5)] = a.value;
      }
      return out;
    }

    function close(refocus) {
      if (activeMenuClose === close) activeMenuClose = null;
      if (menuEl && menuEl.parentNode) menuEl.parentNode.removeChild(menuEl);
      menuEl = null;
      currentItems = [];
      if (refocus && triggerEl && typeof triggerEl.focus === "function") triggerEl.focus();
      triggerEl = null;
      if (typeof opts.onClose === "function") opts.onClose();
    }

    function itemsFor(kind, data, rowEl) {
      if (typeof opts.itemsFor === "function") return opts.itemsFor(kind, data, rowEl);
      if (kind === "coin") {
        return menuItemsForCoin({
          utxo: data.utxo, address: data.address,
          is_fidelity_bond: data["fidelity-bond"] === "true",
          confirmations: data.confirmations, frozen: data.frozen === "true",
          mixdepth: data.mixdepth,
        }, { mixdepth: data.mixdepth, mode: data.mode });
      }
      if (kind === "pocket") {
        return menuItemsForPocket({
          mixdepth: data.mixdepth,
          spendable_sats: data["spendable-sats"],
          total_sats: data["total-sats"],
        }, {});
      }
      return menuItemsForActivity({
        txid: data.txid, amount_sats: data["amount-sats"],
        address: data.address,
      }, {});
    }

    function open(rowEl, x, y) {
      closeActiveContextMenu(); // close any other root's menu first
      close(false);
      activeMenuClose = close;
      var kind = rowEl.getAttribute("data-context-menu") || "activity";
      var data = datasetOf(rowEl);
      currentItems = itemsFor(kind, data, rowEl) || [];
      var rendered = renderContextMenu(currentItems, {
        label: rowEl.getAttribute("aria-label") || "Row actions",
      });
      var wrap = doc.createElement("div");
      wrap.innerHTML = rendered.html;
      menuEl = wrap.firstChild;
      triggerEl = rowEl;
      doc.body.appendChild(menuEl);
      var rect = typeof menuEl.getBoundingClientRect === "function"
        ? menuEl.getBoundingClientRect() : { width: 240, height: 200 };
      var win = doc.defaultView || {};
      var placed = clampMenuPosition({
        x: x, y: y,
        menuWidth: rect.width, menuHeight: rect.height,
        viewportWidth: win.innerWidth || 0,
        viewportHeight: win.innerHeight || 0,
      });
      menuEl.style.left = placed.x + "px";
      menuEl.style.top = placed.y + "px";
      var first = menuEl.querySelector("[data-menu-autofocus]");
      if (first && typeof first.focus === "function") first.focus();
    }

    function rowFromEvent(event) {
      var el = event && event.target;
      while (el && el !== rootEl) {
        if (el.getAttribute && el.getAttribute("data-context-menu")) return el;
        el = el.parentNode;
      }
      return null;
    }

    function onContextMenu(event) {
      var row = rowFromEvent(event);
      if (!row) return;
      event.preventDefault();
      open(row, event.clientX || 0, event.clientY || 0);
    }

    function onClick(event) {
      var el = event && event.target;
      // Menu item click.
      if (menuEl && el && menuEl.contains && menuEl.contains(el)) {
        var btn = el;
        while (btn && btn !== menuEl && !(btn.getAttribute && btn.getAttribute("data-action"))) {
          btn = btn.parentNode;
        }
        if (btn && btn !== menuEl && !btn.disabled) {
          var action = btn.getAttribute("data-action");
          var data = datasetOf(btn);
          var row = triggerEl;
          close(true);
          if (typeof opts.onAction === "function") opts.onAction(action, data, row);
        }
        return;
      }
      // Visible "..." fallback button inside a row.
      var node = el;
      while (node && node !== rootEl) {
        if (node.getAttribute && node.getAttribute("data-action") === "open-context-menu") {
          var row2 = rowFromEvent({ target: node });
          if (row2) {
            var r = typeof node.getBoundingClientRect === "function"
              ? node.getBoundingClientRect() : { left: 0, bottom: 0 };
            open(row2, r.left || 0, r.bottom || 0);
          }
          return;
        }
        node = node.parentNode;
      }
      if (menuEl) close(false);
    }

    function onKeyDown(event) {
      // The handler is bound on both the root and the document (menu
      // lives on body); ignore the bubbled second delivery.
      if (event.__velumMenuHandled) return;
      if (menuEl) {
        event.__velumMenuHandled = true;
        var buttons = Array.prototype.slice.call(
          menuEl.querySelectorAll(".context-menu-item"));
        var idx = buttons.indexOf(doc.activeElement);
        // Map button index back to item index (separators have no button).
        var itemIndex = -1;
        var seen = -1;
        for (var i = 0; i < currentItems.length; i++) {
          if (currentItems[i] && !currentItems[i].separator) {
            seen += 1;
            if (seen === idx) { itemIndex = i; break; }
          }
        }
        var result = menuKeyAction(currentItems, itemIndex, event.key);
        if (result.action === "close") {
          event.preventDefault();
          close(true);
        } else if (result.action === "focus") {
          event.preventDefault();
          var seen2 = -1;
          for (var j = 0; j < currentItems.length; j++) {
            if (currentItems[j] && !currentItems[j].separator) {
              seen2 += 1;
              if (j === result.index && buttons[seen2]) buttons[seen2].focus();
            }
          }
        } else if (result.action === "activate") {
          event.preventDefault();
          if (buttons[idx]) buttons[idx].click();
        }
        return;
      }
      if (isContextMenuKey(event)) {
        var row = rowFromEvent(event);
        if (row) {
          event.__velumMenuHandled = true;
          event.preventDefault();
          var r = typeof row.getBoundingClientRect === "function"
            ? row.getBoundingClientRect() : { left: 0, bottom: 0 };
          open(row, (r.left || 0) + 8, r.bottom || 0);
        }
      }
    }

    function onScroll() { if (menuEl) close(false); }

    rootEl.addEventListener("contextmenu", onContextMenu);
    rootEl.addEventListener("keydown", onKeyDown);
    doc.addEventListener("click", onClick);
    doc.addEventListener("keydown", onKeyDown);
    if (doc.defaultView && doc.defaultView.addEventListener) {
      doc.defaultView.addEventListener("scroll", onScroll, true);
      doc.defaultView.addEventListener("resize", onScroll);
    }

    return {
      close: function () { close(false); },
      detach: function () {
        close(false);
        rootEl.removeEventListener("contextmenu", onContextMenu);
        rootEl.removeEventListener("keydown", onKeyDown);
        doc.removeEventListener("click", onClick);
        doc.removeEventListener("keydown", onKeyDown);
        if (doc.defaultView && doc.defaultView.removeEventListener) {
          doc.defaultView.removeEventListener("scroll", onScroll, true);
          doc.defaultView.removeEventListener("resize", onScroll);
        }
      },
    };
  }

  var ContextMenu = {
    esc: esc,
    isValidTxid: isValidTxid,
    menuItemsForCoin: menuItemsForCoin,
    menuItemsForPocket: menuItemsForPocket,
    menuItemsForActivity: menuItemsForActivity,
    renderContextMenu: renderContextMenu,
    clampMenuPosition: clampMenuPosition,
    isContextMenuKey: isContextMenuKey,
    menuKeyAction: menuKeyAction,
    attachContextMenus: attachContextMenus,
    closeActiveContextMenu: closeActiveContextMenu,
  };

  if (typeof module !== "undefined" && module.exports) {
    module.exports = ContextMenu;
  }
  root.ContextMenu = ContextMenu;
})(typeof globalThis !== "undefined" ? globalThis : this);
