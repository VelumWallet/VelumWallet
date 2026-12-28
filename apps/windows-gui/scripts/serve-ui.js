#!/usr/bin/env node
// Static file server for `tauri dev` only.
// Plain `cargo build` / `cargo run` embed apps/windows-gui/ui via frontendDist
// (custom-protocol is the crate default) and do not need this process.
// Loopback only; serves the ui/ tree except ui/test; symlinks that escape
// the ui/ root are refused; malformed URLs get a 400 instead of crashing.
"use strict";

const http = require("http");
const fs = require("fs");
const path = require("path");

const types = {
  ".html": "text/html; charset=utf-8",
  ".js": "text/javascript; charset=utf-8",
  ".mjs": "text/javascript; charset=utf-8",
  ".css": "text/css; charset=utf-8",
  ".png": "image/png",
  ".ico": "image/x-icon",
  ".svg": "image/svg+xml",
  ".json": "application/json",
  ".woff2": "font/woff2",
};

/** Validate a TCP port from argv/env; returns null when invalid. */
function parsePort(raw) {
  if (raw == null || raw === "") return 1430;
  if (!/^\d+$/.test(String(raw).trim())) return null;
  const n = Number(raw);
  if (!Number.isInteger(n) || n < 1 || n > 65535) return null;
  return n;
}

/**
 * Map a request URL to a file under root.
 * Returns { status, file } — status 200 only for a servable file path
 * (existence/symlink checks happen in the handler).
 */
function resolveRequestPath(root, url) {
  let urlPath;
  try {
    urlPath = decodeURIComponent(String(url || "/").split("?")[0]);
  } catch (_) {
    return { status: 400, file: null };
  }
  if (urlPath.includes("\0")) return { status: 400, file: null };
  const rel = urlPath === "/" ? "index.html" : urlPath.replace(/^\/+/, "");
  const segments = rel.split(/[\\/]+/).filter(Boolean);
  // Never serve the test tree over the dev server.
  if (segments[0] === "test") return { status: 403, file: null };
  const file = path.normalize(path.join(root, rel));
  const rootNorm = path.normalize(root);
  const rootWithSep = path.normalize(root + path.sep);
  if (file !== rootNorm && !file.startsWith(rootWithSep)) {
    return { status: 403, file: null };
  }
  return { status: 200, file };
}

function createServer(root) {
  const rootReal = (() => {
    try {
      return fs.realpathSync(root);
    } catch (_) {
      return path.normalize(root);
    }
  })();
  return http.createServer((req, res) => {
    if (req.method !== "GET" && req.method !== "HEAD") {
      res.writeHead(405, { "content-type": "text/plain" });
      res.end("method not allowed");
      return;
    }
    const resolved = resolveRequestPath(root, req.url);
    if (resolved.status !== 200) {
      res.writeHead(resolved.status, { "content-type": "text/plain" });
      res.end(resolved.status === 400 ? "bad request" : "forbidden");
      return;
    }
    // Resolve symlinks and refuse anything that lands outside ui/.
    fs.realpath(resolved.file, (realErr, realFile) => {
      if (realErr) {
        res.writeHead(realErr.code === "ENOENT" ? 404 : 500, {
          "content-type": "text/plain",
        });
        res.end(realErr.code === "ENOENT" ? "not found" : "error");
        return;
      }
      const rootWithSep = rootReal.endsWith(path.sep)
        ? rootReal
        : rootReal + path.sep;
      if (realFile !== rootReal && !realFile.startsWith(rootWithSep)) {
        res.writeHead(403, { "content-type": "text/plain" });
        res.end("forbidden");
        return;
      }
      fs.readFile(realFile, (err, data) => {
        if (err) {
          const code = err.code === "ENOENT" || err.code === "EISDIR" ? 404 : 500;
          res.writeHead(code, { "content-type": "text/plain" });
          res.end(code === 404 ? "not found" : "error");
          return;
        }
        const ct =
          types[path.extname(realFile).toLowerCase()] ||
          "application/octet-stream";
        res.writeHead(200, { "content-type": ct, "cache-control": "no-store" });
        res.end(req.method === "HEAD" ? undefined : data);
      });
    });
  });
}

if (require.main === module) {
  const root = path.resolve(__dirname, "..", "ui");
  const port = parsePort(process.argv[2] || process.env.PRIVACY_WALLET_DEV_PORT);
  if (port == null) {
    console.error("serve-ui: invalid port (want an integer from 1 to 65535)");
    process.exit(2);
  }
  createServer(root).listen(port, "127.0.0.1", () => {
    console.log("serving", root, "on http://127.0.0.1:" + port);
  });
}

module.exports = { parsePort, resolveRequestPath, createServer };
