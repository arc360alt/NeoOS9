// Chrome's extension API for Voyager. Injected into an extension's own
// pages (background, menu, options) and, in a separate script world, next
// to its content scripts. Calls travel as JSON through the
// "neoos9ext" message handler to the helper, then to the browser, which
// answers or passes them to the right page; answers come back through
// globalThis.__neoos9ext_recv.
(() => {
  const M = __M__, L = __L__, ID = __ID__, CTX = __CTX__;
  const BASE = 'chrome-extension://' + ID + '/';
  if (CTX !== 'content' && (location.protocol !== 'chrome-extension:' || location.host !== ID)) return;
  if (globalThis.__neoos9ext_recv && globalThis.chrome && globalThis.chrome.runtime && globalThis.chrome.runtime.id === ID) return;
  const W = CTX === 'content' ? 'c' : 'p';
  const post = o => {
    o.ext = ID; o.w = W; o.ctx = CTX; o.url = location.href;
    try { window.webkit.messageHandlers.neoos9ext.postMessage(JSON.stringify(o)); } catch (e) { }
  };
  const rnd = () => Math.random().toString(36).slice(2) + Date.now().toString(36);
  const pend = new Map();
  const call = (api, args) => new Promise((res, rej) => {
    const id = rnd();
    pend.set(id, { res, rej });
    post({ k: 'call', id, api, args: args === undefined ? [] : JSON.parse(JSON.stringify(args, (k, v) => typeof v === 'function' ? v.toString() : v)) });
  });
  const c = {};
  const runtime = c.runtime = { id: ID, lastError: undefined };
  // A Chrome-style function: returns a promise, or calls a trailing callback
  // (with runtime.lastError set on failure).
  const api = (name, fix) => (...a) => {
    const cb = a.length && typeof a[a.length - 1] === 'function' ? a.pop() : null;
    if (fix) a = fix(a);
    const p = call(name, a);
    if (!cb) return p;
    p.then(v => cb(v), e => {
      runtime.lastError = { message: String((e && e.message) || e) };
      try { cb(); } finally { runtime.lastError = undefined; }
    });
  };
  const local = (v) => (...a) => {
    const cb = a.length && typeof a[a.length - 1] === 'function' ? a.pop() : null;
    const r = typeof v === 'function' ? v(...a) : v;
    if (cb) { setTimeout(() => cb(r), 0); return; }
    return Promise.resolve(r);
  };
  const evs = {};
  const ev = (name) => {
    const ls = [];
    const e = {
      addListener: (f) => { if (!ls.includes(f)) ls.push(f); if (name && CTX === 'bg' && ls.length === 1) post({ k: 'listen', ev: name }); },
      removeListener: f => { const i = ls.indexOf(f); if (i >= 0) ls.splice(i, 1); },
      hasListener: f => ls.includes(f), hasListeners: () => ls.length > 0,
      _fire: (...a) => { let r; for (const f of ls.slice()) { try { const x = f(...a); if (x !== undefined) r = x; } catch (err) { console.error(err); } } return r; },
      _ls: ls,
    };
    if (name) evs[name] = e;
    return e;
  };
  const url = p => /^[a-z-]+:/.test(p) ? p : BASE + String(p).replace(/^\//, '');

  // ---- i18n ----
  const msg = (name, subs) => {
    const key = Object.keys(L).find(k => k.toLowerCase() === String(name).toLowerCase());
    if (name === '@@extension_id') return ID;
    if (name === '@@ui_locale') return (navigator.language || 'en').replace('-', '_');
    if (name === '@@bidi_dir') return 'ltr';
    if (name === '@@bidi_reversed_dir') return 'rtl';
    if (name === '@@bidi_start_edge') return 'left';
    if (name === '@@bidi_end_edge') return 'right';
    const e = key && L[key]; if (!e) return '';
    let s = e.message || '';
    subs = subs == null ? [] : [].concat(subs);
    if (e.placeholders) for (const p in e.placeholders) s = s.replace(new RegExp('\\$' + p + '\\$', 'gi'), e.placeholders[p].content || '');
    return s.replace(/\$(\d)/g, (m, n) => subs[n - 1] !== undefined ? String(subs[n - 1]) : '').replace(/\$\$/g, '$');
  };
  c.i18n = { getMessage: msg, getUILanguage: () => navigator.language || 'en', getAcceptLanguages: local(() => [navigator.language || 'en']), detectLanguage: local({ isReliable: false, languages: [] }) };

  // ---- runtime ----
  const ports = new Map();
  const mkPort = (id, name, sender) => {
    const p = {
      name: name || '', sender, onMessage: ev(), onDisconnect: ev(), _open: true,
      postMessage(m) { if (!p._open) throw new Error('Attempting to use a disconnected port object'); post({ k: 'portmsg', port: id, msg: m }); },
      disconnect() { if (!p._open) return; p._open = false; ports.delete(id); post({ k: 'portclose', port: id }); },
    };
    ports.set(id, p);
    return p;
  };
  Object.assign(runtime, {
    getURL: url, getManifest: () => M,
    sendMessage: (...a) => {
      const cb = a.length && typeof a[a.length - 1] === 'function' ? a.pop() : null;
      // (extensionId?, message, options?)
      let m;
      if (a.length === 1) m = a[0];
      else if (a.length >= 3) m = a[1];
      else m = (a[0] == null || (typeof a[0] === 'string' && /^[a-p]{32}$/.test(a[0]))) ? a[1] : a[0];
      const p = call('runtime.sendMessage', [m]);
      if (!cb) return p;
      p.then(v => cb(v), e => { runtime.lastError = { message: String((e && e.message) || e) }; try { cb(); } finally { runtime.lastError = undefined; } });
    },
    connect: (...a) => {
      const info = a.find(x => x && typeof x === 'object') || {};
      const id = rnd();
      const p = mkPort(id, info.name, { id: ID, url: location.href });
      post({ k: 'call', id: rnd(), api: 'runtime.connect', args: [{ name: info.name || '' }], port: id });
      return p;
    },
    connectNative: () => mkPort(rnd(), 'native'),
    sendNativeMessage: api('runtime.sendNativeMessage'),
    onMessage: ev('runtime.onMessage'), onMessageExternal: ev('runtime.onMessageExternal'), onConnect: ev('runtime.onConnect'),
    onConnectExternal: ev('runtime.onConnectExternal'), onInstalled: ev('runtime.onInstalled'), onStartup: ev('runtime.onStartup'),
    onSuspend: ev('runtime.onSuspend'), onUpdateAvailable: ev('runtime.onUpdateAvailable'),
    openOptionsPage: api('runtime.openOptionsPage'),
    getPlatformInfo: local({ os: 'linux', arch: 'x86-64', nacl_arch: 'x86-64' }),
    getBrowserInfo: local({ name: 'Voyager', vendor: 'NeoOS', version: '9.0', buildID: '1' }),
    setUninstallURL: local(undefined), reload: () => post({ k: 'call', id: rnd(), api: 'runtime.reload', args: [] }),
    requestUpdateCheck: local(['no_update']), getContexts: api('runtime.getContexts'),
    getBackgroundPage: local(null), getPackageDirectoryEntry: local(null),
  });
  c.extension = {
    getURL: url, getBackgroundPage: () => null, getViews: () => [], inIncognitoContext: false,
    isAllowedIncognitoAccess: local(false), isAllowedFileSchemeAccess: local(true),
    sendMessage: runtime.sendMessage, onMessage: runtime.onMessage, onRequest: ev(), sendRequest: runtime.sendMessage,
  };

  // ---- storage ----
  const area = n => ({
    get: api('storage.' + n + '.get', a => a.length ? a : [null]), set: api('storage.' + n + '.set'),
    remove: api('storage.' + n + '.remove'), clear: api('storage.' + n + '.clear'),
    getBytesInUse: api('storage.' + n + '.getBytesInUse'), getKeys: api('storage.' + n + '.getKeys'),
    setAccessLevel: local(undefined), onChanged: ev('storage.' + n + '.onChanged'),
    QUOTA_BYTES: 10485760,
  });
  c.storage = { local: area('local'), sync: area('sync'), session: area('session'), managed: area('managed'), onChanged: ev('storage.onChanged') };

  // ---- tabs and windows ----
  const tabsConnect = (tabId, info) => {
    const id = rnd();
    const p = mkPort(id, (info && info.name) || '', { id: ID });
    post({ k: 'call', id: rnd(), api: 'tabs.connect', args: [tabId, { name: (info && info.name) || '' }], port: id });
    return p;
  };
  const execFix = a => a; // functions are sent as source text
  c.tabs = {
    query: api('tabs.query'), get: api('tabs.get'), getCurrent: api('tabs.getCurrent'), create: api('tabs.create'),
    update: api('tabs.update'), remove: api('tabs.remove'), reload: api('tabs.reload'), duplicate: api('tabs.duplicate'),
    goBack: api('tabs.goBack'), goForward: api('tabs.goForward'), sendMessage: api('tabs.sendMessage'),
    executeScript: api('tabs.executeScript', execFix), insertCSS: api('tabs.insertCSS'), removeCSS: api('tabs.removeCSS'),
    getZoom: local(1), setZoom: local(undefined), detectLanguage: local('und'), captureVisibleTab: api('tabs.captureVisibleTab'),
    highlight: api('tabs.update'), move: api('tabs.get'), discard: api('tabs.get'), group: local(-1), ungroup: local(undefined),
    connect: tabsConnect,
    onUpdated: ev('tabs.onUpdated'), onActivated: ev('tabs.onActivated'), onRemoved: ev('tabs.onRemoved'), onCreated: ev('tabs.onCreated'),
    onReplaced: ev('tabs.onReplaced'), onHighlighted: ev('tabs.onHighlighted'), onMoved: ev(), onAttached: ev(), onDetached: ev(), onZoomChange: ev(),
    TAB_ID_NONE: -1,
  };
  c.windows = {
    get: api('windows.get'), getCurrent: api('windows.getCurrent'), getLastFocused: api('windows.getCurrent'), getAll: api('windows.getAll'),
    create: api('windows.create'), update: api('windows.update'), remove: api('windows.remove'),
    onCreated: ev('windows.onCreated'), onRemoved: ev('windows.onRemoved'), onFocusChanged: ev('windows.onFocusChanged'), onBoundsChanged: ev(),
    WINDOW_ID_CURRENT: -2, WINDOW_ID_NONE: -1,
  };
  c.scripting = {
    executeScript: api('scripting.executeScript'), insertCSS: api('scripting.insertCSS'), removeCSS: api('scripting.removeCSS'),
    registerContentScripts: api('scripting.registerContentScripts'), unregisterContentScripts: api('scripting.unregisterContentScripts'),
    getRegisteredContentScripts: api('scripting.getRegisteredContentScripts'), updateContentScripts: api('scripting.updateContentScripts'),
    ExecutionWorld: { ISOLATED: 'ISOLATED', MAIN: 'MAIN' },
  };
  c.userScripts = { register: api('scripting.registerContentScripts'), unregister: api('scripting.unregisterContentScripts'), getScripts: api('scripting.getRegisteredContentScripts'), update: api('scripting.updateContentScripts'), configureWorld: local(undefined) };

  // ---- blocking rules ----
  c.declarativeNetRequest = {
    updateDynamicRules: api('dnr.updateDynamicRules'), getDynamicRules: api('dnr.getDynamicRules'),
    updateSessionRules: api('dnr.updateSessionRules'), getSessionRules: api('dnr.getSessionRules'),
    updateEnabledRulesets: api('dnr.updateEnabledRulesets'), getEnabledRulesets: api('dnr.getEnabledRulesets'),
    updateStaticRules: local(undefined), getDisabledRuleIds: local([]),
    getAvailableStaticRuleCount: local(300000), isRegexSupported: local({ isSupported: true }),
    setExtensionActionOptions: local(undefined), getMatchedRules: local({ rulesInfo: [] }), testMatchOutcome: local({ matchedRules: [] }),
    onRuleMatchedDebug: ev(),
    MAX_NUMBER_OF_DYNAMIC_RULES: 30000, MAX_NUMBER_OF_SESSION_RULES: 5000, MAX_NUMBER_OF_REGEX_RULES: 1000,
    MAX_NUMBER_OF_ENABLED_STATIC_RULESETS: 50, GUARANTEED_MINIMUM_STATIC_RULES: 300000, DYNAMIC_RULESET_ID: '_dynamic', SESSION_RULESET_ID: '_session',
  };

  // ---- toolbar button ----
  const action = {
    setBadgeText: api('action.setBadgeText'), getBadgeText: api('action.getBadgeText'),
    setBadgeBackgroundColor: api('action.setBadgeBackgroundColor'), getBadgeBackgroundColor: local([217, 48, 37, 255]),
    setBadgeTextColor: local(undefined), getBadgeTextColor: local([255, 255, 255, 255]),
    setIcon: api('action.setIcon', a => { const d = a[0] || {}; if (d.imageData) delete d.imageData; return [d]; }),
    setTitle: api('action.setTitle'), getTitle: api('action.getTitle'), setPopup: api('action.setPopup'), getPopup: api('action.getPopup'),
    enable: local(undefined), disable: local(undefined), isEnabled: local(true), openPopup: api('action.openPopup'),
    getUserSettings: local({ isOnToolbar: true }), onClicked: ev('action.onClicked'), onUserSettingsChanged: ev(),
  };
  c.action = action; c.browserAction = action; c.pageAction = Object.assign({ show: local(undefined), hide: local(undefined) }, action);

  // ---- the rest ----
  c.contextMenus = {
    create: (p, cb) => { const id = (p && p.id) || rnd(); post({ k: 'call', id: rnd(), api: 'contextMenus.create', args: [p] }); if (cb) setTimeout(cb, 0); return id; },
    update: api('contextMenus.update'), remove: api('contextMenus.remove'), removeAll: api('contextMenus.removeAll'),
    onClicked: ev('contextMenus.onClicked'), ContextType: {}, ItemType: {},
  };
  c.menus = c.contextMenus;
  const alarms = new Map();
  c.alarms = {
    create: (...a) => {
      const name = typeof a[0] === 'string' ? a.shift() : '';
      const info = a[0] || {};
      const old = alarms.get(name); if (old) clearTimeout(old.t);
      const when = info.when || (Date.now() + (info.delayInMinutes || info.periodInMinutes || 0) * 60000);
      const al = { name, scheduledTime: when, periodInMinutes: info.periodInMinutes };
      const fire = () => {
        evs['alarms.onAlarm']._fire({ name, scheduledTime: al.scheduledTime, periodInMinutes: al.periodInMinutes });
        if (al.periodInMinutes) { al.scheduledTime = Date.now() + al.periodInMinutes * 60000; al.t = setTimeout(fire, al.periodInMinutes * 60000); } else alarms.delete(name);
      };
      al.t = setTimeout(fire, Math.max(0, when - Date.now()));
      alarms.set(name, al);
      return Promise.resolve();
    },
    get: local(n => { const a = alarms.get(n || ''); return a ? { name: a.name, scheduledTime: a.scheduledTime, periodInMinutes: a.periodInMinutes } : undefined; }),
    getAll: local(() => [...alarms.values()].map(a => ({ name: a.name, scheduledTime: a.scheduledTime, periodInMinutes: a.periodInMinutes }))),
    clear: local(n => { const a = alarms.get(n || ''); if (a) { clearTimeout(a.t); alarms.delete(n || ''); } return !!a; }),
    clearAll: local(() => { for (const a of alarms.values()) clearTimeout(a.t); alarms.clear(); return true; }),
    onAlarm: ev('alarms.onAlarm'),
  };
  c.notifications = { create: api('notifications.create'), clear: local(true), update: local(true), getAll: local({}), getPermissionLevel: local('granted'), onClicked: ev(), onClosed: ev(), onButtonClicked: ev(), onShown: ev() };
  c.permissions = {
    contains: local(true), request: local(true), remove: local(true),
    getAll: local({ permissions: M.permissions || [], origins: (M.host_permissions || []).concat((M.permissions || []).filter(p => /[:*]/.test(p))) }),
    onAdded: ev(), onRemoved: ev(),
  };
  c.management = {
    getSelf: local({ id: ID, name: M.name, shortName: M.short_name || M.name, version: M.version, enabled: true, installType: 'normal', type: 'extension', mayDisable: true, optionsUrl: (M.options_ui && M.options_ui.page) || M.options_page ? url((M.options_ui && M.options_ui.page) || M.options_page) : '' }),
    getAll: api('management.getAll'), get: api('management.get'), onEnabled: ev(), onDisabled: ev(), onInstalled: ev(), onUninstalled: ev(),
  };
  c.commands = { getAll: local(() => Object.entries(M.commands || {}).map(([name, v]) => ({ name, description: v.description || '', shortcut: '' }))), onCommand: ev('commands.onCommand') };
  const navEv = n => ev('webNavigation.' + n);
  c.webNavigation = {
    onBeforeNavigate: navEv('onBeforeNavigate'), onCommitted: navEv('onCommitted'), onDOMContentLoaded: navEv('onDOMContentLoaded'),
    onCompleted: navEv('onCompleted'), onErrorOccurred: navEv('onErrorOccurred'), onHistoryStateUpdated: navEv('onHistoryStateUpdated'),
    onReferenceFragmentUpdated: navEv('onReferenceFragmentUpdated'), onCreatedNavigationTarget: navEv('onCreatedNavigationTarget'), onTabReplaced: ev(),
    getFrame: api('webNavigation.getFrame'), getAllFrames: api('webNavigation.getAllFrames'),
  };
  const wr = () => ({ addListener() { }, removeListener() { }, hasListener: () => false });
  c.webRequest = { onBeforeRequest: wr(), onBeforeSendHeaders: wr(), onSendHeaders: wr(), onHeadersReceived: wr(), onAuthRequired: wr(), onResponseStarted: wr(), onBeforeRedirect: wr(), onCompleted: wr(), onErrorOccurred: wr(), handlerBehaviorChanged: local(undefined), MAX_HANDLER_BEHAVIOR_CHANGED_CALLS_PER_10_MINUTES: 20 };
  c.cookies = { get: local(null), getAll: local([]), set: local(null), remove: local(null), getAllCookieStores: local([{ id: '0', tabIds: [] }]), onChanged: ev() };
  c.downloads = { download: api('downloads.download'), search: local([]), pause: local(undefined), resume: local(undefined), cancel: local(undefined), open: local(undefined), show: local(undefined), erase: local([]), onCreated: ev(), onChanged: ev(), onErased: ev(), onDeterminingFilename: ev() };
  c.history = { search: local([]), getVisits: local([]), addUrl: local(undefined), deleteUrl: local(undefined), deleteAll: local(undefined), onVisited: ev(), onVisitRemoved: ev() };
  c.bookmarks = { get: local([]), getTree: local([]), search: local([]), create: local({}), remove: local(undefined), onCreated: ev(), onRemoved: ev(), onChanged: ev() };
  c.privacy = { network: {}, services: {}, websites: {} };
  c.idle = { queryState: local('active'), setDetectionInterval() { }, onStateChanged: ev() };
  c.offscreen = { createDocument: api('offscreen.createDocument'), closeDocument: local(undefined), hasDocument: local(false), Reason: {} };
  c.sidePanel = { setOptions: local(undefined), setPanelBehavior: local(undefined), open: local(undefined), getOptions: local({}) };
  c.tts = { speak: local(undefined), stop() { }, getVoices: local([]) };
  c.fontSettings = { getFontList: local([]) };
  c.dns = { resolve: local({ resultCode: -1 }) };
  c.contentSettings = {};
  c.browsingData = { remove: local(undefined), removeCache: local(undefined), removeCookies: local(undefined) };

  // ---- answers and events from the browser ----
  globalThis.__neoos9ext_recv = (m) => {
    if (m.ext && m.ext !== ID) return;
    if (m.k === 'ret') {
      const p = pend.get(m.id); if (!p) return;
      pend.delete(m.id);
      if (m.err !== undefined) p.rej(new Error(m.err)); else p.res(m.val === null ? undefined : m.val);
    } else if (m.k === 'dispatch') {
      const l = runtime.onMessage._ls;
      let done = false;
      const reply = (v, none) => { if (done) return; done = true; post({ k: 'reply', rid: m.rid, val: v === undefined ? null : v, none: !!none }); };
      if (!l.length) return reply(undefined, true);
      let wait = false;
      for (const f of l.slice()) {
        try {
          const r = f(m.msg, m.sender || { id: ID }, v => reply(v));
          if (r === true) wait = true;
          else if (r && typeof r.then === 'function') { wait = true; r.then(v => reply(v), () => reply(undefined)); }
        } catch (err) { console.error(err); }
      }
      if (!wait && !done) reply(undefined, true);
    } else if (m.k === 'connect') {
      const p = mkPort(m.port, m.name, m.sender);
      runtime.onConnect._fire(p);
    } else if (m.k === 'portmsg') {
      const p = ports.get(m.port); if (p) p.onMessage._fire(m.msg, p);
    } else if (m.k === 'portclose') {
      const p = ports.get(m.port); if (p) { p._open = false; ports.delete(m.port); p.onDisconnect._fire(p); }
    } else if (m.k === 'ev') {
      const e = evs[m.ev]; if (e) e._fire(...(m.args || []));
      if (m.ev === 'storage.onChanged' && m.args && evs['storage.' + m.args[1] + '.onChanged']) evs['storage.' + m.args[1] + '.onChanged']._fire(m.args[0]);
    }
  };

  // Content scripts see only part of the API, as in Chrome.
  if (CTX === 'content') {
    const keep = ['runtime', 'storage', 'i18n', 'extension'];
    for (const k of Object.keys(c)) if (!keep.includes(k)) delete c[k];
  }
  globalThis.chrome = Object.assign(globalThis.chrome || {}, c);
  if (!globalThis.browser) globalThis.browser = globalThis.chrome;

  // Service workers' globals, for MV3 background scripts run as a page.
  if (CTX === 'bg') {
    const scripts = new Set();
    globalThis.importScripts = (...us) => {
      for (const u of us) {
        const full = new URL(u, location.href).href;
        if (scripts.has(full)) continue;
        scripts.add(full);
        const x = new XMLHttpRequest(); x.open('GET', full, false); x.send();
        (0, eval)(x.responseText + '\n//# sourceURL=' + full);
      }
    };
    globalThis.registration = { scope: BASE, showNotification: local(undefined), getNotifications: local([]), unregister: local(true), active: {} };
    globalThis.clients = { matchAll: local([]), claim: local(undefined), get: local(undefined), openWindow: u => c.tabs.create({ url: u }) };
    globalThis.skipWaiting = local(undefined);
    globalThis.serviceWorker = { state: 'activated', addEventListener() { } };
    addEventListener('load', () => { for (const t of ['install', 'activate']) { try { dispatchEvent(new Event(t)); } catch (e) { } } });
  }
})();
