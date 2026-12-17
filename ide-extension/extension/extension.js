const vscode = require('vscode');
const { execFile, spawn } = require('child_process');
const crypto = require('crypto');
const fs = require('fs');
const https = require('https');
const http = require('http');
const os = require('os');
const path = require('path');
const { promisify } = require('util');

const execFileAsync = promisify(execFile);

const GATEWAY_HOST = '127.0.0.1';
const GATEWAY_PORT = 24180;
const GATEWAY = `http://${GATEWAY_HOST}:${GATEWAY_PORT}`;
const LOCAL_APPDATA = process.env.LOCALAPPDATA || path.join(os.homedir(), 'AppData', 'Local');
const BIN_PATH = path.join(LOCAL_APPDATA, 'liftgate', 'bin', 'liftgate.exe');

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

function httpJson(urlPath, method = 'GET', bodyObj = null, timeoutMs = 4000) {
  return new Promise((resolve, reject) => {
    const payload = bodyObj !== null ? JSON.stringify(bodyObj) : null;
    const headers = { 'Content-Type': 'application/json' };
    if (payload !== null) {
      headers['Content-Length'] = Buffer.byteLength(payload);
    }
    const req = http.request(
      {
        hostname: GATEWAY_HOST,
        port: GATEWAY_PORT,
        path: urlPath,
        method,
        headers,
        timeout: timeoutMs,
      },
      (res) => {
        let raw = '';
        res.setEncoding('utf8');
        res.on('data', (chunk) => { raw += chunk; });
        res.on('end', () => {
          let data = {};
          try { data = raw ? JSON.parse(raw) : {}; } catch { data = { raw }; }
          resolve({ ok: res.statusCode >= 200 && res.statusCode < 300, status: res.statusCode, data });
        });
      },
    );
    req.on('timeout', () => req.destroy(new Error('Request timeout')));
    req.on('error', (err) => reject(err));
    if (payload !== null) req.write(payload);
    req.end();
  });
}

async function runExec(file, args, timeout = 15000, extraEnv = null) {
  try {
    const { stdout, stderr } = await execFileAsync(file, args, {
      timeout,
      windowsHide: true,
      maxBuffer: 2 * 1024 * 1024,
      env: extraEnv ? { ...process.env, ...extraEnv } : process.env,
    });
    return { ok: true, stdout: String(stdout || '').trim(), stderr: String(stderr || '').trim() };
  } catch (err) {
    return {
      ok: false,
      stdout: String(err && err.stdout ? err.stdout : '').trim(),
      stderr: String(err && err.stderr ? err.stderr : '').trim(),
      error: String(err && err.message ? err.message : err),
    };
  }
}

function verifyDeepSeekKey(apiKey) {
  return new Promise((resolve, reject) => {
    const req = https.request(
      {
        hostname: 'api.deepseek.com',
        path: '/user/balance',
        method: 'GET',
        headers: {
          Authorization: `Bearer ${apiKey}`,
          Accept: 'application/json',
        },
        timeout: 6000,
      },
      (res) => {
        let raw = '';
        res.setEncoding('utf8');
        res.on('data', (c) => { raw += c; });
        res.on('end', () => {
          if (res.statusCode === 401 || res.statusCode === 403) {
            return reject(new Error('DeepSeek API Key is invalid (HTTP ' + res.statusCode + ')'));
          }
          if (res.statusCode >= 200 && res.statusCode < 300) {
            try {
              const data = JSON.parse(raw || '{}');
              const infos = Array.isArray(data.balance_infos) ? data.balance_infos : [];
              const bal = infos.map((b) => `${b.total_balance} ${b.currency}`).filter(Boolean).join(', ');
              return resolve(bal || null);
            } catch {
              return resolve(null);
            }
          }
          resolve(null);
        });
      },
    );
    req.on('timeout', () => { req.destroy(); resolve(null); });
    req.on('error', () => resolve(null));
    req.end();
  });
}

async function fetchOverview(timeoutMs = 2500) {
  try {
    const res = await httpJson('/api/v1/overview', 'GET', null, timeoutMs);
    if (!res.ok) return { online: false, error: `HTTP ${res.status}` };
    const d = res.data || {};
    return {
      online: true,
      liveModels: Array.isArray(d.models) ? d.models : [],
      health: Array.isArray(d.health) ? d.health : [],
      inFlight: Number(d.inFlight || 0),
      desktopRouting: Boolean(d.antigravity && d.antigravity.desktopHook && d.antigravity.desktopHook.installed),
    };
  } catch (err) {
    return { online: false, error: String(err && err.message ? err.message : err) };
  }
}

async function fetchMaskedProviders() {
  try {
    const res = await httpJson('/api/v1/config', 'GET', null, 2500);
    if (!res.ok || !res.data) return [];
    const cfg = res.data.config || res.data;
    const providers = Array.isArray(cfg.providers) ? cfg.providers : [];
    return providers.map((p) => ({
      id: p.id || p.name || '',
      name: p.name || p.id || '',
      type: p.type || '',
      enabled: p.enabled !== false,
      models: Array.isArray(p.models)
        ? p.models.map((m) => ({
            id: m.id || '',
            label: m.label || m.name || m.id || '',
            enabled: m.enabled !== false,
          }))
        : [],
    }));
  } catch {
    return [];
  }
}

async function getDoctorSummary() {
  if (!fs.existsSync(BIN_PATH)) {
    return { binExists: false, error: `Binary not found: ${BIN_PATH}` };
  }
  const res = await runExec(BIN_PATH, ['doctor', '--json'], 12000);
  const raw = res.stdout || res.stderr;
  try {
    const doc = JSON.parse(raw);
    return {
      binExists: true,
      version: doc.version || 'unknown',
      providers: Number(doc.providers || 0),
      validationOk: Boolean(doc.validationOk),
      chatgptAccounts: Array.isArray(doc.chatgptAccounts)
        ? doc.chatgptAccounts.map((a) => ({
            email: a.email || a.name || a.id || 'unknown',
            planType: a.planType || 'unknown',
            status: a.status || 'unknown',
            active: Boolean(a.active),
          }))
        : [],
      syncedKeys: doc.antigravity && Array.isArray(doc.antigravity.syncedKeys) ? doc.antigravity.syncedKeys : [],
      inSync: Boolean(doc.antigravity && doc.antigravity.inSync),
      ideInSync: Boolean(doc.antigravity && doc.antigravity.ide && doc.antigravity.ide.inSync),
    };
  } catch {
    return {
      binExists: true,
      error: res.error || res.stderr || 'Failed to parse liftgate doctor --json output',
    };
  }
}

// The IDE is routed through its own settings ("jetski.cloudCodeUrl", written
// by `liftgate sync-antigravity`). The Desktop App is routed separately (on
// Windows through the User environment); the master switch leaves it alone.
const CLOUD_CODE_SETTING = 'jetski.cloudCodeUrl';

function readCloudCodeUrl() {
  return String(vscode.workspace.getConfiguration().get(CLOUD_CODE_SETTING) || '').trim().replace(/\/+$/, '');
}

// The IDE reads the setting once at startup, so remember what this session got.
const CLOUD_CODE_URL_AT_START = readCloudCodeUrl();

function getRoutingState() {
  return { envEnabled: readCloudCodeUrl() === GATEWAY };
}

async function startGateway() {
  if (!fs.existsSync(BIN_PATH)) throw new Error(`Binary not found: ${BIN_PATH}`);
  const cur = await fetchOverview(1200);
  if (cur.online) return { ok: true, alreadyRunning: true };
  // On Windows the Startup launcher restarts the gateway if it crashes.
  const vbs = process.platform === 'win32' && process.env.APPDATA
    ? path.join(process.env.APPDATA, 'Microsoft', 'Windows', 'Start Menu', 'Programs', 'Startup', 'liftgate.vbs')
    : '';
  const child = vbs && fs.existsSync(vbs)
    ? spawn('wscript.exe', [vbs], { detached: true, stdio: 'ignore', windowsHide: true })
    : spawn(BIN_PATH, ['serve'], { detached: true, stdio: 'ignore', windowsHide: true });
  child.unref();
  for (let i = 0; i < 20; i += 1) {
    await sleep(250);
    const probe = await fetchOverview(1000);
    if (probe.online) return { ok: true, started: true };
  }
  throw new Error('Started liftgate serve, but gateway did not respond within 5s');
}

async function stopGateway() {
  // A clean stop also hands Antigravity its own backend back until the next start.
  const r = await runExec(BIN_PATH, ['stop'], 15000);
  if (!r.ok) {
    // Builds before 2.0.2 have no `stop`.
    await runExec('taskkill.exe', ['/IM', 'liftgate.exe', '/F'], 8000);
  }
  await sleep(300);
  const probe = await fetchOverview(1000);
  return { ok: !probe.online };
}

async function relaunchAntigravity() {
  const script = `
    $candidates = @(
      (Join-Path $env:LOCALAPPDATA 'Programs\\Antigravity IDE\\Antigravity.exe'),
      (Join-Path $env:LOCALAPPDATA 'Programs\\antigravity\\Antigravity.exe'),
      (Join-Path $env:LOCALAPPDATA 'Programs\\Antigravity 2\\Antigravity.exe'),
      (Join-Path $env:LOCALAPPDATA 'Programs\\Antigravity\\Antigravity.exe'),
      (Join-Path $env:ProgramFiles 'Antigravity\\Antigravity.exe'),
      (Join-Path $env:ProgramFiles 'Antigravity 2\\Antigravity.exe')
    )
    $exe = $candidates | Where-Object { Test-Path $_ } | Select-Object -First 1
    if (-not $exe) { exit 1 }
    $procs = Get-Process -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $exe }
    foreach ($p in $procs) { $null = $p.CloseMainWindow() }
    for ($i = 0; $i -lt 30; $i++) {
      Start-Sleep -Milliseconds 300
      $alive = Get-Process -ErrorAction SilentlyContinue | Where-Object { $_.Path -eq $exe }
      if (-not $alive) { break }
    }
    Start-Process -FilePath $exe
  `;
  const child = spawn('powershell.exe', ['-NoProfile', '-NonInteractive', '-WindowStyle', 'Hidden', '-Command', script], {
    detached: true,
    stdio: 'ignore',
    windowsHide: true,
  });
  child.unref();
}

async function restartGateway() {
  await stopGateway();
  await sleep(300);
  return startGateway();
}

async function toggleModel(providerId, modelId, enabled) {
  const cfgRes = await httpJson('/api/v1/config', 'GET', null, 3000);
  if (!cfgRes.ok || !cfgRes.data) throw new Error('Gateway is offline or config is unavailable');
  const cfg = cfgRes.data.config || cfgRes.data;
  const providers = Array.isArray(cfg.providers) ? cfg.providers : [];
  const prov = providers.find((p) => (p.id || p.name) === providerId);
  if (!prov || !Array.isArray(prov.models)) throw new Error(`Provider not found: ${providerId}`);
  const mod = prov.models.find((m) => m.id === modelId);
  if (!mod) throw new Error(`Model not found: ${modelId}`);
  mod.enabled = Boolean(enabled);
  const putRes = await httpJson('/api/v1/config?sync=1', 'PUT', cfg, 8000);
  if (!putRes.ok) throw new Error((putRes.data && putRes.data.error) || `HTTP ${putRes.status}`);
  return { ok: true };
}

async function deleteModel(providerId, modelId) {
  const cfgRes = await httpJson('/api/v1/config', 'GET', null, 3000);
  if (!cfgRes.ok || !cfgRes.data) throw new Error('Gateway is offline or config is unavailable');
  const cfg = cfgRes.data.config || cfgRes.data;
  const providers = Array.isArray(cfg.providers) ? cfg.providers : [];
  const prov = providers.find((p) => (p.id || p.name) === providerId);
  if (!prov || !Array.isArray(prov.models)) throw new Error(`Provider not found: ${providerId}`);
  prov.models = prov.models.filter((m) => m.id !== modelId);
  if (prov.models.length === 0) {
    cfg.providers = providers.filter((p) => (p.id || p.name) !== providerId);
  }
  const putRes = await httpJson('/api/v1/config?sync=1', 'PUT', cfg, 8000);
  if (!putRes.ok) throw new Error((putRes.data && putRes.data.error) || `HTTP ${putRes.status}`);
  return { ok: true };
}

async function getChatgptSnapshot() {
  const res = await runExec(BIN_PATH, ['chatgpt', 'status', '--json'], 8000);
  if (!res.ok) return '';
  try {
    const data = JSON.parse(res.stdout || '{}');
    const accs = Array.isArray(data.accounts) ? data.accounts : [];
    return accs.map((a) => `${a.id}:${a.status}:${a.updatedAt || ''}`).sort().join('|');
  } catch {
    return '';
  }
}

function watchChatgptLoginAndSync(prevSnap, provider) {
  let stopped = false;
  (async () => {
    for (let i = 0; i < 40 && !stopped; i += 1) {
      await sleep(3000);
      const curSnap = await getChatgptSnapshot();
      if (curSnap && curSnap !== prevSnap && curSnap.includes(':connected:')) {
        stopped = true;
        const r = await runExec(BIN_PATH, ['chatgpt', 'models', '--add', '--sync'], 20000);
        if (r.ok) {
          try {
            await restartGateway();
            await provider.pushState('ChatGPT models fetched, synced, and Gateway restarted!');
          } catch (err) {
            await provider.pushState(`ChatGPT models synced. Please click Restart (${err.message}).`, true);
          }
        }
        return;
      }
    }
  })().catch(() => {});
  return () => { stopped = true; };
}

async function startChatgptLogin(provider) {
  const prevSnap = await getChatgptSnapshot();
  const ov = await fetchOverview(1200);
  if (!ov.online) await startGateway();
  const signinStatus = async () => (await chatgptRequest('signin/status')).status;
  const pending = (st) => st?.status === 'starting' || st?.status === 'pending';
  let status = await signinStatus();
  if (!pending(status)) {
    const res = await httpJson('/api/v1/chatgpt/signin', 'POST', {}, 15000);
    status = res.data?.status;
    if (!res.ok && !(res.status === 409 && pending(status))) {
      throw new Error(res.data?.error || `Could not start ChatGPT sign-in (HTTP ${res.status})`);
    }
  }
  for (let i = 0; i < 20 && pending(status) && !status.loginUrl; i += 1) {
    await sleep(250);
    status = await signinStatus();
  }
  if (status?.status === 'success') return 'ChatGPT sign-in is already complete.';
  if (status?.status !== 'pending' || !status.loginUrl) {
    throw new Error(status?.error || 'ChatGPT sign-in is not ready. Try again in a moment.');
  }
  if (!await vscode.env.openExternal(vscode.Uri.parse(status.loginUrl))) {
    throw new Error('Could not open the ChatGPT sign-in page. Click + to retry.');
  }
  provider.stopChatgptWatch?.();
  provider.stopChatgptWatch = watchChatgptLoginAndSync(prevSnap, provider);
  return 'Browser opened for ChatGPT sign-in. Models will auto-sync once complete.';
}

function isProcessEnvReady() {
  return CLOUD_CODE_URL_AT_START === GATEWAY;
}

async function chatgptRequest(action, body = null) {
  const result = await httpJson(`/api/v1/chatgpt/${action}`, body ? 'POST' : 'GET', body, 12000);
  if (!result.ok || result.data?.ok === false) {
    throw new Error(result.data?.error || `ChatGPT Gateway: HTTP ${result.status}`);
  }
  return result.data;
}

function accountsByPriority(accounts) {
  return (Array.isArray(accounts) ? accounts : [])
    .map((account, index) => ({ account, priority: account.priority > 0 ? account.priority : 1000 + index }))
    .sort((a, b) => a.priority - b.priority || Number(Boolean(b.account.active)) - Number(Boolean(a.account.active)))
    .map(({ account }) => account);
}

async function testModel(providerId, modelId) {
  const res = await httpJson('/api/v1/providers/test', 'POST', { providerId, modelId }, 22000);
  if (!res.ok || res.data?.ok === false) {
    throw new Error(res.data?.error || `HTTP ${res.status}`);
  }
  const ms = Number(res.data?.latencyMs || 0);
  return ms > 0 ? `OK (${modelId} · ${ms}ms)` : `OK (${modelId})`;
}

async function getState(context) {
  const autoEnabled = context ? context.globalState.get('liftgate.autoEnabled', true) : true;
  const [overview, doctor, env, providers, chatgpt, chatgptUsage] = await Promise.all([
    fetchOverview(2500),
    getDoctorSummary(),
    getRoutingState(),
    fetchMaskedProviders(),
    chatgptRequest('accounts').catch(() => null),
    chatgptRequest('usage').catch(() => null),
  ]);
  const usageById = {};
  if (chatgptUsage && Array.isArray(chatgptUsage.accounts)) {
    chatgptUsage.accounts.forEach((u) => {
      if (u && u.accountId) usageById[u.accountId] = u;
    });
  }
  return {
    chatgpt: chatgpt ? { ...chatgpt, accounts: accountsByPriority(chatgpt.accounts), usageById } : null,
    gatewayUrl: GATEWAY,
    autoEnabled,
    processEnvReady: isProcessEnvReady(),
    overview,
    doctor,
    env,
    providers,
  };
}

let ensurePromise = null;
async function ensureReady(context, force = false) {
  if (ensurePromise) return ensurePromise;
  ensurePromise = (async () => {
    const autoEnabled = context ? context.globalState.get('liftgate.autoEnabled', true) : true;
    if (!force && !autoEnabled) return;

    if (!fs.existsSync(BIN_PATH)) return;

    let ov = await fetchOverview(1500);
    if (!ov.online) {
      await startGateway().catch(() => {});
      ov = await fetchOverview(1500);
    }

    const [doc, providers] = await Promise.all([
      getDoctorSummary(),
      fetchMaskedProviders(),
    ]);
    if (!doc.binExists) return;

    const hasChatgptModels = providers.some(
      (p) => (p.type === 'chatgpt' || String(p.id || p.name).toLowerCase().includes('chatgpt')) &&
        Array.isArray(p.models) && p.models.length > 0,
    );

    if (doc.chatgptAccounts.length > 0 && !hasChatgptModels) {
      const r = await runExec(BIN_PATH, ['chatgpt', 'models', '--add', '--sync'], 20000);
      if (r.ok) {
        await restartGateway().catch(() => {});
        return;
      }
    }

    if (!doc.inSync || !doc.ideInSync) {
      await runExec(BIN_PATH, ['sync-antigravity'], 12000);
    }

    const syncedCount = Array.isArray(doc.syncedKeys) ? doc.syncedKeys.length : 0;
    const ovAfter = await fetchOverview(1500);
    if (ovAfter.online && syncedCount > 0 && ovAfter.liveModels.length === 0) {
      await restartGateway().catch(() => {});
    }
  })().finally(() => {
    ensurePromise = null;
  });
  return ensurePromise;
}

class LiftgateViewProvider {
  constructor(statusBarItem, context) {
    this.view = null;
    this.statusBarItem = statusBarItem;
    this.context = context;
    this.isBusy = false;
    this.refreshTimer = null;
  }

  updateStatusBar(state) {
    if (!this.statusBarItem) return;
    const online = Boolean(state && state.overview && state.overview.online);
    const liveCount = state && state.overview && Array.isArray(state.overview.liveModels) ? state.overview.liveModels.length : 0;
    this.statusBarItem.text = online ? `$(server) Liftgate: ON (${liveCount})` : '$(circle-slash) Liftgate: OFF';
    this.statusBarItem.tooltip = 'Click to open Liftgate';
  }

  async pushState(toast = null, isErr = false, isAuto = false) {
    const state = await getState(this.context);
    this.updateStatusBar(state);
    if (this.view) {
      this.view.webview.postMessage({ type: 'state', state, toast, isErr, isAuto });
    }
    return state;
  }

  async ensureAndPush(isAuto = false) {
    await ensureReady(this.context).catch(() => {});
    return this.pushState(null, false, isAuto);
  }

  resolveWebviewView(webviewView) {
    this.view = webviewView;
    webviewView.webview.options = { enableScripts: true };
    webviewView.webview.html = getHtml();

    if (this.refreshTimer) clearInterval(this.refreshTimer);
    this.refreshTimer = setInterval(() => {
      if (webviewView.visible && !this.isBusy) {
        this.ensureAndPush(true).catch(() => {});
      }
    }, 5000);

    webviewView.onDidChangeVisibility(() => {
      if (webviewView.visible && !this.isBusy) {
        this.ensureAndPush(true).catch(() => {});
      }
    });

    webviewView.onDidDispose(() => {
      if (this.refreshTimer) {
        clearInterval(this.refreshTimer);
        this.refreshTimer = null;
      }
      this.view = null;
    });

    webviewView.webview.onDidReceiveMessage(async (msg) => {
      if (!msg || !msg.type) return;
      this.isBusy = true;
      try {
        switch (msg.type) {
          case 'loadState':
            await this.ensureAndPush(false);
            break;
          case 'toggleMaster': {
            const enabled = Boolean(msg.enabled);
            if (this.context) {
              await this.context.globalState.update('liftgate.autoEnabled', enabled);
            }
            if (enabled) {
              await ensureReady(this.context, true);
              await this.pushState('Liftgate enabled! Gateway & routing are active.');
            } else {
              // Restore only this IDE's default routing: the Desktop App keeps
              // using Liftgate, so the gateway stays up while it is routed.
              if (fs.existsSync(BIN_PATH)) {
                const r = await runExec(BIN_PATH, ['sync-antigravity', '--remove', '--ide-only'], 12000);
                // Builds before 2.0.2 lack --ide-only.
                if (!r.ok && /ide-only/.test(r.stderr + r.error)) await runExec(BIN_PATH, ['sync-antigravity', '--remove'], 12000);
              }
              const ov = await fetchOverview(1500);
              if (ov.online && ov.desktopRouting) {
                await this.pushState('Liftgate disabled for this IDE. The gateway keeps running for the Antigravity App.');
              } else {
                await stopGateway();
                await this.pushState('Liftgate disabled. Default routing restored.');
              }
            }
            break;
          }
          case 'relaunchAntigravity':
            await relaunchAntigravity();
            await this.pushState('Restarting Antigravity...');
            break;
          case 'gatewayRestart':
            await ensureReady(this.context, true);
            await restartGateway();
            await this.pushState('Liftgate Gateway restarted!');
            break;
          case 'toggleModel':
            await toggleModel(msg.providerId, msg.modelId, msg.enabled);
            await this.pushState(`${msg.enabled ? 'Enabled' : 'Disabled'} model ${msg.modelId}.`);
            break;
          case 'testModel': {
            const msgText = await testModel(msg.providerId, msg.modelId);
            await this.pushState(msgText);
            break;
          }
          case 'deleteModel':
            await deleteModel(msg.providerId, msg.modelId);
            await this.pushState(`Deleted model ${msg.modelId}.`);
            break;
          case 'chatgptToggle':
          case 'chatgptActivate':
          case 'chatgptRemove': {
            const accountId = typeof msg.accountId === 'string' ? msg.accountId.trim() : '';
            if (!accountId) throw new Error('Missing ChatGPT account ID');
            const action = { chatgptToggle: 'toggle', chatgptActivate: 'activate', chatgptRemove: 'remove' }[msg.type];
            if (action === 'remove') {
              const confirm = await vscode.window.showWarningMessage('Remove this ChatGPT account from Liftgate?', { modal: true }, 'Remove');
              if (confirm !== 'Remove') { await this.pushState(); break; }
            }
            await chatgptRequest(action, action === 'toggle' ? { accountId, enabled: msg.enabled === true } : { accountId });
            await this.pushState('ChatGPT account updated.');
            break;
          }
          case 'chatgptMove': {
            if (msg.direction !== 'up' && msg.direction !== 'down') throw new Error('Invalid move direction');
            const current = await chatgptRequest('accounts');
            const order = accountsByPriority(current.accounts).map((a) => a.id);
            const from = order.indexOf(msg.accountId);
            const to = from + (msg.direction === 'up' ? -1 : 1);
            if (from < 0) throw new Error('ChatGPT account not found');
            if (to >= 0 && to < order.length) {
              [order[from], order[to]] = [order[to], order[from]];
              await chatgptRequest('reorder', { order });
            }
            await this.pushState('Account priority saved.');
            break;
          }
          case 'chatgptPool': {
            if (!['fill-first', 'round-robin'].includes(msg.strategy)) throw new Error('Invalid pool strategy');
            const current = await chatgptRequest('accounts');
            await chatgptRequest('pool', { strategy: msg.strategy, stickyLimit: current.pool?.stickyLimit || 3 });
            await this.pushState('ChatGPT pool strategy updated.');
            break;
          }
          case 'chatgptLogin': {
            const text = await startChatgptLogin(this);
            await this.pushState(text);
            break;
          }
          case 'detectLocal': {
            const r = await runExec(BIN_PATH, ['detect-local', '--add', '--sync', '--json'], 20000);
            if (!r.ok) throw new Error(r.stderr || r.error || 'Failed to detect local LLMs');
            await restartGateway();
            await this.pushState('Detected Local LLMs & restarted Gateway!');
            break;
          }
          case 'addProvider': {
            const preset = String(msg.preset || '').trim();
            const model = String(msg.model || '').trim();
            const apiKey = String(msg.apiKey || '').trim();
            if (!preset || !model || !apiKey) throw new Error('Please fill in Preset, Model ID, and API Key');
            let balanceText = '';
            if (preset === 'deepseek' || preset === 'deepseek-v4') {
              const bal = await verifyDeepSeekKey(apiKey);
              if (bal) balanceText = ` (Balance: ${bal})`;
            }
            const r = await runExec(
              BIN_PATH,
              ['add-provider', '--preset', preset, '--api-key-env', 'LIFTGATE_TMP_KEY', '--model', model, '--sync', '--json'],
              20000,
              { LIFTGATE_TMP_KEY: apiKey },
            );
            if (!r.ok) throw new Error(r.stderr || r.error || 'Failed to add provider');
            await restartGateway();
            await this.pushState(`Added ${preset}/${model}${balanceText} and restarted Gateway!`);
            break;
          }
          default:
            break;
        }
      } catch (err) {
        await this.pushState(`Error: ${err && err.message ? err.message : String(err)}`, true);
      } finally {
        this.isBusy = false;
      }
    });

    this.ensureAndPush(false).catch(() => {});
  }
}

function getHtml() {
  const nonce = crypto.randomBytes(16).toString('hex');
  return `<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8" />
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; script-src 'nonce-${nonce}';" />
<meta name="viewport" content="width=device-width, initial-scale=1" />
<style>
  * { box-sizing: border-box; }
  body {
    margin: 0; padding: 2px 8px 8px;
    color: var(--vscode-foreground);
    background: var(--vscode-sideBar-background);
    font-family: var(--vscode-font-family);
    font-size: 12px; line-height: 1.45;
  }
  .wrap { display: grid; gap: 5px; }
  .head { display: flex; justify-content: space-between; align-items: center; gap: 6px; }
  .badge {
    padding: 2px 7px; border-radius: 999px; font-size: 10px; font-weight: 700;
    border: 1px solid var(--vscode-panel-border);
  }
  .ok { color: #5ec269; border-color: rgba(94, 194, 105, 0.45); }
  .err { color: var(--vscode-errorForeground, #f48771); border-color: rgba(244, 135, 113, 0.45); }
  .warn { color: #e2b93b; border-color: rgba(226, 185, 59, 0.45); }
  .tabs { display: flex; gap: 4px; border-bottom: 1px solid var(--vscode-panel-border); padding-bottom: 2px; }
  .tab {
    background: transparent; color: var(--vscode-descriptionForeground);
    border: 1px solid transparent; border-radius: 4px; padding: 2px 7px; cursor: pointer; font-size: 11px;
  }
  .tab.active {
    color: var(--vscode-foreground);
    background: var(--vscode-list-activeSelectionBackground, rgba(128,128,128,0.2));
  }
  .card {
    border: 1px solid var(--vscode-panel-border);
    background: var(--vscode-editor-background);
    border-radius: 6px; padding: 7px; display: grid; gap: 5px;
  }
  .title { font-weight: 600; display: flex; justify-content: space-between; align-items: center; gap: 6px; }
  .muted { color: var(--vscode-descriptionForeground); font-size: 11px; }
  .mono { font-family: var(--vscode-editor-font-family, monospace); font-size: 11px; }
  .btns { display: flex; flex-wrap: wrap; gap: 6px; }
  button.btn {
    border: 1px solid var(--vscode-button-border, transparent);
    background: var(--vscode-button-secondaryBackground);
    color: var(--vscode-button-secondaryForeground);
    border-radius: 4px; padding: 5px 9px; cursor: pointer; font-size: 11px;
  }
  button.btn.primary {
    background: var(--vscode-button-background);
    color: var(--vscode-button-foreground);
  }
  button.btn.danger { color: var(--vscode-errorForeground, #f48771); }
  button:disabled { opacity: 0.5; cursor: not-allowed; }
  .banner {
    border-radius: 5px; padding: 7px 9px; font-size: 11px;
    border: 1px solid var(--vscode-panel-border);
    background: var(--vscode-inputValidation-warningBackground, rgba(226,185,59,0.12));
  }
  .banner.err {
    background: var(--vscode-inputValidation-errorBackground, rgba(244,135,113,0.14));
  }
  .field { display: grid; gap: 4px; }
  .input-wrap { position: relative; display: flex; align-items: center; }
  .input-wrap input { padding-right: 28px; }
  .input-eye { position: absolute; right: 2px; width: 22px; height: 22px; }
  .input-eye:hover:not(:disabled) { color: var(--vscode-foreground); background: var(--vscode-toolbar-hoverBackground); border-color: transparent; }
  input, select {
    width: 100%; padding: 5px 7px; border-radius: 4px; font-size: 11px;
    color: var(--vscode-input-foreground);
    background: var(--vscode-input-background);
    border: 1px solid var(--vscode-input-border, var(--vscode-panel-border));
  }
  .list { display: grid; gap: 5px; }
  .item {
    display: flex; justify-content: space-between; align-items: center; gap: 8px;
    padding: 6px 8px; border-radius: 6px; border: 1px solid var(--vscode-panel-border);
  }
  .item-actions { display: flex; align-items: center; gap: 8px; flex-shrink: 0; }
  .account-name { overflow-wrap: anywhere; }
  .account-row { flex-wrap: wrap; gap: 4px 6px; }
  .account-row .account-name { flex: 1 1 100px; min-width: 0; }
  .account-row .item-actions { gap: 3px; margin-left: auto; }
  .account-row .icon-btn { width: 22px; height: 24px; }
  .account-move svg { pointer-events: none; }
  .account-move:hover:not(:disabled) { color: var(--vscode-foreground); background: var(--vscode-toolbar-hoverBackground); border-color: transparent; }
  .account-active { color: var(--vscode-charts-yellow, #e5b648); }
  .account-active[aria-pressed="true"]:disabled { opacity: 1; }
  .account-activate:hover:not(:disabled) { color: var(--vscode-charts-yellow, #e5b648); background: var(--vscode-toolbar-hoverBackground); border-color: transparent; }
  .icon-btn:focus-visible, .switch input:focus-visible + .slider { outline: 1px solid var(--vscode-focusBorder); outline-offset: 2px; }
  .switch { position: relative; display: inline-block; width: 32px; height: 18px; cursor: pointer; }
  .switch input { opacity: 0; width: 0; height: 0; position: absolute; }
  .slider {
    position: absolute; inset: 0; border-radius: 999px; transition: 0.18s ease;
    background: rgba(128, 128, 128, 0.35); border: 1px solid var(--vscode-panel-border);
  }
  .slider::before {
    content: ""; position: absolute; width: 12px; height: 12px; left: 2px; top: 2px;
    border-radius: 50%; background: #ffffff; transition: 0.18s ease;
  }
  .switch input:checked + .slider {
    background: var(--vscode-button-background, #007acc); border-color: transparent;
  }
  .switch input:checked + .slider::before { transform: translateX(14px); }
  .switch input:disabled + .slider { opacity: 0.5; cursor: not-allowed; }
  .icon-btn {
    display: inline-flex; align-items: center; justify-content: center;
    width: 24px; height: 24px; padding: 0; border-radius: 5px;
    border: 1px solid transparent; background: transparent; cursor: pointer;
    color: var(--vscode-descriptionForeground);
  }
  .icon-btn:hover:not(:disabled) {
    color: var(--vscode-errorForeground, #f48771);
    background: rgba(244, 135, 113, 0.14);
    border-color: rgba(244, 135, 113, 0.35);
  }
  .icon-btn:disabled { opacity: 0.45; cursor: not-allowed; }
  .chip {
    display: inline-block; padding: 2px 6px; border-radius: 4px; font-size: 10px;
    border: 1px solid var(--vscode-panel-border); margin: 2px 3px 2px 0;
  }
  .hidden { display: none; }
  .toast { font-size: 11px; }
  #alerts:empty, .toast:empty { display: none; }
</style>
</head>
<body>
<div class="wrap">
  <div class="tabs" style="align-items:center;justify-content:space-between;flex-wrap:wrap">
    <div style="display:flex;gap:4px">
      <button class="tab active" data-tab="overview">Overview</button>
      <button class="tab" data-tab="models">Models</button>
    </div>
    <div style="display:flex;align-items:center;gap:6px">
      <span id="gwBadge" class="badge">...</span>
      <label class="switch" title="Turn Liftgate ON/OFF (auto-manages Gateway, Windows Env & Sync)">
        <input id="masterSwitch" type="checkbox" checked />
        <span class="slider"></span>
      </label>
    </div>
  </div>

  <div id="alerts"></div>
  <div id="toast" class="toast muted"></div>

  <div id="tab-overview" class="wrap">
    <div class="card">
      <div class="title"><span>Auto Status</span><span id="verText" class="mono muted"></span></div>
      <div id="summaryText" class="muted">Loading...</div>
      <div class="title" style="font-weight:400">
        <span class="muted">Windows Routing &amp; API Key</span>
        <span id="envBadge" class="badge">...</span>
      </div>
      <div class="btns">
        <button id="btnRestart" class="btn">Restart Gateway</button>
      </div>
    </div>

    <div class="card">
      <div class="title">
        <span>ChatGPT Subscription</span>
        <div class="item-actions">
          <button type="button" id="poolSettings" class="icon-btn account-move hidden" aria-label="Account selection">
            <svg id="fillFirstIcon" aria-hidden="true" width="14" height="14" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"><path d="M3 4h10M3 8h7M3 12h4"/></svg>
            <svg id="roundRobinIcon" class="hidden" aria-hidden="true" width="14" height="14" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M2 5h11m-3-3 3 3-3 3M14 11H3m3-3-3 3 3 3"/></svg>
          </button>
        <button type="button" id="btnChatgptLogin" class="icon-btn account-activate" title="Sign in with ChatGPT" aria-label="Sign in with ChatGPT">
          <svg aria-hidden="true" width="14" height="14" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round"><path d="M8 3v10M3 8h10"/></svg>
        </button>
        </div>
      </div>
      <div id="accountsList" class="list muted">Loading accounts...</div>
    </div>

    <div class="card">
      <div class="title"><span>Local LLM (Ollama / LM Studio)</span></div>
      <div class="btns">
        <button id="btnDetectLocal" class="btn">Detect Local LLM</button>
      </div>
    </div>

    <div class="card">
      <div class="title"><span>Add API Provider</span></div>
      <div class="field">
        <label class="muted">Preset</label>
        <select id="presetInput">
          <option value="openrouter">openrouter</option>
          <option value="openai">openai</option>
          <option value="anthropic">anthropic</option>
          <option value="deepseek">deepseek</option>
          <option value="deepseek-v4">deepseek-v4</option>
          <option value="gemini">gemini</option>
          <option value="qwen">qwen</option>
          <option value="groq">groq</option>
          <option value="together">together</option>
          <option value="fireworks">fireworks</option>
          <option value="zai">zai</option>
          <option value="kimi">kimi</option>
        </select>
      </div>
      <div class="field">
        <label class="muted">Model ID</label>
        <input id="modelInput" type="text" placeholder="e.g. anthropic/claude-sonnet-4.5" />
      </div>
      <div class="field">
        <label class="muted">API Key</label>
        <div class="input-wrap">
          <input id="apiKeyInput" type="password" placeholder="sk-..." />
          <button type="button" id="btnToggleApiKey" class="icon-btn input-eye" title="Show API Key" aria-label="Show API Key">
            <svg id="eyeOpenIcon" aria-hidden="true" width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M1 12s4-8 11-8 11 8 11 8-4 8-11 8-11-8-11-8z"/><circle cx="12" cy="12" r="3"/></svg>
            <svg id="eyeOffIcon" class="hidden" aria-hidden="true" width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M17.94 17.94A10.07 10.07 0 0 1 12 20c-7 0-11-8-11-8a18.45 18.45 0 0 1 5.06-5.94M9.9 4.24A9.12 9.12 0 0 1 12 4c7 0 11 8 11 8a18.5 18.5 0 0 1-2.16 3.19m-6.72-1.07a3 3 0 1 1-4.24-4.24"/><line x1="1" y1="1" x2="23" y2="23"/></svg>
          </button>
        </div>
      </div>
      <div class="btns">
        <button id="btnAddProvider" class="btn primary">Add &amp; Sync</button>
      </div>
    </div>
  </div>

  <div id="tab-models" class="wrap hidden">
    <div class="card">
      <div class="title"><span>Models</span><span id="modelsCount" class="muted"></span></div>
      <div id="modelsList" class="list"></div>
    </div>
  </div>
</div>

<script nonce="${nonce}">
const vscode = acquireVsCodeApi();
let busy = false;
let accountMarkup;

function esc(s) {
  return String(s ?? '').replace(/[&<>"']/g, (c) => ({'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;',"'":'&#39;'}[c]));
}

function setBusy(v, msg, isErr) {
  busy = v;
  document.querySelectorAll('button.btn, #btnChatgptLogin, #poolSettings').forEach((b) => { b.disabled = v; });
  const ms = document.getElementById('masterSwitch');
  if (ms) ms.disabled = v;
  document.querySelectorAll('#accountsList [data-toggle], #accountsList [data-action]').forEach((el) => { el.disabled = v || el.dataset.locked === 'true'; });
  if (msg !== undefined) {
    const t = document.getElementById('toast');
    t.textContent = msg || '';
    t.style.color = isErr ? 'var(--vscode-errorForeground, #f48771)' : 'var(--vscode-descriptionForeground)';
  }
}

function send(type, payload, loadingMsg) {
  if (busy) return;
  setBusy(true, loadingMsg || 'Working...');
  vscode.postMessage({ type, ...(payload || {}) });
}

document.querySelectorAll('.tab').forEach((btn) => {
  btn.addEventListener('click', () => {
    const tab = btn.dataset.tab;
    document.querySelectorAll('.tab').forEach((t) => t.classList.toggle('active', t === btn));
    ['overview', 'models'].forEach((k) => {
      document.getElementById('tab-' + k).classList.toggle('hidden', k !== tab);
    });
  });
});

document.getElementById('masterSwitch').addEventListener('change', (e) => {
  const enabled = Boolean(e.target.checked);
  send('toggleMaster', { enabled }, enabled ? 'Enabling Liftgate...' : 'Disabling Liftgate...');
});
document.getElementById('btnRestart').addEventListener('click', () => send('gatewayRestart', {}, 'Restarting Gateway...'));
document.getElementById('btnChatgptLogin').addEventListener('click', () => send('chatgptLogin', {}, 'Opening ChatGPT sign-in...'));
document.getElementById('btnDetectLocal').addEventListener('click', () => send('detectLocal', {}, 'Scanning Local LLMs...'));
document.getElementById('btnToggleApiKey').addEventListener('click', () => {
  const input = document.getElementById('apiKeyInput');
  const show = input.type === 'password';
  input.type = show ? 'text' : 'password';
  document.getElementById('eyeOpenIcon').classList.toggle('hidden', show);
  document.getElementById('eyeOffIcon').classList.toggle('hidden', !show);
  const btn = document.getElementById('btnToggleApiKey');
  btn.title = show ? 'Hide API Key' : 'Show API Key';
  btn.setAttribute('aria-label', btn.title);
});
document.getElementById('btnAddProvider').addEventListener('click', () => {
  const preset = document.getElementById('presetInput').value;
  const model = document.getElementById('modelInput').value;
  const apiKey = document.getElementById('apiKeyInput').value;
  send('addProvider', { preset, model, apiKey }, 'Adding provider...');
  document.getElementById('apiKeyInput').value = '';
});

function render(state) {
  const ov = state.overview || {};
  const doc = state.doctor || {};
  const env = state.env || {};
  const autoEnabled = state.autoEnabled !== false;
  const providers = Array.isArray(state.providers) ? state.providers : [];

  document.getElementById('masterSwitch').checked = autoEnabled;

  const gw = document.getElementById('gwBadge');
  gw.className = 'badge ' + (ov.online ? 'ok' : 'err');
  gw.textContent = ov.online ? 'ONLINE' : 'OFFLINE';

  const eb = document.getElementById('envBadge');
  eb.className = 'badge ' + (env.envEnabled ? 'ok' : 'warn');
  eb.textContent = env.envEnabled ? 'ENABLED' : 'DISABLED';

  document.getElementById('verText').textContent = doc.version ? ('v' + doc.version) : '';

  const liveModels = Array.isArray(ov.liveModels) ? ov.liveModels : [];
  const syncedKeys = Array.isArray(doc.syncedKeys) ? doc.syncedKeys : [];
  const alerts = [];
  if (!autoEnabled) {
    alerts.push('<div class="banner">Liftgate is OFF. Turn on the switch above to auto-start Gateway and routing.</div>');
  } else {
    if (env.envEnabled && !state.processEnvReady) {
      alerts.push('<div class="banner" style="display:flex;justify-content:space-between;align-items:center;gap:6px"><span>Liftgate routing is saved in the IDE settings. Restart Antigravity once to apply.</span><button type="button" id="btnRelaunchIde" class="btn primary" style="flex-shrink:0">Restart</button></div>');
    }
    if (!ov.online) {
      alerts.push('<div class="banner err">Gateway is offline. Starting automatically...</div>');
    }
  }
  document.getElementById('alerts').innerHTML = alerts.join('');
  const relaunchBtn = document.getElementById('btnRelaunchIde');
  if (relaunchBtn) {
    relaunchBtn.addEventListener('click', () => send('relaunchAntigravity', {}, 'Restarting Antigravity...'));
  }

  document.getElementById('summaryText').textContent =
    'Live RAM: ' + liveModels.length + ' | Synced: ' + syncedKeys.length + ' | IDE sync: ' + (doc.ideInSync ? 'OK' : 'Pending');

  document.getElementById('modelsCount').textContent = liveModels.length + ' live / ' + syncedKeys.length + ' synced';
  const listEl = document.getElementById('modelsList');
  const rows = [];
  providers.forEach((p) => {
    (p.models || []).forEach((m) => {
      rows.push(
        '<div class="item"><div><div class="mono">' + esc(m.label || m.id) + '</div><div class="muted">' + esc(p.name || p.id) + '</div></div>' +
        '<div class="item-actions">' +
        '<label class="switch" title="' + (m.enabled ? 'Enabled — click to disable' : 'Disabled — click to enable') + '">' +
        '<input type="checkbox" data-provider="' + esc(p.id) + '" data-model="' + esc(m.id) + '" ' + (m.enabled ? 'checked' : '') + ' />' +
        '<span class="slider"></span></label>' +
        '<button type="button" class="icon-btn account-move" title="Test model" aria-label="Test model" data-test-provider="' + esc(p.id) + '" data-test-model="' + esc(m.id) + '">' +
        '<svg aria-hidden="true" width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">' +
        '<polygon points="13 2 3 14 12 14 11 22 21 10 12 10 13 2"/></svg></button>' +
        '<button class="icon-btn" title="Delete model" data-del-provider="' + esc(p.id) + '" data-del-model="' + esc(m.id) + '">' +
        '<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">' +
        '<polyline points="3 6 5 6 21 6"/><path d="M19 6l-1 14a2 2 0 0 1-2 2H8a2 2 0 0 1-2-2L5 6"/>' +
        '<path d="M10 11v6"/><path d="M14 11v6"/><path d="M9 6V4a1 1 0 0 1 1-1h4a1 1 0 0 1 1 1v2"/></svg></button>' +
        '</div></div>'
      );
    });
  });
  if (rows.length) {
    listEl.innerHTML = rows.join('');
    listEl.querySelectorAll('input[type="checkbox"]').forEach((cb) => {
      cb.addEventListener('change', () => {
        send('toggleModel', { providerId: cb.dataset.provider, modelId: cb.dataset.model, enabled: cb.checked }, 'Updating model...');
      });
    });
    listEl.querySelectorAll('button[data-test-model]').forEach((btn) => {
      btn.addEventListener('click', () => {
        send('testModel', { providerId: btn.dataset.testProvider, modelId: btn.dataset.testModel }, 'Testing ' + btn.dataset.testModel + '...');
      });
    });
    listEl.querySelectorAll('button[data-del-model]').forEach((btn) => {
      btn.addEventListener('click', () => {
        send('deleteModel', { providerId: btn.dataset.delProvider, modelId: btn.dataset.delModel }, 'Deleting model...');
      });
    });
  } else if (syncedKeys.length) {
    listEl.innerHTML = '<div>' + syncedKeys.map((k) => '<span class="chip mono">' + esc(k) + '</span>').join('') + '</div><div class="muted">Start or Restart Gateway to toggle individual models.</div>';
  } else {
    listEl.innerHTML = '<div class="muted">No models yet. Open the Overview tab to add one.</div>';
  }

  const chatgpt = state.chatgpt;
  const accs = Array.isArray(chatgpt?.accounts) ? chatgpt.accounts : [];
  const usageById = chatgpt?.usageById || {};
  const fmtQuota = (u) => {
    if (!u || u.status !== 'ok') return '';
    if (u.limitReached) return ' · 0% (limit)';
    const qs = u.quotas && typeof u.quotas === 'object' ? Object.values(u.quotas) : [];
    if (!qs.length) return '';
    const w = qs.reduce((min, cur) => (Number(cur.remainingPct) < Number(min.remainingPct) ? cur : min), qs[0]);
    const pct = Math.max(0, Math.min(100, Math.round(Number(w.remainingPct))));
    let reset = '';
    if (w.resetAt) {
      const diffMs = Date.parse(w.resetAt) - Date.now();
      if (diffMs > 0) {
        const mins = Math.ceil(diffMs / 60000);
        reset = mins >= 60 ? ' ' + Math.floor(mins / 60) + 'h' + (mins % 60 ? (mins % 60) + 'm' : '') : ' ' + mins + 'm';
      }
    }
    return ' · ' + pct + '%' + (reset ? ' (' + reset.trim() + ')' : '');
  };
  const list = document.getElementById('accountsList');
  const markup = accs.length ? accs.map((a, index) => {
    const id = esc(a.id);
    const move = (direction, label, icon, locked) => '<button type="button" class="icon-btn account-move" title="' + label + '" aria-label="' + label + '" data-action="chatgptMove" data-account="' + id + '" data-direction="' + direction + '" data-locked="' + locked + '" ' + (locked ? 'disabled' : '') + '>' + icon + '</button>';
    const chevron = (d) => '<svg aria-hidden="true" width="12" height="12" viewBox="0 0 12 12" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"><path d="' + d + '"/></svg>';
    const arrows = accs.length > 1 ? move('up', 'Move up', chevron('M3 7.5 6 4.5 9 7.5'), index === 0) + move('down', 'Move down', chevron('M3 4.5 6 7.5 9 4.5'), index === accs.length - 1) : '';
    const quotaText = fmtQuota(usageById[a.id]);
    return '<div class="item account-row"><div class="account-name"><b>' + esc(a.email || a.id) + '</b><div class="muted">' + esc(a.planType || a.status) + (a.active && !a.disabled ? ' · Active' : '') + esc(quotaText) + '</div></div>' +
      '<div class="item-actions">' + arrows + '<label class="switch"><input type="checkbox" aria-label="Enable ' + esc(a.email || a.id) + '" data-toggle="' + id + '" ' + (!a.disabled ? 'checked' : '') + '><span class="slider"></span></label>' +
      '<button type="button" class="icon-btn account-activate ' + (a.active && !a.disabled ? 'account-active' : '') + '" title="' + (a.disabled ? 'Enable account first' : a.active ? 'Active account' : 'Make active') + '" aria-label="Make active" aria-pressed="' + Boolean(a.active && !a.disabled) + '" data-action="chatgptActivate" data-account="' + id + '" data-locked="' + Boolean(a.active || a.disabled) + '" ' + (a.active || a.disabled ? 'disabled' : '') + '><svg aria-hidden="true" width="14" height="14" viewBox="0 0 24 24" fill="' + (a.active && !a.disabled ? 'currentColor' : 'none') + '" stroke="currentColor" stroke-width="2"><path d="m12 2 3 6 7 1-5 5 1 7-6-3-6 3 1-7-5-5 7-1z"/></svg></button>' +
      '<button type="button" class="icon-btn" title="Remove account" aria-label="Remove account" data-action="chatgptRemove" data-account="' + id + '"><svg aria-hidden="true" width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M3 6h18M8 6V4h8v2m3 0-1 14H6L5 6m5 4v6m4-6v6"/></svg></button></div></div>';
  }).join('') : chatgpt ? 'No ChatGPT accounts connected.' : 'ChatGPT accounts are unavailable. Check the Gateway.';
  if (markup !== accountMarkup) {
    list.innerHTML = markup;
    accountMarkup = markup;
    list.querySelectorAll('[data-toggle]').forEach((el) => el.addEventListener('change', () => {
      const enabled = el.checked;
      el.checked = el.defaultChecked;
      send('chatgptToggle', { accountId: el.dataset.toggle, enabled });
    }));
    list.querySelectorAll('[data-action]').forEach((el) => el.addEventListener('click', () => send(el.dataset.action, { accountId: el.dataset.account, direction: el.dataset.direction })));
  }
  const poolButton = document.getElementById('poolSettings');
  const roundRobin = chatgpt?.pool?.strategy === 'round-robin';
  poolButton.classList.toggle('hidden', accs.length < 2);
  poolButton.dataset.nextStrategy = roundRobin ? 'fill-first' : 'round-robin';
  poolButton.title = roundRobin ? 'Round robin · Switch to Fill first' : 'Fill first · Switch to Round robin';
  poolButton.setAttribute('aria-label', poolButton.title);
  document.getElementById('fillFirstIcon').classList.toggle('hidden', roundRobin);
  document.getElementById('roundRobinIcon').classList.toggle('hidden', !roundRobin);
}

window.addEventListener('message', (ev) => {
  const msg = ev.data || {};
  if (msg.type === 'state') {
    if (msg.isAuto && busy) return;
    if (msg.state) render(msg.state);
    if (!msg.isAuto) {
      setBusy(false, msg.toast || '', Boolean(msg.isErr));
    }
  }
});

document.getElementById('poolSettings').addEventListener('click', (e) => {
  send('chatgptPool', { strategy: e.currentTarget.dataset.nextStrategy });
});
send('loadState', {}, 'Loading...');
</script>
</body>
</html>`;
}

function activate(context) {
  const statusBarItem = vscode.window.createStatusBarItem(vscode.StatusBarAlignment.Right, 100);
  statusBarItem.command = 'liftgate.open';
  statusBarItem.text = '$(server) Liftgate';
  statusBarItem.show();

  const provider = new LiftgateViewProvider(statusBarItem, context);

  const statusTimer = setInterval(() => {
    getState(context).then((s) => provider.updateStatusBar(s)).catch(() => {});
  }, 15000);

  context.subscriptions.push(
    statusBarItem,
    { dispose: () => clearInterval(statusTimer) },
    vscode.window.registerWebviewViewProvider('liftgateView', provider),
    vscode.commands.registerCommand('liftgate.open', () => {
      vscode.commands.executeCommand('liftgateView.focus');
    }),
    vscode.commands.registerCommand('liftgate.restartGateway', async () => {
      try {
        await ensureReady(context, true);
        await restartGateway();
        await provider.pushState('Liftgate Gateway restarted!');
        vscode.window.showInformationMessage('Liftgate: Gateway restarted.');
      } catch (err) {
        vscode.window.showErrorMessage(`Liftgate: ${err && err.message ? err.message : String(err)}`);
      }
    }),
  );

  ensureReady(context)
    .then(() => getState(context))
    .then((s) => provider.updateStatusBar(s))
    .catch(() => {});
}

function deactivate() {}

module.exports = { activate, deactivate };
