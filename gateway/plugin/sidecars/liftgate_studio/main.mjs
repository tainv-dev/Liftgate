import { SidecarApp, Response } from 'sidecar_sdk';

const GATEWAY = (process.env.LIFTGATE_URL || 'http://127.0.0.1:24180').replace(/\/+$/, '');

async function proxyGateway(path, opts = {}, timeoutMs = 20000) {
  try {
    const res = await fetch(`${GATEWAY}${path}`, {
      ...opts,
      headers: { 'Content-Type': 'application/json', ...(opts.headers || {}) },
      signal: AbortSignal.timeout(timeoutMs),
    });
    const text = await res.text();
    let data;
    try {
      data = JSON.parse(text);
    } catch {
      data = { raw: text };
    }
    return new Response(JSON.stringify(data), {
      status: res.status,
      contentType: 'application/json; charset=utf-8',
    });
  } catch (err) {
    return new Response(JSON.stringify({ offline: true, error: String(err?.message || err) }), {
      status: 503,
      contentType: 'application/json; charset=utf-8',
    });
  }
}

const HTML = `<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8" />
<meta name="viewport" content="width=device-width, initial-scale=1" />
<title>Liftgate Studio</title>
<script src="/preload.js"></script>
<style>
  /*
   * Host-native styling modeled on Antigravity's Swarm aux pane.
   * Colors come from /preload.js host theme tokens (--background, --foreground,
   * --card, --secondary, --muted, --secondary-foreground, --muted-foreground,
   * --placeholder, --border, --card-border, --primary, --primary-foreground,
   * --error, --font-family, --editor-font-family) with light/dark fallbacks.
   * Monochrome hierarchy, 4px spacing scale, 11/12/13/14px type, hairlines.
   */
  :root {
    color-scheme: light;
    /* Surfaces */
    --by-bg: var(--background, #f7f7f8);
    --by-card: var(--card, #ffffff);
    --by-secondary: var(--secondary, #e6e7e9);
    --by-muted: var(--muted, #eff0f1);
    /* Text */
    --by-fg: var(--foreground, #1d1f21);
    --by-fg-2: var(--secondary-foreground, #3d4348);
    --by-fg-muted: var(--muted-foreground, #5d676f);
    --by-fg-faint: var(--placeholder, #9da5ab);
    /* Lines + accents */
    --by-border: var(--border, rgba(0, 0, 0, 0.08));
    --by-card-border: var(--card-border, rgba(0, 0, 0, 0.1));
    --by-primary: var(--primary, #007acc);
    --by-primary-fg: var(--primary-foreground, #ffffff);
    --by-error: var(--error, #cb3d3d);
    /* Status hues (no host token exists for these) */
    --by-success: #63984f;
    --by-warning: #bca136;
    /* Derived monochrome surfaces */
    --by-hover: color-mix(in srgb, var(--by-fg) 5%, transparent);
    --by-press: color-mix(in srgb, var(--by-fg) 9%, transparent);
    --by-ring: color-mix(in srgb, var(--by-primary) 70%, transparent);
    --by-line: color-mix(in srgb, var(--by-fg) 8%, transparent);
    --by-fill: color-mix(in srgb, var(--by-fg) 6%, transparent);
    --by-field: color-mix(in srgb, var(--by-fg) 4.5%, transparent);
    --by-success-soft: color-mix(in srgb, var(--by-success) 13%, transparent);
    --by-warning-soft: color-mix(in srgb, var(--by-warning) 14%, transparent);
    --by-error-soft: color-mix(in srgb, var(--by-error) 12%, transparent);
    --by-primary-soft: color-mix(in srgb, var(--by-primary) 12%, transparent);
    /* Type */
    --by-font: var(--font-family, "Google Sans Flex", "Google Sans", system-ui, -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, "Helvetica Neue", Arial, sans-serif);
    --by-mono: var(--editor-font-family, "Google Sans Code", ui-monospace, SFMono-Regular, Menlo, Monaco, Consolas, "Liberation Mono", monospace);
    --text-2xs: 11px;
    --text-xs: 12px;
    --text-sm: 13px;
    --text-base: 14px;
    /* Radii */
    --r-sm: 4px;
    --r-md: 6px;
    --r-lg: 8px;
    /* Layout: 4px spacing scale, centered column on wide panes */
    --pad-x: 16px;
    --col: 760px;
    --inline: max(var(--pad-x), calc((100% - var(--col)) / 2));
  }
  @media (prefers-color-scheme: dark) {
    :root:not([data-theme-override]) {
      --by-bg: var(--background, #141517);
      --by-card: var(--card, #1c1e22);
      --by-secondary: var(--secondary, #272a30);
      --by-muted: var(--muted, #212429);
      --by-fg: var(--foreground, #e8eaed);
      --by-fg-2: var(--secondary-foreground, #c4c9d0);
      --by-fg-muted: var(--muted-foreground, #9299a3);
      --by-fg-faint: var(--placeholder, #68707a);
      --by-border: var(--border, rgba(255, 255, 255, 0.09));
      --by-card-border: var(--card-border, rgba(255, 255, 255, 0.12));
      --by-primary: var(--primary, #4ea1f3);
      --by-primary-fg: var(--primary-foreground, #0b1220);
      --by-error: var(--error, #e06363);
    }
  }
  :root[data-theme="dark"] {
    color-scheme: dark;
    --by-success: #7aae66;
    --by-warning: #cab43e;
    --by-hover: color-mix(in srgb, var(--by-fg) 6%, transparent);
    --by-press: color-mix(in srgb, var(--by-fg) 11%, transparent);
    --by-line: color-mix(in srgb, var(--by-fg) 9%, transparent);
    --by-fill: color-mix(in srgb, var(--by-fg) 8%, transparent);
    --by-field: color-mix(in srgb, var(--by-fg) 6.5%, transparent);
    --by-success-soft: color-mix(in srgb, var(--by-success) 15%, transparent);
    --by-warning-soft: color-mix(in srgb, var(--by-warning) 15%, transparent);
    --by-error-soft: color-mix(in srgb, var(--by-error) 15%, transparent);
    --by-primary-soft: color-mix(in srgb, var(--by-primary) 16%, transparent);
  }
  :root[data-theme-override="light"] {
    color-scheme: light;
    --by-bg: #f7f7f8;
    --by-card: #ffffff;
    --by-secondary: #e6e7e9;
    --by-muted: #eff0f1;
    --by-fg: #1d1f21;
    --by-fg-2: #3d4348;
    --by-fg-muted: #5d676f;
    --by-fg-faint: #9da5ab;
    --by-border: rgba(0, 0, 0, 0.08);
    --by-card-border: rgba(0, 0, 0, 0.1);
    --by-primary: #007acc;
    --by-primary-fg: #ffffff;
    --by-error: #cb3d3d;
  }
  :root[data-theme-override="dark"] {
    color-scheme: dark;
    --by-bg: #141517;
    --by-card: #1c1e22;
    --by-secondary: #272a30;
    --by-muted: #212429;
    --by-fg: #e8eaed;
    --by-fg-2: #c4c9d0;
    --by-fg-muted: #9299a3;
    --by-fg-faint: #68707a;
    --by-border: rgba(255, 255, 255, 0.09);
    --by-card-border: rgba(255, 255, 255, 0.12);
    --by-primary: #4ea1f3;
    --by-primary-fg: #0b1220;
    --by-error: #e06363;
  }

  * { box-sizing: border-box; }
  html { background: var(--by-bg) !important; }
  body {
    margin: 0 !important;
    padding: 0 !important;
    background: var(--by-bg) !important;
    color: var(--by-fg) !important;
    font-family: var(--by-font) !important;
    font-size: var(--text-sm);
    line-height: 1.5;
    -webkit-font-smoothing: antialiased;
    text-rendering: optimizeLegibility;
  }
  .hidden { display: none !important; }
  .spacer { flex: 1 1 auto; }
  button, input, select, textarea { font: inherit; color: inherit; }
  button { cursor: pointer; }
  :focus { outline: none; }
  :focus-visible { outline: 2px solid var(--by-ring); outline-offset: 1px; }
  ::selection { background: color-mix(in srgb, var(--by-primary) 28%, transparent); }

  /* Thin scrollbars matching host */
  * { scrollbar-width: thin; scrollbar-color: color-mix(in srgb, var(--by-fg) 22%, transparent) transparent; }
  ::-webkit-scrollbar { width: 10px; height: 10px; }
  ::-webkit-scrollbar-thumb {
    background: color-mix(in srgb, var(--by-fg) 20%, transparent);
    border: 3px solid transparent;
    background-clip: padding-box;
    border-radius: 10px;
  }
  ::-webkit-scrollbar-track { background: transparent; }

  code, pre { font-family: var(--by-mono); }
  code {
    font-size: var(--text-2xs);
    padding: 1px 4px;
    border-radius: var(--r-sm);
    background: var(--by-fill);
    color: var(--code-foreground, var(--by-fg-2));
  }
  pre {
    margin: 0;
    padding: 12px;
    font-size: var(--text-xs);
    line-height: 1.55;
    overflow-x: auto;
    border-radius: var(--r-md);
    background: var(--by-muted);
    border: 1px solid var(--by-border);
    color: var(--by-fg-2);
  }
  a { color: var(--by-primary); text-decoration: none; }
  a:hover { text-decoration: underline; }

  .icon {
    width: 15px;
    height: 15px;
    flex: none;
    fill: none;
    stroke: currentColor;
    stroke-width: 1.5;
    stroke-linecap: round;
    stroke-linejoin: round;
  }

  .studio { display: flex; flex-direction: column; min-height: 100vh; }

  /* Sticky Header + Underline Tabs (modeled on Swarm) */
  .header {
    position: sticky;
    top: 0;
    z-index: 20;
    background: var(--by-bg);
    border-bottom: 1px solid var(--by-border);
    padding: 12px var(--inline) 0;
    display: flex;
    flex-direction: column;
    gap: 4px;
  }
  .header-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    min-width: 0;
  }
  .studio-title {
    margin: 0;
    font-size: var(--text-base);
    font-weight: 600;
    line-height: 20px;
    letter-spacing: -0.01em;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .header-actions {
    display: flex;
    align-items: center;
    gap: 4px;
    flex: none;
  }

  .live {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    height: 24px;
    padding: 0 6px;
    font-size: var(--text-xs);
    color: var(--by-fg-muted);
    white-space: nowrap;
  }
  .live-dot {
    position: relative;
    flex: none;
    width: 6px;
    height: 6px;
    border-radius: 50%;
    background: var(--by-fg-faint);
  }
  .live.is-live .live-dot { background: var(--by-success); }
  .live.is-live .live-dot::after {
    content: "";
    position: absolute;
    inset: 0;
    border-radius: 50%;
    background: inherit;
    opacity: 0.45;
    animation: ping 2.6s cubic-bezier(0.22, 1, 0.36, 1) infinite;
  }
  .live.is-warn { color: var(--by-fg-2); }
  .live.is-warn .live-dot { background: var(--by-warning); }
  .live.is-off { color: var(--by-error); }
  .live.is-off .live-dot { background: var(--by-error); }
  @keyframes ping { 0% { transform: scale(1); opacity: 0.45; } 70%, 100% { transform: scale(2.5); opacity: 0; } }

  .tabs {
    display: flex;
    gap: 20px;
    margin-top: 4px;
    overflow-x: auto;
    scrollbar-width: none;
  }
  .tabs::-webkit-scrollbar { display: none; }
  .tab {
    position: relative;
    flex: none;
    display: inline-flex;
    align-items: center;
    gap: 6px;
    height: 32px;
    padding: 0;
    border: 0;
    background: transparent;
    color: var(--by-fg-muted);
    font-size: var(--text-sm);
    font-weight: 500;
    transition: color 0.12s ease;
  }
  .tab::after {
    content: "";
    position: absolute;
    left: 0;
    right: 0;
    bottom: 0;
    height: 2px;
    border-radius: 2px 2px 0 0;
    background: transparent;
    transition: background-color 0.12s ease;
  }
  .tab:hover { color: var(--by-fg); }
  .tab.active { color: var(--by-fg); font-weight: 600; }
  .tab.active::after { background: var(--by-fg); }
  .tab:focus-visible { outline-offset: -2px; border-radius: var(--r-sm); }
  .tab-count {
    font-size: var(--text-xs);
    font-weight: 400;
    font-variant-numeric: tabular-nums;
    color: var(--by-fg-muted);
  }
  .tab-count:empty { display: none; }

  .main {
    padding: 12px var(--inline) 32px;
    flex: 1;
  }
  .panel { display: none; }
  .panel.active { display: block; animation: fade-in 0.14s ease-out; }
  @keyframes fade-in { from { opacity: 0; } }

  /* More subviews bar */
  .subnav {
    display: flex;
    gap: 4px;
    padding-bottom: 12px;
    margin-bottom: 12px;
    border-bottom: 1px solid var(--by-border);
    overflow-x: auto;
    scrollbar-width: none;
  }
  .subnav::-webkit-scrollbar { display: none; }
  .subtab {
    flex: none;
    display: inline-flex;
    align-items: center;
    gap: 6px;
    height: 28px;
    padding: 0 10px;
    border: 0;
    border-radius: var(--r-md);
    background: transparent;
    color: var(--by-fg-muted);
    font-size: var(--text-xs);
    font-weight: 500;
    white-space: nowrap;
    transition: background-color 0.12s ease, color 0.12s ease;
  }
  .subtab:hover { background: var(--by-hover); color: var(--by-fg); }
  .subtab.active { background: var(--by-fill); color: var(--by-fg); font-weight: 600; }
  .subview { display: none; }
  .subview.active { display: block; animation: fade-in 0.12s ease-out; }

  /* Actionable Alerts Stack */
  .alerts { display: flex; flex-direction: column; gap: 8px; margin-bottom: 12px; }
  .alerts:not(:has(.notice:not(.hidden))) { display: none; }
  .notice {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 12px;
    padding: 10px 12px;
    border-radius: var(--r-lg);
    border: 1px solid var(--by-border);
    background: var(--by-card);
    font-size: var(--text-xs);
  }
  .notice-warn {
    background: var(--by-warning-soft);
    border-color: color-mix(in srgb, var(--by-warning) 30%, transparent);
  }
  .notice-err {
    background: var(--by-error-soft);
    border-color: color-mix(in srgb, var(--by-error) 30%, transparent);
  }
  .notice-body { flex: 1 1 auto; min-width: 0; }
  .notice-title { font-size: var(--text-sm); font-weight: 600; color: var(--by-fg); line-height: 1.35; }
  .notice-text { color: var(--by-fg-2); margin-top: 2px; line-height: 1.45; }
  .notice-actions { display: flex; align-items: center; gap: 4px; flex: none; align-self: center; }

  /* Buttons */
  .btn, .icon-btn, .ghost-btn {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: 6px;
    border-radius: var(--r-md);
    font-size: var(--text-xs);
    font-weight: 500;
    white-space: nowrap;
    transition: background-color 0.12s ease, border-color 0.12s ease, color 0.12s ease;
  }
  .btn {
    height: 28px;
    padding: 0 10px;
    border: 1px solid var(--by-card-border);
    background: var(--by-card);
    color: var(--by-fg);
  }
  .btn:hover:not(:disabled) { background: var(--by-secondary); border-color: color-mix(in srgb, var(--by-fg) 22%, transparent); }
  .btn:active:not(:disabled) { background: var(--by-press); }
  .btn:disabled { opacity: 0.45; cursor: not-allowed; }
  .btn-sm { height: 24px; padding: 0 8px; font-size: var(--text-xs); }
  .btn-primary {
    background: var(--by-primary);
    border-color: var(--by-primary);
    color: var(--by-primary-fg);
    font-weight: 600;
  }
  .btn-primary:hover:not(:disabled) {
    background: color-mix(in srgb, var(--by-primary) 88%, var(--by-fg));
    border-color: transparent;
  }
  .btn-danger {
    background: transparent;
    border-color: color-mix(in srgb, var(--by-error) 35%, transparent);
    color: var(--by-error);
  }
  .btn-danger:hover:not(:disabled) {
    background: var(--by-error-soft);
    border-color: var(--by-error);
  }
  .ghost-btn {
    height: 26px;
    padding: 0 8px;
    border: 0;
    background: transparent;
    color: var(--by-fg-muted);
  }
  .ghost-btn:hover:not(:disabled) { background: var(--by-hover); color: var(--by-fg); }
  .ghost-btn:active:not(:disabled) { background: var(--by-press); }
  .ghost-btn:disabled { opacity: 0.45; cursor: default; }
  .ghost-btn.sm { height: 24px; padding: 0 8px; font-size: var(--text-2xs); }
  .ghost-btn.danger:hover:not(:disabled) { background: var(--by-error-soft); color: var(--by-error); }
  .icon-btn {
    width: 28px;
    height: 28px;
    padding: 0;
    border: 0;
    background: transparent;
    color: var(--by-fg-muted);
  }
  .icon-btn.sm { width: 24px; height: 24px; }
  .icon-btn:hover:not(:disabled) { background: var(--by-hover); color: var(--by-fg); }
  .icon-btn:active:not(:disabled) { background: var(--by-press); }
  .icon-btn.active { color: var(--by-fg); background: var(--by-fill); }
  .icon-btn:disabled { opacity: 0.4; cursor: default; }

  /* Compact Switch (Swarm-inspired accessible full-hit-area track) */
  .switch {
    position: relative;
    display: inline-flex;
    align-items: center;
    gap: 6px;
    cursor: pointer;
    user-select: none;
    flex: none;
  }
  .switch input {
    position: absolute;
    inset: -4px;
    z-index: 1;
    opacity: 0;
    margin: 0;
    cursor: pointer;
  }
  .switch input:disabled { cursor: wait; }
  .switch-track {
    position: relative;
    flex: none;
    width: 28px;
    height: 16px;
    border-radius: 999px;
    background: color-mix(in srgb, var(--by-fg) 20%, transparent);
    transition: background-color 0.15s ease, opacity 0.15s ease;
    pointer-events: none;
  }
  .switch-track::after {
    content: "";
    position: absolute;
    left: 2px;
    top: 2px;
    width: 12px;
    height: 12px;
    border-radius: 50%;
    background: var(--by-card);
    box-shadow: 0 1px 2px rgba(0, 0, 0, 0.2);
    transition: transform 0.15s ease;
  }
  .switch input:checked + .switch-track { background: var(--by-fg-2); }
  .switch input:checked + .switch-track::after { transform: translateX(12px); }
  .switch input:disabled + .switch-track { opacity: 0.45; }
  .switch input:focus-visible + .switch-track { outline: 2px solid var(--by-ring); outline-offset: 2px; }

  /* Search bar (modeled on Swarm) */
  .search {
    flex: 1 1 180px;
    min-width: 0;
    display: flex;
    align-items: center;
    gap: 8px;
    height: 32px;
    padding: 0 10px;
    border-radius: var(--r-lg);
    background: var(--by-field);
    border: 1px solid transparent;
    color: var(--by-fg-muted);
    transition: border-color 0.12s ease, background-color 0.12s ease;
  }
  .search .icon { width: 14px; height: 14px; }
  .search:focus-within {
    background: var(--by-card);
    border-color: color-mix(in srgb, var(--by-primary) 55%, transparent);
  }
  .search input {
    flex: 1;
    min-width: 0;
    height: 100%;
    border: 0;
    outline: none;
    background: transparent;
    font-size: var(--text-sm);
    color: var(--by-fg);
    padding: 0;
  }
  .search input::placeholder { color: var(--by-fg-faint); }
  .search input::-webkit-search-cancel-button { filter: grayscale(1); opacity: 0.6; cursor: pointer; }

  /* Cards & Sections */
  .card {
    background: var(--by-card);
    border: 1px solid var(--by-card-border);
    border-radius: var(--r-lg);
    padding: 12px 16px;
    margin-bottom: 12px;
    min-width: 0;
  }
  .card-flush { padding: 0; overflow: hidden; }
  .ch {
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 8px;
    margin-bottom: 8px;
    flex-wrap: wrap;
  }
  .ch-title {
    font-weight: 600;
    font-size: var(--text-sm);
    color: var(--by-fg);
    display: flex;
    align-items: center;
    gap: 8px;
  }
  .mut { color: var(--by-fg-muted); font-size: var(--text-xs); }
  .mono { font-family: var(--by-mono); font-size: var(--text-2xs); }
  .divider { height: 1px; background: var(--by-line); margin: 12px 0; }

  /* Quiet badges (monochrome by default; semantic hues only for exceptions/status) */
  .badge {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    height: 18px;
    padding: 0 6px;
    border-radius: var(--r-sm);
    font-size: var(--text-2xs);
    font-weight: 500;
    white-space: nowrap;
    background: var(--by-fill);
    color: var(--by-fg-muted);
  }
  .b-ok { background: var(--by-success-soft); color: var(--by-success); }
  .b-warn { background: var(--by-warning-soft); color: var(--by-warning); }
  .b-err { background: var(--by-error-soft); color: var(--by-error); }
  .b-primary { background: var(--by-primary-soft); color: var(--by-primary); }
  .b-gray { background: var(--by-fill); color: var(--by-fg-muted); }

  /* Models Catalog */
  .catalog-tools {
    display: flex;
    gap: 8px;
    align-items: center;
    flex-wrap: wrap;
    margin-bottom: 12px;
  }
  .catalog-count {
    font-size: var(--text-xs);
    color: var(--by-fg-muted);
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }
  .catalog-group { border-bottom: 1px solid var(--by-border); }
  .catalog-group:last-child { border-bottom: 0; }
  .catalog-group-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    padding: 8px 16px;
    background: var(--by-muted);
    border-bottom: 1px solid var(--by-line);
  }
  .catalog-group-title {
    display: flex;
    align-items: center;
    gap: 8px;
    flex-wrap: wrap;
    min-width: 0;
    font-size: var(--text-xs);
    font-weight: 600;
    color: var(--by-fg);
  }
  .catalog-group-meta {
    font-size: var(--text-2xs);
    font-weight: 400;
    color: var(--by-fg-muted);
  }
  .catalog-row {
    display: flex;
    align-items: center;
    gap: 8px;
    flex-wrap: wrap;
    padding: 8px 16px;
    border-bottom: 1px solid var(--by-line);
    transition: background-color 0.12s ease;
  }
  .catalog-row:last-child { border-bottom: 0; }
  .catalog-row:hover { background: var(--by-hover); }
  .catalog-row.is-dim .cat-name { color: var(--by-fg-muted); }
  .catalog-row .cat-name {
    font-weight: 500;
    font-size: var(--text-sm);
    color: var(--by-fg);
    overflow-wrap: anywhere;
  }
  .m-test-res {
    font-size: var(--text-2xs);
    font-family: var(--by-mono);
    font-variant-numeric: tabular-nums;
    white-space: nowrap;
  }
  .m-test-res.ok { color: var(--by-success); }
  .m-test-res.err { color: var(--by-error); }

  /* Forms */
  .toolbar {
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 8px;
    flex-wrap: wrap;
    margin-bottom: 12px;
  }
  .grid-2 { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 8px 12px; }
  .grid-1 { display: grid; grid-template-columns: 1fr; gap: 8px; }
  .field { display: flex; flex-direction: column; gap: 4px; min-width: 0; }
  .field.span-2 { grid-column: 1 / -1; }
  .field label { font-size: var(--text-xs); color: var(--by-fg-muted); font-weight: 500; }
  input[type="text"], input[type="number"], input[type="password"], select, textarea {
    width: 100%;
    min-height: 30px;
    background: var(--by-field);
    border: 1px solid var(--by-border);
    color: var(--by-fg);
    border-radius: var(--r-md);
    padding: 4px 8px;
    font-size: var(--text-sm);
    transition: border-color 0.12s ease, background-color 0.12s ease;
  }
  select option { background: var(--by-card); color: var(--by-fg); }
  input::placeholder, textarea::placeholder { color: var(--by-fg-faint); opacity: 1; }
  input:focus, select:focus, textarea:focus {
    background: var(--by-card);
    border-color: color-mix(in srgb, var(--by-primary) 60%, transparent);
  }
  textarea { font-family: var(--by-mono); font-size: var(--text-xs); padding: 8px; resize: vertical; }

  .toggle-row {
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 12px;
    padding: 6px 0;
  }
  .toggle-label { font-size: var(--text-sm); font-weight: 500; color: var(--by-fg); }

  /* Progressive disclosure (<details>) */
  details.disclosure {
    margin-top: 8px;
    border-top: 1px solid var(--by-line);
    padding-top: 8px;
  }
  details.disclosure > summary {
    display: flex;
    align-items: center;
    gap: 6px;
    cursor: pointer;
    list-style: none;
    font-size: var(--text-xs);
    font-weight: 500;
    color: var(--by-fg-muted);
    user-select: none;
    padding: 2px 0;
  }
  details.disclosure > summary::-webkit-details-marker { display: none; }
  details.disclosure > summary::before {
    content: "";
    width: 6px;
    height: 6px;
    flex: none;
    border-right: 1.5px solid currentColor;
    border-bottom: 1.5px solid currentColor;
    transform: rotate(-45deg);
    transition: transform 0.14s ease;
    margin-right: 2px;
  }
  details.disclosure[open] > summary::before { transform: rotate(45deg); }
  details.disclosure > summary:hover { color: var(--by-fg); }
  .disclosure-body { padding-top: 8px; }

  /* Connect: Provider Cards & Model Items */
  .prov-card {
    background: var(--by-card);
    border: 1px solid var(--by-card-border);
    border-radius: var(--r-lg);
    padding: 12px 16px;
    margin-bottom: 12px;
    scroll-margin-top: 100px;
  }
  .prov-card.target-flash { animation: target-flash 1.6s ease-out; }
  @keyframes target-flash {
    from {
      border-color: var(--by-primary);
      box-shadow: 0 0 0 3px var(--by-primary-soft);
    }
  }
  .prov-head {
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 8px;
    flex-wrap: wrap;
  }
  .prov-title {
    display: flex;
    align-items: center;
    gap: 8px;
    flex-wrap: wrap;
    min-width: 0;
  }
  .prov-name { font-weight: 600; font-size: var(--text-sm); color: var(--by-fg); }
  .prov-actions { display: flex; align-items: center; gap: 4px; flex-wrap: wrap; }
  .prov-body {
    margin-top: 12px;
    padding-top: 12px;
    border-top: 1px solid var(--by-line);
  }
  .hdr-row {
    display: grid;
    grid-template-columns: 1fr 1.2fr auto;
    gap: 6px;
    margin-top: 6px;
    align-items: center;
  }
  .quick-add-bar {
    display: flex;
    gap: 6px;
    align-items: center;
    margin-top: 12px;
  }
  .quick-add-bar input { flex: 1; min-width: 0; }
  .model-rows { margin-top: 8px; display: flex; flex-direction: column; gap: 6px; }
  .model-item {
    background: var(--by-muted);
    border: 1px solid var(--by-border);
    border-radius: var(--r-md);
    padding: 6px 10px;
  }
  .model-row {
    display: flex;
    align-items: center;
    gap: 8px;
    flex-wrap: wrap;
  }
  .model-row .m-label {
    font-weight: 500;
    font-size: var(--text-xs);
    font-family: var(--by-mono);
    color: var(--by-fg);
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .model-item details.disclosure {
    margin-top: 6px;
    padding-top: 6px;
  }
  .model-item details.disclosure > summary { font-size: var(--text-2xs); }
  .model-adv { padding-top: 8px; }
  .pills { display: flex; gap: 6px; flex-wrap: wrap; margin-top: 8px; }
  .pill-chk {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    padding: 2px 8px;
    border-radius: var(--r-sm);
    border: 1px solid var(--by-border);
    background: var(--by-card);
    font-size: var(--text-2xs);
    color: var(--by-fg-2);
    cursor: pointer;
  }
  .picker-box {
    margin-top: 8px;
    padding: 8px 10px;
    background: var(--by-muted);
    border: 1px solid var(--by-border);
    border-radius: var(--r-md);
  }
  .picker-list {
    display: flex;
    flex-wrap: wrap;
    gap: 4px;
    margin-top: 8px;
    max-height: 200px;
    overflow-y: auto;
  }
  .picker-chip {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    padding: 2px 8px;
    border-radius: var(--r-sm);
    border: 1px solid var(--by-border);
    background: var(--by-card);
    font-size: var(--text-2xs);
    font-family: var(--by-mono);
    color: var(--by-fg);
  }
  .picker-chip:hover:not(.added) { border-color: var(--by-primary); background: var(--by-hover); }
  .picker-chip.added { opacity: 0.55; cursor: default; color: var(--by-success); }

  .acct-row {
    display: flex;
    align-items: center;
    gap: 8px;
    flex-wrap: wrap;
    padding: 8px 0;
    border-top: 1px solid var(--by-line);
  }
  .acct-name {
    font-size: var(--text-xs);
    font-weight: 600;
    color: var(--by-fg);
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .signin-bar {
    margin: 8px 0;
    padding: 8px 10px;
    border-radius: var(--r-md);
    background: var(--by-muted);
    border: 1px solid var(--by-border);
    font-size: var(--text-xs);
    color: var(--by-fg-2);
    display: flex;
    align-items: center;
    gap: 8px;
    flex-wrap: wrap;
    word-break: break-all;
  }

  /* Usage KPIs, Context Bar, Chart, Tables */
  .meta-line {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    flex-wrap: wrap;
    margin-bottom: 12px;
    font-size: var(--text-xs);
    color: var(--by-fg-muted);
    font-variant-numeric: tabular-nums;
  }
  .meta-line strong { color: var(--by-fg); font-weight: 600; }
  .kpi-strip {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    background: var(--by-card);
    border: 1px solid var(--by-card-border);
    border-radius: var(--r-lg);
    overflow: hidden;
    margin-bottom: 12px;
  }
  .kpi-cell {
    padding: 12px 14px;
    border-bottom: 1px solid var(--by-line);
    border-right: 1px solid var(--by-line);
  }
  .kpi-cell:nth-child(2n) { border-right: none; }
  .kpi-cell:nth-last-child(-n+2) { border-bottom: none; }
  .kl { font-size: var(--text-2xs); color: var(--by-fg-muted); font-weight: 500; }
  .kv {
    font-family: var(--by-mono);
    font-size: var(--text-base);
    font-weight: 600;
    color: var(--by-fg);
    margin: 2px 0;
    font-variant-numeric: tabular-nums;
  }
  .kv.ok { color: var(--by-success); }
  .ks { font-size: var(--text-2xs); color: var(--by-fg-muted); font-variant-numeric: tabular-nums; }

  .track {
    position: relative;
    height: 6px;
    background: var(--by-fill);
    border-radius: 999px;
    overflow: hidden;
  }
  .fill { height: 100%; background: var(--by-success); transition: width 0.25s ease; }
  .fill.warn { background: var(--by-warning); }
  .fill.danger { background: var(--by-error); }
  .tick { position: absolute; top: 0; bottom: 0; width: 1px; background: var(--by-border); }

  .chart-wrap { position: relative; min-height: 148px; }
  .chart-svg { width: 100%; height: 148px; display: block; overflow: visible; }
  .chart-hit { cursor: crosshair; transition: opacity 0.12s ease; }
  .chart-hit:hover { opacity: 1 !important; }
  .chart-tip {
    position: absolute;
    pointer-events: none;
    z-index: 20;
    background: var(--by-card);
    border: 1px solid var(--by-card-border);
    border-radius: var(--r-md);
    padding: 6px 8px;
    font-size: var(--text-2xs);
    color: var(--by-fg);
    box-shadow: 0 4px 12px rgba(0, 0, 0, 0.14);
    opacity: 0;
    transition: opacity 0.1s ease;
    white-space: nowrap;
  }
  .chart-tip.visible { opacity: 1; }
  .legend { display: flex; align-items: center; gap: 10px; font-size: var(--text-2xs); color: var(--by-fg-muted); }
  .legend span { display: inline-flex; align-items: center; gap: 4px; }
  .lg-dot { width: 7px; height: 7px; border-radius: 2px; display: inline-block; }

  .segmented {
    display: inline-flex;
    gap: 2px;
    padding: 2px;
    border-radius: var(--r-md);
    background: var(--by-fill);
  }
  .seg-btn {
    height: 24px;
    padding: 0 8px;
    border: 0;
    border-radius: var(--r-sm);
    background: transparent;
    color: var(--by-fg-muted);
    font-size: var(--text-2xs);
    font-weight: 500;
  }
  .seg-btn:hover { color: var(--by-fg); }
  .seg-btn.active {
    background: var(--by-card);
    color: var(--by-fg);
    font-weight: 600;
    box-shadow: 0 1px 2px rgba(0, 0, 0, 0.08);
  }

  .list-rows { display: flex; flex-direction: column; }
  .list-row {
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 10px;
    padding: 8px 0;
    border-bottom: 1px solid var(--by-line);
  }
  .list-row:first-child { padding-top: 2px; }
  .list-row:last-child { border-bottom: none; padding-bottom: 2px; }

  .table-wrap { overflow-x: auto; }
  table { width: 100%; border-collapse: collapse; font-size: var(--text-xs); }
  th {
    text-align: left;
    color: var(--by-fg-muted);
    font-weight: 500;
    font-size: var(--text-2xs);
    padding: 6px 6px 8px;
    border-bottom: 1px solid var(--by-line);
  }
  td { padding: 8px 6px; border-bottom: 1px solid var(--by-line); vertical-align: middle; }
  tr:last-child td { border-bottom: none; }
  .num { text-align: right; font-variant-numeric: tabular-nums; font-family: var(--by-mono); }

  .pipe-strip {
    display: flex;
    align-items: center;
    gap: 6px;
    flex-wrap: wrap;
    font-size: var(--text-2xs);
    color: var(--by-fg-muted);
    margin-bottom: 12px;
  }
  .pipe-node {
    padding: 2px 8px;
    border-radius: var(--r-sm);
    background: var(--by-card);
    border: 1px solid var(--by-border);
    color: var(--by-fg-2);
    font: inherit;
    font-weight: 500;
    cursor: pointer;
  }
  .pipe-node:hover { color: var(--by-fg); border-color: color-mix(in srgb, var(--by-fg) 22%, transparent); }
  .jump-flash { outline: 2px solid var(--by-primary, #4c8dff); outline-offset: 4px; border-radius: var(--r-sm); transition: outline-color 0.6s; }

  .empty-state {
    padding: 20px 16px;
    text-align: center;
    color: var(--by-fg-muted);
    font-size: var(--text-xs);
  }
  .empty-state strong { color: var(--by-fg); font-size: var(--text-sm); display: block; margin-bottom: 4px; }

  /* Quiet Toasts (Swarm-inspired) */
  .toasts {
    position: fixed;
    right: 16px;
    bottom: 16px;
    z-index: 60;
    display: flex;
    flex-direction: column;
    gap: 6px;
    max-width: min(340px, calc(100vw - 32px));
  }
  .toast {
    background: var(--by-card);
    border: 1px solid var(--by-card-border);
    border-left: 3px solid var(--by-fg-2);
    color: var(--by-fg);
    padding: 8px 12px;
    border-radius: var(--r-md);
    font-size: var(--text-xs);
    box-shadow: 0 4px 16px rgba(0, 0, 0, 0.14);
  }
  .toast.ok { border-left-color: var(--by-success); }
  .toast.err { border-left-color: var(--by-error); }

  /* In-page confirm: Antigravity's sandboxed side pane silently blocks window.confirm() */
  .confirm-backdrop {
    position: fixed;
    inset: 0;
    z-index: 70;
    display: flex;
    align-items: center;
    justify-content: center;
    padding: 16px;
    background: rgba(0, 0, 0, 0.45);
  }
  .confirm-box {
    width: min(380px, 100%);
    background: var(--by-card);
    border: 1px solid var(--by-card-border);
    border-radius: var(--r-md);
    padding: 14px 16px 12px;
    box-shadow: 0 8px 28px rgba(0, 0, 0, 0.3);
  }
  .confirm-box p { margin: 0 0 12px; color: var(--by-fg); font-size: var(--text-sm); line-height: 1.45; overflow-wrap: anywhere; }
  .confirm-actions { display: flex; justify-content: flex-end; gap: 8px; }

  /* Provider Usage Accordion & Per-Account Quota Bars */
  .usage-section-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    flex-wrap: wrap;
    margin: 14px 0 8px;
  }
  .usage-section-title {
    font-size: var(--text-xs);
    font-weight: 600;
    color: var(--by-fg-2);
    letter-spacing: 0.01em;
  }
  .usage-prov-list {
    display: flex;
    flex-direction: column;
    gap: 8px;
    margin-bottom: 12px;
  }
  .usage-prov {
    background: var(--by-card);
    border: 1px solid var(--by-card-border);
    border-radius: var(--r-lg);
    overflow: hidden;
  }
  .usage-prov > summary {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 10px 14px;
    cursor: pointer;
    list-style: none;
    user-select: none;
    flex-wrap: wrap;
    transition: background-color 0.12s ease;
  }
  .usage-prov > summary::-webkit-details-marker { display: none; }
  .usage-prov > summary:hover { background: var(--by-hover); }
  .usage-prov-chev {
    width: 6px;
    height: 6px;
    flex: none;
    border-right: 1.5px solid var(--by-fg-muted);
    border-bottom: 1.5px solid var(--by-fg-muted);
    transform: rotate(-45deg);
    transition: transform 0.14s ease;
    margin-right: 2px;
  }
  .usage-prov[open] > summary .usage-prov-chev { transform: rotate(45deg); }
  .usage-prov-dot {
    width: 7px;
    height: 7px;
    border-radius: 50%;
    flex: none;
    background: var(--by-fg-faint);
  }
  .usage-prov-dot.ok { background: var(--by-success); }
  .usage-prov-dot.warn { background: var(--by-warning); }
  .usage-prov-dot.err { background: var(--by-error); }
  .usage-prov-main {
    display: flex;
    align-items: baseline;
    gap: 8px;
    min-width: 0;
    flex-wrap: wrap;
  }
  .usage-prov-name {
    font-size: var(--text-sm);
    font-weight: 600;
    color: var(--by-fg);
  }
  .usage-prov-kind {
    font-size: var(--text-xs);
    color: var(--by-fg-muted);
  }
  .usage-prov-metrics {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    flex-wrap: wrap;
    font-family: var(--by-mono);
    font-size: var(--text-xs);
    color: var(--by-fg-muted);
    font-variant-numeric: tabular-nums;
  }
  .usage-prov-metrics strong { color: var(--by-fg); font-weight: 600; }
  .usage-prov-body {
    padding: 12px 14px;
    border-top: 1px solid var(--by-line);
    display: flex;
    flex-direction: column;
    gap: 12px;
  }
  .usage-mini-grid {
    display: grid;
    grid-template-columns: repeat(4, minmax(0, 1fr));
    gap: 8px;
  }
  .usage-mini {
    background: var(--by-muted);
    border: 1px solid var(--by-border);
    border-radius: var(--r-md);
    padding: 8px 10px;
    min-width: 0;
  }
  .usage-mini-k {
    font-size: var(--text-2xs);
    color: var(--by-fg-muted);
    font-weight: 500;
  }
  .usage-mini-v {
    font-family: var(--by-mono);
    font-size: var(--text-sm);
    font-weight: 600;
    color: var(--by-fg);
    font-variant-numeric: tabular-nums;
    margin-top: 2px;
  }
  .usage-mini-s {
    font-size: var(--text-2xs);
    color: var(--by-fg-muted);
    font-variant-numeric: tabular-nums;
    margin-top: 1px;
  }
  .usage-subhead {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    flex-wrap: wrap;
    font-size: var(--text-xs);
    font-weight: 600;
    color: var(--by-fg-2);
  }
  .usage-acct-list {
    display: flex;
    flex-direction: column;
    gap: 8px;
  }
  .usage-acct-card {
    background: var(--by-muted);
    border: 1px solid var(--by-border);
    border-radius: var(--r-md);
    padding: 10px 12px;
    display: flex;
    flex-direction: column;
    gap: 8px;
  }
  .usage-acct-head {
    display: flex;
    align-items: center;
    gap: 6px;
    flex-wrap: wrap;
  }
  .quota-grid {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 8px 14px;
  }
  .quota-item {
    display: flex;
    flex-direction: column;
    gap: 4px;
    min-width: 0;
  }
  .quota-row {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
    gap: 6px;
    font-size: var(--text-2xs);
    font-variant-numeric: tabular-nums;
  }
  .quota-label { color: var(--by-fg-2); font-weight: 500; }
  .quota-val { font-family: var(--by-mono); color: var(--by-fg); font-weight: 600; }
  .quota-track {
    position: relative;
    height: 5px;
    border-radius: 999px;
    background: var(--by-fill);
    overflow: hidden;
  }
  .quota-fill {
    height: 100%;
    border-radius: 999px;
    background: var(--by-success);
    transition: width 0.2s ease;
  }
  .quota-fill.warn { background: var(--by-warning); }
  .quota-fill.err { background: var(--by-error); }
  .quota-meta {
    font-size: var(--text-2xs);
    color: var(--by-fg-muted);
    font-variant-numeric: tabular-nums;
  }
  .usage-acct-foot {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    flex-wrap: wrap;
    padding-top: 6px;
    border-top: 1px solid var(--by-line);
    font-family: var(--by-mono);
    font-size: var(--text-2xs);
    color: var(--by-fg-muted);
    font-variant-numeric: tabular-nums;
  }
  .usage-prov-foot {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    flex-wrap: wrap;
    padding-top: 4px;
  }

  @media (prefers-reduced-motion: reduce) {
    *, *::before, *::after { transition: none !important; animation: none !important; }
  }
  @media (max-width: 560px) {
    .usage-mini-grid { grid-template-columns: repeat(2, minmax(0, 1fr)); }
  }
  @media (max-width: 460px) {
    :root { --pad-x: 12px; }
    .grid-2, .kpi-strip, .quota-grid { grid-template-columns: 1fr; }
    .kpi-cell { border-right: none; }
    .kpi-cell:nth-last-child(-n+2) { border-bottom: 1px solid var(--by-line); }
    .kpi-cell:last-child { border-bottom: none; }
    .hdr-row { grid-template-columns: 1fr; }
  }
</style>
</head>
<body>
<div class="studio">
  <header class="header">
    <div class="header-row">
      <h1 class="studio-title">Liftgate Studio</h1>
      <div class="header-actions">
        <span class="live" id="status-pill" role="status" title="Connecting to Liftgate gateway…">
          <span class="live-dot" aria-hidden="true"></span>
          <span id="status-label">Connecting</span>
        </span>
        <button type="button" class="btn btn-primary btn-sm hidden" id="btn-save">Save &amp; Apply</button>
        <button type="button" class="icon-btn" id="btn-refresh" title="Refresh" aria-label="Refresh status">
          <svg class="icon" viewBox="0 0 16 16" aria-hidden="true"><path d="M13.5 8a5.5 5.5 0 1 1-1.4-3.67L13.5 5.5"/><path d="M13.5 2.5v3h-3"/></svg>
        </button>
        <button type="button" class="icon-btn" id="btn-theme" title="Theme: following host" aria-label="Toggle color theme">
          <svg class="icon" viewBox="0 0 16 16" aria-hidden="true"><circle cx="8" cy="8" r="2.75"/><path d="M8 1.75v1.5M8 12.75v1.5M3.58 3.58l1.06 1.06M11.36 11.36l1.06 1.06M1.75 8h1.5M12.75 8h1.5M3.58 12.42l1.06-1.06M11.36 4.64l1.06-1.06"/></svg>
        </button>
      </div>
    </div>
    <nav class="tabs" id="tabs" role="tablist" aria-label="Liftgate Studio sections">
      <button type="button" role="tab" id="tabbtn-models" class="tab active" data-tab="models" aria-controls="panel-models" aria-selected="true">Models <span class="tab-count" id="cnt-models"></span></button>
      <button type="button" role="tab" id="tabbtn-usage" class="tab" data-tab="usage" aria-controls="panel-usage" aria-selected="false" tabindex="-1">Usage</button>
      <button type="button" role="tab" id="tabbtn-connect" class="tab" data-tab="connect" aria-controls="panel-connect" aria-selected="false" tabindex="-1">Connect <span class="tab-count" id="cnt-prov"></span></button>
      <button type="button" role="tab" id="tabbtn-more" class="tab" data-tab="more" aria-controls="panel-more" aria-selected="false" tabindex="-1">More</button>
      <button type="button" role="tab" id="tabbtn-advanced" class="tab" data-tab="advanced" aria-controls="panel-advanced" aria-selected="false" tabindex="-1">Advanced</button>
    </nav>
  </header>

  <main class="main">
    <div id="alerts" class="alerts" aria-live="polite">
      <div id="alert-offline" class="notice notice-err hidden" role="alert">
        <div class="notice-body">
          <div class="notice-title">Gateway offline</div>
          <div class="notice-text" id="alert-offline-msg">Cannot reach the local Liftgate gateway. Start it with <code>liftgate serve</code> or install the background service with <code>./install.sh</code>.</div>
        </div>
        <div class="notice-actions">
          <button type="button" class="btn btn-sm" id="btn-retry-offline">Retry</button>
        </div>
      </div>

      <div id="alert-welcome" class="notice hidden">
        <div class="notice-body">
          <div class="notice-title">Welcome to Liftgate Studio</div>
          <div class="notice-text">Add an API provider (URL &amp; key) or sign in with ChatGPT to use custom models in Antigravity.</div>
        </div>
        <div class="notice-actions">
          <button type="button" class="btn btn-primary btn-sm" id="btn-welcome-connect">Connect</button>
        </div>
      </div>

      <div id="alert-pending" class="notice notice-warn hidden">
        <div class="notice-body">
          <div class="notice-title" id="alert-pending-title">Unsaved changes</div>
          <div class="notice-text" id="alert-pending-text"></div>
        </div>
        <div class="notice-actions">
          <button type="button" class="btn btn-primary btn-sm" id="btn-pending-apply">Apply now</button>
        </div>
      </div>

      <div id="alert-restart" class="notice hidden" role="status">
        <div class="notice-body">
          <div class="notice-title">Antigravity settings updated</div>
          <div class="notice-text" id="alert-restart-text">If new or changed models do not appear in the model picker, restart Antigravity (IDE or Desktop App).</div>
        </div>
        <div class="notice-actions">
          <button type="button" class="icon-btn sm" id="btn-dismiss-restart" title="Dismiss" aria-label="Dismiss restart hint">
            <svg class="icon" viewBox="0 0 16 16" aria-hidden="true"><path d="M4 4l8 8M12 4l-8 8"/></svg>
          </button>
        </div>
      </div>
    </div>

    <!-- TAB 1: MODELS -->
    <section class="panel active" id="panel-models" role="tabpanel" aria-labelledby="tabbtn-models">
      <div class="catalog-tools">
        <label class="search">
          <svg class="icon" viewBox="0 0 16 16" aria-hidden="true"><circle cx="7" cy="7" r="4.25"/><path d="m10.25 10.25 3.25 3.25"/></svg>
          <input type="search" id="model-search" placeholder="Search models or providers…" aria-label="Search models or providers" autocomplete="off" />
        </label>
        <span class="catalog-count" id="catalog-count" aria-live="polite"></span>
        <button type="button" class="btn btn-sm" id="btn-connect-models">+ Connect</button>
      </div>
      <div class="card card-flush hidden" id="models-catalog"></div>
    </section>

    <!-- TAB 2: USAGE -->
    <section class="panel" id="panel-usage" role="tabpanel" aria-labelledby="tabbtn-usage">
      <div class="meta-line">
        <span>Gateway <code id="meta-endpoint">127.0.0.1:24180</code> · <strong id="meta-inflight">0</strong> active · up <strong id="meta-uptime">0s</strong></span>
        <div style="display:flex;align-items:center;gap:6px;">
          <button type="button" class="ghost-btn sm hidden" id="btn-refresh-quota" title="Fetch live ChatGPT quota for all connected accounts">Refresh quota</button>
          <button type="button" class="ghost-btn sm" id="btn-reset-breakers">Reset breakers</button>
          <button type="button" class="ghost-btn sm" id="btn-reset-metrics">Clear metrics</button>
        </div>
      </div>

      <div class="kpi-strip">
        <div class="kpi-cell">
          <div class="kl">Requests</div>
          <div class="kv" id="k-req">—</div>
          <div class="ks" id="k-err">—</div>
        </div>
        <div class="kpi-cell">
          <div class="kl">Cache hit rate</div>
          <div class="kv ok" id="k-cache">—</div>
          <div class="ks" id="k-ctok">—</div>
        </div>
        <div class="kpi-cell">
          <div class="kl">Average latency</div>
          <div class="kv" id="k-lat">—</div>
          <div class="ks" id="k-ttft">TTFT: —</div>
        </div>
        <div class="kpi-cell">
          <div class="kl">Estimated API value</div>
          <div class="kv" id="k-save">$0.00</div>
          <div class="ks" id="k-csave">Cache saved $0.00</div>
        </div>
      </div>

      <div class="usage-section-head">
        <span class="usage-section-title">Providers (click to expand details)</span>
        <span class="mut" id="usage-prov-summary"></span>
      </div>
      <div class="usage-prov-list" id="usage-providers"></div>

      <div class="card">
        <div class="ch">
          <span class="ch-title">Context window <span class="badge b-gray" id="ctx-mod">Idle</span></span>
          <span class="mono" id="ctx-txt">0 / 1.0M (0%)</span>
        </div>
        <div class="track">
          <div class="fill" id="ctx-bar" style="width:0%"></div>
          <span class="tick" style="left:50%"></span>
          <span class="tick" style="left:80%"></span>
        </div>
      </div>

      <div class="card">
        <div class="ch">
          <span class="ch-title">Traffic &amp; cache share</span>
          <div style="display:flex;align-items:center;gap:10px;flex-wrap:wrap;">
            <div class="legend">
              <span><i class="lg-dot" style="background:var(--by-primary)"></i>Requests</span>
              <span><i class="lg-dot" style="background:var(--by-success)"></i>Cached</span>
              <span><i class="lg-dot" style="background:var(--by-error)"></i>Errors</span>
            </div>
            <div class="segmented" id="chart-range">
              <button type="button" class="seg-btn active" data-range="hourly">24h</button>
              <button type="button" class="seg-btn" data-range="daily">14d</button>
            </div>
          </div>
        </div>
        <div class="chart-wrap" id="chart-wrap"></div>
      </div>
    </section>

    <!-- TAB 3: CONNECT -->
    <section class="panel" id="panel-connect" role="tabpanel" aria-labelledby="tabbtn-connect">
      <div class="card">
        <div class="ch">
          <span class="ch-title" id="connect-api-heading" tabindex="-1">Add API provider</span>
        </div>
        <div class="mut" style="margin-bottom:8px;">Pick a preset or scan local runtimes, then enter its Base URL and API key.</div>
        <div style="display:flex;gap:8px;flex-wrap:wrap;align-items:center;">
          <select id="preset-select" aria-label="API provider preset" style="flex:1;min-width:170px;">
            <option value="openai">OpenAI (Chat Completions)</option>
            <option value="openai-responses">OpenAI (Responses API / GPT-5+)</option>
            <option value="anthropic">Anthropic Messages API (/v1/messages)</option>
            <option value="openrouter">OpenRouter (openrouter.ai/api/v1)</option>
            <option value="deepseek">DeepSeek (api.deepseek.com/v1)</option>
            <option value="groq">Groq (api.groq.com/openai/v1)</option>
            <option value="together">Together AI</option>
            <option value="fireworks">Fireworks AI</option>
            <option value="gemini">Google AI Studio</option>
            <option value="qwen">Qwen / DashScope</option>
            <option value="zai">Z.ai / GLM</option>
            <option value="kimi">Moonshot / Kimi</option>
            <option value="ollama">Ollama (Local :11434)</option>
            <option value="lmstudio">LM Studio (Local :1234)</option>
          </select>
          <button type="button" class="btn btn-primary btn-sm" id="btn-add-provider">Add provider</button>
          <button type="button" class="btn btn-sm" id="btn-detect-local" title="Scan for local Ollama, LM Studio, vLLM, or llama.cpp">Detect local</button>
        </div>
      </div>

      <div class="card">
        <div class="ch">
          <span class="ch-title">ChatGPT Sign-in <span class="badge b-gray" id="chatgpt-pool-ready">0/0 ready</span></span>
        </div>
        <div class="mut" style="margin-bottom:8px;">Sign in with your ChatGPT plan (separate from OpenAI API keys). Enabled accounts rotate automatically on rate limits.</div>
        <div style="display:flex;gap:6px;flex-wrap:wrap;margin-bottom:8px;">
          <button type="button" class="btn btn-sm" id="btn-chatgpt-signin" aria-label="Sign in to ChatGPT account">+ Add account</button>
          <button type="button" class="btn btn-sm" id="btn-chatgpt-import-codex" title="Import an existing Codex CLI login from ~/.codex/auth.json">Import ~/.codex</button>
          <button type="button" class="btn btn-primary btn-sm" id="btn-chatgpt-models">Fetch &amp; add models</button>
          <button type="button" class="btn btn-sm hidden" id="btn-chatgpt-reset-cooldowns" title="Clear all account cooldowns">Reset cooldowns</button>
        </div>
        <div id="chatgpt-signin-url" class="signin-bar hidden">
          <span>Waiting for browser sign-in…</span>
          <a id="chatgpt-signin-link" href="#" target="_blank" rel="noopener">Open login URL</a>
          <button type="button" class="btn btn-sm" id="btn-chatgpt-copy-url">Copy URL</button>
          <button type="button" class="btn btn-sm btn-danger" id="btn-chatgpt-cancel">Cancel</button>
        </div>
        <div id="chatgpt-accounts" class="mut">Checking ChatGPT accounts…</div>
        <details class="disclosure" id="chatgpt-options-details">
          <summary>OAuth mode &amp; pool strategy</summary>
          <div class="disclosure-body grid-2">
            <div class="field">
              <label for="chatgpt-auth-mode">OAuth mode</label>
              <select id="chatgpt-auth-mode" aria-label="ChatGPT OAuth mode">
                <option value="codex" selected>Codex OAuth (Free/Plus/Pro)</option>
                <option value="siwc">SIWC (sharing beta)</option>
              </select>
            </div>
            <div class="field">
              <label for="chatgpt-pool-strategy">Pool rotation strategy</label>
              <select id="chatgpt-pool-strategy" aria-label="Account rotation strategy">
                <option value="fill-first">Fill first</option>
                <option value="round-robin">Round-robin</option>
              </select>
            </div>
            <div class="field hidden" id="chatgpt-sticky-wrap">
              <label for="chatgpt-pool-sticky">Sticky requests per account</label>
              <input type="number" id="chatgpt-pool-sticky" min="1" max="50" value="3" title="Consecutive requests per account before rotating" />
            </div>
          </div>
          <div class="toggle-row" style="margin-top:8px;">
            <div><div class="toggle-label">Wake idle accounts</div><div class="mut">The 5-hour window only starts at an account's first request. When an account's window is unused, send one tiny request so its reset countdown starts now. Checked every 5 minutes.</div></div>
            <label class="switch"><input type="checkbox" id="chatgpt-pool-wake" aria-label="Wake idle accounts" /><span class="switch-track" aria-hidden="true"></span></label>
          </div>
          <div class="field" style="margin-top:8px;">
            <label for="chatgpt-pool-wake-model">Wake-up model</label>
            <select id="chatgpt-pool-wake-model" aria-label="Model used for wake-up requests" title="Smaller models use less of the plan's quota"></select>
          </div>
          <div style="margin-top:6px;"><button type="button" class="btn btn-sm" id="btn-chatgpt-wake-now" title="Wake every account whose 5-hour window is unused">Wake idle accounts now</button></div>
        </details>
      </div>

      <div id="providers-list"></div>
    </section>

    <!-- TAB 4: MORE (Activity, Routing, Integration) -->
    <section class="panel" id="panel-more" role="tabpanel" aria-labelledby="tabbtn-more">
      <nav class="subnav" id="more-tabs" role="tablist" aria-label="More views">
        <button type="button" role="tab" id="subbtn-activity" class="subtab active" data-sub="activity" aria-controls="sub-activity" aria-selected="true">Activity <span class="tab-count" id="cnt-reqs"></span></button>
        <button type="button" role="tab" id="subbtn-routing" class="subtab" data-sub="routing" aria-controls="sub-routing" aria-selected="false" tabindex="-1">Routing</button>
        <button type="button" role="tab" id="subbtn-integration" class="subtab" data-sub="integration" aria-controls="sub-integration" aria-selected="false" tabindex="-1">Integration</button>
      </nav>

      <!-- SUBVIEW 1: ACTIVITY (Feed) -->
      <div class="subview active" id="sub-activity" role="tabpanel" aria-labelledby="subbtn-activity">
        <div class="toolbar">
          <div class="segmented" id="feed-qf">
            <button type="button" class="seg-btn active" data-q="">All</button>
            <button type="button" class="seg-btn" data-q="err">Errors</button>
            <button type="button" class="seg-btn" data-q="cached">Cached</button>
            <button type="button" class="seg-btn" data-q="reroute">Rerouted</button>
          </div>
          <label class="search" style="max-width:240px;">
            <svg class="icon" viewBox="0 0 16 16" aria-hidden="true"><circle cx="7" cy="7" r="4.25"/><path d="m10.25 10.25 3.25 3.25"/></svg>
            <input type="search" id="feed-search" placeholder="Filter model, route, status…" aria-label="Filter request activity" autocomplete="off" />
          </label>
        </div>
        <div class="card" style="padding:4px 16px;">
          <div class="list-rows" id="feed-list"></div>
        </div>
      </div>

      <!-- SUBVIEW 3: ROUTING -->
      <div class="subview" id="sub-routing" role="tabpanel" aria-labelledby="subbtn-routing">
        <div class="pipe-strip">
          <button type="button" class="pipe-node" data-jump="rt-bg-guard" title="Jump to the background request guard">Background guard</button><span aria-hidden="true">›</span>
          <button type="button" class="pipe-node" data-jump="rt-default" title="Jump to the default model (requests for a model you selected go straight to it)">Direct lookup</button><span aria-hidden="true">›</span>
          <button type="button" class="pipe-node" data-jump="rt-flash" title="Jump to the Flash / Pro tier map">Tier map</button><span aria-hidden="true">›</span>
          <button type="button" class="pipe-node" data-jump="rt-mm-route" title="Jump to multimodal auto-route">Multimodal reroute</button><span aria-hidden="true">›</span>
          <button type="button" class="pipe-node" data-jump="rt-fallback-order" title="Jump to the fallback order">Fallback</button>
        </div>

        <div class="card">
          <div class="ch"><span class="ch-title">Smart routing</span></div>
          <div class="grid-2">
            <div class="field"><label for="rt-default">Default model</label><select id="rt-default"></select></div>
            <div class="field"><label for="rt-flash">Flash tier (fast)</label><select id="rt-flash"></select></div>
            <div class="field"><label for="rt-flash-lite">Flash Lite tier</label><select id="rt-flash-lite"></select></div>
            <div class="field"><label for="rt-pro">Pro tier (deep reasoning)</label><select id="rt-pro"></select></div>
          </div>
          <div class="divider"></div>
          <div class="toggle-row">
            <div><div class="toggle-label">Background request guard</div><div class="mut">Route title and summary utility calls to fast model</div></div>
            <label class="switch"><input type="checkbox" id="rt-bg-guard" aria-label="Background request guard" /><span class="switch-track" aria-hidden="true"></span></label>
          </div>
          <div class="grid-2" style="margin-top:8px;">
            <div class="field"><label for="rt-bg-model">Background model</label><select id="rt-bg-model"></select></div>
            <div class="field"><label for="rt-bg-effort">Background effort</label>
              <select id="rt-bg-effort"><option value="minimal">minimal</option><option value="low">low</option><option value="medium">medium</option></select>
            </div>
          </div>
          <div class="divider"></div>
          <div class="toggle-row">
            <div><div class="toggle-label">Multimodal auto-route</div><div class="mut">Promote image or video requests to a capable model</div></div>
            <label class="switch"><input type="checkbox" id="rt-mm-route" aria-label="Multimodal auto-route" /><span class="switch-track" aria-hidden="true"></span></label>
          </div>
          <div class="grid-1" style="margin-top:8px;">
            <div class="field"><label for="rt-mm-model">Multimodal target model</label><select id="rt-mm-model"></select></div>
            <div class="field"><label for="rt-fallback-order">Fallback order (one <code>provider/model</code> per line)</label><textarea id="rt-fallback-order" rows="3"></textarea></div>
          </div>
          <div class="divider"></div>
          <div class="toggle-row">
            <div class="toggle-label">Automatic fallback on 429 / 5xx</div>
            <label class="switch"><input type="checkbox" id="rt-fallback-enabled" aria-label="Automatic fallback on 429 or 5xx" /><span class="switch-track" aria-hidden="true"></span></label>
          </div>
          <div class="toggle-row">
            <div><div class="toggle-label">Anthropic prompt cache control</div><div class="mut">Sliding ephemeral breakpoints for Liftgate models only. Native Google/Claude/GPT caching is never touched.</div></div>
            <label class="switch"><input type="checkbox" id="rt-prompt-cache" aria-label="Anthropic prompt cache control" /><span class="switch-track" aria-hidden="true"></span></label>
          </div>
        </div>

        <div class="card">
          <div class="ch"><span class="ch-title">Guardrails &amp; network</span></div>
          <div class="grid-2">
            <div class="field"><label for="gd-rpm">Max requests / min</label><input type="number" id="gd-rpm" min="0" max="10000" /></div>
            <div class="field"><label for="gd-concurrent">Max concurrent requests</label><input type="number" id="gd-concurrent" min="1" max="128" /></div>
            <div class="field"><label for="gd-breaker-limit">Breaker failure limit</label><input type="number" id="gd-breaker-limit" min="1" max="50" /></div>
            <div class="field"><label for="gd-breaker-cooldown">Cooldown (seconds)</label><input type="number" id="gd-breaker-cooldown" min="5" max="600" /></div>
            <div class="field"><label for="gd-retries">Retries (0–5)</label><input type="number" id="gd-retries" min="0" max="5" /></div>
            <div class="field"><label for="srv-port">Listen port (restart required)</label><input type="number" id="srv-port" min="1024" max="65535" /></div>
          </div>
          <div class="divider"></div>
          <div class="toggle-row">
            <div><div class="toggle-label">Allow private LAN HTTP upstreams</div><div class="mut">Enable for self-hosted Ollama / vLLM on local LAN IPs</div></div>
            <label class="switch"><input type="checkbox" id="srv-allow-lan" aria-label="Allow private LAN HTTP upstreams" /><span class="switch-track" aria-hidden="true"></span></label>
          </div>
        </div>
      </div>

      <!-- SUBVIEW 4: INTEGRATION (Antigravity Sync) -->
      <div class="subview" id="sub-integration" role="tabpanel" aria-labelledby="subbtn-integration">
        <div class="card">
          <div class="ch"><span class="ch-title">Antigravity integration</span></div>
          <div id="sync-status-box" style="margin-bottom:12px;">Checking…</div>
          <div class="grid-1">
            <div class="field"><label for="agy-settings-path">CLI settings.json path</label><input type="text" id="agy-settings-path" placeholder="~/.gemini/antigravity-cli/settings.json" /></div>
            <div class="field"><label for="agy-ide-settings-path">IDE settings.json path (auto-detected)</label><input type="text" id="agy-ide-settings-path" placeholder="~/.config/Antigravity IDE/User/settings.json" /></div>
            <div class="field"><label for="agy-prefix">Display label prefix (optional)</label><input type="text" id="agy-prefix" placeholder="Leave blank for clean names" /></div>
          </div>
          <div style="display:flex;gap:8px;flex-wrap:wrap;margin-top:12px;">
            <button type="button" class="btn btn-primary btn-sm" id="btn-agy-apply">Apply integration</button>
            <button type="button" class="btn btn-danger btn-sm" id="btn-agy-remove">Remove integration</button>
          </div>
        </div>

        <div class="card">
          <div class="ch">
            <span class="ch-title">Generated settings.json snippet</span>
            <button type="button" class="btn btn-sm" id="btn-copy-snippet">Copy JSON</button>
          </div>
          <pre id="agy-snippet">{}</pre>
        </div>
      </div>
    </section>
    <section class="panel" id="panel-advanced" role="tabpanel" aria-labelledby="tabbtn-advanced">
      <div class="card">
        <div class="ch"><span class="ch-title">Orchestrator mode</span></div>
        <div class="toggle-row">
          <div><div class="toggle-label">Unlock Orchestrator mode (free tiers)</div><div class="mut">Injects the tier-gated Orchestrator selector so accounts whose catalog lacks it can run Orchestrator/Executor on Liftgate models, defaulting both slots to your Liftgate models. Restart Antigravity after applying.</div></div>
          <label class="switch"><input type="checkbox" id="agy-unlock-orch" aria-label="Unlock Orchestrator mode" /><span class="switch-track" aria-hidden="true"></span></label>
        </div>
      </div>
      <div class="card">
        <div class="ch"><span class="ch-title">Remove Liftgate Studio</span></div>
        <div class="mut" id="plugin-remove-note">Removes this plugin (Studio panel, MCP server, rules and skill) from Antigravity. The gateway, your providers and the Antigravity routing stay; reinstall the plugin any time with <code>liftgate install-plugin</code>. To remove Liftgate completely, run its uninstall script instead.</div>
        <div style="margin-top:8px; display:flex; gap:8px; align-items:center;">
          <button type="button" class="btn btn-sm btn-danger" id="btn-plugin-remove">Remove plugin from Antigravity</button>
          <button type="button" class="btn btn-sm hidden" id="btn-plugin-remove-cancel">Keep the plugin</button>
          <span class="badge b-warn hidden" id="plugin-remove-pending">Removal pending: close Antigravity to finish</span>
        </div>
      </div>
    </section>
  </main>
</div>

<div class="toasts" id="toasts" role="status" aria-live="polite" aria-atomic="false"></div>

<script>
const THEME_KEY = 'liftgate-sidecar-theme';

const state = {
  tab: 'models',
  subview: 'activity',
  modelSearch: '',
  chartRange: 'hourly',
  overview: null,
  config: null,
  offline: false,
  offlineError: '',
  dirty: false,
  savingConfig: false,
  savingModelKey: '',
  restartHintVisible: false,
  restartHintText: '',
  openSettings: {},      // provider ID -> provider drawer open
  openProvAdvanced: {},  // provider ID -> <details> dialect/headers open
  openModel: {},         // provider ID::model ID -> <details> model parameters open
  openUsageProv: {},     // provider ID -> Usage <details> card open
  chatgptUsage: null,    // map of accountId -> ChatGPTAccountUsage
  chatgptUsageLoading: false,
  chatgptUsageError: '',
  chatgptUsageFetchedAt: 0,
  discovered: {},        // provider ID -> { models: [], filter: '' }
  modelTest: {},         // provider ID::model ID -> { ok, ms, err }
  feedQF: '',
  feedSearch: '',
  lastProvidersSig: '',
  lastFormSig: '',
};

const $ = (s) => document.querySelector(s);
const $$ = (s) => Array.from(document.querySelectorAll(s));
const fmt = (n) => {
  n = Number(n || 0);
  if (n >= 1e6) return (n / 1e6).toFixed(2) + 'M';
  if (n >= 1e3) return (n / 1e3).toFixed(1) + 'K';
  return String(n);
};
const esc = (s) => String(s ?? '').replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));
const fmtUp = (s) => {
  s = Number(s || 0);
  const h = Math.floor(s / 3600);
  const m = Math.floor((s % 3600) / 60);
  return h ? h + 'h ' + m + 'm' : m ? m + 'm ' + (s % 60) + 's' : s + 's';
};

/* ---------- Host-native theme sync ---------- */
function getThemeOverride() {
  try {
    const v = localStorage.getItem(THEME_KEY);
    return (v === 'light' || v === 'dark') ? v : '';
  } catch {
    return '';
  }
}

function detectHostTheme() {
  const hostBg = getComputedStyle(document.documentElement).getPropertyValue('--background').trim();
  if (!hostBg) {
    return (window.matchMedia && window.matchMedia('(prefers-color-scheme: dark)').matches) ? 'dark' : 'light';
  }
  const probe = document.createElement('span');
  probe.style.cssText = 'position:absolute;visibility:hidden;pointer-events:none;color:var(--background, #f7f7f8)';
  document.documentElement.appendChild(probe);
  const c = getComputedStyle(probe).color;
  probe.remove();
  const nums = (c.match(/[\\d.]+/g) || []).map(Number);
  if (nums.length < 3) return 'light';
  const scale = c.startsWith('color(') ? 1 : 255;
  const r = nums[0] / scale;
  const g = nums[1] / scale;
  const b = nums[2] / scale;
  const lum = 0.2126 * r + 0.7152 * g + 0.0722 * b;
  return lum < 0.5 ? 'dark' : 'light';
}

function updateThemeButton(override, resolved) {
  const btn = $('#btn-theme');
  if (!btn) return;
  btn.classList.toggle('active', !!override);
  const msg = override
    ? ('Theme override: ' + override + ' (click to follow host)')
    : ('Theme: following host (' + resolved + ') — click to override');
  btn.title = msg;
  btn.setAttribute('aria-label', msg);
}

function syncTheme() {
  const override = getThemeOverride();
  const root = document.documentElement;
  if (override) {
    root.dataset.themeOverride = override;
    root.dataset.theme = override;
  } else {
    delete root.dataset.themeOverride;
    const next = detectHostTheme();
    if (root.dataset.theme !== next) root.dataset.theme = next;
  }
  updateThemeButton(override, root.dataset.theme || 'light');
}

function toggleThemeOverride() {
  const override = getThemeOverride();
  const hostTheme = detectHostTheme();
  try {
    if (override) {
      localStorage.removeItem(THEME_KEY);
    } else {
      localStorage.setItem(THEME_KEY, hostTheme === 'dark' ? 'light' : 'dark');
    }
  } catch { /* ignore storage errors */ }
  syncTheme();
}

/* ---------- Feedback & Dirty State ---------- */
function toast(msg, kind = 'ok') {
  const el = document.createElement('div');
  el.className = 'toast ' + kind;
  el.setAttribute('role', kind === 'err' ? 'alert' : 'status');
  el.textContent = msg;
  $('#toasts').appendChild(el);
  setTimeout(() => el.remove(), 4200);
}

// window.confirm() returns false without showing anything inside
// Antigravity's sandboxed side pane, so ask with an in-page dialog instead.
function confirmDialog(message, okLabel = 'Remove') {
  return new Promise((resolve) => {
    const prevFocus = document.activeElement;
    const wrap = document.createElement('div');
    wrap.className = 'confirm-backdrop';
    wrap.innerHTML = '<div class="confirm-box" role="alertdialog" aria-modal="true"><p></p>'
      + '<div class="confirm-actions"><button type="button" class="btn btn-sm" data-r="0">Cancel</button>'
      + '<button type="button" class="btn btn-danger btn-sm" data-r="1"></button></div></div>';
    wrap.querySelector('p').textContent = message;
    wrap.querySelector('[data-r="1"]').textContent = okLabel;
    const done = (ok) => {
      document.removeEventListener('keydown', onKey, true);
      wrap.remove();
      if (prevFocus && prevFocus.focus) prevFocus.focus();
      resolve(ok);
    };
    const onKey = (e) => {
      if (e.key === 'Escape') { e.preventDefault(); done(false); }
    };
    wrap.addEventListener('click', (e) => {
      if (e.target === wrap) return done(false);
      const r = e.target.closest('[data-r]');
      if (r) done(r.dataset.r === '1');
    });
    document.addEventListener('keydown', onKey, true);
    document.body.appendChild(wrap);
    wrap.querySelector('[data-r="0"]').focus();
  });
}

// navigator.clipboard is often denied in the sandboxed pane; fall back to a
// hidden textarea + execCommand('copy').
async function copyText(text) {
  try {
    await navigator.clipboard.writeText(text);
    return true;
  } catch {
    const ta = document.createElement('textarea');
    ta.value = text;
    ta.setAttribute('readonly', '');
    ta.style.cssText = 'position:fixed;left:-9999px;top:0;opacity:0';
    document.body.appendChild(ta);
    ta.select();
    let ok = false;
    try { ok = document.execCommand('copy'); } catch { ok = false; }
    ta.remove();
    return ok;
  }
}

function extractSettingsChanged(res) {
  return Boolean(res && (res.settingsChanged === true || res.antigravity?.settingsChanged === true));
}

function showRestartHint(text) {
  state.restartHintVisible = true;
  state.restartHintText = text || 'If new or changed models do not appear in the model picker, restart Antigravity (IDE or Desktop App).';
  renderHeaderAndAlerts();
}

function dismissRestartHint() {
  state.restartHintVisible = false;
  renderHeaderAndAlerts();
}

function markDirty(v = true, rerenderCatalog = true) {
  state.dirty = v;
  const saveBtn = $('#btn-save');
  if (saveBtn) {
    saveBtn.classList.toggle('hidden', !v);
    saveBtn.setAttribute('aria-label', v ? 'Save and apply pending configuration changes' : 'Configuration saved');
  }
  renderHeaderAndAlerts();
  if (rerenderCatalog) renderModelCatalog();
}

/* ---------- API Client ---------- */
async function api(path, method = 'GET', body) {
  const opts = {
    method,
    headers: { 'Content-Type': 'application/json' },
    body: body !== undefined ? JSON.stringify(body) : undefined,
  };
  let res;
  if (window.sidecar && typeof window.sidecar.fetch === 'function') {
    res = await window.sidecar.fetch(path, opts);
  } else {
    const tok = new URLSearchParams(location.search).get('token');
    const sep = path.includes('?') ? '&' : '?';
    res = await fetch(path + (tok ? sep + 'token=' + encodeURIComponent(tok) : ''), opts);
  }
  const data = await res.json().catch(() => ({}));
  if (!res.ok || data.offline) {
    const err = new Error(data.error || ('HTTP ' + res.status));
    err.status = res.status;
    err.data = data;
    err.offline = !!(data.offline || res.status === 503);
    throw err;
  }
  return data;
}

async function loadAll(preserveDraft = false) {
  try {
    const skipConfig = (preserveDraft && (state.dirty || state.savingConfig)) && !!state.config;
    const [ov, cfgRes] = await Promise.all([
      api('/api/overview', 'GET'),
      skipConfig ? Promise.resolve(null) : api('/api/config', 'GET'),
    ]);
    state.offline = false;
    state.offlineError = '';
    state.overview = ov;
    if (cfgRes && cfgRes.config && !state.savingConfig && !(preserveDraft && state.dirty)) {
      state.config = cfgRes.config;
      state.dirty = false;
      $('#btn-save')?.classList.add('hidden');
    }
    renderAll(preserveDraft);
  } catch (err) {
    state.offline = true;
    state.offlineError = err.message || 'Gateway unreachable';
    renderHeaderAndAlerts();
    if (!preserveDraft) toast(err.message, 'err');
  }
}

/* ---------- Header Status & Actionable Alerts ---------- */
function getPendingSyncSummary() {
  const provs = state.config?.providers || [];
  const agy = state.overview?.antigravity || {};
  if (!provs.length) return { pending: false, detail: '' };
  const pendingCount = (agy.pendingKeys || []).length;
  // Windows keeps a CLOUD_CODE_URL the user set; Apply cannot change that.
  const hookOk = agy.desktopHook?.installed || agy.desktopHook?.routing === 'custom';
  const idePending = !!(agy.ide?.installed && !agy.ide?.inSync);
  if (pendingCount === 0 && hookOk && !idePending) return { pending: false, detail: '' };
  const parts = [];
  if (pendingCount > 0) parts.push(pendingCount + ' model' + (pendingCount === 1 ? '' : 's') + ' pending sync');
  if (idePending) parts.push('IDE settings pending sync');
  if (!hookOk) parts.push('desktop hook inactive');
  return {
    pending: true,
    detail: parts.length ? (parts.join(' · ') + '. Apply to update Antigravity.') : 'Antigravity integration needs to be applied.',
  };
}

function renderHeaderAndAlerts() {
  const pill = $('#status-pill');
  const label = $('#status-label');
  const ov = state.overview;
  const ep = (ov?.endpoint || '').replace(/^https?:\\/\\//, '') || '127.0.0.1:24180';
  const syncInfo = getPendingSyncSummary();

  if (state.offline) {
    pill.className = 'live is-off';
    label.textContent = 'Offline';
    pill.title = 'Gateway offline (' + ep + '): ' + (state.offlineError || 'unreachable');
  } else if (!ov) {
    pill.className = 'live';
    label.textContent = 'Connecting';
    pill.title = 'Connecting to gateway (' + ep + ')…';
  } else if (state.dirty || syncInfo.pending) {
    pill.className = 'live is-warn';
    label.textContent = 'Needs apply';
    pill.title = state.dirty
      ? 'Unsaved configuration draft · ' + ep
      : (syncInfo.detail + ' · ' + ep);
  } else {
    pill.className = 'live is-live';
    const inFlight = Number(ov.inFlight || 0);
    label.textContent = inFlight > 0 ? ('Live · ' + inFlight + ' active') : 'Live';
    pill.title = 'Gateway ' + ep + ' · ' + inFlight + ' active · up ' + fmtUp(ov.uptimeSec);
  }

  const saveBtn = $('#btn-save');
  if (saveBtn) saveBtn.classList.toggle('hidden', !state.dirty || state.offline);

  const offEl = $('#alert-offline');
  const welEl = $('#alert-welcome');
  const penEl = $('#alert-pending');
  const rstEl = $('#alert-restart');

  if (state.offline) {
    offEl.classList.remove('hidden');
    const detail = state.offlineError ? (' (' + state.offlineError + ')') : '';
    $('#alert-offline-msg').innerHTML =
      'Cannot reach the local Liftgate gateway' + esc(detail) + '. Start it with <code>liftgate serve</code> or install the service with <code>./install.sh</code>.';
    welEl.classList.add('hidden');
    penEl.classList.add('hidden');
  } else {
    offEl.classList.add('hidden');
    const provs = state.config?.providers || [];
    const showWelcome = !!state.config && provs.length === 0 && state.tab !== 'connect';
    welEl.classList.toggle('hidden', !showWelcome);

    if (state.config && (state.dirty || (provs.length > 0 && syncInfo.pending))) {
      penEl.classList.remove('hidden');
      if (state.dirty) {
        $('#alert-pending-title').textContent = 'Unsaved changes';
        $('#alert-pending-text').textContent = 'Save and apply your changes to update Antigravity.';
        $('#btn-pending-apply').textContent = 'Save & Apply';
      } else {
        $('#alert-pending-title').textContent = 'Antigravity sync pending';
        $('#alert-pending-text').textContent = syncInfo.detail;
        $('#btn-pending-apply').textContent = 'Apply now';
      }
    } else {
      penEl.classList.add('hidden');
    }
  }

  if (state.restartHintVisible) {
    $('#alert-restart-text').textContent = state.restartHintText ||
      'If new or changed models do not appear in the model picker, restart Antigravity (IDE or Desktop App).';
    rstEl.classList.remove('hidden');
  } else {
    rstEl.classList.add('hidden');
  }

  const anyAlert = [offEl, welEl, penEl, rstEl].some((el) => el && !el.classList.contains('hidden'));
  $('#alerts')?.classList.toggle('hidden', !anyAlert);
}

/* ---------- Navigation ---------- */
function setTab(tab, subview) {
  if (tab === 'providers') tab = 'connect';
  if (tab === 'overview') tab = 'usage';
  if (tab === 'feed' || tab === 'routing' || tab === 'sync') {
    const map = { feed: 'activity', routing: 'routing', sync: 'integration' };
    subview = map[tab];
    tab = 'more';
  }
  state.tab = tab;
  $$('#tabs .tab').forEach((btn) => {
    const active = btn.dataset.tab === tab;
    btn.classList.toggle('active', active);
    btn.setAttribute('aria-selected', active ? 'true' : 'false');
    btn.tabIndex = active ? 0 : -1;
  });
  $$('.panel').forEach((p) => p.classList.toggle('active', p.id === 'panel-' + tab));
  if (tab === 'more' && subview) setSubview(subview);
  if (tab === 'usage') maybeLoadChatGPTUsage(false);
  renderHeaderAndAlerts();
}

function setSubview(sub) {
  state.subview = sub;
  $$('#more-tabs .subtab').forEach((btn) => {
    const active = btn.dataset.sub === sub;
    btn.classList.toggle('active', active);
    btn.setAttribute('aria-selected', active ? 'true' : 'false');
    btn.tabIndex = active ? 0 : -1;
  });
  $$('#panel-more .subview').forEach((el) => el.classList.toggle('active', el.id === 'sub-' + sub));
}

function bindTablistKeys(containerSelector, itemSelector, onSelect) {
  const nav = $(containerSelector);
  if (!nav) return;
  nav.addEventListener('keydown', (e) => {
    if (e.key !== 'ArrowLeft' && e.key !== 'ArrowRight' && e.key !== 'Home' && e.key !== 'End') return;
    const tabs = Array.from(nav.querySelectorAll(itemSelector));
    const idx = tabs.indexOf(document.activeElement);
    if (idx < 0) return;
    e.preventDefault();
    let next = idx;
    if (e.key === 'ArrowRight') next = (idx + 1) % tabs.length;
    else if (e.key === 'ArrowLeft') next = (idx - 1 + tabs.length) % tabs.length;
    else if (e.key === 'Home') next = 0;
    else if (e.key === 'End') next = tabs.length - 1;
    tabs[next].focus();
    onSelect(tabs[next]);
  });
}

/* ---------- Render Coordinator ---------- */
function renderPluginRemoval() {
  const pending = !!state.overview?.pluginRemovalPending;
  $('#btn-plugin-remove')?.classList.toggle('hidden', pending);
  $('#btn-plugin-remove-cancel')?.classList.toggle('hidden', !pending);
  $('#plugin-remove-pending')?.classList.toggle('hidden', !pending);
}

function renderAll(isBackgroundPoll = false) {
  renderHeaderAndAlerts();
  if (!state.overview) return;
  const ov = state.overview;
  const ep = (ov.endpoint || '').replace(/^https?:\\/\\//, '') || '127.0.0.1:24180';
  $('#meta-endpoint').textContent = ep;
  $('#meta-inflight').textContent = ov.inFlight ?? 0;
  $('#meta-uptime').textContent = fmtUp(ov.uptimeSec);

  const reqCount = ov.summary?.totalRequests ?? 0;
  const provCount = (state.config?.providers || ov.health || []).length;
  const modelCount = (state.config?.providers || []).reduce((n, p) => n + (p.models || []).length, 0);
  $('#cnt-reqs').textContent = reqCount > 0 ? String(reqCount) : '';
  $('#cnt-prov').textContent = provCount > 0 ? String(provCount) : '';
  $('#cnt-models').textContent = modelCount > 0 ? String(modelCount) : '';

  const catHost = $('#models-catalog');
  const catBusy = state.savingConfig || (isBackgroundPoll && catHost && (catHost.contains(document.activeElement) || !!catHost.querySelector('.cat-test:disabled')));
  if (!catBusy) renderModelCatalog();

  renderUsage();
  renderActivity();
  renderIntegration();
  renderChatGPTAccounts();
  renderPluginRemoval();

  if (!state.dirty && state.config) {
    const provHost = $('#providers-list');
    const provBusy = isBackgroundPoll && provHost && (provHost.contains(document.activeElement) || !!provHost.querySelector('button:disabled'));
    const provSig = JSON.stringify({ p: state.config.providers, a: (ov.chatgptAccounts || []).map((a) => [a.id, a.email, a.status, a.disabled, a.cooldownUntil]) });
    if (!provBusy && (!isBackgroundPoll || provSig !== state.lastProvidersSig)) {
      state.lastProvidersSig = provSig;
      renderProviders();
    }

    const formBusy = isBackgroundPoll && (
      $('#sub-routing')?.contains(document.activeElement) ||
      $('#sub-integration')?.contains(document.activeElement)
    );
    const formSig = JSON.stringify({
      r: state.config.routing,
      g: state.config.guardrails,
      s: state.config.server,
      a: state.config.antigravity,
      m: (state.config.providers || []).map((p) => [p.id, (p.models || []).map((m) => [m.id, m.name])]),
    });
    if (!formBusy && (!isBackgroundPoll || formSig !== state.lastFormSig)) {
      state.lastFormSig = formSig;
      renderRoutingForm();
    }
  }
}

/* ---------- Models Catalog ---------- */
function providerHost(url) {
  try { return new URL(url).host; } catch { return ''; }
}

function providerKindLabel(p) {
  if (p.auth === 'chatgpt-oauth') {
    const accounts = state.overview?.chatgptAccounts || [];
    if (p.accountId) {
      const pinned = accounts.find((a) => a.id === p.accountId);
      return 'ChatGPT OAuth · ' + (pinned ? (pinned.email || pinned.name || pinned.id) : p.accountId);
    }
    const now = Date.now();
    const ready = accounts.filter((a) => !a.disabled && a.status === 'connected' && !(a.cooldownUntil > now)).length;
    return 'ChatGPT OAuth · Pool (' + ready + '/' + accounts.length + ' ready)';
  }
  if (p.auth === 'none') {
    const host = providerHost(p.baseUrl);
    return host ? 'Local · ' + host : 'Local';
  }
  const host = providerHost(p.baseUrl);
  return host ? 'API Key · ' + host : 'API Key';
}

function renderModelCatalog() {
  const host = $('#models-catalog');
  if (!host) return;
  const query = (state.modelSearch || '').trim().toLowerCase();
  const providers = state.config?.providers || [];
  const prefix = state.config?.antigravity?.modelPrefix || '';
  const syncKeys = state.overview?.antigravity?.syncedKeys || [];

  if (!providers.length) {
    $('#catalog-count').textContent = '0 models';
    host.classList.add('hidden');
    host.innerHTML = '';
    return;
  }
  host.classList.remove('hidden');

  let total = 0;
  let configuredTotal = 0;
  const groups = providers.map((p) => {
    configuredTotal += (p.models || []).length;
    const kind = providerKindLabel(p);
    const models = (p.models || []).filter((m) =>
      ((p.name || '') + ' ' + p.id + ' ' + kind + ' ' + m.id + ' ' + (m.name || '') + ' ' + (m.alias || '')).toLowerCase().includes(query)
    );
    if (!models.length) return '';
    total += models.length;
    const rows = models.map((m) => {
      const key = p.id + '::' + m.id;
      const test = state.modelTest[key];
      const displayName = m.name || m.id;
      const showIdCode = !!(m.name && m.name !== m.id);
      const label = prefix + displayName;
      const labelOwners = providers.flatMap((provider) =>
        provider.enabled
          ? (provider.models || []).filter((model) => model.enabled && (prefix + (model.name || model.id)) === label)
          : []
      );
      const currentlySynced = syncKeys.includes(label);
      const willRemoveFromSync = currentlySynced && labelOwners.length === 0;
      const isSavingThis = state.savingConfig && state.savingModelKey === key;

      /* Show only exceptions (omit routine synced-state badges) */
      let statusBadge = '';
      if (isSavingThis) {
        statusBadge = '<span class="badge b-gray">Saving…</span>';
      } else if (!p.enabled) {
        statusBadge = '<span class="badge b-gray">Provider off</span>' +
          (willRemoveFromSync ? '<span class="badge b-warn">Pending</span>' : '');
      } else if (!m.enabled) {
        statusBadge = willRemoveFromSync ? '<span class="badge b-warn">Pending</span>' : '';
      } else if (!state.dirty && labelOwners.length > 1) {
        statusBadge = '<span class="badge b-warn" title="Multiple enabled models share this display name">Duplicate name</span>';
      } else if (state.dirty || !currentlySynced) {
        statusBadge = '<span class="badge b-warn">Pending</span>';
      }

      const testBadge = test
        ? (test.ok
            ? '<span class="m-test-res ok" role="status" aria-live="polite" title="Last test succeeded">✓ ' + (Number(test.ms) || 0) + 'ms</span>'
            : '<span class="badge b-err" role="status" aria-live="polite" title="' + esc(test.err || 'Test failed') + '">Test failed</span>')
        : '';

      const rowDim = (!p.enabled || !m.enabled) ? ' is-dim' : '';
      return '<div class="catalog-row' + rowDim + '">' +
        '<label class="switch">' +
          '<input type="checkbox" class="cat-en" aria-label="Enable ' + esc(displayName) + ' on ' + esc(p.name || p.id) + '" data-p="' + esc(p.id) + '" data-m="' + esc(m.id) + '" ' + (m.enabled ? 'checked' : '') + (state.savingConfig ? ' disabled' : '') + ' />' +
          '<span class="switch-track" aria-hidden="true"></span>' +
        '</label>' +
        '<span class="cat-name">' + esc(displayName) + '</span>' +
        (showIdCode ? '<code>' + esc(m.id) + '</code>' : '') +
        statusBadge + testBadge +
        '<span class="spacer"></span>' +
        '<button type="button" class="ghost-btn sm cat-test" aria-label="Test ' + esc(displayName) + ' on ' + esc(p.name || p.id) + '" data-p="' + esc(p.id) + '" data-m="' + esc(m.id) + '">Test</button>' +
        '<button type="button" class="ghost-btn sm cat-configure" aria-label="Configure provider ' + esc(p.name || p.id) + '" data-p="' + esc(p.id) + '">Configure</button>' +
      '</div>';
    }).join('');
    return '<div class="catalog-group">' +
      '<div class="catalog-group-head">' +
        '<div class="catalog-group-title">' +
          '<span>' + esc(p.name || p.id) + '</span>' +
          '<span class="catalog-group-meta">' + esc(kind) + '</span>' +
          (!p.enabled ? '<span class="badge b-gray">Disabled</span>' : '') +
        '</div>' +
      '</div>' +
      rows +
    '</div>';
  }).join('');

  $('#catalog-count').textContent = total + ' model' + (total === 1 ? '' : 's');
  if (groups) {
    host.innerHTML = groups;
  } else if (configuredTotal === 0) {
    host.innerHTML = '<div class="empty-state"><strong>No models added yet</strong>Add or fetch models for your connected providers in Connect.<div style="margin-top:8px;"><button type="button" class="btn btn-sm" id="catalog-open-connect">Open Connect</button></div></div>';
    const openBtn = $('#catalog-open-connect');
    if (openBtn) openBtn.onclick = () => { setTab('connect'); $('#connect-api-heading')?.focus(); };
  } else {
    host.innerHTML = '<div class="empty-state">No models match this search.</div>';
  }

  host.querySelectorAll('.cat-en').forEach((el) => {
    el.onchange = () => toggleCatalogModel(el.dataset.p, el.dataset.m, el);
  });
  host.querySelectorAll('.cat-configure').forEach((b) => {
    b.onclick = () => {
      const pid = b.dataset.p;
      state.openSettings[pid] = true;
      setTab('connect');
      renderProviders();
      requestAnimationFrame(() => {
        const card = Array.from(document.querySelectorAll('.prov-card')).find((x) => x.dataset.pid === pid);
        if (card) {
          card.scrollIntoView({ behavior: 'smooth', block: 'start' });
          card.classList.remove('target-flash');
          void card.offsetWidth;
          card.classList.add('target-flash');
          const firstInput = card.querySelector('.p-name, .p-url, .p-key');
          if (firstInput) firstInput.focus({ preventScroll: true });
        }
      });
    };
  });
  host.querySelectorAll('.cat-test').forEach((b) => {
    b.onclick = () => {
      const p = providers.find((x) => x.id === b.dataset.p);
      if (p) runProbe(p, b.dataset.m, b);
    };
  });
}

async function toggleCatalogModel(pid, mid, checkboxEl) {
  if (!state.config || state.savingConfig) return;
  const p = (state.config.providers || []).find((x) => x.id === pid);
  const m = p && (p.models || []).find((x) => x.id === mid);
  if (!m) return;

  const key = pid + '::' + mid;
  const displayName = m.name || m.id;
  const prevEnabled = !!m.enabled;
  const nextEnabled = !!checkboxEl.checked;

  collectRoutingAndSync();
  m.enabled = nextEnabled;
  state.savingConfig = true;
  state.savingModelKey = key;
  checkboxEl.disabled = true;
  renderModelCatalog();

  try {
    const res = await api('/api/config', 'PUT', state.config);
    state.config = res.config || state.config;
    if (res.antigravity) {
      state.overview = { ...(state.overview || {}), antigravity: res.antigravity };
    }
    state.savingConfig = false;
    state.savingModelKey = '';
    markDirty(false, false);

    const changed = extractSettingsChanged(res);
    if (res.syncError) {
      toast('Saved ' + displayName + ', but sync note: ' + res.syncError, 'err');
    } else if (changed) {
      showRestartHint('Antigravity settings updated. If new or changed models do not appear in the model picker, restart Antigravity (IDE or Desktop App).');
      toast('Applied ' + displayName + '. Restart Antigravity if it does not appear.');
    } else {
      toast('Applied ' + displayName + '.');
    }

    await loadAll(false);
    renderProviders();
  } catch (err) {
    /* Rollback checkbox + model state and mark dirty on failure */
    m.enabled = prevEnabled;
    checkboxEl.checked = prevEnabled;
    state.savingConfig = false;
    state.savingModelKey = '';
    if (err.offline) {
      state.offline = true;
      state.offlineError = err.message || 'Gateway unreachable';
    }
    markDirty(true, false);
    renderModelCatalog();
    renderProviders();
    toast('Failed to apply ' + displayName + ': ' + err.message, 'err');
  } finally {
    const ref = Array.from(document.querySelectorAll('#models-catalog .cat-en')).find(
      (x) => x.dataset.p === pid && x.dataset.m === mid
    );
    if (ref) ref.focus();
  }
}

/* ---------- Usage (Per-Provider & ChatGPT Per-Account Quota) ---------- */
function fmtResetIn(iso) {
  if (!iso) return '';
  const ts = Date.parse(iso);
  if (!Number.isFinite(ts)) return '';
  const diffSec = Math.max(0, Math.round((ts - Date.now()) / 1000));
  if (diffSec === 0) return 'resets soon';
  const d = Math.floor(diffSec / 86400);
  const h = Math.floor((diffSec % 86400) / 3600);
  const m = Math.floor((diffSec % 3600) / 60);
  if (d > 0) return 'resets in ' + d + 'd ' + h + 'h';
  if (h > 0) return 'resets in ' + h + 'h ' + m + 'm';
  return 'resets in ' + Math.max(1, m) + 'm';
}

function fmtRelativeTime(iso) {
  if (!iso) return 'never';
  const ts = Date.parse(iso);
  if (!Number.isFinite(ts)) return '';
  const diffSec = Math.max(0, Math.round((Date.now() - ts) / 1000));
  if (diffSec < 60) return diffSec + 's ago';
  if (diffSec < 3600) return Math.floor(diffSec / 60) + 'm ago';
  if (diffSec < 86400) return Math.floor(diffSec / 3600) + 'h ago';
  return Math.floor(diffSec / 86400) + 'd ago';
}

function maybeLoadChatGPTUsage(force = false) {
  const accounts = state.overview?.chatgptAccounts || [];
  if (!accounts.length || state.offline || state.chatgptUsageLoading) return;
  const stale = !state.chatgptUsageFetchedAt || (Date.now() - state.chatgptUsageFetchedAt) > 60000;
  if (!force && !stale) return;
  loadChatGPTUsage(force);
}

async function loadChatGPTUsage(force = false) {
  if (state.chatgptUsageLoading) return;
  state.chatgptUsageLoading = true;
  state.chatgptUsageError = '';
  const btn = $('#btn-refresh-quota');
  if (btn) { btn.disabled = true; btn.textContent = 'Refreshing…'; }
  renderProviderUsageCards();
  try {
    const res = await api('/api/chatgpt/usage', 'POST', { force: !!force });
    const map = {};
    (res.accounts || []).forEach((u) => {
      if (u && u.accountId) map[u.accountId] = u;
    });
    state.chatgptUsage = map;
    state.chatgptUsageFetchedAt = Date.now();
    if (force) toast('Refreshed ChatGPT account quotas.');
  } catch (err) {
    state.chatgptUsageError = err.message || 'Quota check failed';
    if (force) toast('Quota check failed: ' + state.chatgptUsageError, 'err');
  } finally {
    state.chatgptUsageLoading = false;
    if (btn) { btn.disabled = false; btn.textContent = 'Refresh quota'; }
    renderProviderUsageCards();
  }
}

function fmtWindowLabel(fallbackLabel, win) {
  const sec = Number(win?.windowSeconds || 0);
  if (!sec) return fallbackLabel;
  if (sec >= 2419200 && sec <= 2764800) return 'Monthly (' + Math.round(sec / 86400) + 'd)';
  if (sec === 604800) return 'Weekly (7d)';
  if (sec >= 86400) return Math.round(sec / 86400) + 'd window';
  if (sec >= 3600) return Math.round(sec / 3600) + 'h Session';
  return fallbackLabel;
}

function fmtWindowShort(win) {
  const sec = Number(win?.windowSeconds || 0);
  if (!sec) return 'Quota';
  if (sec >= 86400) return Math.round(sec / 86400) + 'd';
  if (sec >= 3600) return Math.round(sec / 3600) + 'h';
  return Math.max(1, Math.round(sec / 60)) + 'm';
}

function renderQuotaWindow(label, win) {
  if (!win) return '';
  const rem = Math.max(0, Math.min(100, Number(win.remainingPct ?? (100 - Number(win.usedPct || 0)))));
  const used = Math.max(0, Math.min(100, Number(win.usedPct ?? (100 - rem))));
  const fillCls = rem <= 15 ? ' err' : rem <= 40 ? ' warn' : '';
  const resetTxt = fmtResetIn(win.resetAt);
  return '<div class="quota-item">' +
    '<div class="quota-row">' +
      '<span class="quota-label">' + esc(label) + '</span>' +
      '<span class="quota-val">' + rem.toFixed(0) + '% left</span>' +
    '</div>' +
    '<div class="quota-track" role="progressbar" aria-label="' + esc(label) + '" aria-valuenow="' + Math.round(rem) + '" aria-valuemin="0" aria-valuemax="100">' +
      '<div class="quota-fill' + fillCls + '" style="width:' + rem.toFixed(1) + '%"></div>' +
    '</div>' +
    '<div class="quota-meta">' + used.toFixed(0) + '% used' + (resetTxt ? ' · ' + esc(resetTxt) : '') + '</div>' +
  '</div>';
}

function renderChatGPTQuotaSection(providerId) {
  const accounts = state.overview?.chatgptAccounts || [];
  const pool = state.overview?.chatgptPool || { strategy: 'fill-first', stickyLimit: 3 };
  const byAcct = state.overview?.summary?.byAccount || [];
  const acctStatsMap = {};
  byAcct.forEach((a) => {
    if (a.providerId === providerId || !providerId) acctStatsMap[a.accountId] = a;
  });
  const now = Date.now();
  const usageMap = state.chatgptUsage || {};
  const fetchedNote = state.chatgptUsageLoading
    ? 'Checking live quotas…'
    : state.chatgptUsageFetchedAt
      ? 'Updated ' + fmtRelativeTime(new Date(state.chatgptUsageFetchedAt).toISOString())
      : 'Click Refresh quota for live 5h/weekly limits';

  if (!accounts.length) {
    return '<div class="mut">No ChatGPT accounts connected yet. Open <strong>Connect</strong> to sign in.</div>';
  }

  const cards = accounts.map((a) => {
    const q = usageMap[a.id];
    const st = acctStatsMap[a.id];
    const cooling = a.cooldownUntil > now;
    const plan = q?.planType || a.planType || '';
    let statusBadge;
    if (a.disabled) statusBadge = '<span class="badge b-gray">Disabled</span>';
    else if (a.status === 'reauth_required') statusBadge = '<span class="badge b-err">Re-auth needed</span>';
    else if (q?.limitReached) statusBadge = '<span class="badge b-err">Limit reached</span>';
    else if (cooling) statusBadge = '<span class="badge b-warn" data-cooldown-until="' + (Number(a.cooldownUntil) || 0) + '" title="' + esc(a.cooldownReason || 'rate limited') + '">Cooldown ' + fmtCooldown(a.cooldownUntil - now) + '</span>';
    else statusBadge = '<span class="badge b-ok">Ready</span>';

    let quotaHTML = '';
    if (q && q.status === 'ok') {
      const qs = q.quotas || {};
      const items = [
        renderQuotaWindow(fmtWindowLabel('Session', qs.session), qs.session),
        renderQuotaWindow(fmtWindowLabel('Weekly', qs.weekly), qs.weekly),
        renderQuotaWindow('Code Review (' + fmtWindowShort(qs.review_session) + ')', qs.review_session),
        renderQuotaWindow('Code Review (' + fmtWindowShort(qs.review_weekly) + ')', qs.review_weekly),
        renderQuotaWindow('Spark (' + fmtWindowShort(qs.spark_session) + ')', qs.spark_session),
        renderQuotaWindow('Spark (' + fmtWindowShort(qs.spark_weekly) + ')', qs.spark_weekly),
      ].filter(Boolean);
      quotaHTML = items.length
        ? '<div class="quota-grid">' + items.join('') + '</div>'
        : '<div class="mut">Connected — no active rate-limit window reported yet (triggers after first request).</div>';
    } else if (q && (q.status === 'unsupported' || q.status === 'unavailable' || q.status === 'error')) {
      quotaHTML = '<div class="mut">' + esc(q.message || 'Live quota unavailable for this account.') + '</div>';
    } else if (state.chatgptUsageLoading) {
      quotaHTML = '<div class="mut">Loading live quota…</div>';
    } else if (state.chatgptUsageError) {
      quotaHTML = '<div class="mut" style="color:var(--by-error);">' + esc(state.chatgptUsageError) + '</div>';
    }

    const reqs = Number(st?.requests ?? a.requestCount ?? 0);
    const errs = Number(st?.errors || 0);
    const tokIn = Number(st?.inputTokens || 0);
    const tokCache = Number(st?.cacheReadTokens || 0);
    const tokOut = Number(st?.outputTokens || 0);
    const avgMs = Number(st?.avgLatencyMs || 0);
    const lastTxt = st?.lastRequestAt ? (' · last ' + fmtRelativeTime(st.lastRequestAt)) : '';
    const creditsBadge = (q && Number(q.resetCredits) > 0)
      ? '<span class="badge b-primary">' + Number(q.resetCredits) + ' reset credit' + (Number(q.resetCredits) === 1 ? '' : 's') + '</span>'
      : '';

    return '<div class="usage-acct-card">' +
      '<div class="usage-acct-head">' +
        '<span class="acct-name">' + esc(a.email || a.name || a.id) + '</span>' +
        '<span class="badge b-gray">' + esc(a.authMode || 'codex') + (plan ? ' · ' + esc(plan) : '') + '</span>' +
        statusBadge +
        creditsBadge +
      '</div>' +
      quotaHTML +
      '<div class="usage-acct-foot">' +
        '<span>' + fmt(reqs) + ' req' + (errs > 0 ? ' · <span style="color:var(--by-error);">' + errs + ' err</span>' : '') + (avgMs > 0 ? ' · ' + avgMs + 'ms avg' : '') + esc(lastTxt) + '</span>' +
        '<span>In ' + fmt(tokIn) + ' · Cache ' + fmt(tokCache) + ' · Out ' + fmt(tokOut) + '</span>' +
      '</div>' +
    '</div>';
  }).join('');

  return '<div>' +
    '<div class="usage-subhead" style="margin-bottom:8px;">' +
      '<span>ChatGPT Accounts (' + accounts.length + ') · <span class="mut" style="font-weight:400;">' + esc(pool.strategy || 'fill-first') + ' · ' + esc(fetchedNote) + '</span></span>' +
      '<button type="button" class="btn btn-sm btn-refresh-quota-inline"' + (state.chatgptUsageLoading ? ' disabled' : '') + '>' + (state.chatgptUsageLoading ? 'Refreshing…' : 'Refresh quota') + '</button>' +
    '</div>' +
    '<div class="usage-acct-list">' + cards + '</div>' +
  '</div>';
}

function renderProviderUsageCards() {
  const host = $('#usage-providers');
  if (!host || !state.overview) return;
  if (host.querySelector('.usage-probe:disabled')) return;

  const sum = state.overview.summary || {};
  const provs = state.config?.providers || [];
  const healthList = state.overview.health || [];
  const byProv = sum.byProvider || [];
  const byModel = sum.byModel || [];
  const accounts = state.overview.chatgptAccounts || [];

  const healthMap = {};
  healthList.forEach((h) => { healthMap[h.providerId] = h; });
  const statsMap = {};
  byProv.forEach((ps) => { statsMap[ps.providerId] = ps; });

  // Merge configured providers with any telemetry-only providers so nothing is hidden
  const ordered = [];
  const seen = new Set();
  provs.forEach((p) => { ordered.push({ id: p.id, cfg: p }); seen.add(p.id); });
  byProv.forEach((ps) => { if (!seen.has(ps.providerId)) { ordered.push({ id: ps.providerId, cfg: null }); seen.add(ps.providerId); } });

  const sumEl = $('#usage-prov-summary');
  if (sumEl) sumEl.textContent = ordered.length + ' provider' + (ordered.length === 1 ? '' : 's');

  const refreshBtn = $('#btn-refresh-quota');
  if (refreshBtn) refreshBtn.classList.toggle('hidden', accounts.length === 0);

  if (!ordered.length) {
    host.innerHTML = '<div class="card"><div class="empty-state">No providers configured yet. Open <strong>Connect</strong> to add one.</div></div>';
    return;
  }

  host.innerHTML = ordered.map(({ id, cfg }) => {
    const ps = statsMap[id] || {
      providerId: id, requests: 0, errors: 0, inputTokens: 0, outputTokens: 0,
      cacheReadTokens: 0, cacheCreateTokens: 0, cacheHitRatePct: 0, avgLatencyMs: 0, avgTtftMs: 0, equivUsd: 0, cacheSavedUsd: 0,
    };
    const h = healthMap[id];
    const isOAuth = cfg?.auth === 'chatgpt-oauth' || id === 'chatgpt-sub';
    const isOpen = !!state.openUsageProv[id];
    const name = cfg ? (cfg.name || cfg.id) : id;
    const kind = cfg ? providerKindLabel(cfg) : 'Historical telemetry';
    const dotCls = !cfg || cfg.enabled === false
      ? ''
      : !h || h.state === 'closed'
        ? ' ok'
        : h.state === 'half-open'
          ? ' warn'
          : ' err';

    const totalTok = Number(ps.inputTokens || 0) + Number(ps.cacheReadTokens || 0) + Number(ps.outputTokens || 0);
    const cachePct = Number(ps.cacheHitRatePct || 0);

    // Compact live quota pill on ChatGPT summary row if loaded
    let quotaPill = '';
    if (isOAuth && state.chatgptUsage) {
      const vals = Object.values(state.chatgptUsage).filter((u) => u && u.status === 'ok' && u.quotas?.session);
      if (vals.length) {
        const bestObj = vals.reduce((a, b) => (Number(b.quotas.session.remainingPct || 0) > Number(a.quotas.session.remainingPct || 0) ? b : a));
        const best = Number(bestObj.quotas.session.remainingPct || 0);
        const winTag = fmtWindowShort(bestObj.quotas.session);
        const cls = best <= 15 ? 'b-err' : best <= 40 ? 'b-warn' : 'b-ok';
        quotaPill = '<span class="badge ' + cls + '" title="Best ' + esc(winTag) + ' quota remaining across connected ChatGPT accounts">' + esc(winTag) + ' ' + Math.round(best) + '%</span>';
      }
    }

    // Per-model rows for this provider (combine configured models + telemetry)
    const modelStatsForProv = byModel.filter((m) => m.providerId === id);
    const mStatMap = {};
    modelStatsForProv.forEach((m) => { mStatMap[m.modelId] = m; });
    const modelRows = [];
    const seenModels = new Set();
    modelStatsForProv.forEach((m) => {
      seenModels.add(m.modelId);
      const cfgM = cfg && (cfg.models || []).find((x) => x.id === m.modelId);
      modelRows.push({ id: m.modelId, label: (cfgM && cfgM.name) || m.modelId, st: m });
    });
    if (cfg) {
      (cfg.models || []).forEach((cm) => {
        if (!seenModels.has(cm.id)) {
          modelRows.push({
            id: cm.id,
            label: cm.name || cm.id,
            st: { requests: 0, errors: 0, cacheHitRatePct: 0, avgLatencyMs: 0, inputTokens: 0, cacheReadTokens: 0, outputTokens: 0 },
          });
        }
      });
    }

    const modelsTable = '<div class="table-wrap"><table>' +
      '<thead><tr><th>Model</th><th class="num">Req / Err</th><th class="num">Cache</th><th class="num">Latency</th><th class="num">Tokens (In / Cache / Out)</th></tr></thead>' +
      '<tbody>' +
        (modelRows.map((row) => {
          const m = row.st;
          return '<tr>' +
            '<td><strong>' + esc(row.label) + '</strong>' + (row.label !== row.id ? '<div class="mut mono">' + esc(row.id) + '</div>' : '') + '</td>' +
            '<td class="num">' + fmt(m.requests) + (Number(m.errors) > 0 ? ' / <span style="color:var(--by-error)">' + Number(m.errors) + '</span>' : '') + '</td>' +
            '<td class="num"><span class="badge ' + (Number(m.cacheHitRatePct) >= 50 ? 'b-ok' : 'b-gray') + '">' + Number(m.cacheHitRatePct || 0).toFixed(1) + '%</span></td>' +
            '<td class="num">' + (Number(m.avgLatencyMs) ? Number(m.avgLatencyMs) + 'ms' : '—') + '</td>' +
            '<td class="num">' + fmt(m.inputTokens) + ' / ' + fmt(m.cacheReadTokens) + ' / ' + fmt(m.outputTokens) + '</td>' +
          '</tr>';
        }).join('') || '<tr><td colspan="5" class="mut" style="text-align:center;padding:12px;">No models recorded for this provider yet.</td></tr>') +
      '</tbody></table></div>';

    const errRate = ps.requests > 0 ? ((Number(ps.errors || 0) * 100) / Number(ps.requests)).toFixed(1) : '0.0';
    const healthBadge = h
      ? '<span class="badge ' + (h.state === 'closed' ? 'b-ok' : h.state === 'half-open' ? 'b-warn' : 'b-err') + '">' +
          (h.state === 'closed' ? 'Healthy' : h.state === 'half-open' ? 'Probing' : 'Circuit open') +
        '</span>'
      : '';

    return '<details class="usage-prov" data-pid="' + esc(id) + '"' + (isOpen ? ' open' : '') + '>' +
      '<summary>' +
        '<span class="usage-prov-chev" aria-hidden="true"></span>' +
        '<span class="usage-prov-dot' + dotCls + '" aria-hidden="true"></span>' +
        '<span class="usage-prov-main">' +
          '<span class="usage-prov-name">' + esc(name) + '</span>' +
          '<span class="usage-prov-kind">' + esc(kind) + '</span>' +
        '</span>' +
        quotaPill +
        '<span class="spacer"></span>' +
        '<span class="usage-prov-metrics">' +
          '<span><strong>' + fmt(ps.requests) + '</strong> req</span>' +
          '<span><strong>' + fmt(totalTok) + '</strong> tok</span>' +
          '<span>' + cachePct.toFixed(0) + '% cache</span>' +
          (Number(ps.avgLatencyMs) > 0 ? '<span>' + Number(ps.avgLatencyMs) + 'ms</span>' : '') +
        '</span>' +
      '</summary>' +
      '<div class="usage-prov-body">' +
        '<div class="usage-mini-grid">' +
          '<div class="usage-mini"><div class="usage-mini-k">Requests</div><div class="usage-mini-v">' + fmt(ps.requests) + '</div><div class="usage-mini-s">' + Number(ps.errors || 0) + ' err (' + errRate + '%)</div></div>' +
          '<div class="usage-mini"><div class="usage-mini-k">Tokens</div><div class="usage-mini-v">' + fmt(totalTok) + '</div><div class="usage-mini-s">In ' + fmt(ps.inputTokens) + ' · Out ' + fmt(ps.outputTokens) + '</div></div>' +
          '<div class="usage-mini"><div class="usage-mini-k">Prompt cache</div><div class="usage-mini-v">' + cachePct.toFixed(1) + '%</div><div class="usage-mini-s">' + fmt(ps.cacheReadTokens) + ' cached</div></div>' +
          '<div class="usage-mini"><div class="usage-mini-k">Latency / Value</div><div class="usage-mini-v">' + (Number(ps.avgLatencyMs) ? Number(ps.avgLatencyMs) + 'ms' : '—') + '</div><div class="usage-mini-s">~$' + Number(ps.equivUsd || 0).toFixed(2) + (Number(ps.avgTtftMs) ? ' · TTFT ' + Number(ps.avgTtftMs) + 'ms' : '') + '</div></div>' +
        '</div>' +
        (isOAuth ? renderChatGPTQuotaSection(id) : '') +
        '<div>' +
          '<div class="usage-subhead" style="margin-bottom:6px;"><span>Models</span>' + healthBadge + '</div>' +
          modelsTable +
        '</div>' +
        '<div class="usage-prov-foot">' +
          '<span class="mut mono" style="overflow:hidden;text-overflow:ellipsis;white-space:nowrap;">' + esc(cfg ? (cfg.baseUrl || '') : '') + (h && h.lastError ? ' · ' + esc(h.lastError) : '') + '</span>' +
          (cfg ? '<button type="button" class="btn btn-sm usage-probe" data-p="' + esc(id) + '">Probe</button>' : '') +
        '</div>' +
      '</div>' +
    '</details>';
  }).join('');

  host.querySelectorAll('details.usage-prov').forEach((d) => {
    d.addEventListener('toggle', () => {
      const pid = d.dataset.pid;
      state.openUsageProv[pid] = d.open;
      const p = (state.config?.providers || []).find((x) => x.id === pid);
      if (d.open && (p?.auth === 'chatgpt-oauth' || pid === 'chatgpt-sub')) {
        maybeLoadChatGPTUsage(false);
      }
    });
  });
  host.querySelectorAll('.usage-probe').forEach((b) => {
    b.onclick = () => runProbe(b.dataset.p, '', b);
  });
  host.querySelectorAll('.btn-refresh-quota-inline').forEach((b) => {
    b.onclick = () => loadChatGPTUsage(true);
  });
}

function renderUsage() {
  const sum = state.overview.summary || {};
  const tot = sum.totalRequests || 0;
  const errs = sum.totalErrors || 0;
  const pctErr = tot > 0 ? ((errs * 100) / tot).toFixed(1) : '0.0';
  $('#k-req').textContent = fmt(tot);
  $('#k-err').textContent = errs + ' errors (' + pctErr + '%)';
  $('#k-cache').textContent = Number(sum.overallCacheHitPct || 0).toFixed(1) + '%';
  $('#k-ctok').textContent = fmt(sum.totalCacheReadTokens) + ' tokens cached';
  $('#k-lat').textContent = (sum.avgLatencyMs || 0) + ' ms';

  const models = sum.byModel || [];
  let ttftSum = 0;
  let ttftCnt = 0;
  models.forEach((m) => { if (m.avgTtftMs > 0) { ttftSum += m.avgTtftMs; ttftCnt++; } });
  $('#k-ttft').textContent = 'TTFT: ' + (ttftCnt ? Math.round(ttftSum / ttftCnt) + ' ms' : '—');

  const sav = sum.savings || {};
  $('#k-save').textContent = '$' + Number(sav.totalEquivUsd || 0).toFixed(2);
  $('#k-csave').textContent = 'Cache saved $' + Number(sav.cacheSavedUsd || 0).toFixed(2);

  const ctx = sum.latestContext;
  if (ctx) {
    const pct = Math.min(100, Number(ctx.fillPct || 0));
    $('#ctx-mod').textContent = ctx.modelRef;
    $('#ctx-mod').className = 'badge b-primary';
    $('#ctx-txt').textContent = fmt(ctx.promptTokens) + ' / ' + fmt(ctx.contextWindow) + ' (' + pct.toFixed(1) + '%)';
    const bar = $('#ctx-bar');
    bar.style.width = Math.max(1.5, pct) + '%';
    bar.className = 'fill' + (ctx.advice === 'compact' ? ' danger' : ctx.advice === 'watch' ? ' warn' : '');
  } else {
    $('#ctx-mod').textContent = 'Idle';
    $('#ctx-mod').className = 'badge b-gray';
    $('#ctx-txt').textContent = '0 / 1.0M (0%)';
    $('#ctx-bar').style.width = '0%';
    $('#ctx-bar').className = 'fill';
  }

  renderProviderUsageCards();
  renderChart(state.chartRange === 'hourly' ? (sum.hourly || []) : (sum.daily || []));
}

function renderChart(buckets) {
  const wrap = $('#chart-wrap');
  if (!buckets.length) {
    wrap.innerHTML = '<div class="empty-state" style="padding:36px 8px;">No traffic recorded yet. Probe a provider or send a request.</div>';
    return;
  }
  const w = 480, h = 148, padL = 28, padR = 8, padT = 10, padB = 22;
  const maxReq = Math.max(1, ...buckets.map((b) => Number(b.requests || 0)));
  const step = (w - padL - padR) / buckets.length;
  const bw = Math.max(6, Math.min(26, step - 4));
  let bars = '', labels = '';
  buckets.forEach((b, i) => {
    const req = Number(b.requests || 0);
    const errCount = Number(b.errors || 0);
    const x = padL + i * step + (step - bw) / 2;
    const bh = (req / maxReq) * (h - padT - padB);
    const y = h - padB - bh;
    const totTok = Number(b.inputTokens || 0) + Number(b.cacheReadTokens || 0);
    const share = totTok > 0 ? Number(b.cacheReadTokens || 0) / totTok : 0;
    const ch = bh * share;
    const cy = h - padB - ch;
    const keyStr = String(b.key || '');
    const shortKey = keyStr.length > 10 ? keyStr.slice(11) + 'h' : keyStr.slice(5);
    bars += '<g class="chart-hit" opacity="0.9" data-key="' + esc(keyStr) + '" data-req="' + req + '" data-err="' + errCount + '" data-cache="' + esc(fmt(b.cacheReadTokens)) + '" data-pct="' + Math.round(share * 100) + '">' +
      '<rect x="' + x.toFixed(1) + '" y="' + y.toFixed(1) + '" width="' + bw.toFixed(1) + '" height="' + Math.max(2, bh).toFixed(1) + '" rx="2.5" fill="' + (errCount > 0 ? 'var(--by-error)' : 'var(--by-primary)') + '" />' +
      (ch > 2 ? '<rect x="' + x.toFixed(1) + '" y="' + cy.toFixed(1) + '" width="' + bw.toFixed(1) + '" height="' + ch.toFixed(1) + '" rx="2" fill="var(--by-success)" opacity="0.9" />' : '') +
    '</g>';
    if (buckets.length <= 10 || i % Math.ceil(buckets.length / 6) === 0) {
      labels += '<text x="' + (x + bw / 2).toFixed(1) + '" y="' + (h - 5) + '" text-anchor="middle" fill="var(--by-fg-muted)" font-size="9.5">' + esc(shortKey) + '</text>';
    }
  });
  const grid = [0, 0.5, 1].map((r) => {
    const y = h - padB - r * (h - padT - padB);
    return '<line x1="' + padL + '" y1="' + y + '" x2="' + (w - padR) + '" y2="' + y + '" stroke="var(--by-line)" stroke-dasharray="2,2" />' +
      '<text x="' + (padL - 5) + '" y="' + (y + 3) + '" text-anchor="end" fill="var(--by-fg-muted)" font-size="9.5">' + Math.round(maxReq * r) + '</text>';
  }).join('');
  wrap.innerHTML = '<svg class="chart-svg" viewBox="0 0 ' + w + ' ' + h + '" preserveAspectRatio="none">' + grid + bars + labels + '</svg><div class="chart-tip" id="chart-tip"></div>';
  const tip = $('#chart-tip');
  wrap.querySelectorAll('.chart-hit').forEach((g) => {
    g.onmousemove = (e) => {
      const r = wrap.getBoundingClientRect();
      tip.innerHTML = '<strong>' + esc(g.dataset.key) + '</strong><br/>' + esc(g.dataset.req) + ' reqs · ' + esc(g.dataset.err) + ' errs<br/>Cache: ' + esc(g.dataset.cache) + ' (' + esc(g.dataset.pct) + '%)';
      tip.style.left = Math.min(r.width - 130, Math.max(4, e.clientX - r.left + 10)) + 'px';
      tip.style.top = Math.max(4, e.clientY - r.top - 44) + 'px';
      tip.classList.add('visible');
    };
    g.onmouseleave = () => tip.classList.remove('visible');
  });
}

/* ---------- Connect: Providers & Progressive Disclosure ---------- */
function renderProviders() {
  const list = state.config?.providers || [];
  if (!list.length) {
    $('#providers-list').innerHTML = '<div class="card"><div class="empty-state">No providers configured yet. Add an API provider above or sign in with ChatGPT.</div></div>';
    return;
  }
  const accounts = state.overview?.chatgptAccounts || [];
  $('#providers-list').innerHTML = list.map((p, pi) => {
    const pid = p.id;
    const settingsOpen = !!state.openSettings[pid];
    const advOpen = !!state.openProvAdvanced[pid];
    const hdrEntries = Object.entries(p.customHeaders || {});
    const disc = state.discovered[pid];
    const isOAuth = p.auth === 'chatgpt-oauth';
    const accountField = (isOAuth || p.api === 'openai-responses') ? (
      '<div class="field"><label>ChatGPT account</label>' +
        '<select class="p-account">' +
          '<option value="" ' + (!p.accountId ? 'selected' : '') + '>Pool (all enabled accounts)</option>' +
          accounts.map((a) => '<option value="' + esc(a.id) + '" ' + (p.accountId === a.id ? 'selected' : '') + '>' + esc(a.email || a.name || a.id) + '</option>').join('') +
        '</select>' +
      '</div>'
    ) : '';
    const advSummary = 'Dialect, auth & custom headers' + (hdrEntries.length ? ' (' + hdrEntries.length + ')' : '');

    return '<div class="prov-card" data-pi="' + pi + '" data-pid="' + esc(pid) + '">' +
      '<div class="prov-head">' +
        '<div class="prov-title">' +
          '<label class="switch">' +
            '<input type="checkbox" class="p-en" aria-label="Enable provider ' + esc(p.name || p.id) + '" ' + (p.enabled ? 'checked' : '') + ' />' +
            '<span class="switch-track" aria-hidden="true"></span>' +
          '</label>' +
          '<span class="prov-name">' + esc(p.name || p.id) + '</span>' +
          '<span class="mut">' + esc(providerKindLabel(p)) + '</span>' +
          '<span class="badge b-gray">' + (p.models || []).length + ' model' + ((p.models || []).length === 1 ? '' : 's') + '</span>' +
        '</div>' +
        '<div class="prov-actions">' +
          '<button type="button" class="ghost-btn sm p-probe" aria-label="Test provider ' + esc(p.name || p.id) + '">Test</button>' +
          '<button type="button" class="ghost-btn sm p-test-tools" aria-label="Test tools for ' + esc(p.name || p.id) + '">Test tools</button>' +
          '<button type="button" class="btn btn-sm p-toggle">' + (settingsOpen ? 'Close' : 'Settings') + '</button>' +
          '<button type="button" class="ghost-btn sm danger p-del" aria-label="Delete provider ' + esc(p.name || p.id) + '">Delete</button>' +
        '</div>' +
      '</div>' +
      (settingsOpen ? (
        '<div class="prov-body">' +
          '<div class="grid-2">' +
            '<div class="field"><label>Display name</label><input type="text" class="p-name" value="' + esc(p.name) + '" /></div>' +
            '<div class="field"><label>Base URL</label><input type="text" class="p-url" value="' + esc(p.baseUrl) + '" /></div>' +
            '<div class="field span-2"><label>API key (leave masked value to keep)</label><input type="password" class="p-key" value="' + esc(p.apiKey || '') + '" placeholder="' + (isOAuth ? 'Managed by ChatGPT OAuth' : 'Enter API key…') + '" autocomplete="off" /></div>' +
          '</div>' +
          '<details class="disclosure p-adv-details"' + (advOpen ? ' open' : '') + '>' +
            '<summary>' + esc(advSummary) + '</summary>' +
            '<div class="disclosure-body">' +
              '<div class="grid-2">' +
                '<div class="field"><label>Provider ID</label><input type="text" class="p-id" value="' + esc(p.id) + '" /></div>' +
                '<div class="field"><label>API dialect</label>' +
                  '<select class="p-api">' +
                    '<option value="anthropic-messages" ' + (p.api === 'anthropic-messages' ? 'selected' : '') + '>anthropic-messages (/v1/messages)</option>' +
                    '<option value="openai-compatible" ' + (p.api === 'openai-compatible' ? 'selected' : '') + '>openai-compatible (/v1/chat/completions)</option>' +
                    '<option value="openai-responses" ' + (p.api === 'openai-responses' ? 'selected' : '') + '>openai-responses (/v1/responses)</option>' +
                  '</select>' +
                '</div>' +
                '<div class="field"><label>Auth header mode</label>' +
                  '<select class="p-auth">' +
                    '<option value="apiKey" ' + (p.auth === 'apiKey' ? 'selected' : '') + '>x-api-key</option>' +
                    '<option value="bearer" ' + (p.auth === 'bearer' ? 'selected' : '') + '>Authorization: Bearer</option>' +
                    '<option value="none" ' + (p.auth === 'none' ? 'selected' : '') + '>None (local)</option>' +
                    '<option value="chatgpt-oauth" ' + (p.auth === 'chatgpt-oauth' ? 'selected' : '') + '>ChatGPT Subscription (OAuth)</option>' +
                  '</select>' +
                '</div>' +
                accountField +
              '</div>' +
              '<div style="margin-top:10px;">' +
                '<div style="display:flex;justify-content:space-between;align-items:center;gap:8px;">' +
                  '<label class="mut">Custom headers (automatically masked on save)</label>' +
                  '<button type="button" class="btn btn-sm p-add-hdr">Add header</button>' +
                '</div>' +
                '<div class="hdr-list">' +
                  hdrEntries.map(([hk, hv], hi) =>
                    '<div class="hdr-row" data-hi="' + hi + '">' +
                      '<input type="text" class="h-k" placeholder="Header-Name" value="' + esc(hk) + '" />' +
                      '<input type="text" class="h-v" placeholder="Value" value="' + esc(hv) + '" />' +
                      '<button type="button" class="btn btn-sm btn-danger h-del">Remove</button>' +
                    '</div>'
                  ).join('') +
                '</div>' +
              '</div>' +
            '</div>' +
          '</details>' +
        '</div>'
      ) : '') +
      '<div class="quick-add-bar">' +
        '<input type="text" class="m-quick-id" placeholder="Add model ID (e.g. gpt-5.4, claude-sonnet-4-6)" aria-label="Add model ID to ' + esc(p.name || p.id) + '" />' +
        '<button type="button" class="btn btn-sm btn-primary m-quick-add">+ Add</button>' +
        '<button type="button" class="btn btn-sm p-fetch-models">Fetch</button>' +
      '</div>' +
      (disc ? renderModelPicker(p, disc) : '') +
      '<div class="model-rows">' + (p.models || []).map((m, mi) => renderModelRow(p, m, mi)).join('') + '</div>' +
    '</div>';
  }).join('');

  bindProviderEvents();
}

function renderModelPicker(p, disc) {
  const have = new Set((p.models || []).map((m) => m.id));
  const filter = (disc.filter || '').toLowerCase();
  const items = (disc.models || []).filter((dm) => !filter || String(dm.id || '').toLowerCase().includes(filter));
  return '<div class="picker-box">' +
    '<div style="display:flex;gap:6px;align-items:center;">' +
      '<input type="text" class="picker-filter" placeholder="Filter discovered models…" value="' + esc(disc.filter || '') + '" style="flex:1;" />' +
      '<button type="button" class="btn btn-sm picker-add-all">Add all</button>' +
      '<button type="button" class="btn btn-sm picker-close">Close</button>' +
    '</div>' +
    '<div class="picker-list">' +
      (items.map((dm) => {
        const added = have.has(dm.id);
        return '<button type="button" class="picker-chip' + (added ? ' added' : '') + '" data-mid="' + esc(dm.id) + '" ' + (added ? 'disabled' : '') + '>' + (added ? '✓ ' : '+ ') + esc(dm.id) + '</button>';
      }).join('') || '<span class="mut">No matching models.</span>') +
    '</div>' +
  '</div>';
}

function renderModelRow(p, m, mi) {
  const key = p.id + '::' + m.id;
  const advOpen = !!state.openModel[key];
  const test = state.modelTest[key];
  const mode = m.thinking?.mode || (m.reasoning ? 'anthropic-adaptive' : 'off');
  const pills =
    '<span class="badge b-gray">' + fmt(m.contextWindow || 0) + '</span>' +
    (m.reasoning ? '<span class="badge b-gray">reasoning</span>' : '') +
    ((m.inputs || []).includes('image') ? '<span class="badge b-gray">vision</span>' : '');
  const testRes = test
    ? '<span class="m-test-res ' + (test.ok ? 'ok' : 'err') + '" role="status" aria-live="polite" title="' + esc(test.err || '') + '">' + (test.ok ? '✓ ' + (Number(test.ms) || 0) + 'ms' : '✕ failed') + '</span>'
    : '';
  return '<div class="model-item" data-mi="' + mi + '" data-mkey="' + esc(key) + '">' +
    '<div class="model-row">' +
      '<label class="switch">' +
        '<input type="checkbox" class="m-en" aria-label="Enable model ' + esc(m.id) + '" ' + (m.enabled ? 'checked' : '') + ' />' +
        '<span class="switch-track" aria-hidden="true"></span>' +
      '</label>' +
      '<span class="m-label" title="' + esc(m.name || m.id) + '">' + esc(m.id) + '</span>' +
      pills + testRes +
      '<span class="spacer"></span>' +
      '<button type="button" class="ghost-btn sm m-test" aria-label="Test model ' + esc(m.id) + '">Test</button>' +
      '<button type="button" class="ghost-btn sm danger m-del" aria-label="Remove model ' + esc(m.id) + '" title="Remove model">×</button>' +
    '</div>' +
    '<details class="disclosure model-adv-details" data-mi="' + mi + '" data-mkey="' + esc(key) + '"' + (advOpen ? ' open' : '') + '>' +
      '<summary>Model parameters</summary>' +
      '<div class="model-adv" data-mi="' + mi + '" data-mkey="' + esc(key) + '">' +
        '<div class="grid-2">' +
          '<div class="field"><label>Upstream model ID</label><input type="text" class="m-id" value="' + esc(m.id) + '" /></div>' +
          '<div class="field"><label>Alias</label><input type="text" class="m-alias" value="' + esc(m.alias || '') + '" /></div>' +
          '<div class="field"><label>Display name</label><input type="text" class="m-name" value="' + esc(m.name || '') + '" /></div>' +
          '<div class="field"><label>Context window</label><input type="number" class="m-ctx" value="' + (Number(m.contextWindow) || 200000) + '" /></div>' +
          '<div class="field"><label>Max output tokens</label><input type="number" class="m-max" value="' + (Number(m.maxTokens) || 32768) + '" /></div>' +
          '<div class="field"><label>Thinking mode</label>' +
            '<select class="m-think-mode">' +
              '<option value="anthropic-adaptive" ' + (mode === 'anthropic-adaptive' ? 'selected' : '') + '>anthropic-adaptive</option>' +
              '<option value="enabled" ' + (mode === 'enabled' ? 'selected' : '') + '>enabled (budgetTokens)</option>' +
              '<option value="off" ' + (mode === 'off' ? 'selected' : '') + '>off</option>' +
            '</select>' +
          '</div>' +
          '<div class="field"><label>Default effort</label><input type="text" class="m-effort" value="' + esc(m.thinking?.defaultLevel || 'high') + '" /></div>' +
          '<div class="field"><label>Budget tokens (if enabled)</label><input type="number" class="m-budget" value="' + (Number(m.thinking?.budgetTokens) || 0) + '" /></div>' +
        '</div>' +
        '<div class="field" style="margin-top:8px;"><label>Supported efforts (comma-separated)</label><input type="text" class="m-efforts" value="' + esc((m.thinking?.efforts || []).join(', ')) + '" /></div>' +
        '<div class="pills">' +
          '<label class="pill-chk"><input type="checkbox" class="m-in-text" ' + ((m.inputs || ['text']).includes('text') ? 'checked' : '') + ' /> Text</label>' +
          '<label class="pill-chk"><input type="checkbox" class="m-in-img" ' + ((m.inputs || []).includes('image') ? 'checked' : '') + ' /> Image</label>' +
          '<label class="pill-chk"><input type="checkbox" class="m-in-vid" ' + ((m.inputs || []).includes('video') ? 'checked' : '') + ' /> Video</label>' +
          '<label class="pill-chk"><input type="checkbox" class="m-tools" ' + (m.supportsTools !== false ? 'checked' : '') + ' /> Tools</label>' +
          '<label class="pill-chk"><input type="checkbox" class="m-role-orch" ' + (!m.roles?.length || m.roles.includes('orchestrator') ? 'checked' : '') + ' /> Orchestrator</label>' +
          '<label class="pill-chk"><input type="checkbox" class="m-role-exec" ' + (!m.roles?.length || m.roles.includes('executor') ? 'checked' : '') + ' /> Executor</label>' +
        '</div>' +
      '</div>' +
    '</details>' +
  '</div>';
}

function uniqueAlias(base, excludeProviderId = '', extraUsed = null) {
  const clean = String(base || 'model').toLowerCase().replace(/[^a-z0-9._:-]/g, '-');
  const used = new Set(extraUsed || []);
  for (const p of state.config?.providers || []) {
    if (excludeProviderId && p.id === excludeProviderId) continue;
    for (const m of p.models || []) {
      used.add((m.alias || m.id || '').toLowerCase());
    }
  }
  let out = clean;
  if (used.has(out)) {
    let n = 2;
    while (used.has(clean + '-' + n)) n++;
    out = clean + '-' + n;
  }
  if (extraUsed) extraUsed.add(out);
  return out;
}

function bindProviderEvents() {
  $$('.prov-card').forEach((card) => {
    const pi = Number(card.dataset.pi);
    const getP = () => state.config.providers[pi];

    const syncProvBody = (mark = true) => {
      const p = getP();
      if (!p) return;
      p.enabled = card.querySelector('.p-en').checked;
      const body = card.querySelector('.prov-body');
      if (body) {
        const idInput = body.querySelector('.p-id');
        if (idInput) {
          const newId = idInput.value.trim();
          if (newId && newId !== p.id) {
            if (state.openSettings[p.id]) { state.openSettings[newId] = true; delete state.openSettings[p.id]; }
            if (state.openProvAdvanced[p.id]) { state.openProvAdvanced[newId] = true; delete state.openProvAdvanced[p.id]; }
            if (state.discovered[p.id]) { state.discovered[newId] = state.discovered[p.id]; delete state.discovered[p.id]; }
            for (const m of p.models || []) {
              const oldKey = p.id + '::' + m.id;
              const nextKey = newId + '::' + m.id;
              if (state.openModel[oldKey]) { state.openModel[nextKey] = true; delete state.openModel[oldKey]; }
              if (state.modelTest[oldKey]) { state.modelTest[nextKey] = state.modelTest[oldKey]; delete state.modelTest[oldKey]; }
            }
            p.id = newId;
            card.dataset.pid = newId;
          }
        }
        p.name = body.querySelector('.p-name').value.trim();
        p.baseUrl = body.querySelector('.p-url').value.trim();
        p.api = body.querySelector('.p-api').value;
        p.auth = body.querySelector('.p-auth').value;
        p.apiKey = body.querySelector('.p-key').value.trim();
        const acctSel = body.querySelector('.p-account');
        if (acctSel) p.accountId = acctSel.value;

        const hdrs = {};
        body.querySelectorAll('.hdr-row').forEach((hr) => {
          const k = hr.querySelector('.h-k').value.trim();
          const v = hr.querySelector('.h-v').value;
          if (k) hdrs[k] = v;
        });
        p.customHeaders = hdrs;
      }
      if (mark) markDirty(true);
    };

    const syncModelAdv = (box) => {
      const p = getP();
      const mi = Number(box.dataset.mi);
      const m = p && p.models[mi];
      if (!m) return;
      const oldKey = p.id + '::' + m.id;
      const newId = box.querySelector('.m-id').value.trim();
      if (newId && newId !== m.id) {
        if (state.openModel[oldKey]) { state.openModel[p.id + '::' + newId] = true; delete state.openModel[oldKey]; }
        m.id = newId;
      }
      m.alias = box.querySelector('.m-alias').value.trim();
      m.name = box.querySelector('.m-name').value.trim();
      m.contextWindow = Number(box.querySelector('.m-ctx').value) || 200000;
      m.maxTokens = Number(box.querySelector('.m-max').value) || 32768;
      const mode = box.querySelector('.m-think-mode').value;
      m.reasoning = mode !== 'off';
      m.thinking = {
        mode,
        defaultLevel: box.querySelector('.m-effort').value.trim() || 'high',
        budgetTokens: Number(box.querySelector('.m-budget').value) || 0,
        efforts: box.querySelector('.m-efforts').value.split(',').map((s) => s.trim()).filter(Boolean),
      };
      const ins = [];
      if (box.querySelector('.m-in-text').checked) ins.push('text');
      if (box.querySelector('.m-in-img').checked) ins.push('image');
      if (box.querySelector('.m-in-vid').checked) ins.push('video');
      m.inputs = ins.length ? ins : ['text'];
      m.supportsTools = box.querySelector('.m-tools').checked;
      const rOrch = box.querySelector('.m-role-orch')?.checked ?? true;
      const rExec = box.querySelector('.m-role-exec')?.checked ?? true;
      if (rOrch && rExec) m.roles = [];
      else if (rOrch) m.roles = ['orchestrator'];
      else if (rExec) m.roles = ['executor'];
      else m.roles = ['none'];
      markDirty(true);
    };

    card.querySelector('.p-en').addEventListener('change', () => syncProvBody(true));
    card.querySelectorAll('.prov-body input, .prov-body select').forEach((el) => {
      el.addEventListener('change', () => syncProvBody(true));
      el.addEventListener('input', () => syncProvBody(true));
    });
    const provAdvDetails = card.querySelector('.p-adv-details');
    if (provAdvDetails) {
      provAdvDetails.addEventListener('toggle', () => {
        const p = getP();
        if (p) state.openProvAdvanced[p.id] = provAdvDetails.open;
      });
    }

    card.querySelectorAll('.model-item').forEach((item) => {
      const mi = Number(item.dataset.mi);
      item.querySelector('.m-en').addEventListener('change', (e) => {
        const p = getP();
        if (p && p.models[mi]) { p.models[mi].enabled = e.target.checked; markDirty(true); }
      });
      const advDetails = item.querySelector('.model-adv-details');
      if (advDetails) {
        advDetails.addEventListener('toggle', () => {
          const p = getP();
          const m = p && p.models[mi];
          if (m) state.openModel[p.id + '::' + m.id] = advDetails.open;
        });
      }
      const advBox = item.querySelector('.model-adv');
      if (advBox) {
        advBox.querySelectorAll('input, select').forEach((el) => {
          el.addEventListener('change', () => syncModelAdv(advBox));
          el.addEventListener('input', () => syncModelAdv(advBox));
        });
      }
      item.querySelector('.m-test').onclick = async (e) => {
        syncProvBody(false);
        const p = getP();
        const m = p && p.models[mi];
        if (!m) return;
        const key = p.id + '::' + m.id;
        const btn = e.currentTarget;
        btn.disabled = true;
        btn.textContent = '…';
        try {
          const res = await api('/api/test', 'POST', {
            providerId: p.id, modelId: m.id, baseUrl: p.baseUrl, api: p.api,
            auth: p.auth, apiKey: p.apiKey, accountId: p.accountId || '', customHeaders: p.customHeaders || {},
          });
          state.modelTest[key] = { ok: !!res.ok, ms: res.latencyMs || 0, err: res.error || '' };
          if (res.ok) toast(p.id + '/' + m.id + ' OK (' + (res.latencyMs || 0) + 'ms)');
          else toast(m.id + ' failed: ' + (res.error || 'unknown error'), 'err');
        } catch (err) {
          state.modelTest[key] = { ok: false, ms: 0, err: err.message };
          toast('Test error: ' + err.message, 'err');
        }
        renderProviders();
        renderModelCatalog();
      };
      item.querySelector('.m-del').onclick = async () => {
        const p = getP();
        const m = p && p.models[mi];
        if (m && !(await confirmDialog('Remove model “' + m.id + '” from ' + (p.name || p.id) + '? This draft will take effect after Save & Apply.'))) return;
        if (m) {
          delete state.openModel[p.id + '::' + m.id];
          delete state.modelTest[p.id + '::' + m.id];
        }
        p.models.splice(mi, 1);
        markDirty(true);
        renderProviders();
        renderRoutingForm();
      };
    });

    card.querySelector('.p-toggle').onclick = () => {
      const p = getP();
      state.openSettings[p.id] = !state.openSettings[p.id];
      renderProviders();
    };
    card.querySelector('.p-probe').onclick = (e) => {
      syncProvBody(false);
      const p = getP();
      runProbe(p, p.models[0]?.id || '', e.currentTarget);
    };
    card.querySelector('.p-test-tools').onclick = (e) => {
      syncProvBody(false);
      const p = getP();
      runToolTest(p, p.models[0]?.id || '', e.currentTarget);
    };
    card.querySelector('.p-fetch-models').onclick = (e) => {
      syncProvBody(false);
      fetchModelsForProvider(pi, e.currentTarget);
    };
    card.querySelector('.p-del').onclick = async () => {
      const p = getP();
      if (!(await confirmDialog('Delete provider “' + (p.name || p.id) + '” and its ' + (p.models || []).length + ' model(s)? This draft will take effect after Save & Apply.', 'Delete'))) return;
      delete state.openSettings[p.id];
      delete state.openProvAdvanced[p.id];
      delete state.discovered[p.id];
      state.config.providers.splice(pi, 1);
      markDirty(true);
      renderProviders();
      renderRoutingForm();
    };

    const quickInput = card.querySelector('.m-quick-id');
    // Same table as the gateway's KNOWN_MODELS (src/auth/codex.rs).
    const KNOWN_MODELS = {
      'gpt-6.3-astra': { contextWindow: 272000, defaultLevel: 'low', efforts: ['low', 'medium', 'high', 'xhigh', 'max', 'ultra', 'persistent'] },
    };
    const quickAdd = () => {
      const p = getP();
      const id = quickInput.value.trim();
      if (!id) { toast('Enter a model ID first.', 'err'); return; }
      p.models = p.models || [];
      if (p.models.some((m) => m.id === id)) { toast('Model ' + id + ' already exists.', 'err'); return; }
      const known = KNOWN_MODELS[id.toLowerCase()];
      const isReasoning = Boolean(known) || p.api === 'anthropic-messages' || p.api === 'openai-responses';
      p.models.push({
        id, alias: uniqueAlias(id), name: id, enabled: true,
        inputs: ['text'], reasoning: isReasoning,
        thinking: {
          mode: isReasoning ? 'anthropic-adaptive' : 'off',
          efforts: known ? known.efforts.slice() : ['low', 'medium', 'high'],
          defaultLevel: known ? known.defaultLevel : 'high',
        },
        contextWindow: known ? known.contextWindow : 128000, maxTokens: 16384, defaultMaxOut: 8192, supportsTools: true,
      });
      quickInput.value = '';
      markDirty(true);
      renderProviders();
      renderRoutingForm();
      toast('Added ' + id + '. Click Save & Apply to sync.');
    };
    card.querySelector('.m-quick-add').onclick = quickAdd;
    quickInput.addEventListener('keydown', (e) => { if (e.key === 'Enter') { e.preventDefault(); quickAdd(); } });

    const picker = card.querySelector('.picker-box');
    if (picker) {
      const p = getP();
      const disc = state.discovered[p.id];
      const addDiscovered = (dm) => {
        p.models = p.models || [];
        if (p.models.some((m) => m.id === dm.id)) return false;
        const isReasoning = p.api === 'anthropic-messages' || p.api === 'openai-responses';
        const efforts = (dm.reasoningEfforts && dm.reasoningEfforts.length) ? dm.reasoningEfforts : ['low', 'medium', 'high'];
        p.models.push({
          id: dm.id, alias: uniqueAlias(dm.id), name: dm.name || dm.id, enabled: true,
          inputs: (dm.inputs && dm.inputs.length) ? dm.inputs : ['text'],
          reasoning: dm.reasoning !== undefined ? dm.reasoning !== false : isReasoning,
          thinking: { mode: isReasoning ? 'anthropic-adaptive' : 'off', efforts, defaultLevel: dm.defaultEffort || 'high' },
          contextWindow: dm.contextWindow || 128000, maxTokens: 16384, defaultMaxOut: 8192, supportsTools: true,
        });
        return true;
      };
      const bindPickerChips = () => {
        picker.querySelectorAll('.picker-chip:not(.added)').forEach((chip) => {
          chip.onclick = () => {
            const dm = (disc.models || []).find((x) => x.id === chip.dataset.mid);
            if (dm && addDiscovered(dm)) {
              markDirty(true);
              renderProviders();
              renderRoutingForm();
            }
          };
        });
      };
      picker.querySelector('.picker-filter').addEventListener('input', (e) => {
        disc.filter = e.target.value;
        const listEl = picker.querySelector('.picker-list');
        const have = new Set((p.models || []).map((m) => m.id));
        const filter = disc.filter.toLowerCase();
        const items = (disc.models || []).filter((dm) => !filter || String(dm.id || '').toLowerCase().includes(filter));
        listEl.innerHTML = items.map((dm) => {
          const added = have.has(dm.id);
          return '<button type="button" class="picker-chip' + (added ? ' added' : '') + '" data-mid="' + esc(dm.id) + '" ' + (added ? 'disabled' : '') + '>' + (added ? '✓ ' : '+ ') + esc(dm.id) + '</button>';
        }).join('') || '<span class="mut">No matching models.</span>';
        bindPickerChips();
      });
      bindPickerChips();
      picker.querySelector('.picker-add-all').onclick = () => {
        let n = 0;
        for (const dm of disc.models || []) if (addDiscovered(dm)) n++;
        markDirty(true);
        renderProviders();
        renderRoutingForm();
        toast(n ? 'Added ' + n + ' model(s). Click Save & Apply.' : 'All discovered models already added.');
      };
      picker.querySelector('.picker-close').onclick = () => {
        delete state.discovered[getP().id];
        renderProviders();
      };
    }

    const addHdrBtn = card.querySelector('.p-add-hdr');
    if (addHdrBtn) {
      addHdrBtn.onclick = () => {
        const p = getP();
        p.customHeaders = p.customHeaders || {};
        p.customHeaders['X-Custom-Header-' + (Object.keys(p.customHeaders).length + 1)] = '';
        state.openProvAdvanced[p.id] = true;
        markDirty(true);
        renderProviders();
      };
    }
    card.querySelectorAll('.h-del').forEach((b) => {
      b.onclick = () => {
        b.closest('.hdr-row').remove();
        syncProvBody(true);
      };
    });
  });
}

/* ---------- Routing & Integration Forms ---------- */
function modelOptions() {
  const opts = [];
  for (const p of state.config?.providers || []) {
    for (const m of p.models || []) {
      opts.push({ ref: p.id + '/' + m.id, label: (m.name || m.id) + ' (' + p.id + ')' });
    }
  }
  return opts;
}

function fillSelect(sel, val) {
  const opts = modelOptions();
  const hasVal = !val || opts.some((o) => o.ref === val);
  sel.innerHTML = '<option value="">Unset</option>' +
    opts.map((o) => '<option value="' + esc(o.ref) + '" ' + (o.ref === val ? 'selected' : '') + '>' + esc(o.label) + '</option>').join('') +
    (hasVal ? '' : '<option value="' + esc(val) + '" selected>' + esc(val) + '</option>');
}

function renderRoutingForm() {
  if (!state.config) return;
  const rt = state.config.routing || {};
  const gd = state.config.guardrails || {};
  const srv = state.config.server || {};
  const agy = state.config.antigravity || {};
  fillSelect($('#rt-default'), rt.defaultModel || '');
  fillSelect($('#rt-flash'), rt.tierMap?.flash || '');
  fillSelect($('#rt-flash-lite'), rt.tierMap?.flash_lite || '');
  fillSelect($('#rt-pro'), rt.tierMap?.pro || '');
  fillSelect($('#rt-bg-model'), rt.backgroundModel || '');
  fillSelect($('#rt-mm-model'), rt.multimodalModel || '');

  $('#rt-bg-guard').checked = !!rt.backgroundGuard;
  $('#rt-bg-effort').value = rt.backgroundEffort || 'minimal';
  $('#rt-mm-route').checked = !!rt.multimodalAutoRoute;
  $('#rt-fallback-enabled').checked = !!rt.fallbackEnabled;
  $('#rt-fallback-order').value = (rt.fallbackOrder || []).join('\\n');
  $('#rt-prompt-cache').checked = !!rt.promptCacheControl;

  $('#gd-rpm').value = gd.maxRequestsPerMinute ?? 120;
  $('#gd-concurrent').value = gd.maxConcurrent ?? 12;
  $('#gd-breaker-limit').value = gd.breakerFailureLimit ?? 5;
  $('#gd-breaker-cooldown').value = gd.breakerCooldownSec ?? 30;
  $('#gd-retries').value = gd.maxRetries ?? 1;
  $('#srv-port').value = srv.port ?? 24180;
  $('#srv-allow-lan').checked = !!srv.allowInsecureLan;

  $('#agy-settings-path').value = agy.settingsPath || '';
  $('#agy-prefix').value = agy.modelPrefix || '';
  $('#agy-ide-settings-path').value = agy.ideSettingsPath || '';
  $('#agy-unlock-orch').checked = !!agy.unlockOrchestrator;
}

function collectRoutingAndSync() {
  if (!state.config) return;
  state.config.routing = state.config.routing || {};
  state.config.guardrails = state.config.guardrails || {};
  state.config.server = state.config.server || {};
  state.config.antigravity = state.config.antigravity || {};

  const rt = state.config.routing;
  rt.defaultModel = $('#rt-default').value;
  rt.tierMap = { flash: $('#rt-flash').value, flash_lite: $('#rt-flash-lite').value, pro: $('#rt-pro').value };
  rt.backgroundGuard = $('#rt-bg-guard').checked;
  rt.backgroundModel = $('#rt-bg-model').value;
  rt.backgroundEffort = $('#rt-bg-effort').value;
  rt.multimodalAutoRoute = $('#rt-mm-route').checked;
  rt.multimodalModel = $('#rt-mm-model').value;
  rt.fallbackEnabled = $('#rt-fallback-enabled').checked;
  rt.fallbackOrder = $('#rt-fallback-order').value.split('\\n').map((s) => s.trim()).filter(Boolean);
  rt.promptCacheControl = $('#rt-prompt-cache').checked;

  const gd = state.config.guardrails;
  gd.maxRequestsPerMinute = Number($('#gd-rpm').value) || 0;
  gd.maxConcurrent = Number($('#gd-concurrent').value) || 8;
  gd.breakerFailureLimit = Number($('#gd-breaker-limit').value) || 5;
  gd.breakerCooldownSec = Number($('#gd-breaker-cooldown').value) || 30;
  gd.maxRetries = Number($('#gd-retries').value) || 0;

  state.config.server.port = Number($('#srv-port').value) || 24180;
  state.config.server.allowInsecureLan = $('#srv-allow-lan').checked;
  state.config.antigravity.settingsPath = $('#agy-settings-path').value.trim();
  state.config.antigravity.modelPrefix = $('#agy-prefix').value.trim();
  state.config.antigravity.ideSettingsPath = $('#agy-ide-settings-path').value.trim();
  state.config.antigravity.unlockOrchestrator = $('#agy-unlock-orch').checked;
}

/* ---------- Activity (Feed) ---------- */
function renderActivity() {
  const list = (state.overview.summary?.recentRequests || []).filter((r) => {
    if (state.feedQF === 'err' && !(r.statusCode >= 400 || r.error)) return false;
    if (state.feedQF === 'cached' && !(r.cacheReadTokens > 0)) return false;
    if (state.feedQF === 'reroute' && r.routeReason === 'direct') return false;
    if (!state.feedSearch) return true;
    const hay = (r.requestedModel + ' ' + r.modelRef + ' ' + r.routeReason + ' ' + r.statusCode + ' ' + (r.accountId || '') + ' ' + (r.error || '')).toLowerCase();
    return hay.includes(state.feedSearch.toLowerCase());
  });
  $('#feed-list').innerHTML = list.map((r) => {
    const t = new Date(r.timestamp).toLocaleTimeString([], { hour12: false });
    const statusNum = Number(r.statusCode) || 0;
    const sc = statusNum < 300 ? 'b-ok' : statusNum < 500 ? 'b-warn' : 'b-err';
    const rc = r.routeReason === 'multimodal-reroute' ? 'b-primary' : r.routeReason === 'background-guard' ? 'b-warn' : r.fallbackUsed ? 'b-err' : 'b-gray';
    return '<div class="list-row" style="flex-direction:column;align-items:stretch;gap:4px;">' +
      '<div style="display:flex;justify-content:space-between;align-items:center;gap:6px;flex-wrap:wrap;">' +
        '<div style="min-width:0;"><code>' + esc(r.requestedModel) + '</code> › <strong>' + esc(r.modelRef) + '</strong></div>' +
        '<div style="display:flex;align-items:center;gap:4px;flex-wrap:wrap;">' +
          '<span class="badge ' + rc + '">' + esc(r.routeReason) + '</span>' +
          (r.accountId ? '<span class="badge b-gray" title="ChatGPT account">' + esc(String(r.accountId).replace(/^chatgpt-codex-/, 'acct:')) + '</span>' : '') +
          (r.effort ? '<span class="badge b-gray">' + esc(r.effort) + '</span>' : '') +
          '<span class="badge ' + sc + '">' + statusNum + '</span>' +
        '</div>' +
      '</div>' +
      '<div style="display:flex;justify-content:space-between;gap:8px;flex-wrap:wrap;" class="mut mono">' +
        '<span>' + esc(t) + (r.stream ? ' · SSE' : '') + ' · ' + (Number(r.latencyMs) || 0) + 'ms' + (r.ttftMs ? ' (TTFT ' + (Number(r.ttftMs) || 0) + 'ms)' : '') + '</span>' +
        '<span>In ' + fmt(r.inputTokens) + ' · Cache ' + fmt(r.cacheReadTokens) + ' · Out ' + fmt(r.outputTokens) + '</span>' +
      '</div>' +
      (r.error ? '<div class="mut" style="color:var(--by-error);">' + esc(r.error) + '</div>' : '') +
    '</div>';
  }).join('') || '<div class="empty-state">No matching requests yet.</div>';
}

/* ---------- Integration (Antigravity Sync) ---------- */
function renderIntegration() {
  const agy = state.overview.antigravity;
  if (!agy) return;
  const dh = agy.desktopHook || {};
  const ide = agy.ide || {};
  const syncedLen = (agy.syncedKeys || []).length;
  const pendingLen = (agy.pendingKeys || []).length;
  const dBadge = dh.installed
    ? '<span class="badge b-ok">Desktop routing active</span>'
    : dh.routing === 'custom'
      ? '<span class="badge b-warn">Your own CLOUD_CODE_URL kept</span>'
      : '<span class="badge b-warn">Desktop routing inactive</span>';
  const cBadge = pendingLen === 0 && syncedLen > 0
    ? '<span class="badge b-ok">CLI: ' + syncedLen + ' synced</span>'
    : '<span class="badge b-warn">CLI: ' + pendingLen + ' pending</span>';
  const iBadge = !ide.installed
    ? '<span class="badge b-gray">IDE not detected</span>'
    : ide.inSync ? '<span class="badge b-ok">IDE synced</span>' : '<span class="badge b-warn">IDE pending</span>';
  $('#sync-status-box').innerHTML =
    '<div style="display:flex;gap:6px;flex-wrap:wrap;margin-bottom:8px;">' + dBadge + cBadge + iBadge + '</div>' +
    '<div class="mut">Hook: <code>' + esc(dh.rcFile || dh.envFile || '—') + '</code></div>' +
    (dh.routing === 'custom' ? '<div class="mut">CLOUD_CODE_URL in your User environment points elsewhere, so Antigravity is not routed through Liftgate. Clear it to let Liftgate set it.</div>' : '') +
    (dh.routing === 'stale' ? '<div class="mut">The routing variables point at another port. Click Apply to update them.</div>' : '') +
    (dh.warning ? '<div class="mut" style="color:var(--by-warning)">' + esc(dh.warning) + '</div>' : '') +
    pickerHiddenNote(state.overview.pickerHiddenLevels) +
    '<div class="mut">Settings: <code>' + esc(agy.settingsPath || '—') + '</code>' + (agy.backupExists ? ' · .liftgate.bak present' : '') + '</div>' +
    (ide.installed ? '<div class="mut">IDE: <code>' + esc(ide.settingsPath || '—') + '</code>' + (ide.backupExists ? ' · .liftgate.bak present' : '') + (ide.note ? ' · ' + esc(ide.note) : '') + '</div>' : '') +
    '<div class="mut" style="margin-top:6px;">Native Google, Claude, and GPT models stay untouched; only Liftgate entries are appended. If newly synced models do not appear, restart Antigravity.</div>';
  $('#agy-snippet').textContent = JSON.stringify({ modelProvider: 'gemini', customModelsConfig: { customModels: agy.snippet || [] } }, null, 2);
}

// Antigravity has 32 catalog slots for custom models; with many models enabled
// the levels furthest from each model's default are left out of the picker.
function pickerHiddenNote(list) {
  if (!Array.isArray(list) || !list.length) return '';
  const items = list.map((h) => {
    const lv = Array.isArray(h.hidden) ? h.hidden : [];
    return esc(h.model) + ' (' + (lv.includes('all') ? 'not shown' : esc(lv.join(', '))) + ')';
  });
  return '<div class="mut" style="color:var(--by-warning)">The model picker has 32 slots, so some thinking levels are left out: ' +
    items.join('; ') + '. Disable models you do not use to show every level.</div>';
}

/* ---------- Save, Sync & Probes ---------- */
async function saveConfig() {
  if (!state.config || state.savingConfig) return false;
  collectRoutingAndSync();
  const btn = $('#btn-save');
  const pendingBtn = $('#btn-pending-apply');
  state.savingConfig = true;
  if (btn) btn.disabled = true;
  if (pendingBtn) pendingBtn.disabled = true;
  try {
    const res = await api('/api/config', 'PUT', state.config);
    state.config = res.config || state.config;
    if (res.antigravity) {
      state.overview = { ...(state.overview || {}), antigravity: res.antigravity };
    }
    state.savingConfig = false;
    markDirty(false, false);

    const changed = extractSettingsChanged(res);
    if (res.syncError) {
      toast('Saved config. Antigravity sync note: ' + res.syncError, 'err');
    } else if (res.synced) {
      if (changed) {
        showRestartHint('Antigravity settings updated. If new or changed models do not appear in the model picker, restart Antigravity (IDE or Desktop App).');
        toast('Saved & applied. Restart Antigravity if models do not appear.');
      } else {
        toast('Saved & applied.');
      }
    } else {
      toast('Saved configuration.');
    }
    await loadAll(false);
    return true;
  } catch (err) {
    state.savingConfig = false;
    toast('Save failed: ' + err.message, 'err');
    return false;
  } finally {
    state.savingConfig = false;
    if (btn) btn.disabled = false;
    if (pendingBtn) pendingBtn.disabled = false;
  }
}

async function applyAntigravitySync(triggerBtn) {
  if (triggerBtn) triggerBtn.disabled = true;
  try {
    if (state.dirty) {
      /* PUT /api/config already executes ?sync=1 and surfaces any syncError/settingsChanged. */
      await saveConfig();
      return;
    }
    const res = await api('/api/antigravity/sync', 'POST', { action: 'apply' });
    if (res.antigravity) {
      state.overview = { ...(state.overview || {}), antigravity: res.antigravity };
    }
    if (extractSettingsChanged(res)) {
      showRestartHint('Antigravity settings updated. If new or changed models do not appear in the model picker, restart Antigravity (IDE or Desktop App).');
      toast('Applied Antigravity integration. Restart Antigravity if models do not appear.');
    } else {
      toast('Antigravity integration applied.');
    }
    await loadAll(true);
  } catch (err) {
    toast('Apply failed: ' + err.message, 'err');
  } finally {
    if (triggerBtn) triggerBtn.disabled = false;
  }
}

async function runProbe(providerOrId, modelId, btn) {
  const payload = typeof providerOrId === 'object' && providerOrId !== null
    ? {
        providerId: providerOrId.id,
        modelId: modelId || providerOrId.models?.[0]?.id || '',
        baseUrl: providerOrId.baseUrl,
        api: providerOrId.api,
        auth: providerOrId.auth,
        apiKey: providerOrId.apiKey,
        accountId: providerOrId.accountId || '',
        customHeaders: providerOrId.customHeaders || {},
      }
    : { providerId: providerOrId, modelId: modelId || '' };
  const old = btn.textContent;
  const fromCatalog = btn.classList.contains('cat-test');
  btn.disabled = true;
  btn.textContent = '…';
  try {
    const res = await api('/api/test', 'POST', payload);
    const testedMid = res.modelId || payload.modelId;
    if (payload.providerId && testedMid) {
      state.modelTest[payload.providerId + '::' + testedMid] = {
        ok: !!res.ok,
        ms: res.latencyMs || 0,
        err: res.error || '',
      };
    }
    if (res.ok) toast(res.providerId + '/' + res.modelId + ' OK (' + res.latencyMs + 'ms)');
    else toast(res.providerId + ' failed: ' + res.error, 'err');
    await loadAll(true);
  } catch (err) {
    if (payload.providerId && payload.modelId) {
      state.modelTest[payload.providerId + '::' + payload.modelId] = { ok: false, ms: 0, err: err.message };
    }
    toast('Probe error: ' + err.message, 'err');
  } finally {
    btn.disabled = false;
    btn.textContent = old;
    if (fromCatalog) {
      const hadFocus = document.activeElement === btn;
      renderModelCatalog();
      if (hadFocus && payload.providerId && payload.modelId) {
        const nextBtn = Array.from(document.querySelectorAll('#models-catalog .cat-test')).find(
          (x) => x.dataset.p === payload.providerId && x.dataset.m === payload.modelId
        );
        if (nextBtn) nextBtn.focus();
      }
    }
  }
}

async function runToolTest(providerOrId, modelId, btn) {
  const payload = typeof providerOrId === 'object' && providerOrId !== null
    ? {
        providerId: providerOrId.id,
        modelId: modelId || providerOrId.models?.[0]?.id || '',
        baseUrl: providerOrId.baseUrl,
        api: providerOrId.api,
        auth: providerOrId.auth,
        apiKey: providerOrId.apiKey,
        accountId: providerOrId.accountId || '',
        customHeaders: providerOrId.customHeaders || {},
      }
    : { providerId: providerOrId, modelId: modelId || '' };
  const old = btn.textContent;
  btn.disabled = true;
  btn.textContent = '…';
  try {
    const res = await api('/api/test-tools', 'POST', payload);
    if (res.ok) toast(res.providerId + '/' + res.modelId + ' tools OK (' + res.latencyMs + 'ms)');
    else toast('Tool test failed: ' + res.error, 'err');
  } catch (err) {
    toast('Tool test error: ' + err.message, 'err');
  } finally {
    btn.disabled = false;
    btn.textContent = old;
  }
}

/* ---------- ChatGPT OAuth Pool ---------- */
function fmtCooldown(ms) {
  const sec = Math.max(0, Math.ceil(ms / 1000));
  if (sec >= 60) return Math.floor(sec / 60) + 'm ' + (sec % 60) + 's';
  return sec + 's';
}

function renderChatGPTAccounts() {
  const el = $('#chatgpt-accounts');
  if (!el) return;
  const list = state.overview?.chatgptAccounts || [];
  const pool = state.overview?.chatgptPool || { strategy: 'fill-first', stickyLimit: 3 };
  const now = Date.now();
  const ready = list.filter((a) => !a.disabled && a.status === 'connected' && !(a.cooldownUntil > now)).length;

  const readyEl = $('#chatgpt-pool-ready');
  if (readyEl) {
    readyEl.textContent = ready + '/' + list.length + ' ready';
    readyEl.className = 'badge ' + (list.length === 0 ? 'b-gray' : ready > 0 ? 'b-ok' : 'b-warn');
  }
  const stratEl = $('#chatgpt-pool-strategy');
  if (stratEl && document.activeElement !== stratEl) stratEl.value = pool.strategy || 'fill-first';
  const stickyEl = $('#chatgpt-pool-sticky');
  if (stickyEl && document.activeElement !== stickyEl) stickyEl.value = pool.stickyLimit || 3;
  const wakeEl = $('#chatgpt-pool-wake');
  if (wakeEl && document.activeElement !== wakeEl) wakeEl.checked = !!pool.wakeUp;
  const wakeModelEl = $('#chatgpt-pool-wake-model');
  if (wakeModelEl && document.activeElement !== wakeModelEl) {
    const ids = (state.config?.providers || []).filter((p) => p.enabled && p.auth === 'chatgpt-oauth')
      .flatMap((p) => (p.models || []).map((m) => m.id)).filter((id) => !/spark/i.test(id));
    const auto = state.overview?.chatgptWakeModel || '';
    const chosen = pool.wakeModel || '';
    const opts = [['', 'Auto (smallest)' + (auto && !chosen ? ': ' + auto : '')]].concat([...new Set(ids)].map((id) => [id, id]));
    wakeModelEl.innerHTML = opts.map(([v, t]) => '<option value="' + esc(v) + '"' + (v === chosen ? ' selected' : '') + '>' + esc(t) + '</option>').join('');
  }
  const stickyWrap = $('#chatgpt-sticky-wrap');
  if (stickyWrap) stickyWrap.classList.toggle('hidden', (pool.strategy || 'fill-first') !== 'round-robin');
  const resetBtn = $('#btn-chatgpt-reset-cooldowns');
  if (resetBtn) resetBtn.classList.toggle('hidden', !list.some((a) => a.cooldownUntil > now));

  if (!list.length) {
    el.innerHTML = 'No ChatGPT account yet. Click <strong>+ Add account</strong> (Codex OAuth works on Free plans) or <strong>Import ~/.codex</strong>.';
    return;
  }
  el.innerHTML = list.map((a, i) => {
    const cooling = a.cooldownUntil > now;
    let statusBadge;
    if (a.disabled) statusBadge = '<span class="badge b-gray">Disabled</span>';
    else if (a.status === 'reauth_required') statusBadge = '<span class="badge b-err">Re-auth needed</span>';
    else if (cooling) statusBadge = '<span class="badge b-warn" data-cooldown-until="' + (Number(a.cooldownUntil) || 0) + '" title="' + esc(a.cooldownReason || 'rate limited') + '">Cooldown ' + fmtCooldown(a.cooldownUntil - now) + '</span>';
    else statusBadge = '<span class="badge b-ok">Ready</span>';
    return '<div class="acct-row">' +
      '<label class="switch">' +
        '<input type="checkbox" class="cgpt-en" aria-label="Enable account ' + esc(a.email || a.name || a.id) + ' in pool" data-id="' + esc(a.id) + '" ' + (a.disabled ? '' : 'checked') + ' />' +
        '<span class="switch-track" aria-hidden="true"></span>' +
      '</label>' +
      '<span class="acct-name">' + esc(a.email || a.name || a.id) + '</span>' +
      '<span class="badge b-gray">' + esc(a.authMode || 'codex') + (a.planType ? ' · ' + esc(a.planType) : '') + '</span>' +
      statusBadge +
      (cooling && !a.disabled ? '<button type="button" class="btn btn-sm cgpt-reset" data-id="' + esc(a.id) + '">Reset</button>' : '') +
      (a.status === 'reauth_required' ? '<button type="button" class="btn btn-sm cgpt-reauth" data-id="' + esc(a.id) + '">Re-auth</button>' : '') +
      (Number(a.requestCount) ? '<span class="badge b-gray" title="Requests served this session">' + Number(a.requestCount) + ' req</span>' : '') +
      (Number(a.lastWakeAt) ? '<span class="badge b-gray" title="A wake-up request started the 5-hour window of this account">woken ' + esc(new Date(Number(a.lastWakeAt)).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' })) + '</span>' : '') +
      '<span class="spacer"></span>' +
      '<button type="button" class="icon-btn sm cgpt-up" data-i="' + i + '" title="Move up (higher priority)" aria-label="Move account up" ' + (i === 0 ? 'disabled' : '') + '>↑</button>' +
      '<button type="button" class="icon-btn sm cgpt-down" data-i="' + i + '" title="Move down" aria-label="Move account down" ' + (i === list.length - 1 ? 'disabled' : '') + '>↓</button>' +
      '<button type="button" class="ghost-btn sm danger cgpt-del" data-id="' + esc(a.id) + '" aria-label="Sign out ' + esc(a.email || a.name || a.id) + '" title="Sign out">×</button>' +
    '</div>';
  }).join('');

  el.querySelectorAll('.cgpt-en').forEach((b) => {
    b.onchange = async () => {
      try {
        await api('/api/chatgpt/toggle', 'POST', { accountId: b.dataset.id, enabled: b.checked });
        toast(b.checked ? 'Account enabled.' : 'Account disabled.');
        loadAll(true);
      } catch (err) { toast('Toggle failed: ' + err.message, 'err'); b.checked = !b.checked; }
    };
  });
  el.querySelectorAll('.cgpt-reset').forEach((b) => {
    b.onclick = async () => {
      try {
        await api('/api/chatgpt/reset-cooldown', 'POST', { accountId: b.dataset.id });
        toast('Cooldown cleared.');
        loadAll(true);
      } catch (err) { toast('Reset failed: ' + err.message, 'err'); }
    };
  });
  el.querySelectorAll('.cgpt-reauth').forEach((b) => {
    b.onclick = () => {
      const mode = list.find((a) => a.id === b.dataset.id)?.authMode || 'codex';
      const modeSel = $('#chatgpt-auth-mode');
      if (modeSel) modeSel.value = mode;
      $('#btn-chatgpt-signin').click();
    };
  });
  const reorder = async (from, to) => {
    const ids = list.map((a) => a.id);
    if (to < 0 || to >= ids.length) return;
    const [moved] = ids.splice(from, 1);
    ids.splice(to, 0, moved);
    try {
      await api('/api/chatgpt/reorder', 'POST', { order: ids });
      loadAll(true);
    } catch (err) { toast('Reorder failed: ' + err.message, 'err'); }
  };
  el.querySelectorAll('.cgpt-up').forEach((b) => { b.onclick = () => reorder(Number(b.dataset.i), Number(b.dataset.i) - 1); });
  el.querySelectorAll('.cgpt-down').forEach((b) => { b.onclick = () => reorder(Number(b.dataset.i), Number(b.dataset.i) + 1); });
  el.querySelectorAll('.cgpt-del').forEach((b) => {
    b.onclick = async () => {
      const account = list.find((a) => a.id === b.dataset.id);
      if (!(await confirmDialog('Sign out and remove ChatGPT account “' + (account?.email || account?.name || b.dataset.id) + '”? This takes effect immediately.', 'Sign out'))) return;
      try {
        await api('/api/chatgpt/remove', 'POST', { accountId: b.dataset.id });
        toast('Removed ChatGPT account.');
        loadAll(true);
      } catch (err) { toast('Sign out failed: ' + err.message, 'err'); }
    };
  });
}

setInterval(() => {
  const now = Date.now();
  document.querySelectorAll('[data-cooldown-until]').forEach((el) => {
    const until = Number(el.dataset.cooldownUntil || 0);
    if (until <= now) { el.textContent = 'Ready'; el.className = 'badge b-ok'; return; }
    el.textContent = 'Cooldown ' + fmtCooldown(until - now);
  });
}, 1000);

/* ---------- Discovery & Presets ---------- */
async function detectLocalRuntimes(btn) {
  if (!state.config) { toast('Gateway offline — cannot scan yet.', 'err'); return; }
  const old = btn.textContent;
  btn.disabled = true;
  btn.textContent = 'Scanning…';
  try {
    const res = await api('/api/detect-local', 'GET');
    const rts = res.runtimes || [];
    if (!rts.length) { toast('No local runtimes found (Ollama/LM Studio/vLLM/llama.cpp).', 'err'); return; }
    for (const rt of rts) {
      if (!rt.models?.length) continue;
      const batchUsed = new Set();
      const models = rt.models.map((mid) => ({
        id: mid, alias: uniqueAlias(mid, rt.id, batchUsed), name: mid, enabled: true,
        inputs: ['text'], reasoning: false, thinking: { mode: 'off', efforts: ['low', 'medium', 'high'], defaultLevel: 'high' },
        contextWindow: 128000, maxTokens: 16384, defaultMaxOut: 8192, supportsTools: true,
      }));
      const existing = state.config.providers.find((p) => p.id === rt.id);
      if (existing) {
        const have = new Set((existing.models || []).map((m) => m.id));
        for (const m of models) if (!have.has(m.id)) existing.models.push(m);
      } else {
        state.config.providers.push({
          id: rt.id, name: rt.name, enabled: true, api: rt.api, baseUrl: rt.baseUrl, auth: 'none', apiKey: '', source: 'local', models,
        });
      }
    }
    markDirty(true);
    renderProviders();
    renderRoutingForm();
    toast('Detected ' + rts.length + ' local runtime(s). Click Save & Apply.');
  } catch (err) {
    toast('Detect failed: ' + err.message, 'err');
  } finally {
    btn.disabled = false;
    btn.textContent = old;
  }
}

async function fetchModelsForProvider(pi, btn) {
  const p = state.config.providers[pi];
  if (!p || !p.baseUrl) { toast('Enter a Base URL first (Settings).', 'err'); return; }
  const old = btn.textContent;
  btn.disabled = true;
  btn.textContent = 'Fetching…';
  try {
    const res = await api('/api/models', 'POST', {
      providerId: p.id,
      baseUrl: p.baseUrl,
      api: p.api,
      auth: p.auth,
      apiKey: p.apiKey,
      accountId: p.accountId || '',
      customHeaders: p.customHeaders || {},
    });
    if (!res.ok) throw new Error(res.error || 'discovery failed');
    const discovered = res.models || [];
    if (!discovered.length) { toast('Upstream returned no models.', 'err'); return; }
    state.discovered[p.id] = { models: discovered, filter: '' };
    renderProviders();
    toast('Discovered ' + discovered.length + ' model(s) — click to add.');
  } catch (err) {
    toast('Fetch models failed: ' + err.message, 'err');
  } finally {
    btn.disabled = false;
    btn.textContent = old;
  }
}

function addProviderPreset(kind) {
  if (!state.config) { toast('Gateway offline — cannot add provider yet.', 'err'); return; }
  const n = state.config.providers.length + 1;
  const presets = {
    anthropic: { id: 'anthropic-' + n, name: 'Anthropic ' + n, api: 'anthropic-messages', auth: 'apiKey', baseUrl: 'https://api.anthropic.com', model: 'claude-sonnet-4-5' },
    openai: { id: 'openai-' + n, name: 'OpenAI ' + n, api: 'openai-compatible', auth: 'bearer', baseUrl: 'https://api.openai.com/v1', model: 'gpt-4.1' },
    'openai-responses': { id: 'openai-resp-' + n, name: 'OpenAI Responses ' + n, api: 'openai-responses', auth: 'bearer', baseUrl: 'https://api.openai.com/v1', model: 'gpt-5.4' },
    openrouter: { id: 'openrouter-' + n, name: 'OpenRouter ' + n, api: 'openai-compatible', auth: 'bearer', baseUrl: 'https://openrouter.ai/api/v1', model: 'anthropic/claude-sonnet-4.5' },
    deepseek: { id: 'deepseek-' + n, name: 'DeepSeek ' + n, api: 'openai-compatible', auth: 'bearer', baseUrl: 'https://api.deepseek.com/v1', model: 'deepseek-chat' },
    groq: { id: 'groq-' + n, name: 'Groq ' + n, api: 'openai-compatible', auth: 'bearer', baseUrl: 'https://api.groq.com/openai/v1', model: 'llama-3.3-70b-versatile' },
    together: { id: 'together-' + n, name: 'Together AI ' + n, api: 'openai-compatible', auth: 'bearer', baseUrl: 'https://api.together.xyz/v1', model: 'meta-llama/Llama-3.3-70B-Instruct-Turbo' },
    fireworks: { id: 'fireworks-' + n, name: 'Fireworks AI ' + n, api: 'openai-compatible', auth: 'bearer', baseUrl: 'https://api.fireworks.ai/inference/v1', model: 'accounts/fireworks/models/deepseek-v3' },
    gemini: { id: 'gemini-api-' + n, name: 'Google AI Studio ' + n, api: 'openai-compatible', auth: 'bearer', baseUrl: 'https://generativelanguage.googleapis.com/v1beta/openai', model: 'gemini-2.5-pro' },
    qwen: { id: 'qwen-' + n, name: 'Qwen / DashScope ' + n, api: 'openai-compatible', auth: 'bearer', baseUrl: 'https://dashscope-intl.aliyuncs.com/compatible-mode/v1', model: 'qwen-max' },
    zai: { id: 'zai-' + n, name: 'Z.ai / GLM ' + n, api: 'openai-compatible', auth: 'bearer', baseUrl: 'https://api.z.ai/api/paas/v4', model: 'glm-5.3' },
    kimi: { id: 'kimi-' + n, name: 'Moonshot / Kimi ' + n, api: 'openai-compatible', auth: 'bearer', baseUrl: 'https://api.moonshot.ai/v1', model: 'kimi-k2.5' },
    ollama: { id: 'ollama-' + n, name: 'Ollama (Local) ' + n, api: 'openai-compatible', auth: 'none', baseUrl: 'http://127.0.0.1:11434/v1', model: 'llama3.3' },
    lmstudio: { id: 'lmstudio-' + n, name: 'LM Studio (Local) ' + n, api: 'openai-compatible', auth: 'none', baseUrl: 'http://127.0.0.1:1234/v1', model: 'local-model' },
  };
  const p = presets[kind] || presets.openai;
  const isReasoning = p.api === 'anthropic-messages' || p.api === 'openai-responses';
  state.config.providers.push({
    id: p.id, name: p.name, enabled: true, api: p.api, baseUrl: p.baseUrl, auth: p.auth, apiKey: '', source: p.auth === 'none' ? 'local' : 'manual',
    models: [{
      id: p.model, alias: uniqueAlias(p.model), name: p.model, enabled: true, inputs: ['text'],
      reasoning: isReasoning, thinking: { mode: isReasoning ? 'anthropic-adaptive' : 'off', efforts: ['low', 'medium', 'high'], defaultLevel: 'high' },
      contextWindow: 200000, maxTokens: 32768, defaultMaxOut: 16384, supportsTools: true,
    }],
  });
  state.openSettings[p.id] = true;
  markDirty(true);
  renderProviders();
  renderRoutingForm();
}

/* ---------- Init ---------- */
function init() {
  syncTheme();
  new MutationObserver(() => syncTheme()).observe(document.documentElement, {
    attributes: true,
    attributeFilter: ['style'],
  });
  if (window.matchMedia) {
    const mq = window.matchMedia('(prefers-color-scheme: dark)');
    if (typeof mq.addEventListener === 'function') mq.addEventListener('change', syncTheme);
  }
  requestAnimationFrame(syncTheme);

  $$('#tabs .tab').forEach((b) => { b.onclick = () => setTab(b.dataset.tab); });
  $$('#more-tabs .subtab').forEach((b) => { b.onclick = () => setSubview(b.dataset.sub); });
  bindTablistKeys('#tabs', '.tab', (b) => setTab(b.dataset.tab));
  bindTablistKeys('#more-tabs', '.subtab', (b) => setSubview(b.dataset.sub));

  $('#model-search').oninput = (e) => { state.modelSearch = e.target.value; renderModelCatalog(); };
  $$('#chart-range .seg-btn').forEach((b) => {
    b.onclick = () => {
      state.chartRange = b.dataset.range;
      $$('#chart-range .seg-btn').forEach((x) => x.classList.toggle('active', x === b));
      renderUsage();
    };
  });
  $$('#feed-qf .seg-btn').forEach((b) => {
    b.onclick = () => {
      state.feedQF = b.dataset.q;
      $$('#feed-qf .seg-btn').forEach((x) => x.classList.toggle('active', x === b));
      renderActivity();
    };
  });
  $('#feed-search').oninput = (e) => { state.feedSearch = e.target.value; renderActivity(); };

  $('#btn-theme').onclick = toggleThemeOverride;
  $('#btn-refresh').onclick = () => {
    loadAll(true);
    if (state.tab === 'usage') loadChatGPTUsage(true);
  };
  $('#btn-refresh-quota').onclick = () => loadChatGPTUsage(true);
  $('#btn-save').onclick = saveConfig;
  $('#btn-retry-offline').onclick = async (e) => {
    const btn = e.currentTarget;
    btn.disabled = true;
    btn.textContent = 'Retrying…';
    try { await loadAll(false); } finally { btn.disabled = false; btn.textContent = 'Retry'; }
  };
  $('#btn-welcome-connect').onclick = () => { setTab('connect'); $('#connect-api-heading')?.focus(); };
  $('#btn-connect-models').onclick = () => { setTab('connect'); $('#connect-api-heading')?.focus(); };
  $('#btn-pending-apply').onclick = (e) => applyAntigravitySync(e.currentTarget);
  $('#btn-dismiss-restart').onclick = dismissRestartHint;

  $('#btn-add-provider').onclick = () => addProviderPreset($('#preset-select').value);
  $('#btn-detect-local').onclick = (e) => detectLocalRuntimes(e.currentTarget);

  $('#btn-chatgpt-signin').onclick = async (e) => {
    const btn = e.currentTarget;
    const urlBox = $('#chatgpt-signin-url');
    const urlLink = $('#chatgpt-signin-link');
    btn.disabled = true;
    btn.textContent = 'Browser…';
    try {
      const mode = $('#chatgpt-auth-mode')?.value || 'codex';
      try {
        await api('/api/chatgpt/signin', 'POST', { mode });
      } catch (startErr) {
        if (!(startErr.status === 409 || startErr.data?.conflict)) throw startErr;
        toast('ChatGPT sign-in already in progress — waiting for browser…');
      }
      const deadline = Date.now() + 610000;
      for (;;) {
        await new Promise((r) => setTimeout(r, 1500));
        const st = (await api('/api/chatgpt/signin/status', 'GET')).status || {};
        if (st.loginUrl && /^https?:\\/\\//i.test(st.loginUrl) && urlBox && urlLink) {
          urlLink.href = st.loginUrl;
          urlBox.classList.remove('hidden');
        }
        if (st.status === 'success') {
          toast('Signed in: ' + (st.account?.email || st.account?.id));
          loadAll(true);
          break;
        }
        if (st.status === 'error' || st.status === 'cancelled') throw new Error(st.error || 'Sign-in ' + st.status);
        if (st.status === 'idle') throw new Error('Sign-in flow is no longer running');
        if (Date.now() > deadline) throw new Error('Sign-in timed out — please try again');
      }
    } catch (err) {
      toast('ChatGPT sign-in failed: ' + err.message, 'err');
    } finally {
      if (urlBox) urlBox.classList.add('hidden');
      btn.disabled = false;
      btn.textContent = '+ Add account';
    }
  };
  $('#btn-chatgpt-cancel').onclick = async () => {
    try {
      await api('/api/chatgpt/cancel', 'POST', {});
      toast('ChatGPT sign-in cancelled.');
    } catch (err) { toast('Cancel failed: ' + err.message, 'err'); }
  };
  $('#btn-chatgpt-copy-url').onclick = async () => {
    const url = $('#chatgpt-signin-link')?.href || '';
    if (await copyText(url)) toast('Login URL copied.');
    else toast('Clipboard unavailable — copy the link manually.', 'err');
  };
  const savePoolCfg = async () => {
    try {
      const strategy = $('#chatgpt-pool-strategy').value;
      const stickyLimit = Number($('#chatgpt-pool-sticky').value) || 3;
      await api('/api/chatgpt/pool', 'POST', { strategy, stickyLimit });
      toast('Pool: ' + strategy + (strategy === 'round-robin' ? ' (sticky ' + stickyLimit + ')' : ''));
      loadAll(true);
    } catch (err) { toast('Pool update failed: ' + err.message, 'err'); }
  };
  $('#chatgpt-pool-strategy').onchange = savePoolCfg;
  $('#chatgpt-pool-wake').onchange = async (e) => {
    const wakeUp = !!e.target.checked;
    try {
      await api('/api/chatgpt/pool', 'POST', { wakeUp });
      toast(wakeUp ? 'Idle accounts will be woken automatically.' : 'Wake-up turned off.');
      loadAll(true);
    } catch (err) { e.target.checked = !wakeUp; toast('Pool update failed: ' + err.message, 'err'); }
  };
  $('#chatgpt-pool-wake-model').onchange = async (e) => {
    const wakeModel = e.target.value;
    try {
      await api('/api/chatgpt/pool', 'POST', { wakeModel });
      toast('Wake-up model: ' + (wakeModel || 'auto (smallest)'));
      loadAll(true);
    } catch (err) { toast('Pool update failed: ' + err.message, 'err'); }
  };
  $('#btn-plugin-remove').onclick = async (e) => {
    const btn = e.currentTarget; // currentTarget is null once the handler awaits
    const ok = await confirmDialog('Remove Liftgate Studio from Antigravity? The gateway and routing keep running. While Antigravity is open the removal waits, and finishes when you close it.', 'Remove plugin');
    if (!ok) return;
    btn.disabled = true;
    try {
      const r = await api('/api/plugin/uninstall', 'POST', {});
      if (r?.removal?.pending) toast('Close Antigravity to finish removing the plugin.');
      else toast('Plugin removed. Restart Antigravity.');
      loadAll(true);
    } catch (err) { toast('Remove failed: ' + err.message, 'err'); }
    finally { btn.disabled = false; }
  };
  $('#btn-plugin-remove-cancel').onclick = async () => {
    try {
      await api('/api/plugin/uninstall', 'POST', { cancel: true });
      toast('Plugin removal cancelled.');
      loadAll(true);
    } catch (err) { toast('Cancel failed: ' + err.message, 'err'); }
  };
  $('#btn-chatgpt-wake-now').onclick = async (e) => {
    const btn = e.currentTarget;
    btn.disabled = true;
    try {
      const r = await api('/api/chatgpt/wake', 'POST', {});
      const results = r?.results || [];
      const ok = results.filter((x) => x.ok).length;
      const failed = results.filter((x) => !x.ok);
      if (!results.length) toast('No idle accounts: every 5-hour window is already running.');
      else if (!failed.length) toast('Woke ' + ok + ' account' + (ok === 1 ? '' : 's') + '.');
      else toast('Woke ' + ok + ', failed ' + failed.length + ': ' + (failed[0].message || 'error'), 'err');
      loadAll(true);
    } catch (err) { toast('Wake-up failed: ' + err.message, 'err'); }
    finally { btn.disabled = false; }
  };
  $('#chatgpt-pool-sticky').onchange = savePoolCfg;
  $('#btn-chatgpt-reset-cooldowns').onclick = async () => {
    try {
      await api('/api/chatgpt/reset-cooldown', 'POST', {});
      toast('All cooldowns cleared.');
      loadAll(true);
    } catch (err) { toast('Reset failed: ' + err.message, 'err'); }
  };
  $('#btn-chatgpt-import-codex').onclick = async (e) => {
    const btn = e.currentTarget;
    btn.disabled = true;
    btn.textContent = 'Importing…';
    try {
      const res = await api('/api/chatgpt/import-codex', 'POST', {});
      if (!res.ok) throw new Error(res.error || 'Import failed');
      toast('Imported Codex login: ' + (res.account?.email || res.account?.id));
      loadAll(true);
    } catch (err) { toast('Import ~/.codex failed: ' + err.message, 'err'); }
    finally { btn.disabled = false; btn.textContent = 'Import ~/.codex'; }
  };
  $('#btn-chatgpt-models').onclick = async (e) => {
    if (!state.config) { toast('Gateway offline — cannot add models yet.', 'err'); return; }
    const btn = e.currentTarget;
    btn.disabled = true;
    btn.textContent = 'Fetching…';
    try {
      const res = await api('/api/chatgpt/models', 'POST', {});
      if (!res.ok) throw new Error(res.error || 'Failed to fetch models');
      const list = res.models || [];
      if (!list.length) { toast('No subscription models returned.', 'err'); return; }
      const isCodex = (res.authMode || res.account?.authMode) === 'codex';
      const defaultCtx = isCodex ? 272000 : 400000;
      const batchUsed = new Set();
      const models = list.map((m) => {
        const efforts = (m.reasoningEfforts && m.reasoningEfforts.length) ? m.reasoningEfforts : ['low', 'medium', 'high'];
        return {
          id: m.id, alias: uniqueAlias(m.id, 'chatgpt-sub', batchUsed), name: m.name || m.id, enabled: true,
          inputs: (m.inputs && m.inputs.length) ? m.inputs : ['text', 'image'],
          reasoning: m.reasoning !== false,
          thinking: { mode: 'anthropic-adaptive', efforts, defaultLevel: m.defaultEffort || 'medium' },
          contextWindow: m.contextWindow || defaultCtx, maxTokens: 128000, defaultMaxOut: 16384, supportsTools: true,
        };
      });
      const idx = state.config.providers.findIndex((p) => p.id === 'chatgpt-sub');
      // Keep the user's settings for models that are already configured.
      const prevModels = idx >= 0 ? (state.config.providers[idx].models || []) : [];
      models.forEach((m, i) => {
        const prev = prevModels.find((x) => x.id === m.id);
        if (prev) models[i] = prev;
      });
      const prov = {
        id: 'chatgpt-sub', name: 'ChatGPT Subscription', enabled: true, api: 'openai-responses',
        baseUrl: res.baseUrl || (isCodex ? 'https://chatgpt.com/backend-api/codex' : 'https://api.openai.com/v1'),
        auth: 'chatgpt-oauth', accountId: '', source: 'chatgpt', models,
      };
      if (idx >= 0) {
        const existing = state.config.providers[idx];
        prov.accountId = existing.accountId || '';
        const have = new Set(models.map((m) => m.id));
        for (const m of existing.models || []) if (!have.has(m.id)) models.push(m);
        state.config.providers[idx] = prov;
      } else {
        state.config.providers.push(prov);
      }
      markDirty(true);
      renderProviders();
      renderRoutingForm();
      toast('Fetched ' + models.length + ' ChatGPT model(s) — pool mode. Click Save & Apply.');
    } catch (err) { toast('ChatGPT models failed: ' + err.message, 'err'); }
    finally { btn.disabled = false; btn.textContent = 'Fetch & add models'; }
  };

  $('#btn-reset-metrics').onclick = async () => {
    try { await api('/api/metrics/reset', 'POST', {}); toast('Cleared metrics.'); loadAll(true); }
    catch (err) { toast(err.message, 'err'); }
  };
  $('#btn-reset-breakers').onclick = async () => {
    try { await api('/api/breaker/reset', 'POST', {}); toast('Reset breakers.'); loadAll(true); }
    catch (err) { toast(err.message, 'err'); }
  };
  $('#btn-agy-apply').onclick = (e) => applyAntigravitySync(e.currentTarget);
  $('#btn-agy-remove').onclick = async (e) => {
    const btn = e.currentTarget;
    if (!(await confirmDialog('Remove all Liftgate models from Antigravity (App and IDE settings)? Your providers stay saved; Apply integration brings them back.'))) return;
    btn.disabled = true;
    try {
      const res = await api('/api/antigravity/sync', 'POST', { action: 'remove' });
      if (res.antigravity) state.overview = { ...(state.overview || {}), antigravity: res.antigravity };
      if (extractSettingsChanged(res)) {
        showRestartHint('Antigravity settings updated. If removed models still appear in the model picker, restart Antigravity (IDE or Desktop App).');
      }
      toast('Removed Antigravity integration.');
      loadAll(true);
    } catch (err) {
      toast('Remove failed: ' + err.message, 'err');
    } finally {
      btn.disabled = false;
    }
  };
  document.querySelectorAll('.pipe-node[data-jump]').forEach((b) => {
    b.onclick = () => {
      const input = document.getElementById(b.dataset.jump);
      if (!input) return;
      const box = input.closest('.field, .row, .setting, .toggle-row') || input.parentElement;
      box.scrollIntoView({ behavior: 'smooth', block: 'center' });
      box.classList.add('jump-flash');
      setTimeout(() => box.classList.remove('jump-flash'), 1200);
      input.focus({ preventScroll: true });
    };
  });
  $('#btn-copy-snippet').onclick = async () => {
    const snippet = $('#agy-snippet');
    if (await copyText(snippet.textContent)) { toast('Copied JSON.'); return; }
    const range = document.createRange();
    range.selectNodeContents(snippet);
    const sel = window.getSelection();
    sel.removeAllRanges();
    sel.addRange(range);
    toast('Clipboard blocked here — JSON selected, press Ctrl+C.', 'err');
  };
  ['#sub-routing', '#sub-integration', '#panel-advanced'].forEach((s) => {
    $(s).addEventListener('change', () => markDirty(true));
    $(s).addEventListener('input', () => markDirty(true));
  });

  loadAll(false);
  setInterval(() => loadAll(true), 3500);
}
init();
</script>
</body>
</html>`;

const app = new SidecarApp();

app.page('/', () => new Response(HTML, { contentType: 'text/html; charset=utf-8' }));

app.api('/api/overview', () => proxyGateway('/api/v1/overview'), 'GET');
app.api('/api/config', () => proxyGateway('/api/v1/config'), 'GET');
app.api('/api/config', (data) => proxyGateway('/api/v1/config?sync=1', { method: 'PUT', body: JSON.stringify(data || {}) }), 'PUT');
app.api('/api/test', (data) => proxyGateway('/api/v1/providers/test', {
  method: 'POST',
  body: JSON.stringify(data || {}),
}, 25000), 'POST');
app.api('/api/test-tools', (data) => proxyGateway('/api/v1/providers/test-tools', {
  method: 'POST',
  body: JSON.stringify(data || {}),
}, 30000), 'POST');
app.api('/api/models', (data) => proxyGateway('/api/v1/providers/models', {
  method: 'POST',
  body: JSON.stringify(data || {}),
}), 'POST');
app.api('/api/detect-local', () => proxyGateway('/api/v1/providers/detect-local'), 'GET');
app.api('/api/chatgpt/accounts', () => proxyGateway('/api/v1/chatgpt/accounts'), 'GET');
app.api('/api/chatgpt/signin', (data) => proxyGateway('/api/v1/chatgpt/signin', {
  method: 'POST',
  body: JSON.stringify(data || {}),
}, 30000), 'POST');
app.api('/api/chatgpt/signin/status', () => proxyGateway('/api/v1/chatgpt/signin/status'), 'GET');
app.api('/api/chatgpt/cancel', (data) => proxyGateway('/api/v1/chatgpt/cancel', {
  method: 'POST',
  body: JSON.stringify(data || {}),
}), 'POST');
app.api('/api/chatgpt/import-codex', (data) => proxyGateway('/api/v1/chatgpt/import-codex', {
  method: 'POST',
  body: JSON.stringify(data || {}),
}), 'POST');
app.api('/api/chatgpt/activate', (data) => proxyGateway('/api/v1/chatgpt/activate', {
  method: 'POST',
  body: JSON.stringify(data || {}),
}), 'POST');
app.api('/api/chatgpt/remove', (data) => proxyGateway('/api/v1/chatgpt/remove', {
  method: 'POST',
  body: JSON.stringify(data || {}),
}), 'POST');
app.api('/api/chatgpt/models', (data) => proxyGateway('/api/v1/chatgpt/models', {
  method: 'POST',
  body: JSON.stringify(data || {}),
}), 'POST');
app.api('/api/chatgpt/pool', (data) => proxyGateway('/api/v1/chatgpt/pool', {
  method: 'POST',
  body: JSON.stringify(data || {}),
}), 'POST');
app.api('/api/plugin/uninstall', (data) => proxyGateway('/api/v1/plugin/uninstall', {
  method: 'POST',
  body: JSON.stringify(data || {}),
}), 'POST');
app.api('/api/chatgpt/wake', () => proxyGateway('/api/v1/chatgpt/wake', {
  method: 'POST',
  body: '{}',
}, 120000), 'POST');
app.api('/api/chatgpt/toggle', (data) => proxyGateway('/api/v1/chatgpt/toggle', {
  method: 'POST',
  body: JSON.stringify(data || {}),
}), 'POST');
app.api('/api/chatgpt/reorder', (data) => proxyGateway('/api/v1/chatgpt/reorder', {
  method: 'POST',
  body: JSON.stringify(data || {}),
}), 'POST');
app.api('/api/chatgpt/reset-cooldown', (data) => proxyGateway('/api/v1/chatgpt/reset-cooldown', {
  method: 'POST',
  body: JSON.stringify(data || {}),
}), 'POST');
app.api('/api/chatgpt/usage', () => proxyGateway('/api/v1/chatgpt/usage', {}, 18000), 'GET');
app.api('/api/chatgpt/usage', (data) => proxyGateway('/api/v1/chatgpt/usage', {
  method: 'POST',
  body: JSON.stringify(data || {}),
}, 18000), 'POST');
app.api('/api/antigravity/sync', (data) => proxyGateway('/api/v1/antigravity/sync', { method: 'POST', body: JSON.stringify(data || {}) }), 'POST');
app.api('/api/metrics/reset', () => proxyGateway('/api/v1/metrics/reset', { method: 'POST', body: '{}' }), 'POST');
app.api('/api/breaker/reset', () => proxyGateway('/api/v1/breaker/reset', { method: 'POST', body: '{}' }), 'POST');

app.run();
