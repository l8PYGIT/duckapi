(() => {
  "use strict";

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
                ? `<span class="badge badge-provider">${esc(l.provider || "")}</span> <code dir="ltr">${esc(l.upstream_key_name)}</code> <span class="muted" dir="ltr">(${esc(l.upstream_model || "")})</span>`
                : `<span class="muted">—</span>`;
              return `
                <tr>
                  <td class="tabular-nums muted">${esc(formatTime(l.created_at))}</td>
                  <td><code dir="ltr">${esc(l.requested_model)}</code> ${l.stream ? '<span class="badge badge-neutral">SSE</span>' : ""}</td>
                  <td>${routeStr}</td>
                  <td><span class="badge ${statusCls} tabular-nums">${esc(l.status)}</span></td>
                  <td class="tabular-nums">${esc(l.latency_ms)} ms</td>
                  <td class="muted">${l.error_summary ? `<span class="text-danger">${esc(l.error_summary)}</span>` : "موفق"}</td>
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
    if (!state.keys.length) {
      container.innerHTML = `
        <div class="empty-state">
          <p>هنوز هیچ کلید سرویس‌دهنده‌ای اضافه نکرده‌اید. با یک کلیک کلید رایگان Groq، Google Gemini یا OpenRouter را اضافه کنید.</p>
          <button type="button" class="btn btn-primary btn-sm" id="empty-add-key-btn">+ افزودن اولین کلید</button>
        </div>
      `;
      $("empty-add-key-btn")?.addEventListener("click", () => openKeyDialog(null));
      return;
    }

    container.innerHTML = `
      <div class="table-wrap">
        <table>
          <thead>
            <tr>
              <th>نام و پرووایدر</th>
              <th>کلید و مدل پیش‌فرض</th>
              <th>وضعیت سلامت</th>
              <th>موفق / خطا</th>
              <th>عملیات</th>
            </tr>
          </thead>
          <tbody>
            ${state.keys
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
                      `<div class="muted" style="font-size:11px" dir="ltr">${esc(mc.model)}: ${mc.remaining_secs}s</div>`
                  )
                  .join("");
                const errLine = k.last_error
                  ? `<div class="key-error-line" title="${esc(k.last_error)}" dir="ltr">${esc(k.last_error)}</div>`
                  : "";
                return `
                  <tr>
                    <td>
                      <div style="display:flex;align-items:center;gap:8px;flex-wrap:wrap">
                        <strong dir="ltr">${esc(k.name)}</strong>
                        <span class="badge badge-provider">${esc(k.provider)}</span>
                      </div>
                      <div class="muted" style="font-size:11.5px;margin-top:2px" dir="ltr">${esc(k.base_url)}</div>
                    </td>
                    <td>
                      <div class="mono" dir="ltr">${esc(k.default_model)}</div>
                      <div class="muted mono" style="font-size:11.5px" dir="ltr">${k.has_api_key ? esc(k.api_key_masked) : "بدون کلید"}</div>
                    </td>
                    <td>
                      ${statusHtml}
                      ${modelCds}
                      ${errLine}
                    </td>
                    <td class="tabular-nums">
                      <span class="text-ok">${k.success_count}</span> / <span class="text-danger">${k.error_count}</span>
                    </td>
                    <td>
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
                    </td>
                  </tr>
                `;
              })
              .join("")}
          </tbody>
        </table>
      </div>
    `;
  }

  function renderPools() {
    const container = $("pools-container");
    if (!state.pools.length) {
      container.innerHTML = `<div class="empty-state"><p>هیچ استخری وجود ندارد.</p></div>`;
      return;
    }

    container.innerHTML = state.pools
      .map((p) => {
        const stratLabel =
          p.strategy === "round_robin" ? "چرخشی (Round-Robin)" : "اولویت + Failover";
        const statusBadge = p.enabled
          ? `<span class="badge badge-ok">فعال</span>`
          : `<span class="badge badge-neutral">غیرفعال</span>`;

        let membersHtml = "";
        if (!p.members.length && p.name === "auto") {
          membersHtml = `<div class="muted" style="font-size:12.5px">حالت خودکار: همه کلیدهای فعال از تمام پرووایدرها را به‌صورت خودکار ترکیب می‌کند.</div>`;
        } else if (!p.members.length) {
          membersHtml = `<div class="muted" style="font-size:12.5px">هنوز عضوی اضافه نشده است.</div>`;
        } else {
          membersHtml = `
            <div class="pool-chain">
              ${p.members
                .map((m) => {
                  const effModel = m.model_override || m.key_default_model;
                  return `
                    <div class="pool-member-pill">
                      <div style="display:flex;align-items:center;gap:6px;min-width:0">
                        <span class="badge badge-neutral tabular-nums">#${m.priority}</span>
                        <span class="badge badge-provider">${esc(m.provider)}</span>
                        <strong dir="ltr">${esc(m.upstream_key_name)}</strong>
                      </div>
                      <code class="muted" dir="ltr">${esc(effModel)}</code>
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
              <div>
                <div class="pool-name" dir="ltr">${esc(p.name)}</div>
                <div style="display:flex;gap:6px;margin-top:6px;flex-wrap:wrap">
                  ${statusBadge}
                  <span class="badge badge-neutral">${stratLabel}</span>
                </div>
              </div>
              <div class="row-actions">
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
    const snippets = {
      curl: `curl ${base}/chat/completions \\\n  -H "Authorization: Bearer YOUR_GATEWAY_KEY" \\\n  -H "Content-Type: application/json" \\\n  -d '{\n    "model": "${sampleModel}",\n    "messages": [{"role": "user", "content": "Hello!"}],\n    "stream": true\n  }'`,
      python: `from openai import OpenAI\n\nclient = OpenAI(\n    base_url="${base}",\n    api_key="YOUR_GATEWAY_KEY",\n)\n\nres = client.chat.completions.create(\n    model="${sampleModel}",\n    messages=[{"role": "user", "content": "Hello!"}],\n)\nprint(res.choices[0].message.content)`,
      js: `import OpenAI from "openai";\n\nconst client = new OpenAI({\n  baseURL: "${base}",\n  apiKey: "YOUR_GATEWAY_KEY",\n});\n\nconst res = await client.chat.completions.create({\n  model: "${sampleModel}",\n  messages: [{ role: "user", content: "Hello!" }],\n});\nconsole.log(res.choices[0].message.content);`,
      openwebui: `OpenAI API Base URL:\n  ${base}\n\nAPI Key:\n  YOUR_GATEWAY_KEY\n\nModels available automatically via GET ${base}/models:\n  - ${sampleModel} (virtual combined pool)\n  - key:<key-name> (direct specific key)\n  - <provider>:<model> (rotate across all keys of that provider)`,
    };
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
  }

  function applyPresetDefaults(presetId) {
    const p = state.presets.find((x) => x.id === presetId);
    if (!p) return;
    renderPresetChips(presetId);
    $("kf-base-url").value = p.default_base_url;
    $("kf-model").value = p.example_model;
    $("kf-cf-account").value = "";
    if (!$("kf-id").value && !$("kf-name").value.trim()) {
      const count = state.keys.filter((k) => k.provider === presetId).length + 1;
      $("kf-name").value = `${presetId}-${count}`;
    }
  }

  function openKeyDialog(existing) {
    $("kf-error").hidden = true;
    $("kf-cf-account").value = "";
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
      renderPresetChips(existing.provider);
    } else {
      $("key-dialog-title").textContent = "افزودن کلید سرویس‌دهنده";
      $("kf-id").value = "";
      $("kf-name").value = "";
      $("kf-api-key").value = "";
      $("kf-api-key").placeholder = "gsk_... / AIza... / sk-or-...";
      $("kf-secret-label").textContent = "API Key";
      $("kf-headers").value = "";
      $("kf-enabled").checked = true;
      applyPresetDefaults("groq");
    }
    $("key-dialog").showModal();
  }

  // Pool Dialog Helpers
  function addMemberRow(member = null) {
    const list = $("pf-members-list");
    if (!state.keys.length) {
      list.innerHTML = `<div class="muted" style="font-size:12.5px">ابتدا حداقل یک کلید در بخش «کلیدهای سرویس‌دهنده» بسازید.</div>`;
      return;
    }
    const row = document.createElement("div");
    row.className = "member-row";
    const keyOpts = state.keys
      .map(
        (k) =>
          `<option value="${esc(k.id)}" ${member && member.upstream_key_id === k.id ? "selected" : ""}>[${esc(k.provider)}] ${esc(k.name)} (${esc(k.default_model)})</option>`
      )
      .join("");
    row.innerHTML = `
      <select class="mr-key" aria-label="کلید سرویس‌دهنده" dir="ltr">${keyOpts}</select>
      <input class="mr-model" type="text" placeholder="مدل دلخواه (اختیاری)" value="${esc(member?.model_override || "")}" dir="ltr">
      <input class="mr-prio" type="number" value="${member ? member.priority : (list.children.length + 1) * 10}" min="1" max="9999" title="اولویت (عدد کمتر = اولویت بالاتر)" dir="ltr">
      <button type="button" class="btn btn-danger btn-xs mr-del">حذف</button>
    `;
    row.querySelector(".mr-del").addEventListener("click", () => row.remove());
    list.appendChild(row);
  }

  function openPoolDialog(existing) {
    $("pf-error").hidden = true;
    $("pf-members-list").innerHTML = "";
    if (existing) {
      $("pool-dialog-title").textContent = `ویرایش استخر ${existing.name}`;
      $("pf-id").value = existing.id;
      $("pf-name").value = existing.name;
      $("pf-strategy").value = existing.strategy;
      $("pf-enabled").checked = existing.enabled;
      (existing.members || []).forEach((m) => addMemberRow(m));
    } else {
      $("pool-dialog-title").textContent = "ساخت استخر مدل جدید";
      $("pf-id").value = "";
      $("pf-name").value = "";
      $("pf-strategy").value = "priority";
      $("pf-enabled").checked = true;
      if (state.keys.length) addMemberRow(null);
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
    e.preventDefault();
    const prompt = $("pg-prompt").value.trim();
    if (!prompt) {
      toast("متن پیام تستی را وارد کنید", "err");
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

    $("pg-send").disabled = true;
    $("pg-stop").hidden = false;
    wrap.hidden = false;
    meta.hidden = true;
    output.textContent = "در حال دریافت پاسخ...";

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
        output.textContent = `خطا (${res.status}): ${msg}`;
        return;
      }

      if (prov || keyName) {
        meta.hidden = false;
        meta.innerHTML = `
          <span class="badge badge-provider">${esc(prov || "")}</span>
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
      $("pg-send").disabled = false;
      $("pg-stop").hidden = true;
    }
  }

  function bindEvents() {
    setupDialogFallbacks();

    // Login
    $("login-form").addEventListener("submit", async (e) => {
      e.preventDefault();
      const btn = $("login-submit");
      const errBox = $("login-error");
      errBox.hidden = true;
      btn.disabled = true;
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
      }
    });

    // Logout
    $("logout-btn").addEventListener("click", async () => {
      try {
        await api("/admin/api/logout", { method: "POST" });
      } catch {}
      showLogin();
    });

    // Nav tabs
    document.querySelectorAll(".nav-item").forEach((btn) => {
      btn.addEventListener("click", () => setTab(btn.dataset.tab));
    });

    $("refresh-btn").addEventListener("click", () => refreshAll());
    $("quick-add-key-btn").addEventListener("click", () => openKeyDialog(null));
    $("keys-add-btn").addEventListener("click", () => openKeyDialog(null));
    $("pools-add-btn").addEventListener("click", () => openPoolDialog(null));
    $("pf-add-member").addEventListener("click", () => addMemberRow(null));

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

    // Key Form Submit
    $("key-form").addEventListener("submit", async (e) => {
      e.preventDefault();
      const errBox = $("kf-error");
      errBox.hidden = true;
      const submitBtn = $("kf-submit");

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
      try {
        if (id) {
          await api(`/admin/api/keys/${encodeURIComponent(id)}`, {
            method: "PUT",
            body: JSON.stringify(payload),
          });
          toast("کلید بروزرسانی شد");
        } else {
          await api("/admin/api/keys", {
            method: "POST",
            body: JSON.stringify(payload),
          });
          toast("کلید جدید اضافه شد");
        }
        $("key-dialog").close();
        await refreshAll();
      } catch (err) {
        errBox.textContent = err.message;
        errBox.hidden = false;
      } finally {
        submitBtn.disabled = false;
      }
    });

    // Key Table Actions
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

      btn.disabled = true;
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
          if (!window.confirm(`کلید "${key.name}" حذف شود؟`)) return;
          await api(`/admin/api/keys/${encodeURIComponent(id)}`, { method: "DELETE" });
          toast("کلید حذف شد");
          await refreshAll();
        }
      } catch (err) {
        toast(err.message, "err");
      } finally {
        btn.disabled = false;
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
      const id = btn.dataset.id;
      const pool = state.pools.find((p) => p.id === id);
      if (!pool) return;

      if (act === "edit") {
        openPoolDialog(pool);
      } else if (act === "delete") {
        if (!window.confirm(`استخر "${pool.name}" حذف شود؟`)) return;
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
          if (!window.confirm("این کلید کلاینت برای همیشه لغو شود؟")) return;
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
