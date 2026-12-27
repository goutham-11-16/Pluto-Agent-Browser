(() => {
  'use strict';
  const boot = window.__PLUTO_BOOTSTRAP__ || { state: {}, token: '', demo: true };
  let state = boot.state || {};
  let onbStep = 0;
  let demoVault = [];
  let demoVaultUnlocked = false;

  const $ = (id) => document.getElementById(id);

  function toast(msg) {
    const el = $('toast');
    el.textContent = msg;
    el.classList.add('show');
    clearTimeout(el._t);
    el._t = setTimeout(() => el.classList.remove('show'), 2200);
  }

  async function api(path, body) {
    if (boot.demo) return null;
    const res = await fetch(path, {
      method: body ? 'POST' : 'GET',
      credentials: 'same-origin',
      headers: {
        'Content-Type': 'application/json',
        'X-Pluto-Token': boot.token || '',
      },
      body: body ? JSON.stringify(body) : undefined,
    });
    if (!res.ok) throw new Error(await res.text());
    return res.json();
  }

  function applyTheme(t) {
    if (!t) return;
    const r = document.documentElement.style;
    r.setProperty('--pluto-window-bg', t.windowBg);
    r.setProperty('--pluto-content-bg', t.contentBg);
    r.setProperty('--pluto-glass-wash', t.glassWash);
    r.setProperty('--pluto-fallback-panel', t.fallbackPanel);
    r.setProperty('--pluto-tile-bg', t.tileBg);
    r.setProperty('--pluto-tile-hover', t.tileHover);
    r.setProperty('--pluto-border', t.border);
    r.setProperty('--pluto-text', t.text);
    r.setProperty('--pluto-text-2', t.textSecondary);
    r.setProperty('--pluto-accent', t.accent);
    r.setProperty('--pluto-accent-text', t.accentText);
    r.setProperty('--pluto-danger', t.danger);
    r.setProperty('--pluto-blur', `${t.blurPx}px`);
    r.setProperty('--pluto-saturate', `${t.saturatePercent}%`);
    document.body.classList.toggle('mode-light', !t.dark);
    document.body.classList.toggle('mode-dark', Boolean(t.dark));
    document.body.classList.toggle('mode-black', t.windowBg === '#000000');
    document.body.classList.toggle('material-solid', t.material === 'solid');
  }

  const DEMO_PALETTES = {
    dark: { dark: true, windowBg: 'rgba(32,32,32,0.42)', contentBg: 'rgba(20,20,20,0.36)', glassWash: 'rgba(0,0,0,0.28)', fallbackPanel: 'rgba(28,28,30,0.82)', tileBg: 'rgba(255,255,255,0.055)', tileHover: 'rgba(255,255,255,0.095)', border: 'rgba(255,255,255,0.11)', text: 'rgba(255,255,255,0.94)', textSecondary: 'rgba(255,255,255,0.70)', accent: '#60CDFF', accentText: 'rgba(0,0,0,0.90)', danger: '#FF99A4' },
    light: { dark: false, windowBg: 'rgba(243,243,243,0.45)', contentBg: 'rgba(255,255,255,0.58)', glassWash: 'rgba(255,255,255,0.45)', fallbackPanel: 'rgba(245,245,247,0.86)', tileBg: 'rgba(255,255,255,0.72)', tileHover: 'rgba(249,249,249,0.55)', border: 'rgba(0,0,0,0.09)', text: 'rgba(0,0,0,0.90)', textSecondary: 'rgba(0,0,0,0.62)', accent: '#005FB8', accentText: '#FFFFFF', danger: '#C42B1C' },
    black: { dark: true, windowBg: '#000000', contentBg: '#000000', glassWash: 'rgba(0,0,0,0.92)', fallbackPanel: '#0A0A0A', tileBg: 'rgba(255,255,255,0.04)', tileHover: 'rgba(255,255,255,0.08)', border: 'rgba(255,255,255,0.14)', text: '#FFFFFF', textSecondary: 'rgba(255,255,255,0.72)', accent: '#60CDFF', accentText: 'rgba(0,0,0,0.90)', danger: '#FF99A4' },
  };
  const MAT_BLUR = { glass: [28, 190], acrylic: [22, 155], micaalt: [16, 130], mica: [12, 115], solid: [0, 100] };

  function fmtBytes(b) {
    if (b >= 1e6) return `${(b / 1e6).toFixed(1)} MB`;
    if (b >= 1e3) return `${(b / 1e3).toFixed(1)} KB`;
    return `${b || 0} B`;
  }

  function showView(id) {
    document.querySelectorAll('.view').forEach((v) => v.classList.remove('active'));
    const target = $(id);
    if (target) target.classList.add('active');
    $('btn-view-settings').classList.toggle('active', id === 'view-settings');
  }

  function render() {
    applyTheme(state.theme);
    document.body.classList.toggle('tv-mode', Boolean(state.tvMode));
    const stats = state.stats || { totalBlocked: 0, adsBlocked: 0, trackersBlocked: 0, minersBlocked: 0, cookiesBlocked: 0, bytesSaved: 0, estimatedMsSaved: 0 };
    $('nav-blocked-count').textContent = stats.totalBlocked;
    $('stat-blocked').textContent = stats.totalBlocked;
    $('stat-bandwidth').textContent = fmtBytes(stats.bytesSaved);
    $('stat-time').textContent = `${((stats.estimatedMsSaved || 0) / 1000).toFixed(1)} s`;
    $('stat-https').textContent = state.httpsUpgrades || 0;
    $('prot-ads').textContent = (stats.adsBlocked || 0) + (stats.cookiesBlocked || 0);
    $('prot-trackers').textContent = stats.trackersBlocked || 0;
    $('prot-miners').textContent = stats.minersBlocked || 0;
    $('prot-params').textContent = state.paramsStripped || 0;
    $('rule-count').textContent = state.ruleCount || 110;
    $('cosmetic-count').textContent = state.cosmeticCount || 15;
    $('btn-view-protection').classList.toggle('off', state.shieldsMode === 'off');

    // Tabs + active tab controls
    const tabList = $('tab-list');
    tabList.innerHTML = '';
    const activeTab = (state.tabs || []).find((t) => t.id === state.activeTabId) || (state.tabs && state.tabs[0]);
    if ($('btn-back')) $('btn-back').disabled = !(activeTab && activeTab.canBack);
    if ($('btn-forward')) $('btn-forward').disabled = !(activeTab && activeTab.canForward);
    if ($('btn-bookmark-star')) $('btn-bookmark-star').classList.toggle('active', Boolean(activeTab && activeTab.isBookmarked));
    if (activeTab && document.activeElement !== $('omnibox-input')) {
      $('omnibox-input').value = activeTab.url === 'pluto://newtab' ? '' : activeTab.url;
    }

    (state.tabs || [{ id: 1, title: 'New Tab', url: 'pluto://newtab', sleeping: false, blockedCount: 0 }]).forEach((tab) => {
      const el = document.createElement('div');
      el.className = `tab${tab.id === state.activeTabId ? ' active' : ''}${tab.sleeping ? ' sleeping' : ''}${tab.incognito ? ' incognito' : ''}`;
      el.innerHTML = `${tab.incognito ? '<span class="tab-badge">◐</span>' : ''}${tab.pinned ? '<span class="tab-badge">•</span>' : ''}<span class="tab-title"></span>${tab.sleeping ? '<span class="tab-badge">zzZ</span>' : ''}<button class="tab-close" title="Close (Ctrl+W)">×</button>`;
      el.querySelector('.tab-title').textContent = tab.title || 'New Tab';
      el.addEventListener('click', async (ev) => {
        if (ev.target.classList.contains('tab-close')) return;
        if (!boot.demo) state = await api('/api/tab/switch', { id: tab.id });
        else state.activeTabId = tab.id;
        showView(tab.url === 'pluto://history' ? 'view-history' : 'view-newtab');
        render();
      });
      el.querySelector('.tab-close').addEventListener('click', async () => {
        if (!boot.demo) {
          state = await api('/api/tab/close', { id: tab.id });
        } else if (state.tabs.length > 1) {
          state.tabs = state.tabs.filter((t) => t.id !== tab.id);
          state.activeTabId = state.tabs[state.tabs.length - 1].id;
        }
        render();
      });
      tabList.appendChild(el);
    });

    // History view items
    const histEl = $('history-list');
    if (histEl) {
      histEl.innerHTML = '';
      const rows = state.history || [];
      if (!rows.length) {
        histEl.innerHTML = '<p style="font-size:12.5px;color:var(--pluto-text-2);">No browsing history yet. Visit a site or press Ctrl+L to search.</p>';
      } else {
        rows.forEach((h) => {
          const item = document.createElement('div');
          item.className = 'vault-item';
          item.innerHTML = `<div><strong style="font-size:13px;"></strong><div style="font-size:11.5px;color:var(--pluto-text-2);"></div></div><button class="pill-btn">Open</button>`;
          item.querySelector('strong').textContent = h.title || h.url;
          item.querySelector('div div').textContent = h.url;
          item.querySelector('button').onclick = () => navigate(h.url);
          histEl.appendChild(item);
        });
      }
    }

    // Bookmarks speed dial (capped at 6 tiles on NTP so layout stays crisp on 1 row)
    const dial = $('dial-grid');
    dial.innerHTML = '';
    (state.bookmarks || []).slice(0, 6).forEach((b) => {
      const a = document.createElement('a');
      a.className = 'dial-tile';
      a.href = b.url;
      a.target = '_blank';
      a.rel = 'noopener noreferrer';
      a.innerHTML = `<div class="dial-avatar">${(b.title || '?')[0].toUpperCase()}</div><span></span>`;
      a.querySelector('span').textContent = b.title;
      dial.appendChild(a);
    });

    // Toggle states
    $('opt-https').checked = state.httpsOnly !== false;
    $('opt-params').checked = state.stripParams !== false;
    $('opt-phishing').checked = state.phishingGuard !== false;
    $('opt-fp').checked = state.fingerprintShield !== false;
    $('opt-cookies').checked = state.blockThirdPartyCookies !== false;
    $('opt-memsaver').checked = state.memorySaver !== false;
    $('opt-tv').checked = Boolean(state.tvMode);
    if (state.doh) $('opt-doh').value = state.doh;
    if (state.searchEngine) $('opt-search').value = state.searchEngine;
  }

  async function updateSettings(patch) {
    if (!boot.demo) {
      state = await api('/api/settings', patch);
    } else {
      Object.assign(state, patch);
      if (patch.themeMode || patch.material) {
        const mode = patch.themeMode || (state.theme && state.theme.windowBg === '#000000' ? 'black' : (state.theme && !state.theme.dark ? 'light' : 'dark'));
        const mat = patch.material || (state.theme && state.theme.material) || 'glass';
        const [blurPx, saturatePercent] = MAT_BLUR[mat] || [28, 190];
        state.theme = { ...DEMO_PALETTES[mode], material: mat, blurPx, saturatePercent };
      }
    }
    render();
  }

  function updateClock() {
    const now = new Date();
    $('ntp-time').textContent = now.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' });
    $('ntp-date').textContent = now.toLocaleDateString([], { weekday: 'long', month: 'long', day: 'numeric' });
  }

  function setGroupActive(selector, attr, value) {
    document.querySelectorAll(`${selector} .seg-btn`).forEach((btn) => {
      btn.classList.toggle('active', btn.getAttribute(attr) === value);
    });
  }

  function openOnboarding(step = 0) {
    onbStep = step;
    $('onboarding-overlay').classList.add('show');
    syncOnboardingUI();
  }

  function syncOnboardingUI() {
    document.querySelectorAll('.onb-step').forEach((s) => {
      s.style.display = Number(s.dataset.step) === onbStep ? 'block' : 'none';
    });
    document.querySelectorAll('.onb-dot').forEach((d, idx) => d.classList.toggle('active', idx === onbStep));
    $('onb-back').style.display = onbStep > 0 ? 'inline-flex' : 'none';
    $('onb-next').textContent = onbStep === 2 ? 'Launch Pluto' : 'Next';
  }

  function genPasswordLocal(len) {
    const chars = 'abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789!@#$%^&*()-_=+';
    const arr = new Uint32Array(len);
    crypto.getRandomValues(arr);
    return Array.from(arr, (n) => chars[n % chars.length]).join('');
  }

  function updateStrengthBar(pw) {
    let score = Math.min(100, pw.length * 4);
    if (/[A-Z]/.test(pw)) score += 10;
    if (/[0-9]/.test(pw)) score += 10;
    if (/[^A-Za-z0-9]/.test(pw)) score += 12;
    score = Math.min(100, score);
    const fill = $('pw-strength-fill');
    fill.style.width = `${score}%`;
    fill.style.background = score >= 75 ? '#6CCB5F' : score >= 45 ? '#60CDFF' : '#FF99A4';
  }

  async function refreshVaultList() {
    const list = $('vault-entries');
    list.innerHTML = '';
    const items = boot.demo ? demoVault : await api('/api/vault/list');
    if (!items || !items.length) {
      list.innerHTML = '<p style="font-size:12.5px;color:var(--pluto-text-2);">No saved logins yet.</p>';
      return;
    }
    items.forEach((c) => {
      const row = document.createElement('div');
      row.className = 'vault-item';
      row.innerHTML = `<div><strong style="font-size:13px;"></strong><div style="font-size:11.5px;color:var(--pluto-text-2);"></div></div><div style="display:flex;gap:6px;"><button class="pill-btn btn-rev">Copy</button><button class="pill-btn danger btn-del">Delete</button></div>`;
      row.querySelector('strong').textContent = `${c.title} (${c.origin})`;
      row.querySelector('div div').textContent = `${c.username} • strength: ${c.strength}`;
      row.querySelector('.btn-rev').addEventListener('click', async () => {
        const pw = boot.demo ? c.password : (await api('/api/vault/reveal', { id: c.id })).password;
        if (navigator.clipboard) await navigator.clipboard.writeText(pw || '');
        toast('Password copied');
      });
      row.querySelector('.btn-del').addEventListener('click', async () => {
        if (boot.demo) demoVault = demoVault.filter((x) => x.id !== c.id);
        else await api('/api/vault/delete', { id: c.id });
        await refreshVaultList();
      });
      list.appendChild(row);
    });
  }

  // Wire navigation & controls
  $('btn-home').onclick = $('btn-nav-newtab').onclick = () => showView('view-newtab');
  $('btn-view-settings').onclick = () => showView('view-settings');
  $('btn-view-protection').onclick = () => showView('view-protection');
  $('btn-view-vault').onclick = () => showView('view-vault');
  $('btn-view-tv').onclick = () => updateSettings({ tvMode: !state.tvMode });
  $('btn-onboarding-open').onclick = $('btn-replay-onb').onclick = () => openOnboarding(0);

  $('btn-new-tab').onclick = async () => {
    if (!boot.demo) state = await api('/api/tab/open', { url: 'pluto://newtab' });
    else {
      const id = Date.now();
      state.tabs.push({ id, title: 'New Tab', url: 'pluto://newtab', sleeping: false, blockedCount: 0 });
      state.activeTabId = id;
    }
    showView('view-newtab');
    render();
  };

  async function navigate(raw) {
    if (!raw.trim()) return;
    if (!boot.demo) {
      const out = await api('/api/tab/navigate', { id: state.activeTabId, url: raw });
      state = out.state;
      toast(out.inspection.upgradedHttps ? 'Upgraded to HTTPS & cleaned trackers' : `Resolved → ${out.inspection.url}`);
    } else {
      toast(`Omnibox resolved: ${raw}`);
    }
    render();
  }
  $('omnibox-input').addEventListener('keydown', (e) => { if (e.key === 'Enter') navigate(e.target.value); });
  $('ntp-search-input').addEventListener('keydown', (e) => { if (e.key === 'Enter') navigate(e.target.value); });
  $('btn-ntp-go').onclick = () => navigate($('ntp-search-input').value);

  // Settings sidebar panes
  document.querySelectorAll('.nav-item').forEach((btn) => {
    btn.onclick = () => {
      document.querySelectorAll('.nav-item').forEach((b) => b.classList.remove('active'));
      btn.classList.add('active');
      document.querySelectorAll('.pane').forEach((p) => { p.style.display = p.id === btn.dataset.pane ? 'block' : 'none'; });
    };
  });

  // Theme & Material segmented buttons
  document.querySelectorAll('#theme-mode-group .seg-btn, #onb-theme-group .seg-btn').forEach((btn) => {
    btn.onclick = () => {
      setGroupActive('#theme-mode-group', 'data-mode', btn.dataset.mode);
      setGroupActive('#onb-theme-group', 'data-mode', btn.dataset.mode);
      updateSettings({ themeMode: btn.dataset.mode });
    };
  });
  document.querySelectorAll('#material-group .seg-btn, #onb-material-group .seg-btn').forEach((btn) => {
    btn.onclick = () => {
      setGroupActive('#material-group', 'data-material', btn.dataset.material);
      setGroupActive('#onb-material-group', 'data-material', btn.dataset.material);
      updateSettings({ material: btn.dataset.material });
    };
  });
  document.querySelectorAll('#shields-mode-group .seg-btn, #onb-shields-group .seg-btn').forEach((btn) => {
    btn.onclick = () => {
      setGroupActive('#shields-mode-group', 'data-shields', btn.dataset.shields);
      setGroupActive('#onb-shields-group', 'data-shields', btn.dataset.shields);
      updateSettings({ shieldsMode: btn.dataset.shields });
      toast(`Shields: ${btn.dataset.shields}`);
    };
  });

  $('opacity-slider').oninput = (e) => updateSettings({ surfaceOpacity: parseFloat(e.target.value) });
  $('btn-apply-toml').onclick = () => {
    updateSettings({ customThemeToml: $('custom-toml-input').value });
    toast('Applied Rustyfiles theme.toml');
  };
  $('btn-add-rule').onclick = async () => {
    const rule = $('custom-rule-input').value.trim();
    if (!rule) return;
    if (!boot.demo) state = await api('/api/shields/rule', { rule });
    $('custom-rule-input').value = '';
    toast('Filter rule added to Pluto Shields');
    render();
  };

  const bindToggle = (id, key) => { $(id).onchange = (e) => updateSettings({ [key]: e.target.checked }); };
  bindToggle('opt-https', 'httpsOnly');
  bindToggle('opt-params', 'stripParams');
  bindToggle('opt-phishing', 'phishingGuard');
  bindToggle('opt-fp', 'fingerprintShield');
  bindToggle('opt-cookies', 'blockThirdPartyCookies');
  bindToggle('opt-memsaver', 'memorySaver');
  bindToggle('opt-tv', 'tvMode');
  $('opt-doh').onchange = (e) => updateSettings({ doh: e.target.value });
  $('opt-search').onchange = (e) => updateSettings({ searchEngine: e.target.value });

  // Shields tester
  async function runTest() {
    const url = $('test-url-input').value.trim();
    const sourceUrl = $('test-source-input').value.trim();
    const resourceType = $('test-type-input').value;
    if (!boot.demo) {
      const out = await api('/api/shields/check', { url, sourceUrl, resourceType });
      state = out.state;
      $('test-verdict').textContent = JSON.stringify(out.result, null, 2);
      render();
    } else {
      const blocked = /doubleclick|googlesyndication|google-analytics|coinhive|adservice/.test(url);
      const stripped = url.replace(/[?&](utm_[^=&]+|fbclid|gclid)=[^&#]*/g, '');
      const threat = url.includes('xn--') ? 'Warning (Punycode Homograph)' : 'Safe';
      $('test-verdict').textContent = JSON.stringify({ blocked, threat, sanitizedUrl: stripped.replace(/^http:\/\//, 'https://'), engine: 'Pluto Shields (demo preview)' }, null, 2);
    }
  }
  $('btn-test-url').onclick = runTest;
  document.querySelectorAll('[data-sample]').forEach((b) => {
    b.onclick = () => { $('test-url-input').value = b.dataset.sample; runTest(); };
  });

  // Vault actions
  $('btn-vault-unlock').onclick = async () => {
    const masterPassword = $('vault-master-input').value;
    if (masterPassword.length < 8) return toast('Master password must be 8+ characters');
    try {
      if (!boot.demo) {
        const ep = state.vaultExists ? '/api/vault/unlock' : '/api/vault/create';
        state = await api(ep, { masterPassword });
      } else {
        demoVaultUnlocked = true;
      }
      $('vault-locked-panel').style.display = 'none';
      $('vault-unlocked-panel').style.display = 'block';
      $('vault-master-input').value = '';
      await refreshVaultList();
      toast('Vault unlocked');
    } catch (err) {
      toast(`Unlock failed: ${err.message}`);
    }
  };
  $('btn-vault-lock').onclick = async () => {
    if (!boot.demo) state = await api('/api/vault/lock', {});
    else demoVaultUnlocked = false;
    $('vault-locked-panel').style.display = 'block';
    $('vault-unlocked-panel').style.display = 'none';
    toast('Vault locked & keys zeroized');
  };
  $('cred-pass').oninput = (e) => updateStrengthBar(e.target.value);
  $('btn-gen-pw').onclick = async () => {
    const pw = boot.demo ? genPasswordLocal(20) : (await api('/api/vault/generate', { length: 20 })).password;
    $('cred-pass').value = pw;
    updateStrengthBar(pw);
  };
  $('gen-len').oninput = async (e) => {
    const len = Number(e.target.value);
    $('gen-len-label').textContent = len;
    $('gen-output').value = boot.demo ? genPasswordLocal(len) : (await api('/api/vault/generate', { length: len })).password;
  };
  $('btn-gen-copy').onclick = async () => {
    if (navigator.clipboard) await navigator.clipboard.writeText($('gen-output').value);
    toast('Generated password copied');
  };
  $('btn-cred-save').onclick = async () => {
    const title = $('cred-title').value.trim();
    const origin = $('cred-origin').value.trim();
    const username = $('cred-user').value.trim();
    const password = $('cred-pass').value;
    if (!title || !origin || !password) return toast('Fill title, origin, and password');
    if (boot.demo) {
      demoVault.push({ id: String(Date.now()), title, origin, username, password, strength: 'strong' });
    } else {
      state = await api('/api/vault/add', { title, origin, username, password, notes: '' });
    }
    $('cred-title').value = $('cred-origin').value = $('cred-user').value = $('cred-pass').value = '';
    updateStrengthBar('');
    await refreshVaultList();
    toast('Credential saved encrypted');
  };

  // Teach Mode & AI Agent (MCP + @eN Snapshot)
  let teachActive = false;
  function setAgentAura(on) {
    document.body.classList.toggle('agent-active', Boolean(on));
    $('teach-status-chip').textContent = on ? 'Recording / AI Active' : 'Idle';
  }
  async function refreshSnapshot() {
    if (boot.demo) {
      $('agent-snap-box').textContent =
        'url: pluto://newtab\ntitle: New Tab\nshields_blocked: 0\n---\n- heading "Pluto" [level=1]\n- textbox "Search privately or enter a URL" [ref=e1]\n- button "Go" [ref=e2]\n- link "GitHub" [ref=e3]\n- button "Teach & AI" [ref=e11]';
      return;
    }
    const out = await api('/api/agent/snapshot');
    $('agent-snap-box').textContent = out.text;
  }
  $('btn-view-agent').onclick = () => {
    showView('view-agent');
    refreshSnapshot();
  };
  $('btn-refresh-snap').onclick = refreshSnapshot;
  $('btn-teach-start').onclick = async () => {
    const name = $('teach-flow-name').value.trim() || 'My Taught Flow';
    if (!boot.demo) await api('/api/teach/start', { name, startUrl: 'pluto://newtab' });
    teachActive = true;
    setAgentAura(true);
    $('btn-teach-start').style.display = 'none';
    $('btn-teach-stop').style.display = 'inline-flex';
    $('flow-output').textContent = `Teaching "${name}" — sensitive inputs & CAPTCHA/OTP/payment automatically insert pause_for_human checkpoints.`;
  };
  $('btn-teach-add-nav').onclick = async () => {
    if (!teachActive) return toast('Click Start Teaching first');
    const step = { kind: 'navigate', target: 'https://search.brave.com', label: 'Open Brave Search' };
    if (!boot.demo) {
      const out = await api('/api/teach/record', step);
      $('flow-output').textContent = JSON.stringify(out.draft, null, 2);
    } else {
      $('flow-output').textContent = JSON.stringify(step, null, 2);
    }
  };
  $('btn-teach-add-human').onclick = async () => {
    if (!teachActive) return toast('Click Start Teaching first');
    const step = { kind: 'pause_for_human', target: 'human', label: 'Complete CAPTCHA / OTP / Payment manually', pauseReason: 'human_verification' };
    if (!boot.demo) {
      const out = await api('/api/teach/record', step);
      $('flow-output').textContent = JSON.stringify(out.draft, null, 2);
    } else {
      $('flow-output').textContent = JSON.stringify(step, null, 2);
    }
  };
  $('btn-teach-stop').onclick = async () => {
    teachActive = false;
    setAgentAura(false);
    $('btn-teach-start').style.display = 'inline-flex';
    $('btn-teach-stop').style.display = 'none';
    if (!boot.demo) {
      const out = await api('/api/teach/stop', {});
      $('flow-output').textContent = JSON.stringify(out.flow || out, null, 2);
    }
    toast('Workflow saved (.pluto-flow.json)');
  };
  $('btn-flow-run-demo').onclick = async () => {
    setAgentAura(true);
    if (!boot.demo) {
      const out = await api('/api/flow/run', { index: 0, query: 'pluto rust browser', fromStation: 'HYB' });
      state = out.state;
      $('flow-output').textContent = JSON.stringify(out.report, null, 2);
      render();
      toast(out.report.status === 'paused_for_human' ? 'Paused for human checkpoint!' : 'Flow completed');
    } else {
      $('flow-output').textContent = JSON.stringify({ status: 'paused_for_human', pausedReason: 'captcha_otp_payment', nextStepIndex: 3 }, null, 2);
    }
    setTimeout(() => { if (!teachActive) setAgentAura(false); }, 1800);
  };
  $('btn-copy-mcp').onclick = async () => {
    if (navigator.clipboard) await navigator.clipboard.writeText($('mcp-config-box').textContent);
    toast('Copied pluto-ai MCP config');
  };

  // Chrome-grade navigation controls & keyboard shortcuts
  $('btn-back').onclick = async () => { if (!boot.demo) { state = await api('/api/tab/back', { id: state.activeTabId }); render(); } };
  $('btn-forward').onclick = async () => { if (!boot.demo) { state = await api('/api/tab/forward', { id: state.activeTabId }); render(); } };
  $('btn-reload').onclick = async () => { if (!boot.demo) { state = await api('/api/tab/reload', { id: state.activeTabId }); toast('Reloaded'); render(); } };
  $('btn-bookmark-star').onclick = async () => {
    if (!boot.demo) {
      state = await api('/api/bookmark/toggle', {});
      toast('Bookmark updated');
      render();
    }
  };
  $('btn-new-incognito').onclick = async () => {
    if (!boot.demo) state = await api('/api/tab/open', { url: 'pluto://newtab', incognito: true });
    showView('view-newtab');
    toast('Incognito tab opened');
    render();
  };
  $('btn-view-history').onclick = () => showView('view-history');
  $('btn-reopen-tab').onclick = async () => {
    if (!boot.demo) { state = await api('/api/tab/reopen', {}); toast('Reopened last closed tab'); render(); }
  };
  $('btn-clear-history').onclick = async () => {
    if (!boot.demo) { state = await api('/api/history/clear', {}); toast('History cleared'); render(); }
  };

  document.addEventListener('keydown', (e) => {
    const mod = e.ctrlKey || e.metaKey;
    if (mod && e.key.toLowerCase() === 'l') { e.preventDefault(); $('omnibox-input').focus(); $('omnibox-input').select(); }
    else if (mod && e.shiftKey && e.key.toLowerCase() === 't') { e.preventDefault(); $('btn-reopen-tab').click(); }
    else if (mod && e.shiftKey && e.key.toLowerCase() === 'n') { e.preventDefault(); $('btn-new-incognito').click(); }
    else if (mod && e.key.toLowerCase() === 't') { e.preventDefault(); $('btn-new-tab').click(); }
    else if (mod && e.key.toLowerCase() === 'w') { e.preventDefault(); if (!boot.demo) api('/api/tab/close', { id: state.activeTabId }).then((s) => { state = s; render(); }); }
    else if (mod && e.key.toLowerCase() === 'r') { e.preventDefault(); $('btn-reload').click(); }
    else if (mod && e.key.toLowerCase() === 'd') { e.preventDefault(); $('btn-bookmark-star').click(); }
    else if (mod && e.key.toLowerCase() === 'h') { e.preventDefault(); showView('view-history'); }
    else if (e.altKey && e.key === 'ArrowLeft') { e.preventDefault(); $('btn-back').click(); }
    else if (e.altKey && e.key === 'ArrowRight') { e.preventDefault(); $('btn-forward').click(); }
  });

  // Onboarding wizard controls
  $('onb-skip').onclick = async () => {
    $('onboarding-overlay').classList.remove('show');
    await updateSettings({ onboardingCompleted: true });
  };
  $('onb-back').onclick = () => { if (onbStep > 0) { onbStep--; syncOnboardingUI(); } };
  $('onb-next').onclick = async () => {
    if (onbStep < 2) { onbStep++; syncOnboardingUI(); }
    else {
      $('onboarding-overlay').classList.remove('show');
      await updateSettings({ onboardingCompleted: true });
      toast('Pluto is ready!');
    }
  };

  updateClock();
  setInterval(updateClock, 15000);
  $('gen-output').value = genPasswordLocal(20);
  if (!state.theme) state.theme = { ...DEMO_PALETTES.dark, material: 'glass', blurPx: 28, saturatePercent: 190 };
  render();
  if (!state.onboardingCompleted) openOnboarding(0);
})();
