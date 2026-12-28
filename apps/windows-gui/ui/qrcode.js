/*! Velum local QR — byte mode to SVG. No network. */
(function (root) {
  "use strict";

  var EXP = new Array(512);
  var LOG = new Array(256);
  (function () {
    var x = 1;
    for (var i = 0; i < 255; i++) {
      EXP[i] = x;
      LOG[x] = i;
      x = (x << 1) ^ (x & 0x80 ? 0x11d : 0);
    }
    for (var j = 255; j < 512; j++) EXP[j] = EXP[j - 255];
  })();
  function mul(a, b) {
    return a && b ? EXP[LOG[a] + LOG[b]] : 0;
  }
  function rsGen(n) {
    var g = [1];
    for (var i = 0; i < n; i++) {
      var ng = new Array(g.length + 1).fill(0);
      for (var j = 0; j < g.length; j++) {
        ng[j] ^= g[j];
        ng[j + 1] ^= mul(g[j], EXP[i]);
      }
      g = ng;
    }
    return g;
  }
  function rsEncode(data, n) {
    var gen = rsGen(n);
    var msg = data.concat(new Array(n).fill(0));
    for (var i = 0; i < data.length; i++) {
      var coef = msg[i];
      if (!coef) continue;
      for (var j = 0; j < gen.length; j++) msg[i + j] ^= mul(gen[j], coef);
    }
    return msg.slice(data.length);
  }

  // version -> {size, ecPerBlock, blocks, dataCodewords} ECC-M
  var V = {
    1: [21, 10, 1, 16],
    2: [25, 16, 1, 28],
    3: [29, 26, 1, 44],
    4: [33, 18, 2, 64],
    5: [37, 24, 2, 86],
    6: [41, 16, 4, 108],
    7: [45, 18, 4, 124],
    8: [49, 22, 4, 154],
    9: [53, 22, 5, 182],
    10: [57, 26, 5, 216]
  };
  var ALIGN = {
    2: [6, 18],
    3: [6, 22],
    4: [6, 26],
    5: [6, 30],
    6: [6, 34],
    7: [6, 22, 38],
    8: [6, 24, 42],
    9: [6, 26, 46],
    10: [6, 28, 50]
  };
  // ECC-M format bits for masks 0-7
  var FORMAT = [0x77c4, 0x72f3, 0x7daa, 0x789d, 0x662f, 0x6318, 0x6c41, 0x6976];

  function pickVersion(n) {
    for (var v = 1; v <= 10; v++) {
      var lenBits = v <= 9 ? 8 : 16;
      var need = Math.ceil((4 + lenBits + n * 8 + 4) / 8);
      if (need <= V[v][3]) return v;
    }
    return 10;
  }

  function encode(text, version) {
    var dataCap = V[version][3];
    var bits = [];
    function put(val, len) {
      for (var i = len - 1; i >= 0; i--) bits.push((val >>> i) & 1);
    }
    put(4, 4);
    put(text.length, version <= 9 ? 8 : 16);
    for (var i = 0; i < text.length; i++) put(text.charCodeAt(i) & 255, 8);
    var rem = dataCap * 8 - bits.length;
    put(0, Math.min(4, rem));
    while (bits.length % 8) bits.push(0);
    var data = [];
    for (var i = 0; i < bits.length; i += 8) {
      var b = 0;
      for (var j = 0; j < 8; j++) b = (b << 1) | (bits[i + j] || 0);
      data.push(b);
    }
    var alt = 0;
    while (data.length < dataCap) {
      data.push(alt ? 0x11 : 0xec);
      alt ^= 1;
    }
    return data.slice(0, dataCap);
  }

  function interleave(data, version) {
    var ec = V[version][1];
    var nBlocks = V[version][2];
    var dataLen = V[version][3];
    var g1 = nBlocks - (dataLen % nBlocks);
    var len1 = Math.floor(dataLen / nBlocks);
    var blocks = [];
    var off = 0;
    for (var i = 0; i < nBlocks; i++) {
      var len = i < g1 ? len1 : len1 + 1;
      var bd = data.slice(off, off + len);
      off += len;
      blocks.push({ d: bd, e: rsEncode(bd, ec) });
    }
    var out = [];
    var maxd = 0;
    for (var i = 0; i < blocks.length; i++) if (blocks[i].d.length > maxd) maxd = blocks[i].d.length;
    for (var i = 0; i < maxd; i++) {
      for (var b = 0; b < blocks.length; b++) if (i < blocks[b].d.length) out.push(blocks[b].d[i]);
    }
    for (var i = 0; i < ec; i++) for (var b = 0; b < blocks.length; b++) out.push(blocks[b].e[i]);
    return out;
  }

  function maskFn(m, r, c) {
    switch (m) {
      case 0: return (r + c) % 2 === 0;
      case 1: return r % 2 === 0;
      case 2: return c % 3 === 0;
      case 3: return (r + c) % 3 === 0;
      case 4: return (Math.floor(r / 2) + Math.floor(c / 3)) % 2 === 0;
      case 5: return ((r * c) % 2) + ((r * c) % 3) === 0;
      case 6: return (((r * c) % 2) + ((r * c) % 3)) % 2 === 0;
      default: return (((r + c) % 2) + ((r * c) % 3)) % 2 === 0;
    }
  }

  function build(codewords, version, mask) {
    var size = V[version][0];
    var mat = [];
    var reserved = [];
    for (var r = 0; r < size; r++) {
      mat[r] = [];
      reserved[r] = [];
      for (var c = 0; c < size; c++) {
        mat[r][c] = null;
        reserved[r][c] = false;
      }
    }
    function set(r, c, v, res) {
      if (r < 0 || c < 0 || r >= size || c >= size) return;
      mat[r][c] = v;
      if (res) reserved[r][c] = true;
    }
    function finder(x, y) {
      for (var r = -1; r <= 7; r++) {
        for (var c = -1; c <= 7; c++) {
          var rr = y + r, cc = x + c;
          if (rr < 0 || cc < 0 || rr >= size || cc >= size) continue;
          var dark =
            r >= 0 && r <= 6 && c >= 0 && c <= 6 &&
            (r === 0 || r === 6 || c === 0 || c === 6 || (r >= 2 && r <= 4 && c >= 2 && c <= 4));
          set(rr, cc, dark ? 1 : 0, true);
        }
      }
    }
    finder(0, 0);
    finder(size - 7, 0);
    finder(0, size - 7);
    for (var i = 8; i < size - 8; i++) {
      set(6, i, i % 2 === 0 ? 1 : 0, true);
      set(i, 6, i % 2 === 0 ? 1 : 0, true);
    }
    set(size - 8, 8, 1, true);
    var ap = ALIGN[version];
    if (ap) {
      for (var i = 0; i < ap.length; i++) {
        for (var j = 0; j < ap.length; j++) {
          var cx = ap[i], cy = ap[j];
          if ((cx <= 8 && cy <= 8) || (cx >= size - 9 && cy <= 8) || (cx <= 8 && cy >= size - 9)) continue;
          for (var dy = -2; dy <= 2; dy++) {
            for (var dx = -2; dx <= 2; dx++) {
              var dark = Math.max(Math.abs(dx), Math.abs(dy)) === 2 || (dx === 0 && dy === 0);
              set(cy + dy, cx + dx, dark ? 1 : 0, true);
            }
          }
        }
      }
    }
    for (var i = 0; i < 8; i++) {
      reserved[8][i] = true;
      reserved[i][8] = true;
      reserved[8][size - 1 - i] = true;
      reserved[size - 1 - i][8] = true;
    }
    reserved[8][8] = true;

    var bits = [];
    for (var i = 0; i < codewords.length; i++) {
      for (var b = 7; b >= 0; b--) bits.push((codewords[i] >> b) & 1);
    }
    var bitIdx = 0;
    var col = size - 1;
    var up = true;
    while (col > 0) {
      if (col === 6) col--;
      for (var i = 0; i < size; i++) {
        var row = up ? size - 1 - i : i;
        for (var dc = 0; dc < 2; dc++) {
          var c = col - dc;
          if (reserved[row][c] || mat[row][c] !== null) continue;
          var bit = bitIdx < bits.length ? bits[bitIdx++] : 0;
          if (maskFn(mask, row, c)) bit ^= 1;
          mat[row][c] = bit;
        }
      }
      up = !up;
      col -= 2;
    }
    var fb = FORMAT[mask];
    for (var i = 0; i < 15; i++) {
      var bit = (fb >> i) & 1;
      // horiz
      if (i < 6) mat[8][i] = bit;
      else if (i < 8) mat[8][i + 1] = bit;
      else mat[8][size - 15 + i] = bit;
      // vert
      if (i < 8) mat[size - 1 - i][8] = bit;
      else if (i === 8) mat[8][8] = bit;
      else mat[14 - i][8] = bit;
    }
    for (var r = 0; r < size; r++) for (var c = 0; c < size; c++) if (mat[r][c] === null) mat[r][c] = 0;
    return mat;
  }

  function penalty(mat) {
    var size = mat.length, score = 0, dark = 0;
    for (var y = 0; y < size; y++) {
      var run = 1;
      for (var x = 1; x < size; x++) {
        if (mat[y][x] === mat[y][x - 1]) run++;
        else { if (run >= 5) score += 3 + (run - 5); run = 1; }
      }
      if (run >= 5) score += 3 + (run - 5);
    }
    for (var x = 0; x < size; x++) {
      var run = 1;
      for (var y = 1; y < size; y++) {
        if (mat[y][x] === mat[y - 1][x]) run++;
        else { if (run >= 5) score += 3 + (run - 5); run = 1; }
      }
      if (run >= 5) score += 3 + (run - 5);
    }
    for (var y = 0; y < size - 1; y++) {
      for (var x = 0; x < size - 1; x++) {
        var v = mat[y][x];
        if (v === mat[y][x + 1] && v === mat[y + 1][x] && v === mat[y + 1][x + 1]) score += 3;
      }
    }
    for (var y = 0; y < size; y++) for (var x = 0; x < size; x++) if (mat[y][x]) dark++;
    score += Math.floor(Math.abs((100 * dark) / (size * size) - 50) / 5) * 10;
    return score;
  }

  function makeMatrix(text) {
    var version = pickVersion(text.length);
    var data = encode(text, version);
    var words = interleave(data, version);
    var best = null, bestScore = 1e9;
    for (var m = 0; m < 8; m++) {
      var mat = build(words, version, m);
      var s = penalty(mat);
      if (s < bestScore) { bestScore = s; best = mat; }
    }
    return best;
  }

  function toSvg(text, opts) {
    opts = opts || {};
    var modulePx = opts.modulePx || 4;
    // Quiet zone: scanners need at least 4 clear modules on every side.
    var margin = Math.max(4, opts.margin == null ? 4 : Number(opts.margin) || 4);
    var label = String(opts.label || "QR code").replace(/[<>&"]/g, "");
    var fg = opts.fg || "#120e0b";
    var bg = opts.bg || "#faf5ec";
    var mat = makeMatrix(String(text || ""));
    var size = mat.length;
    var dim = (size + margin * 2) * modulePx;
    var out = [];
    out.push('<svg xmlns="http://www.w3.org/2000/svg" width="' + dim + '" height="' + dim + '" viewBox="0 0 ' + dim + ' ' + dim + '" role="img" aria-label="' + label + '">');
    out.push('<rect width="100%" height="100%" fill="' + bg + '"/>');
    for (var y = 0; y < size; y++) {
      for (var x = 0; x < size; x++) {
        if (!mat[y][x]) continue;
        out.push('<rect x="' + ((x + margin) * modulePx) + '" y="' + ((y + margin) * modulePx) + '" width="' + modulePx + '" height="' + modulePx + '" fill="' + fg + '"/>');
      }
    }
    out.push("</svg>");
    return out.join("");
  }

  root.VelumQr = { toSvg: toSvg, makeMatrix: makeMatrix };
})(typeof window !== "undefined" ? window : globalThis);
