(() => {
  "use strict";

  const PROVIDER_CONSOLES = {
    groq: "https://console.groq.com/keys",
    gemini: "https://aistudio.google.com/apikey",
    openrouter: "https://openrouter.ai/settings/keys",
    cloudflare: "https://dash.cloudflare.com/?to=/:account/ai/workers-ai",
    pollinations: "https://pollinations.ai",
  };

  const state = {
    tab: "overview",
    presets: [],
    keys: [],
    pools: [],
    clientKeys: [],
    models: [],
    overview: null,
    snippet: "curl",
    activePresetId: "groq",
    autoFilledKeyName: "",
    keyFilter: "all",
    keySearch: "",
    sessionClientKey: "",
    onboardingDismissed: false,
    pgAbort: null,
    cooldownTicker: null,
  };

  const TAB_META = {
    overview: ["داشبورد و تست زنده", "وضعیت سلامت کلیدها، تست مستقیم چت و تاریخچه آخرین درخواست‌ها"],
    keys: ["کلیدهای سرویس‌دهنده", "مدیریت چند کلید از پرووایدرهای مختلف، تست زنده و کنترل Cooldown"],
    pools: ["استخرهای ترکیبی", "ترکیب کلیدهای چند پرووایدر زیر نام‌های مدل مجازی با اولویت یا چرخش"],
    clients: ["کلیدهای API و اتصال", "ساخت کلید دسترسی برای کلاینت‌های OpenAI-Compatible و نمونه کدها"],
  };

  const $ = (id) => document.getElementById(id);

  function esc(str) {
    return String(str ?? "")
      .replaceAll("&", "&amp;")
      .replaceAll("<", "&lt;")
      .replaceAll(">", "&gt;")
      .replaceAll('"', "&quot;")
      .replaceAll("'", "&#39;");
  }

  function toast(message, type = "ok") {
    const root = $("toast-root");
    const el = document.createElement("div");
    el.className = `toast ${type === "err" ? "is-err" : "is-ok"}`;
    el.textContent = message;
    root.appendChild(el);
    setTimeout(() => {
      el.style.opacity = "0";
      el.style.transform = "translateY(8px)";
      setTimeout(() => el.remove(), 220);
    }, 3200);
  }

  // Native accessible <dialog> confirmation replacing window.confirm()
  function confirmAction(title, message, okLabel = "حذف") {
    return new Promise((resolve) => {
      const dlg = $("confirm-dialog");
      $("confirm-dialog-title").textContent = title;
      $("confirm-dialog-message").textContent = message;
      $("confirm-dialog-ok").textContent = okLabel;
      dlg.returnValue = "";
      const onClose = () => {
        const confirmed = dlg.returnValue === "confirm";
        dlg.returnValue = "";
        dlg.removeEventListener("close", onClose);
        resolve(confirmed);
      };
      dlg.addEventListener("close", onClose);
      dlg.showModal();
    });
  }

  async function api(path, options = {}) {
    const res = await fetch(path, {
      credentials: "same-origin",
      headers: {
        "Content-Type": "application/json",
        ...(options.headers || {}),
      },
      ...options,
    });
    const text = await res.text();
    let data = null;
    try {
      data = text ? JSON.parse(text) : null;
    } catch {
      data = { error: text };
    }
    if (res.status === 401 && path !== "/admin/api/login") {
      showLogin();
      throw new Error("نشست ادمین منقضی شده است.");
    }
    if (!res.ok) {
      const msg = (data && (data.error?.message || data.error)) || `HTTP ${res.status}`;
      throw new Error(msg);
    }
    return data;
  }

  function showGlobalError(msg) {
    const box = $("global-error");
    if (!msg) {
      box.hidden = true;
      box.textContent = "";
      return;
    }
    box.textContent = msg;
    box.hidden = false;
  }

  function showLogin() {
    $("app-view").hidden = true;
    $("login-view").hidden = false;
    $("login-password").value = "";
    $("login-error").hidden = true;
    setTimeout(() => $("login-password").focus(), 30);
  }

  function showApp() {
    $("login-view").hidden = true;
    $("app-view").hidden = false;
    $("sidebar-base-url").textContent = `${window.location.origin}/v1`;
  }

  function setTab(tab) {
    state.tab = tab;
    document.querySelectorAll(".nav-item").forEach((btn) => {
      btn.classList.toggle("is-active", btn.dataset.tab === tab);
    });
    document.querySelectorAll(".tab-panel").forEach((panel) => {
      panel.hidden = panel.id !== `tab-${tab}`;
    });
    const [title, sub] = TAB_META[tab] || TAB_META.overview;
    $("page-title").textContent = title;
    $("page-subtitle").textContent = sub;
    if (tab === "clients") renderSnippet();
  }

  function formatTime(unixSec) {
    if (!unixSec) return "—";
    try {
      return new Intl.DateTimeFormat("fa-IR", {
        hour: "2-digit",
        minute: "2-digit",
        second: "2-digit",
      }).format(new Date(unixSec * 1000));
    } catch {
      return new Date(unixSec * 1000).toLocaleTimeString();
    }
  }

  function providerBadge(provider) {
    return `<span class="badge badge-provider prov-${esc(provider)}">${esc(provider)}</span>`;
  }

  async function refreshAll() {
    showGlobalError("");
    try {
      const [overview, keysRes, poolsRes, clientsRes, modelsRes] = await Promise.all([
        api("/admin/api/overview"),
        api("/admin/api/keys"),
        api("/admin/api/pools"),
        api("/admin/api/client-keys"),
        api("/admin/api/models"),
      ]);
      state.overview = overview;
      state.presets = keysRes.presets || overview.presets || [];
      state.keys = keysRes.keys || [];
      state.pools = poolsRes.pools || [];
      state.clientKeys = clientsRes.client_keys || [];
      state.models = (modelsRes && modelsRes.data) || [];

      $("nav-badge-keys").textContent = state.keys.length;
      $("nav-badge-pools").textContent = state.pools.length;

      renderOnboarding();
      renderOverview();
      renderKeys();
      renderPools();
      renderClientKeys();
      renderPlaygroundModels();
      renderSnippet();
    } catch (err) {
      if (!$("app-view").hidden) {
        showGlobalError(err.message);
      }
    }
  }

  function renderOnboarding() {
    const card = $("onboarding-card");
    const hasKeys = state.keys.some((k) => k.enabled);
    const hasMultiOrCustomPool =
      state.keys.filter((k) => k.enabled).length >= 2 ||
      state.pools.some((p) => p.members && p.members.length > 0);
    const hasClientKey = state.clientKeys.length > 0;
    const allDone = hasKeys && hasMultiOrCustomPool && hasClientKey;

    if (state.onboardingDismissed || allDone) {
      card.hidden = true;
      return;
    }

    card.hidden = false;
    const steps = [
      {
        done: hasKeys,
        num: "۱",
        title: "افزودن کلیدهای سرویس‌دهنده",
        desc: hasKeys
          ? `${state.keys.filter((k) => k.enabled).length} کلید فعال ثبت شده است.`
          : "کلید رایگان Groq، Google Gemini یا OpenRouter را اضافه کنید.",
        cta: "+ افزودن کلید",
        act: "add-key",
      },
      {
        done: hasMultiOrCustomPool,
        num: "۲",
        title: "ترکیب کلیدها و استخرها",
        desc: hasMultiOrCustomPool
          ? "استخر ترکیبی آماده Failover بین کلیدها است."
          : "کلید دوم را اضافه کنید یا استخر سفارشی با اولویت بسازید.",
        cta: "تنظیم استخرها",
        act: "goto-pools",
      },
      {
        done: hasClientKey,
        num: "۳",
        title: "ساخت کلید اتصال OpenAI",
        desc: hasClientKey
          ? "کلید کلاینت آماده اتصال به OpenWebUI یا اپ‌ها است."
          : "یک کلید اختصاصی برای اندپوینت /v1/* بسازید.",
        cta: "ساخت کلید API",
        act: "goto-clients",
      },
    ];

    $("onboarding-steps").innerHTML = steps
      .map(
        (st) => `
      <div class="ob-step ${st.done ? "is-done" : ""}">
        <div class="stack-md" style="gap:6px">
          <div class="ob-step-top">
            <span class="ob-num">${
              st.done
                ? '<svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="3" stroke-linecap="round" stroke-linejoin="round"><polyline points="20 6 9 17 4 12"/></svg>'
                : st.num
            }</span>
            <span class="ob-step-title">${esc(st.title)}</span>
          </div>
          <p class="ob-step-desc">${esc(st.desc)}</p>
        </div>
        ${
          st.done
            ? `<span class="badge badge-ok" style="align-self:flex-start">انجام شد</span>`
            : `<button type="button" class="btn btn-secondary btn-xs" style="align-self:flex-start" data-ob-act="${st.act}">${esc(st.cta)}</button>`
        }
      </div>
    `
      )
      .join("");
  }

  function renderOverview() {
    const s = state.overview?.stats;
    if (!s) return;
    $("kpi-active-keys").textContent = s.active_keys;
    $("kpi-total-keys").textContent = s.total_keys;
    $("kpi-cooling-note").textContent =
      s.cooling_keys > 0 ? `${s.cooling_keys} کلید در حالت Cooldown` : "همه کلیدهای فعال سالم هستند";
    $("kpi-pools").textContent = s.total_pools;
    $("kpi-success").textContent = s.total_success;
    $("kpi-errors").textContent = s.total_errors;
    $("kpi-latency").textContent = s.recent_avg_latency_ms;

    const hasEnabledKeys = s.active_keys > 0;
    $("pg-no-keys-banner").hidden = hasEnabledKeys;
    $("pg-send").disabled = !hasEnabledKeys || Boolean(state.pgAbort);

    const logs = state.overview?.recent_logs || [];
    const wrap = $("logs-container");
    if (!logs.length) {
      wrap.innerHTML = `<div class="empty-state"><p>هنوز درخواستی ثبت نشده است. از باکس تست زنده بالا یا یک کلاینت OpenAI اولین درخواست را ارسال کنید.</p></div>`;
      return;
    }

    wrap.innerHTML = `
      <table>
        <thead>
          <tr>
            <th>زمان</th>
            <th>مدل درخواستی</th>
            <th>مسیر اجراشده</th>
            <th>وضعیت</th>
            <th>تاخیر</th>
            <th>جزئیات</th>
          </tr>
        </thead>
        <tbody>
          ${logs
            .map((l) => {
              const ok = l.status >= 200 && l.status < 300;
              const statusCls = ok ? "badge-ok" : l.status === 429 ? "badge-warn" : "badge-danger";
              const routeStr = l.upstream_key_name
                ? `${providerBadge(l.provider || "")} <code class="ltr-inline" dir="ltr">${esc(l.upstream_key_name)}</code> <span class="muted ltr-inline" dir="ltr">(${esc(l.upstream_model || "")})</span>`
                : `<span class="muted">—</span>`;
              return `
                <tr>
                  <td class="tabular-nums muted" style="white-space:nowrap">${esc(formatTime(l.created_at))}</td>
                  <td style="white-space:nowrap"><code class="ltr-inline" dir="ltr">${esc(l.requested_model)}</code> ${l.stream ? '<span class="badge badge-neutral">SSE</span>' : ""}</td>
                  <td style="white-space:nowrap">${routeStr}</td>
                  <td><span class="badge ${statusCls} tabular-nums">${esc(l.status)}</span></td>
                  <td class="tabular-nums" style="white-space:nowrap">${esc(l.latency_ms)} ms</td>
                  <td class="muted log-err-cell" title="${esc(l.error_summary || "")}">${l.error_summary ? `<span class="text-danger">${esc(l.error_summary)}</span>` : "موفق"}</td>
                </tr>
              `;
            })
            .join("")}
        </tbody>
      </table>
    `;
  }

  function renderPlaygroundModels() {
    const sel = $("pg-model");
    const prev = sel.value;
    if (!state.models.length) {
      sel.innerHTML = `<option value="auto">auto</option>`;
      return;
    }
    sel.innerHTML = state.models
      .map((m) => `<option value="${esc(m.id)}">${esc(m.id)} (${esc(m.owned_by)})</option>`)
      .join("");
    if (prev && state.models.some((m) => m.id === prev)) {
      sel.value = prev;
    }
  }

  function renderKeys() {
    const container = $("keys-container");
    const toolbar = $("keys-toolbar");
    const testAllBtn = $("keys-test-all-btn");

    if (!state.keys.length) {
      toolbar.hidden = true;
      testAllBtn.hidden = true;
      container.innerHTML = `
        <div class="empty-state">
          <p>هنوز هیچ کلید سرویس‌دهنده‌ای اضافه نکرده‌اید. با یک کلیک کلید رایگان Groq، Google Gemini یا OpenRouter را اضافه کنید.</p>
          <button type="button" class="btn btn-primary btn-sm" id="empty-add-key-btn">+ افزودن اولین کلید</button>
        </div>
      `;
      $("empty-add-key-btn")?.addEventListener("click", () => openKeyDialog(null));
      return;
    }

    toolbar.hidden = false;
    testAllBtn.hidden = false;

    // Build filter chips dynamically from present providers + Cooldown
    const providers = Array.from(new Set(state.keys.map((k) => k.provider)));
    const coolingCount = state.keys.filter((k) => k.cooldown_remaining_secs > 0).length;
    const filters = [
      { id: "all", label: `همه (${state.keys.length})` },
      ...providers.map((p) => ({
        id: p,
        label: `${p} (${state.keys.filter((k) => k.provider === p).length})`,
      })),
    ];
    if (coolingCount > 0) {
      filters.push({ id: "__cooling", label: `Cooldown (${coolingCount})` });
    }
    if (!filters.some((f) => f.id === state.keyFilter)) {
      state.keyFilter = "all";
    }

    $("keys-filter-chips").innerHTML = filters
      .map(
        (f) =>
          `<button type="button" class="chip chip-sm ${state.keyFilter === f.id ? "is-active" : ""}" data-key-filter="${esc(f.id)}">${esc(f.label)}</button>`
      )
      .join("");

    const q = state.keySearch.trim().toLowerCase();
    const visible = state.keys.filter((k) => {
      if (state.keyFilter === "__cooling" && k.cooldown_remaining_secs <= 0) return false;
      if (state.keyFilter !== "all" && state.keyFilter !== "__cooling" && k.provider !== state.keyFilter) {
        return false;
      }
      if (q) {
        const hay = `${k.name} ${k.provider} ${k.default_model} ${k.base_url}`.toLowerCase();
        if (!hay.includes(q)) return false;
      }
      return true;
    });

    if (!visible.length) {
      container.innerHTML = `<div class="empty-state"><p>هیچ کلیدی با این فیلتر یا جستجو پیدا نشد.</p></div>`;
      return;
    }

    container.innerHTML = `
      <div class="keys-list">
        ${visible
          .map((k) => {
            let statusHtml = `<span class="badge badge-ok">سالم</span>`;
            if (!k.enabled) {
              statusHtml = `<span class="badge badge-neutral">غیرفعال</span>`;
            } else if (k.cooldown_remaining_secs > 0) {
              statusHtml = `<span class="badge badge-warn tabular-nums" data-cd-id="${esc(k.id)}">Cooldown: ${k.cooldown_remaining_secs}s</span>`;
            }
            const modelCds = (k.model_cooldowns || [])
              .map(
                (mc) =>
                  `<span class="badge badge-warn tabular-nums" dir="ltr">${esc(mc.model)}: ${mc.remaining_secs}s</span>`
              )
              .join("");
            const errLine = k.last_error
              ? `<div class="key-error-line" title="${esc(k.last_error)}" dir="ltr">${esc(k.last_error)}</div>`
              : "";
            return `
              <article class="key-card ${k.enabled ? "" : "is-disabled"}">
                <div class="key-card-top">
                  <div class="key-card-title">
                    <span class="key-card-name ltr-inline" dir="ltr">${esc(k.name)}</span>
                    ${providerBadge(k.provider)}
                    ${statusHtml}
                    ${modelCds}
                  </div>
                  <div class="row-actions">
                    <button type="button" class="btn btn-secondary btn-xs" data-key-act="test" data-id="${esc(k.id)}">تست</button>
                    ${
                      k.cooldown_remaining_secs > 0 || k.last_error
                        ? `<button type="button" class="btn btn-secondary btn-xs" data-key-act="reset" data-id="${esc(k.id)}">ریست</button>`
                        : ""
                    }
                    <button type="button" class="btn btn-secondary btn-xs" data-key-act="edit" data-id="${esc(k.id)}">ویرایش</button>
                    <button type="button" class="btn btn-ghost btn-xs" data-key-act="toggle" data-id="${esc(k.id)}">${k.enabled ? "غیرفعال" : "فعال"}</button>
                    <button type="button" class="btn btn-danger btn-xs" data-key-act="delete" data-id="${esc(k.id)}">حذف</button>
                  </div>
                </div>
                <div class="key-card-meta">
                  <span class="key-meta-item">مدل: <code class="ltr-inline" dir="ltr" title="${esc(k.default_model)}">${esc(k.default_model)}</code></span>
                  <span class="key-meta-item">کلید: <code class="ltr-inline" dir="ltr">${k.has_api_key ? esc(k.api_key_masked) : "بدون کلید"}</code></span>
                  <span class="key-meta-item">آدرس: <code class="ltr-inline" dir="ltr" title="${esc(k.base_url)}">${esc(k.base_url)}</code></span>
                  <span class="key-meta-item tabular-nums">موفق/خطا: <strong class="text-ok">${k.success_count}</strong> / <strong class="text-danger">${k.error_count}</strong></span>
                </div>
                ${errLine}
              </article>
            `;
          })
          .join("")}
      </div>
    `;
  }

  function renderPools() {
    const container = $("pools-container");
    if (!state.pools.length) {
      container.innerHTML = `<div class="empty-state"><p>هیچ استخری وجود ندارد.</p></div>`;
      return;
    }

    const keyById = new Map(state.keys.map((k) => [k.id, k]));

    container.innerHTML = state.pools
      .map((p) => {
        const stratLabel =
          p.strategy === "round_robin" ? "چرخشی (Round-Robin)" : "اولویت + Failover";
        const statusBadge = p.enabled
          ? `<span class="badge badge-ok">فعال</span>`
          : `<span class="badge badge-neutral">غیرفعال</span>`;

        let membersHtml = "";
        if (!p.members.length && p.name === "auto") {
          const activeCount = state.keys.filter((k) => k.enabled).length;
          membersHtml = `<div class="muted" style="font-size:12.5px">حالت خودکار: همه <strong>${activeCount}</strong> کلید فعال از تمام پرووایدرها را به‌صورت خودکار ترکیب می‌کند.</div>`;
        } else if (!p.members.length) {
          membersHtml = `<div class="muted" style="font-size:12.5px">هنوز عضوی اضافه نشده است. روی «ویرایش» بزنید و کلیدها را اضافه کنید.</div>`;
        } else {
          membersHtml = `
            <div class="pool-chain">
              ${p.members
                .map((m) => {
                  const effModel = m.model_override || m.key_default_model;
                  const keyObj = keyById.get(m.upstream_key_id);
                  let dotCls = "dot-ok";
                  let dotTitle = "سالم";
                  if (!m.enabled || !m.key_enabled) {
                    dotCls = "dot-off";
                    dotTitle = "غیرفعال";
                  } else if (keyObj && keyObj.cooldown_remaining_secs > 0) {
                    dotCls = "dot-warn";
                    dotTitle = `Cooldown (${keyObj.cooldown_remaining_secs}s)`;
                  }
                  return `
                    <div class="pool-member-pill">
                      <div class="pool-member-left">
                        <span class="dot ${dotCls}" title="${esc(dotTitle)}"></span>
                        <span class="badge badge-neutral tabular-nums">#${m.priority}</span>
                        ${providerBadge(m.provider)}
                        <span class="pool-member-key ltr-inline" dir="ltr">${esc(m.upstream_key_name)}</span>
                      </div>
                      <code class="pool-member-model" dir="ltr" title="${esc(effModel)}">${esc(effModel)}</code>
                    </div>
                  `;
                })
                .join("")}
            </div>
          `;
        }

        return `
          <article class="pool-card">
            <div class="pool-card-head">
              <div class="pool-title-group">
                <span class="pool-name ltr-inline" dir="ltr">${esc(p.name)}</span>
                ${statusBadge}
                <span class="badge badge-neutral">${stratLabel}</span>
              </div>
              <div class="row-actions-nowrap">
                <button type="button" class="btn btn-secondary btn-xs" data-pool-act="play" data-name="${esc(p.name)}">تست</button>
                <button type="button" class="btn btn-secondary btn-xs" data-pool-act="edit" data-id="${esc(p.id)}">ویرایش</button>
                <button type="button" class="btn btn-danger btn-xs" data-pool-act="delete" data-id="${esc(p.id)}">حذف</button>
              </div>
            </div>
            ${membersHtml}
          </article>
        `;
      })
      .join("");
  }

  function renderClientKeys() {
    const container = $("client-keys-container");
    if (!state.clientKeys.length) {
      container.innerHTML = `
        <div class="empty-state">
          <p>هنوز کلید کلاینتی نساخته‌اید. یک نام بنویسید و روی «ساخت کلید» بزنید تا توکن Bearer اختصاصی برای <code dir="ltr">/v1/*</code> ساخته شود.</p>
        </div>
      `;
      return;
    }

    container.innerHTML = `
      <div class="table-wrap">
        <table>
          <thead>
            <tr>
              <th>نام</th>
              <th>پیشوند کلید</th>
              <th>وضعیت</th>
              <th>درخواست‌ها</th>
              <th>آخرین استفاده</th>
              <th>عملیات</th>
            </tr>
          </thead>
          <tbody>
            ${state.clientKeys
              .map(
                (ck) => `
              <tr>
                <td><strong>${esc(ck.name)}</strong></td>
                <td><code dir="ltr">${esc(ck.key_prefix)}••••••••</code></td>
                <td>${ck.enabled ? '<span class="badge badge-ok">فعال</span>' : '<span class="badge badge-neutral">غیرفعال</span>'}</td>
                <td class="tabular-nums">${ck.request_count}</td>
                <td class="tabular-nums muted">${esc(formatTime(ck.last_used_at))}</td>
                <td>
                  <div class="row-actions">
                    <button type="button" class="btn btn-ghost btn-xs" data-ck-act="toggle" data-id="${esc(ck.id)}" data-enabled="${ck.enabled ? "1" : "0"}">${ck.enabled ? "غیرفعال" : "فعال"}</button>
                    <button type="button" class="btn btn-danger btn-xs" data-ck-act="delete" data-id="${esc(ck.id)}">حذف</button>
                  </div>
                </td>
              </tr>
            `
              )
              .join("")}
          </tbody>
        </table>
      </div>
    `;
  }

  function renderSnippet() {
    const base = `${window.location.origin}/v1`;
    const sampleModel = state.pools[0]?.name || "auto";
    const apiKey = state.sessionClientKey || "YOUR_GATEWAY_KEY";
    $("snippet-live-badge").hidden = !state.sessionClientKey;

    const snippets = {
      curl: `curl ${base}/chat/completions \\\n  -H "Authorization: Bearer ${apiKey}" \\\n  -H "Content-Type: application/json" \\\n  -d '{\n    "model": "${sampleModel}",\n    "messages": [{"role": "user", "content": "Hello!"}],\n    "stream": true\n  }'`,
      python: `from openai import OpenAI\n\nclient = OpenAI(\n    base_url="${base}",\n    api_key="${apiKey}",\n)\n\nres = client.chat.completions.create(\n    model="${sampleModel}",\n    messages=[{"role": "user", "content": "Hello!"}],\n)\nprint(res.choices[0].message.content)`,
      js: `import OpenAI from "openai";\n\nconst client = new OpenAI({\n  baseURL: "${base}",\n  apiKey: "${apiKey}",\n});\n\nconst res = await client.chat.completions.create({\n  model: "${sampleModel}",\n  messages: [{ role: "user", content: "Hello!" }],\n});\nconsole.log(res.choices[0].message.content);`,
      openwebui: `OpenAI API Base URL:\n  ${base}\n\nAPI Key:\n  ${apiKey}\n\nModels available automatically via GET ${base}/models:\n  - ${sampleModel} (virtual combined pool)\n  - key:<key-name> (direct specific key)\n  - <provider>:<model> (rotate across all keys of that provider)`,
    };
    const labels = {
      curl: "cURL",
      python: "Python (openai)",
      js: "JavaScript / Node (openai)",
      openwebui: "OpenWebUI Settings",
    };
    $("snippet-lang-label").textContent = labels[state.snippet] || "cURL";
    $("snippet-code").textContent = snippets[state.snippet] || snippets.curl;
  }

  // Key Dialog Helpers
  function renderPresetChips(selectedId) {
    state.activePresetId = selectedId;
    const container = $("preset-chips");
    container.innerHTML = state.presets
      .map(
        (p) =>
          `<button type="button" class="chip ${p.id === selectedId ? "is-active" : ""}" data-preset="${esc(p.id)}">${esc(p.display_name)}</button>`
      )
      .join("");
    const active = state.presets.find((p) => p.id === selectedId);
    $("kf-preset-hint").textContent = active ? active.docs_hint : "";
    $("kf-cf-wrap").hidden = !(active && active.needs_account_id);

    const consoleUrl = PROVIDER_CONSOLES[selectedId];
    const link = $("kf-console-link");
    if (consoleUrl) {
      link.href = consoleUrl;
      link.hidden = false;
    } else {
      link.hidden = true;
    }

    // Open advanced section automatically for custom provider (needs Base URL)
    $("kf-advanced").open = selectedId === "custom";
  }

  function applyPresetDefaults(presetId) {
    const p = state.presets.find((x) => x.id === presetId);
    if (!p) return;
    renderPresetChips(presetId);
    $("kf-base-url").value = p.default_base_url;
    $("kf-model").value = p.example_model;
    $("kf-cf-account").value = "";
    const curName = $("kf-name").value.trim();
    if (!$("kf-id").value && (!curName || curName === state.autoFilledKeyName)) {
      const count = state.keys.filter((k) => k.provider === presetId).length + 1;
      const suggested = `${presetId}-${count}`;
      $("kf-name").value = suggested;
      state.autoFilledKeyName = suggested;
    }
  }

  function openKeyDialog(existing) {
    $("kf-error").hidden = true;
    $("kf-cf-account").value = "";
    $("kf-api-key").type = "password";
    if (existing) {
      $("key-dialog-title").textContent = `ویرایش کلید ${existing.name}`;
      $("kf-id").value = existing.id;
      $("kf-name").value = existing.name;
      $("kf-model").value = existing.default_model;
      $("kf-base-url").value = existing.base_url;
      $("kf-api-key").value = "";
      $("kf-api-key").placeholder = existing.has_api_key
        ? `خالی بگذارید تا کلید فعلی (${existing.api_key_masked}) حفظ شود`
        : "کلید جدید (اختیاری)";
      $("kf-secret-label").textContent = "API Key جدید (در صورت نیاز به تغییر)";
      const hasHeaders = existing.extra_headers && Object.keys(existing.extra_headers).length > 0;
      $("kf-headers").value = hasHeaders ? JSON.stringify(existing.extra_headers) : "";
      $("kf-enabled").checked = existing.enabled;
      $("kf-submit-another").hidden = true;
      renderPresetChips(existing.provider);
      if (hasHeaders) $("kf-advanced").open = true;
    } else {
      $("key-dialog-title").textContent = "افزودن کلید سرویس‌دهنده";
      $("kf-id").value = "";
      $("kf-name").value = "";
      state.autoFilledKeyName = "";
      $("kf-api-key").value = "";
      $("kf-api-key").placeholder = "کلید API سرویس‌دهنده را وارد کنید";
      $("kf-secret-label").textContent = "API Key";
      $("kf-headers").value = "";
      $("kf-enabled").checked = true;
      $("kf-submit-another").hidden = false;
      applyPresetDefaults("groq");
    }
    $("key-dialog").showModal();
  }

  async function saveKeyForm(keepOpenForAnother = false) {
    const errBox = $("kf-error");
    errBox.hidden = true;
    const submitBtn = $("kf-submit");
    const anotherBtn = $("kf-submit-another");

    let extraHeaders = {};
    const rawHeaders = $("kf-headers").value.trim();
    if (rawHeaders) {
      try {
        const parsed = JSON.parse(rawHeaders);
        if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) {
          throw new Error("هدرهای اضافی باید JSON Object باشد");
        }
        extraHeaders = parsed;
      } catch (err) {
        errBox.textContent = err.message;
        errBox.hidden = false;
        return;
      }
    }

    const id = $("kf-id").value;
    const payload = {
      name: $("kf-name").value.trim(),
      provider: state.activePresetId,
      base_url: $("kf-base-url").value.trim(),
      default_model: $("kf-model").value.trim(),
      extra_headers: extraHeaders,
      enabled: $("kf-enabled").checked,
    };
    const rawKey = $("kf-api-key").value.trim();
    if (id) {
      if (rawKey) payload.api_key = rawKey;
    } else {
      payload.api_key = rawKey;
    }

    submitBtn.disabled = true;
    anotherBtn.disabled = true;
    try {
      if (id) {
        await api(`/admin/api/keys/${encodeURIComponent(id)}`, {
          method: "PUT",
          body: JSON.stringify(payload),
        });
        toast("کلید بروزرسانی شد");
        $("key-dialog").close();
      } else {
        await api("/admin/api/keys", {
          method: "POST",
          body: JSON.stringify(payload),
        });
        toast(`کلید ${payload.name} اضافه شد`);
        await refreshAll();
        if (keepOpenForAnother) {
          $("kf-api-key").value = "";
          const count = state.keys.filter((k) => k.provider === state.activePresetId).length + 1;
          const nextName = `${state.activePresetId}-${count}`;
          $("kf-name").value = nextName;
          state.autoFilledKeyName = nextName;
          $("kf-api-key").focus();
          return;
        }
        $("key-dialog").close();
      }
      await refreshAll();
    } catch (err) {
      errBox.textContent = err.message;
      errBox.hidden = false;
      if (err.message.includes("Base URL") || err.message.includes("ACCOUNT_ID")) {
        $("kf-advanced").open = true;
      }
    } finally {
      submitBtn.disabled = false;
      anotherBtn.disabled = false;
    }
  }

  // Pool Dialog Helpers
  function syncPoolMemberControls() {
    const rows = Array.from(document.querySelectorAll("#pf-members-list .member-row"));
    $("pf-members-cols").hidden = rows.length === 0;
    rows.forEach((row, idx) => {
      row.querySelector(".mr-prio").value = (idx + 1) * 10;
      const upBtn = row.querySelector(".mr-up");
      const downBtn = row.querySelector(".mr-down");
      if (upBtn) upBtn.disabled = idx === 0;
      if (downBtn) downBtn.disabled = idx === rows.length - 1;
    });
  }

  function updateMemberModelPlaceholder(row) {
    const keyId = row.querySelector(".mr-key").value;
    const keyObj = state.keys.find((k) => k.id === keyId);
    const input = row.querySelector(".mr-model");
    input.placeholder = keyObj ? `پیش‌فرض: ${keyObj.default_model}` : "مدل دلخواه (اختیاری)";
  }

  function addMemberRow(member = null) {
    const list = $("pf-members-list");
    if (!state.keys.length) {
      list.innerHTML = `<div class="muted" style="font-size:12.5px">ابتدا حداقل یک کلید در بخش «کلیدهای سرویس‌دهنده» بسازید.</div>`;
      return;
    }
    // Remove empty hint if present
    const emptyHint = list.querySelector(".pf-empty-hint");
    if (emptyHint) emptyHint.remove();

    const row = document.createElement("div");
    row.className = "member-row";
    const keyOpts = state.keys
      .map(
        (k) =>
          `<option value="${esc(k.id)}" ${member && member.upstream_key_id === k.id ? "selected" : ""}>[${esc(k.provider)}] ${esc(k.name)}</option>`
      )
      .join("");
    row.innerHTML = `
      <div class="reorder-group">
        <button type="button" class="btn btn-ghost btn-xs mr-up" title="اولویت بالاتر" aria-label="انتقال به بالا">↑</button>
        <button type="button" class="btn btn-ghost btn-xs mr-down" title="اولویت پایین‌تر" aria-label="انتقال به پایین">↓</button>
      </div>
      <select class="mr-key" aria-label="کلید سرویس‌دهنده" dir="ltr">${keyOpts}</select>
      <input class="mr-model" type="text" value="${esc(member?.model_override || "")}" dir="ltr">
      <input class="mr-prio" type="number" inputmode="numeric" value="${member ? member.priority : (list.querySelectorAll(".member-row").length + 1) * 10}" min="1" max="9999" title="اولویت" dir="ltr">
      <button type="button" class="btn btn-danger btn-xs mr-del">حذف</button>
    `;
    updateMemberModelPlaceholder(row);
    row.querySelector(".mr-key").addEventListener("change", () => updateMemberModelPlaceholder(row));
    row.querySelector(".mr-del").addEventListener("click", () => {
      row.remove();
      syncPoolMemberControls();
    });
    row.querySelector(".mr-up").addEventListener("click", () => {
      const prev = row.previousElementSibling;
      if (prev) {
        list.insertBefore(row, prev);
        syncPoolMemberControls();
      }
    });
    row.querySelector(".mr-down").addEventListener("click", () => {
      const next = row.nextElementSibling;
      if (next) {
        list.insertBefore(next, row);
        syncPoolMemberControls();
      }
    });
    list.appendChild(row);
    syncPoolMemberControls();
  }

  function addAllEnabledKeysToPool() {
    const enabledKeys = state.keys.filter((k) => k.enabled);
    if (!enabledKeys.length) {
      toast("هیچ کلید فعالی وجود ندارد", "err");
      return;
    }
    const existingKeyIds = new Set(
      Array.from(document.querySelectorAll("#pf-members-list .mr-key")).map((el) => el.value)
    );
    let added = 0;
    for (const k of enabledKeys) {
      if (!existingKeyIds.has(k.id)) {
        addMemberRow({
          upstream_key_id: k.id,
          model_override: "",
          priority: (document.querySelectorAll("#pf-members-list .member-row").length + 1) * 10,
        });
        added += 1;
      }
    }
    if (added > 0) {
      syncPoolMemberControls();
      toast(`${added} کلید فعال به استخر اضافه شد`);
    } else {
      toast("همه کلیدهای فعال از قبل در این استخر هستند");
    }
  }

  function openPoolDialog(existing) {
    $("pf-error").hidden = true;
    $("pf-members-list").innerHTML = "";
    $("pf-members-cols").hidden = true;
    if (existing) {
      $("pool-dialog-title").textContent = `ویرایش استخر ${existing.name}`;
      $("pf-id").value = existing.id;
      $("pf-name").value = existing.name;
      $("pf-strategy").value = existing.strategy;
      $("pf-enabled").checked = existing.enabled;
      if (existing.members?.length) {
        existing.members.forEach((m) => addMemberRow(m));
      } else {
        $("pf-members-list").innerHTML = `<div class="muted pf-empty-hint" style="font-size:12.5px">عضوی انتخاب نشده است. روی «+ افزودن همه کلیدهای فعال» یا «+ افزودن عضو» بزنید.</div>`;
      }
    } else {
      $("pool-dialog-title").textContent = "ساخت استخر مدل جدید";
      $("pf-id").value = "";
      $("pf-name").value = "";
      $("pf-strategy").value = "priority";
      $("pf-enabled").checked = true;
      if (state.keys.length) addMemberRow(null);
      else $("pf-members-list").innerHTML = `<div class="muted pf-empty-hint" style="font-size:12.5px">ابتدا کلید سرویس‌دهنده اضافه کنید.</div>`;
    }
    $("pool-dialog").showModal();
  }

  // Fallback for browsers without native <dialog closedby="any">
  function setupDialogFallbacks() {
    if (!("closedBy" in HTMLDialogElement.prototype)) {
      const outside = (e, dialog) => {
        const r = dialog.getBoundingClientRect();
        return e.clientX < r.left || e.clientX > r.right || e.clientY < r.top || e.clientY > r.bottom;
      };
      for (const dialog of document.querySelectorAll('dialog[closedby="any"]')) {
        let pressedOutside = false;
        dialog.addEventListener("pointerdown", (e) => {
          pressedOutside = outside(e, dialog);
        });
        dialog.addEventListener("pointerup", (e) => {
          if (pressedOutside && outside(e, dialog)) dialog.close();
        });
      }
    }
    document.querySelectorAll("[data-close-dialog]").forEach((btn) => {
      btn.addEventListener("click", () => {
        const dlg = $(btn.dataset.closeDialog);
        if (dlg?.open) dlg.close();
      });
    });
  }

  // Playground Streaming Execution
  async function runPlayground(e) {
    if (e) e.preventDefault();
    const prompt = $("pg-prompt").value.trim();
    if (!prompt) {
      toast("متن پیام تستی را وارد کنید", "err");
      $("pg-prompt").focus();
      return;
    }

    if (state.pgAbort) state.pgAbort.abort();
    const controller = new AbortController();
    state.pgAbort = controller;

    const model = $("pg-model").value || "auto";
    const stream = $("pg-stream").checked;
    const output = $("pg-output");
    const wrap = $("pg-output-wrap");
    const meta = $("pg-meta");
    const sendBtn = $("pg-send");

    sendBtn.disabled = true;
    sendBtn.innerHTML = `<span class="spinner"></span><span>در حال ارسال...</span>`;
    $("pg-stop").hidden = false;
    wrap.hidden = false;
    wrap.classList.remove("is-error");
    meta.hidden = true;
    output.textContent = "در حال انتظار برای پاسخ از پرووایدر...";

    const started = performance.now();
    try {
      const res = await fetch("/admin/api/playground", {
        method: "POST",
        credentials: "same-origin",
        headers: { "Content-Type": "application/json" },
        signal: controller.signal,
        body: JSON.stringify({
          model,
          stream,
          messages: [{ role: "user", content: prompt }],
        }),
      });

      const prov = res.headers.get("x-gateway-provider");
      const keyName = res.headers.get("x-gateway-key");
      const upModel = res.headers.get("x-gateway-model");

      if (!res.ok) {
        const errText = await res.text();
        let msg = errText;
        try {
          const parsed = JSON.parse(errText);
          msg = parsed.error?.message || parsed.error || errText;
        } catch {}
        wrap.classList.add("is-error");
        output.textContent = `خطا (${res.status}): ${msg}`;
        return;
      }

      if (prov || keyName) {
        meta.hidden = false;
        meta.innerHTML = `
          ${providerBadge(prov || "")}
          <span class="badge badge-neutral" dir="ltr">${esc(keyName || "")}</span>
          <span class="badge badge-neutral" dir="ltr">${esc(upModel || "")}</span>
          <span id="pg-lat" class="badge badge-ok tabular-nums">${Math.round(performance.now() - started)} ms</span>
        `;
      }

      if (stream && res.body) {
        output.textContent = "";
        const reader = res.body.getReader();
        const decoder = new TextDecoder();
        let buf = "";
        while (true) {
          const { done, value } = await reader.read();
          if (done) break;
          buf += decoder.decode(value, { stream: true });
          const lines = buf.split("\n");
          buf = lines.pop() || "";
          for (const rawLine of lines) {
            const line = rawLine.trim();
            if (!line.startsWith("data:")) continue;
            const payload = line.slice(5).trim();
            if (!payload || payload === "[DONE]") continue;
            try {
              const parsed = JSON.parse(payload);
              const delta = parsed?.choices?.[0]?.delta?.content;
              if (typeof delta === "string") output.textContent += delta;
            } catch {}
          }
        }
        if (!output.textContent) output.textContent = "(پاسخ خالی دریافت شد)";
      } else {
        const data = await res.json();
        output.textContent =
          data?.choices?.[0]?.message?.content || JSON.stringify(data, null, 2);
      }

      const latEl = $("pg-lat");
      if (latEl) latEl.textContent = `${Math.round(performance.now() - started)} ms`;
      refreshAll();
    } catch (err) {
      if (err.name === "AbortError") {
        output.textContent += "\n[متوقف شد]";
      } else {
        output.textContent = `خطای ارتباط: ${err.message}`;
      }
    } finally {
      state.pgAbort = null;
      sendBtn.innerHTML = "ارسال تست";
      sendBtn.disabled = !(state.overview?.stats?.active_keys > 0);
      $("pg-stop").hidden = true;
    }
  }

  function bindEvents() {
    setupDialogFallbacks();

    // Password / API key visibility toggles
    document.querySelectorAll("[data-toggle-secret]").forEach((btn) => {
      btn.addEventListener("click", () => {
        const target = $(btn.dataset.toggleSecret);
        if (!target) return;
        target.type = target.type === "password" ? "text" : "password";
        target.focus();
      });
    });

    // Login
    $("login-form").addEventListener("submit", async (e) => {
      e.preventDefault();
      const btn = $("login-submit");
      const errBox = $("login-error");
      errBox.hidden = true;
      btn.disabled = true;
      btn.innerHTML = `<span class="spinner"></span><span>در حال ورود...</span>`;
      try {
        await api("/admin/api/login", {
          method: "POST",
          body: JSON.stringify({ password: $("login-password").value }),
        });
        showApp();
        await refreshAll();
      } catch (err) {
        errBox.textContent = err.message;
        errBox.hidden = false;
      } finally {
        btn.disabled = false;
        btn.textContent = "ورود به پنل";
      }
    });

    // Logout
    $("logout-btn").addEventListener("click", async () => {
      try {
        await api("/admin/api/logout", { method: "POST" });
      } catch {}
      state.sessionClientKey = "";
      showLogin();
    });

    // Copy sidebar Base URL
    $("copy-base-url-btn").addEventListener("click", async () => {
      const url = `${window.location.origin}/v1`;
      try {
        await navigator.clipboard.writeText(url);
        toast("آدرس Base URL کپی شد");
      } catch {
        toast("کپی خودکار ممکن نبود", "err");
      }
    });

    // Onboarding actions
    $("dismiss-onboarding-btn").addEventListener("click", () => {
      state.onboardingDismissed = true;
      $("onboarding-card").hidden = true;
    });
    $("onboarding-steps").addEventListener("click", (e) => {
      const btn = e.target.closest("[data-ob-act]");
      if (!btn) return;
      const act = btn.dataset.obAct;
      if (act === "add-key") openKeyDialog(null);
      else if (act === "goto-pools") setTab("pools");
      else if (act === "goto-clients") {
        setTab("clients");
        setTimeout(() => $("client-key-name").focus(), 40);
      }
    });

    // Nav tabs
    document.querySelectorAll(".nav-item").forEach((btn) => {
      btn.addEventListener("click", () => setTab(btn.dataset.tab));
    });

    $("refresh-btn").addEventListener("click", () => refreshAll());
    $("quick-add-key-btn").addEventListener("click", () => openKeyDialog(null));
    $("keys-add-btn").addEventListener("click", () => openKeyDialog(null));
    $("pg-add-first-key").addEventListener("click", () => openKeyDialog(null));
    $("pools-add-btn").addEventListener("click", () => openPoolDialog(null));
    $("pf-add-member").addEventListener("click", () => addMemberRow(null));
    $("pf-add-all").addEventListener("click", () => addAllEnabledKeysToPool());

    // Keys Filter & Search
    $("keys-filter-chips").addEventListener("click", (e) => {
      const btn = e.target.closest("[data-key-filter]");
      if (!btn) return;
      state.keyFilter = btn.dataset.keyFilter;
      renderKeys();
    });
    $("keys-search").addEventListener("input", (e) => {
      state.keySearch = e.target.value;
      renderKeys();
    });

    // Test All Active Keys
    $("keys-test-all-btn").addEventListener("click", async () => {
      const active = state.keys.filter((k) => k.enabled);
      if (!active.length) {
        toast("کلید فعالی برای تست وجود ندارد", "err");
        return;
      }
      const btn = $("keys-test-all-btn");
      btn.disabled = true;
      btn.innerHTML = `<span class="spinner"></span><span>تست ${active.length} کلید...</span>`;
      let okCount = 0;
      try {
        await Promise.all(
          active.map(async (k) => {
            try {
              const r = await api(`/admin/api/keys/${encodeURIComponent(k.id)}/test`, {
                method: "POST",
              });
              if (r.ok) okCount += 1;
            } catch {}
          })
        );
        toast(`نتیجه تست: ${okCount} از ${active.length} کلید سالم بود`, okCount === active.length ? "ok" : "err");
        await refreshAll();
      } finally {
        btn.disabled = false;
        btn.textContent = "تست همه کلیدهای فعال";
      }
    });

    // Preset selection inside key modal
    $("preset-chips").addEventListener("click", (e) => {
      const btn = e.target.closest("[data-preset]");
      if (!btn) return;
      applyPresetDefaults(btn.dataset.preset);
    });

    $("kf-cf-account").addEventListener("input", (e) => {
      const acc = e.target.value.trim();
      if (state.activePresetId === "cloudflare") {
        $("kf-base-url").value = acc
          ? `https://api.cloudflare.com/client/v4/accounts/${acc}/ai/v1`
          : "https://api.cloudflare.com/client/v4/accounts/{ACCOUNT_ID}/ai/v1";
      }
    });

    // Key Form Submit & Save+Another
    $("key-form").addEventListener("submit", (e) => {
      e.preventDefault();
      saveKeyForm(false);
    });
    $("kf-submit-another").addEventListener("click", () => {
      if ($("key-form").reportValidity()) {
        saveKeyForm(true);
      }
    });

    // Key Card Actions
    $("keys-container").addEventListener("click", async (e) => {
      const btn = e.target.closest("[data-key-act]");
      if (!btn) return;
      const act = btn.dataset.keyAct;
      const id = btn.dataset.id;
      const key = state.keys.find((k) => k.id === id);
      if (!key) return;

      if (act === "edit") {
        openKeyDialog(key);
        return;
      }

      if (act === "delete") {
        const ok = await confirmAction(
          "حذف کلید سرویس‌دهنده",
          `کلید «${key.name}» حذف شود؟ این کلید از تمام استخرها نیز خارج می‌شود.`,
          "حذف کلید"
        );
        if (!ok) return;
      }

      const prevHtml = btn.innerHTML;
      btn.disabled = true;
      if (act === "test") {
        btn.innerHTML = `<span class="spinner"></span><span>تست...</span>`;
      }
      try {
        if (act === "test") {
          const res = await api(`/admin/api/keys/${encodeURIComponent(id)}/test`, {
            method: "POST",
          });
          if (res.ok) {
            toast(`اتصال ${key.name} موفق (${res.latency_ms}ms): ${res.reply_preview || "OK"}`);
          } else {
            toast(`تست ${key.name} ناموفق: ${res.error || "خطا"}`, "err");
          }
          await refreshAll();
        } else if (act === "reset") {
          await api(`/admin/api/keys/${encodeURIComponent(id)}/reset-cooldown`, {
            method: "POST",
          });
          toast(`Cooldown کلید ${key.name} ریست شد`);
          await refreshAll();
        } else if (act === "toggle") {
          await api(`/admin/api/keys/${encodeURIComponent(id)}`, {
            method: "PUT",
            body: JSON.stringify({
              name: key.name,
              provider: key.provider,
              base_url: key.base_url,
              default_model: key.default_model,
              extra_headers: key.extra_headers || {},
              enabled: !key.enabled,
            }),
          });
          toast(key.enabled ? "کلید غیرفعال شد" : "کلید فعال شد");
          await refreshAll();
        } else if (act === "delete") {
          await api(`/admin/api/keys/${encodeURIComponent(id)}`, { method: "DELETE" });
          toast("کلید حذف شد");
          await refreshAll();
        }
      } catch (err) {
        toast(err.message, "err");
      } finally {
        btn.disabled = false;
        btn.innerHTML = prevHtml;
      }
    });

    // Pool Form Submit
    $("pool-form").addEventListener("submit", async (e) => {
      e.preventDefault();
      const errBox = $("pf-error");
      errBox.hidden = true;
      const submitBtn = $("pf-submit");

      const members = Array.from(document.querySelectorAll("#pf-members-list .member-row")).map(
        (row) => ({
          upstream_key_id: row.querySelector(".mr-key").value,
          model_override: row.querySelector(".mr-model").value.trim() || null,
          priority: parseInt(row.querySelector(".mr-prio").value, 10) || 100,
          enabled: true,
        })
      );

      const id = $("pf-id").value;
      const payload = {
        name: $("pf-name").value.trim(),
        strategy: $("pf-strategy").value,
        enabled: $("pf-enabled").checked,
        members,
      };

      submitBtn.disabled = true;
      try {
        if (id) {
          await api(`/admin/api/pools/${encodeURIComponent(id)}`, {
            method: "PUT",
            body: JSON.stringify(payload),
          });
          toast("استخر بروزرسانی شد");
        } else {
          await api("/admin/api/pools", {
            method: "POST",
            body: JSON.stringify(payload),
          });
          toast("استخر جدید ساخته شد");
        }
        $("pool-dialog").close();
        await refreshAll();
      } catch (err) {
        errBox.textContent = err.message;
        errBox.hidden = false;
      } finally {
        submitBtn.disabled = false;
      }
    });

    // Pool Card Actions
    $("pools-container").addEventListener("click", async (e) => {
      const btn = e.target.closest("[data-pool-act]");
      if (!btn) return;
      const act = btn.dataset.poolAct;
      if (act === "play") {
        const poolName = btn.dataset.name;
        setTab("overview");
        if (poolName) $("pg-model").value = poolName;
        $("pg-prompt").focus();
        return;
      }
      const id = btn.dataset.id;
      const pool = state.pools.find((p) => p.id === id);
      if (!pool) return;

      if (act === "edit") {
        openPoolDialog(pool);
      } else if (act === "delete") {
        const ok = await confirmAction(
          "حذف استخر مدل",
          `استخر «${pool.name}» برای همیشه حذف شود؟`,
          "حذف استخر"
        );
        if (!ok) return;
        try {
          await api(`/admin/api/pools/${encodeURIComponent(id)}`, { method: "DELETE" });
          toast("استخر حذف شد");
          await refreshAll();
        } catch (err) {
          toast(err.message, "err");
        }
      }
    });

    // Client Keys
    $("client-key-form").addEventListener("submit", async (e) => {
      e.preventDefault();
      const input = $("client-key-name");
      const name = input.value.trim();
      if (!name) return;
      try {
        const res = await api("/admin/api/client-keys", {
          method: "POST",
          body: JSON.stringify({ name }),
        });
        input.value = "";
        state.sessionClientKey = res.raw_key;
        $("secret-raw-value").textContent = res.raw_key;
        $("secret-dialog").showModal();
        await refreshAll();
      } catch (err) {
        toast(err.message, "err");
      }
    });

    $("secret-copy-btn").addEventListener("click", async () => {
      try {
        await navigator.clipboard.writeText($("secret-raw-value").textContent);
        toast("کلید در کلیپ‌بورد کپی شد");
      } catch {
        toast("کپی خودکار ممکن نبود، دستی کپی کنید", "err");
      }
    });

    $("client-keys-container").addEventListener("click", async (e) => {
      const btn = e.target.closest("[data-ck-act]");
      if (!btn) return;
      const act = btn.dataset.ckAct;
      const id = btn.dataset.id;
      try {
        if (act === "toggle") {
          const currentlyEnabled = btn.dataset.enabled === "1";
          await api(`/admin/api/client-keys/${encodeURIComponent(id)}`, {
            method: "PATCH",
            body: JSON.stringify({ enabled: !currentlyEnabled }),
          });
          toast(currentlyEnabled ? "کلید غیرفعال شد" : "کلید فعال شد");
        } else if (act === "delete") {
          const ok = await confirmAction(
            "لغو کلید کلاینت",
            "این کلید کلاینت برای همیشه لغو شود؟ اپ‌هایی که از آن استفاده می‌کنند دیگر دسترسی نخواهند داشت.",
            "لغو و حذف"
          );
          if (!ok) return;
          await api(`/admin/api/client-keys/${encodeURIComponent(id)}`, { method: "DELETE" });
          toast("کلید کلاینت حذف شد");
        }
        await refreshAll();
      } catch (err) {
        toast(err.message, "err");
      }
    });

    // Snippets
    document.querySelectorAll("[data-snippet]").forEach((btn) => {
      btn.addEventListener("click", () => {
        state.snippet = btn.dataset.snippet;
        document.querySelectorAll("[data-snippet]").forEach((b) => {
          b.classList.toggle("is-active", b.dataset.snippet === state.snippet);
        });
        renderSnippet();
      });
    });

    $("copy-snippet-btn").addEventListener("click", async () => {
      try {
        await navigator.clipboard.writeText($("snippet-code").textContent);
        toast("کد اتصال کپی شد");
      } catch {
        toast("کپی خودکار ممکن نبود", "err");
      }
    });

    // Playground
    $("pg-form").addEventListener("submit", runPlayground);
    $("pg-prompt").addEventListener("keydown", (e) => {
      if ((e.ctrlKey || e.metaKey) && e.key === "Enter") {
        e.preventDefault();
        if (!$("pg-send").disabled) runPlayground();
      }
    });
    document.querySelectorAll("[data-sample-prompt]").forEach((btn) => {
      btn.addEventListener("click", () => {
        $("pg-prompt").value = btn.dataset.samplePrompt;
        $("pg-prompt").focus();
      });
    });
    $("pg-copy-btn").addEventListener("click", async () => {
      try {
        await navigator.clipboard.writeText($("pg-output").textContent);
        toast("پاسخ کپی شد");
      } catch {
        toast("کپی خودکار ممکن نبود", "err");
      }
    });
    $("pg-stop").addEventListener("click", () => {
      if (state.pgAbort) state.pgAbort.abort();
    });

    // Live cooldown countdown ticker
    state.cooldownTicker = setInterval(() => {
      if ($("app-view").hidden) return;
      let needsRefresh = false;
      for (const k of state.keys) {
        if (k.cooldown_remaining_secs > 0) {
          k.cooldown_remaining_secs -= 1;
          const badge = document.querySelector(`[data-cd-id="${CSS.escape(k.id)}"]`);
          if (badge) {
            badge.textContent =
              k.cooldown_remaining_secs > 0
                ? `Cooldown: ${k.cooldown_remaining_secs}s`
                : "سالم";
            if (k.cooldown_remaining_secs === 0) needsRefresh = true;
          }
        }
      }
      if (needsRefresh) refreshAll();
    }, 1000);
  }

  async function boot() {
    bindEvents();
    try {
      const sess = await api("/admin/api/session");
      if (sess?.authenticated) {
        showApp();
        await refreshAll();
      } else {
        showLogin();
      }
    } catch {
      showLogin();
    }
  }

  boot();
})();
