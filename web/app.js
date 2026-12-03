"use strict";
(() => {
  const $ = (s) => document.querySelector(s);
  const ROOT = document.body.dataset.root;
  const TITLE = document.body.dataset.title;

  const el = {
    crumbs: $("#crumbs"), folders: $("#folders"), media: $("#media"),
    empty: $("#empty"), error: $("#error"),
    viewer: $("#viewer"), stage: $("#stage"), spinner: $("#spinner"),
    name: $("#v-name"), count: $("#v-count"), date: $("#v-date"),
    prev: $("#btn-prev"), next: $("#btn-next"), close: $("#btn-close"),
    full: $("#btn-full"), download: $("#btn-download"), adjustBtn: $("#btn-adjust"),
    adjust: $("#adjust"), reset: $("#adjust-reset"),
    controls: $("#controls"), play: $("#c-play"), mute: $("#c-mute"), volume: $("#c-volume"),
    time: $("#c-time"), badge: $("#c-badge"), seek: $("#seek"), seekFill: $("#seek-fill"),
    seekBuffer: $("#seek-buffer"), seekHover: $("#seek-hover"),
    subsBtn: $("#c-subs"), subsMenu: $("#subs-menu"), subtitle: $("#subtitle"),
    top: $(".top"), search: $("#search"), searchInput: $("#search-input"), heading: $("#heading"),
  };

  const state = {
    dir: null,        // current folder listing (null while showing search results)
    items: [],        // media files of the current view (folder or search)
    back: "/",        // URL of the current gallery view, where the viewer returns
    beforeSearch: "/",// folder URL to restore when the search is cleared
    index: -1,        // index of the open media in items
    token: 0,         // guards against out-of-order async loads
  };

  const api = async (url) => {
    const r = await fetch(url);
    if (r.status === 401) {
      // Session expired: back to the login form, then here.
      location.href = `/login?next=${encodeURIComponent(location.pathname + location.search)}`;
      throw new Error("Session expirée.");
    }
    if (!r.ok) throw new Error(r.status === 404 ? "Introuvable." : `Erreur ${r.status}`);
    return r.json();
  };

  const fmtTime = (s) => {
    if (!isFinite(s) || s < 0) s = 0;
    s = Math.floor(s);
    const h = Math.floor(s / 3600), m = Math.floor((s % 3600) / 60), sec = String(s % 60).padStart(2, "0");
    return h ? `${h}:${String(m).padStart(2, "0")}:${sec}` : `${m}:${sec}`;
  };

  const h = (tag, attrs = {}, ...children) => {
    const n = document.createElement(tag);
    for (const [k, v] of Object.entries(attrs)) {
      if (k === "class") n.className = v;
      else if (k.startsWith("on")) n.addEventListener(k.slice(2), v);
      else n.setAttribute(k, v);
    }
    for (const c of children) n.append(c);
    return n;
  };
  const svg = (inner) => {
    const t = document.createElement("template");
    t.innerHTML = `<svg viewBox="0 0 24 24">${inner}</svg>`;
    return t.content.firstChild;
  };
  const fadeIn = (img) => {
    img.addEventListener("load", () => img.classList.add("loaded"), { once: true });
    img.addEventListener("error", () => img.remove(), { once: true });
    return img;
  };

  // ------------------------------------------------------------------ routing

  const here = () => location.pathname + location.search;

  const route = () => {
    const m = location.pathname.match(/^\/(d|m)\/([A-Za-z0-9_-]{16})$/);
    if (m) return { type: m[1], id: m[2] };
    const q = new URLSearchParams(location.search).get("q");
    if (location.pathname === "/" && q && q.trim()) return { type: "s", q: q.trim() };
    return { type: "d", id: ROOT };
  };

  const go = (url, replace = false) => {
    if (url === here()) return;
    const from = replace && history.state ? history.state.from : here();
    history[replace ? "replaceState" : "pushState"]({ from }, "", url);
    render();
  };

  document.addEventListener("click", (e) => {
    const a = e.target.closest("a[data-nav]");
    if (!a || e.ctrlKey || e.metaKey || e.shiftKey || e.button !== 0) return;
    e.preventDefault();
    go(a.getAttribute("href"));
  });
  window.addEventListener("popstate", render);

  async function render() {
    const r = route();
    try {
      if (r.type === "m") {
        const info = await api(`/api/media/${r.id}`);
        // Keep the current view (folder or search results) if it holds this media.
        if (!state.items.some((f) => f.id === info.id)) await loadDir(info.parent, false);
        openMedia(info);
        return;
      }
      const wasOpen = !el.viewer.hidden;
      closeViewer();
      // Returning from the viewer to the same view: keep the scroll position.
      if (wasOpen && state.back === here()) return;
      if (r.type === "s") await loadSearch(r.q);
      else await loadDir(r.id);
    } catch (err) {
      closeViewer();
      showError(err.message);
    }
  }

  // ------------------------------------------------------------------ gallery

  function showError(msg) {
    el.heading.hidden = true;
    el.folders.replaceChildren();
    el.media.replaceChildren();
    el.empty.hidden = true;
    el.error.hidden = false;
    el.error.textContent = msg;
  }

  const folderIcon = () =>
    svg('<path d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z"/>');

  function folderCard(d) {
    const cover = h("div", { class: "cover" }, folderIcon());
    if (d.count) cover.append(fadeIn(h("img", { src: `/thumb/${d.id}`, loading: "lazy", alt: "" })));
    const count = h("span", { class: "count" }, d.count ? String(d.count) : "");
    const meta = d.path !== undefined
      ? h("div", { class: "meta" },
          h("div", { class: "txt" },
            h("span", { class: "name", title: d.name }, d.name),
            h("span", { class: "path" }, d.path || TITLE)), count)
      : h("div", { class: "meta" }, h("span", { class: "name", title: d.name }, d.name), count);
    return h("a", { class: "folder", href: `/d/${d.id}`, "data-nav": "" }, cover, meta);
  }

  function fileTile(f) {
    const title = f.path !== undefined ? `${f.path ? f.path + "/" : ""}${f.name}` : f.name;
    const tile = h("a", { class: `tile ${f.kind}`, href: `/m/${f.id}`, "data-nav": "", title },
      h("span", { class: "ph" }, f.name));
    tile.append(fadeIn(h("img", { src: `/thumb/${f.id}?v=${f.v}`, loading: "lazy", alt: f.name })));
    if (f.kind === "video") {
      tile.append(h("span", { class: "play" }, svg('<path class="fill" d="M8 5v14l11-7z"/>'), "vidéo"));
    }
    const label = h("span", { class: "label" }, f.name);
    if (f.path) label.append(h("span", { class: "path" }, f.path));
    tile.append(label);
    return tile;
  }

  async function loadDir(id, scroll = true) {
    const dir = await api(`/api/dir/${id}`);
    state.dir = dir;
    state.items = dir.files;
    state.back = id === ROOT ? "/" : `/d/${id}`;
    state.beforeSearch = state.back;
    if (document.activeElement !== el.searchInput) setSearchValue("");
    el.error.hidden = true;
    el.heading.hidden = true;
    document.title = dir.crumbs.length > 1 ? `${dir.name} — ${TITLE}` : TITLE;

    el.crumbs.replaceChildren();
    dir.crumbs.slice(1).forEach((c, i, arr) => {
      el.crumbs.append(h("span", { class: "sep" }, "/"));
      el.crumbs.append(i === arr.length - 1
        ? h("span", { class: "here" }, c.name)
        : h("a", { href: `/d/${c.id}`, "data-nav": "" }, c.name));
    });

    el.folders.replaceChildren(...dir.dirs.map(folderCard));
    el.media.replaceChildren(...dir.files.map(fileTile));
    el.empty.textContent = "Ce dossier est vide.";
    el.empty.hidden = dir.dirs.length + dir.files.length > 0;
    if (scroll) window.scrollTo(0, 0);
  }

  // ------------------------------------------------------------------ search

  let searchToken = 0;

  async function loadSearch(q) {
    const token = ++searchToken;
    const res = await api(`/api/search?q=${encodeURIComponent(q)}`);
    if (token !== searchToken) return;
    state.dir = null;
    state.items = res.files;
    state.back = `/?q=${encodeURIComponent(q)}`;
    if (document.activeElement !== el.searchInput) setSearchValue(q);
    el.error.hidden = true;
    document.title = `Recherche « ${q} » — ${TITLE}`;
    el.crumbs.replaceChildren(h("span", { class: "sep" }, "/"), h("span", { class: "here" }, "Recherche"));

    const n = res.dirs.length + res.files.length;
    el.heading.hidden = n === 0;
    el.heading.replaceChildren(
      h("strong", {}, `${n}${res.truncated ? "+" : ""} résultat${n > 1 ? "s" : ""}`),
      ` pour « ${q} »`);
    el.folders.replaceChildren(...res.dirs.map(folderCard));
    el.media.replaceChildren(...res.files.map(fileTile));
    el.empty.textContent = `Aucun résultat pour « ${q} ».`;
    el.empty.hidden = n > 0;
    window.scrollTo(0, 0);
  }

  function setSearchValue(v) {
    el.searchInput.value = v;
    el.search.classList.toggle("filled", !!v);
  }

  let searchTimer = 0;
  function runSearch(immediate = false) {
    clearTimeout(searchTimer);
    const q = el.searchInput.value.trim();
    el.search.classList.toggle("filled", !!el.searchInput.value);
    const apply = () => {
      const onSearch = route().type === "s";
      if (!q) { if (onSearch) go(state.beforeSearch, true); return; }
      // First keystroke pushes a history entry; refinements replace it.
      go(`/?q=${encodeURIComponent(q)}`, onSearch);
    };
    if (immediate) apply(); else searchTimer = setTimeout(apply, 250);
  }
  el.searchInput.addEventListener("input", () => runSearch());
  el.search.addEventListener("submit", (e) => { e.preventDefault(); runSearch(true); });
  el.searchInput.addEventListener("keydown", (e) => {
    if (e.key === "Escape") {
      e.stopPropagation();
      if (el.searchInput.value) { setSearchValue(""); runSearch(true); }
      else el.searchInput.blur();
    }
  });
  document.addEventListener("keydown", (e) => {
    if (e.key !== "/" || !el.viewer.hidden || e.ctrlKey || e.metaKey) return;
    if (/^(INPUT|TEXTAREA)$/.test(e.target.tagName)) return;
    e.preventDefault();
    el.searchInput.focus();
    el.searchInput.select();
  });
  window.addEventListener("scroll", () => el.top.classList.toggle("scrolled", window.scrollY > 4), { passive: true });

  // ------------------------------------------------------------------ image adjustments

  const ADJ_DEFAULT = { brightness: 1, gamma: 1, contrast: 1, saturate: 1 };
  let adj = { ...ADJ_DEFAULT };
  try { adj = { ...adj, ...JSON.parse(localStorage.getItem("pellicule.adjust") || "{}") }; } catch (_) {}
  const gammaFuncs = document.querySelectorAll("#pl-gamma feFuncR, #pl-gamma feFuncG, #pl-gamma feFuncB");

  function applyAdjust() {
    const parts = [];
    if (adj.gamma !== 1) {
      const exp = (1 / adj.gamma).toFixed(3);
      gammaFuncs.forEach((f) => f.setAttribute("exponent", exp));
      parts.push("url(#pl-gamma)");
    }
    if (adj.brightness !== 1) parts.push(`brightness(${adj.brightness})`);
    if (adj.contrast !== 1) parts.push(`contrast(${adj.contrast})`);
    if (adj.saturate !== 1) parts.push(`saturate(${adj.saturate})`);
    el.stage.style.setProperty("--pl-filter", parts.join(" ") || "none");
    el.adjustBtn.classList.toggle("on", parts.length > 0 || !el.adjust.hidden);
    for (const input of el.adjust.querySelectorAll("input")) {
      input.value = adj[input.dataset.key];
      el.adjust.querySelector(`output[data-for=${input.dataset.key}]`).textContent =
        Number(adj[input.dataset.key]).toFixed(2);
    }
    localStorage.setItem("pellicule.adjust", JSON.stringify(adj));
  }
  el.adjust.addEventListener("input", (e) => {
    if (!e.target.dataset.key) return;
    adj[e.target.dataset.key] = parseFloat(e.target.value);
    applyAdjust();
  });
  el.adjust.addEventListener("dblclick", (e) => {
    const k = e.target.dataset && e.target.dataset.key;
    if (k) { adj[k] = ADJ_DEFAULT[k]; applyAdjust(); }
  });
  el.reset.addEventListener("click", () => { adj = { ...ADJ_DEFAULT }; applyAdjust(); });
  const toggleAdjust = () => { el.adjust.hidden = !el.adjust.hidden; applyAdjust(); };
  el.adjustBtn.addEventListener("click", toggleAdjust);
  applyAdjust();

  // ------------------------------------------------------------------ viewer

  let player = null;       // active video controller
  const preloaded = new Map();

  function closeViewer() {
    if (el.viewer.hidden) return;
    destroyPlayer();
    el.stage.replaceChildren();
    el.viewer.hidden = true;
    el.adjust.hidden = true;
    document.body.style.overflow = "";
    if (document.fullscreenElement) document.exitFullscreen().catch(() => {});
    if (state.dir) document.title = state.dir.crumbs.length > 1 ? `${state.dir.name} — ${TITLE}` : TITLE;
    else if (route().type === "s") document.title = `Recherche « ${route().q} » — ${TITLE}`;
  }

  function leaveViewer() {
    const url = state.back;
    // Opened from the gallery: going back keeps history tidy and scroll position.
    if (history.state && history.state.from === url) history.back();
    else go(url);
  }

  function step(delta) {
    const i = state.index + delta;
    if (i < 0 || i >= state.items.length) return;
    go(`/m/${state.items[i].id}`, true);
  }

  const dateTimeFmt = new Intl.DateTimeFormat("fr-FR", { dateStyle: "long", timeStyle: "short" });
  const dateFmt = new Intl.DateTimeFormat("fr-FR", { dateStyle: "long" });
  const DATE_SOURCES = {
    exif: "Date de prise de vue (EXIF)",
    video: "Date d'enregistrement (métadonnées de la vidéo)",
    file: "Aucune date de prise de vue : date de modification du fichier",
  };

  function showDate(d) {
    const m = d && d.value.match(/^(\d{4})-(\d\d)-(\d\d)(?:T(\d\d):(\d\d):(\d\d)(Z|[+-]\d\d:\d\d)?)?$/);
    el.date.hidden = !m;
    if (!m) return;
    let text;
    if (!m[4]) text = dateFmt.format(new Date(+m[1], m[2] - 1, +m[3]));
    // With a zone: shown in the viewer's local time.
    else if (m[7]) text = dateTimeFmt.format(new Date(d.value));
    // Without (EXIF): the camera's clock, shown as is.
    else text = dateTimeFmt.format(new Date(+m[1], m[2] - 1, +m[3], +m[4], +m[5], +m[6]));
    el.date.dateTime = d.value;
    el.date.textContent = d.source === "file" ? `Fichier modifié le ${text}` : text;
    el.date.title = DATE_SOURCES[d.source] || "";
    el.date.classList.toggle("approx", d.source === "file");
  }

  function openMedia(info) {
    const token = ++state.token;
    destroyPlayer();
    el.viewer.hidden = false;
    document.body.style.overflow = "hidden";
    state.index = state.items.findIndex((f) => f.id === info.id);
    el.name.textContent = info.name;
    el.name.title = info.name;
    el.count.textContent = state.index >= 0 ? `${state.index + 1} / ${state.items.length}` : "";
    showDate(info.date);
    el.prev.disabled = state.index <= 0;
    el.next.disabled = state.index < 0 || state.index >= state.items.length - 1;
    el.download.href = `/raw/${info.id}?download=1`;
    document.title = `${info.name} — ${TITLE}`;
    el.stage.replaceChildren();
    el.controls.hidden = true;
    el.subtitle.replaceChildren();
    el.viewer.classList.remove("playing", "idle");
    wake();

    if (info.kind === "image") {
      el.spinner.hidden = false;
      const img = new Image();
      img.alt = info.name;
      img.decoding = "async";
      img.onload = () => { if (token === state.token) { el.spinner.hidden = true; el.stage.replaceChildren(img); } };
      img.onerror = () => {
        if (token !== state.token) return;
        el.spinner.hidden = true;
        el.stage.replaceChildren(h("div", { class: "fail" }, "Impossible d'afficher cette image."));
      };
      img.src = `/raw/${info.id}?v=${info.v}`;
      preloadAround();
    } else {
      el.spinner.hidden = true;
      player = createPlayer(info);
    }
  }

  function preloadAround() {
    for (const d of [1, -1, 2]) {
      const f = state.items[state.index + d];
      if (f && f.kind === "image" && !preloaded.has(f.id)) {
        const img = new Image();
        img.src = `/raw/${f.id}?v=${f.v}`;
        preloaded.set(f.id, img);
        if (preloaded.size > 12) preloaded.delete(preloaded.keys().next().value);
      }
    }
  }

  el.prev.addEventListener("click", () => step(-1));
  el.next.addEventListener("click", () => step(1));
  el.close.addEventListener("click", leaveViewer);
  const toggleFullscreen = () => {
    if (document.fullscreenElement) document.exitFullscreen();
    else el.viewer.requestFullscreen && el.viewer.requestFullscreen().catch(() => {});
  };
  el.full.addEventListener("click", toggleFullscreen);

  // Auto-hide chrome while idle.
  let idleTimer = 0;
  function wake() {
    el.viewer.classList.remove("idle");
    clearTimeout(idleTimer);
    idleTimer = setTimeout(() => {
      let hovering = false;
      try { hovering = el.viewer.matches(":has(.controls:hover, .v-top:hover)"); } catch (_) {}
      const busy = !el.adjust.hidden || !el.subsMenu.hidden || hovering;
      if (!busy && (player ? player.playing() : document.fullscreenElement)) el.viewer.classList.add("idle");
    }, 2600);
  }
  el.viewer.addEventListener("mousemove", wake);
  el.viewer.addEventListener("touchstart", wake, { passive: true });

  // Click on the empty backdrop closes panels; swipe navigates images.
  el.stage.addEventListener("click", (e) => {
    if (!el.adjust.hidden) { el.adjust.hidden = true; applyAdjust(); return; }
    if (!el.subsMenu.hidden) { el.subsMenu.hidden = true; return; }
    if (player && e.target.tagName === "VIDEO") player.toggle();
  });
  let touchX = null;
  el.stage.addEventListener("touchstart", (e) => { touchX = e.touches.length === 1 ? e.touches[0].clientX : null; }, { passive: true });
  el.stage.addEventListener("touchend", (e) => {
    if (touchX === null || player) return;
    const dx = e.changedTouches[0].clientX - touchX;
    if (Math.abs(dx) > 60) step(dx < 0 ? 1 : -1);
    touchX = null;
  });

  // ------------------------------------------------------------------ video player

  function destroyPlayer() {
    if (player) { player.destroy(); player = null; }
    el.subsMenu.hidden = true;
  }

  let volume = { level: 1, muted: false };
  try { volume = { ...volume, ...JSON.parse(localStorage.getItem("pellicule.volume") || "{}") }; } catch (_) {}

  function createPlayer(info) {
    const v = info.video || {};
    const video = document.createElement("video");
    video.playsInline = true;
    video.preload = "auto";
    video.autoplay = true;
    el.stage.replaceChildren(video);
    el.controls.hidden = false;

    let mode = v.mode || "direct";
    let offset = 0;                 // start of the current transcoded stream
    let duration = v.duration || 0;
    let cues = [];
    let subIndex = -1;
    let subDelay = 0;
    let lastCue = null;
    let dragging = false;
    const ac = new AbortController();
    const on = (target, ev, fn) => target.addEventListener(ev, fn, { signal: ac.signal });

    const now = () => (mode === "transcode" ? offset + video.currentTime : video.currentTime);
    const total = () => duration || (mode === "direct" && isFinite(video.duration) ? video.duration : 0);

    function load(at = 0) {
      el.badge.hidden = mode !== "transcode";
      if (mode === "transcode") {
        offset = Math.max(0, at);
        video.src = `/stream/${info.id}?t=${offset.toFixed(2)}`;
      } else {
        video.src = `/raw/${info.id}?v=${info.v}`;
        if (at) video.addEventListener("loadedmetadata", () => { video.currentTime = at; }, { once: true });
      }
      el.spinner.hidden = false;
      video.play().catch(() => {});
    }

    function seek(t) {
      const d = total();
      t = Math.max(0, d ? Math.min(t, d - 0.5) : t);
      if (mode === "direct") video.currentTime = t;
      else load(t);
      updateTime(t);
    }

    function updateTime(t = now()) {
      const d = total();
      el.time.textContent = `${fmtTime(t)} / ${fmtTime(d)}`;
      if (!dragging) el.seekFill.style.width = d ? `${Math.min(100, (t / d) * 100)}%` : "0";
      if (mode === "direct" && d && video.buffered.length) {
        el.seekBuffer.style.width = `${Math.min(100, (video.buffered.end(video.buffered.length - 1) / d) * 100)}%`;
      } else if (mode === "transcode" && d && video.buffered.length) {
        const end = offset + video.buffered.end(video.buffered.length - 1);
        el.seekBuffer.style.left = `${(offset / d) * 100}%`;
        el.seekBuffer.style.width = `${Math.min(100, ((end - offset) / d) * 100)}%`;
      }
      renderCue(t);
    }

    function renderCue(t) {
      if (subIndex < 0 || !cues.length) {
        if (lastCue) { el.subtitle.replaceChildren(); lastCue = null; }
        return;
      }
      t -= subDelay;
      // Binary search for the last cue starting before t.
      let lo = 0, hi = cues.length - 1, found = -1;
      while (lo <= hi) {
        const mid = (lo + hi) >> 1;
        if (cues[mid].start <= t) { found = mid; lo = mid + 1; } else hi = mid - 1;
      }
      const active = [];
      for (let i = found; i >= 0 && i > found - 4; i--) if (cues[i].end > t) active.unshift(cues[i]);
      const key = active.map((c) => c.start).join();
      if (key === lastCue) return;
      lastCue = key;
      el.subtitle.replaceChildren(...active.map((c, i) => {
        const span = document.createElement("span");
        // Only <i>, <b>, <u> survive server-side cleaning; escape everything else.
        span.innerHTML = c.text
          .replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;")
          .replace(/&lt;(\/?)(i|b|u)&gt;/g, "<$1$2>");
        return i ? [document.createElement("br"), span] : span;
      }).flat());
    }

    // --- subtitles menu
    const tracks = v.subtitles || [];
    el.subsBtn.parentElement.hidden = tracks.length === 0;
    const selectSub = async (i) => {
      subIndex = i;
      cues = [];
      lastCue = null;
      el.subsBtn.classList.toggle("on", i >= 0);
      buildSubsMenu();
      if (i >= 0) {
        try { cues = await api(tracks[i].url); } catch (_) { cues = []; }
        if (subIndex !== i) return;
        localStorage.setItem("pellicule.subs", "on");
      } else {
        localStorage.setItem("pellicule.subs", "off");
      }
      lastCue = null;
      renderCue(now());
    };
    function buildSubsMenu() {
      const items = [h("div", { class: "head" }, "Sous-titres"),
        h("button", { class: subIndex < 0 ? "sel" : "", onclick: () => selectSub(-1) }, "Désactivés"),
        ...tracks.map((t, i) => h("button", { class: subIndex === i ? "sel" : "", onclick: () => selectSub(i) }, t.label))];
      if (subIndex >= 0) {
        const label = h("span", {}, `Décalage ${subDelay > 0 ? "+" : ""}${subDelay.toFixed(1)} s`);
        const shift = (d) => (e) => { e.stopPropagation(); subDelay = Math.round((subDelay + d) * 10) / 10; lastCue = null; buildSubsMenu(); renderCue(now()); };
        items.push(h("div", { class: "delay" }, label,
          h("span", {}, h("button", { onclick: shift(-0.5) }, "−"), h("button", { onclick: shift(0.5) }, "+"))));
      }
      el.subsMenu.replaceChildren(...items);
    }
    on(el.subsBtn, "click", (e) => { e.stopPropagation(); el.subsMenu.hidden = !el.subsMenu.hidden; buildSubsMenu(); });
    el.subtitle.classList.add("with-controls");
    // Prefer a track in the browser's language (fr, fre, fra, français…).
    const lang = (navigator.language || "fr").slice(0, 2).toLowerCase();
    const aliases = { fr: ["fr", "fre", "fra", "french", "français", "francais", "vf", "vostfr"], en: ["en", "eng", "english", "vo"] };
    const want = aliases[lang] || [lang];
    const preferred = Math.max(0, tracks.findIndex((t) =>
      t.label.toLowerCase().split(/[^a-zà-ÿ]+/).some((w) => want.includes(w))));
    if (tracks.length && localStorage.getItem("pellicule.subs") !== "off") selectSub(preferred);
    else buildSubsMenu();

    // --- volume
    const applyVolume = () => {
      video.volume = volume.level;
      video.muted = volume.muted;
      el.volume.value = volume.muted ? 0 : volume.level;
      el.viewer.classList.toggle("muted-on", volume.muted || volume.level === 0);
      localStorage.setItem("pellicule.volume", JSON.stringify(volume));
    };
    on(el.volume, "input", () => { volume.level = parseFloat(el.volume.value); volume.muted = volume.level === 0; applyVolume(); });
    on(el.mute, "click", () => { volume.muted = !volume.muted; if (!volume.muted && !volume.level) volume.level = 1; applyVolume(); });
    applyVolume();

    // --- playback
    const toggle = () => (video.paused ? video.play().catch(() => {}) : video.pause());
    on(el.play, "click", toggle);
    on(video, "play", () => { el.viewer.classList.add("playing"); wake(); });
    on(video, "pause", () => { el.viewer.classList.remove("playing"); wake(); });
    on(video, "timeupdate", () => updateTime());
    on(video, "progress", () => updateTime());
    on(video, "durationchange", () => updateTime());
    on(video, "waiting", () => { el.spinner.hidden = false; });
    on(video, "playing", () => { el.spinner.hidden = true; });
    on(video, "canplay", () => { el.spinner.hidden = true; });
    on(video, "ended", () => { el.viewer.classList.remove("idle"); });
    on(video, "error", () => {
      el.spinner.hidden = true;
      if (mode === "direct" && v.can_transcode) {
        // The browser cannot decode this file: fall back to ffmpeg.
        const at = video.currentTime || 0;
        mode = "transcode";
        load(at);
      } else if (video.src) {
        el.stage.replaceChildren(h("div", { class: "fail" }, "Impossible de lire cette vidéo."));
      }
    });

    // --- seek bar
    const ratioAt = (e) => {
      const r = el.seek.getBoundingClientRect();
      return Math.min(1, Math.max(0, (e.clientX - r.left) / r.width));
    };
    on(el.seek, "pointerdown", (e) => {
      if (!total()) return;
      dragging = true;
      el.seek.setPointerCapture(e.pointerId);
      el.seekFill.style.width = `${ratioAt(e) * 100}%`;
    });
    on(el.seek, "pointermove", (e) => {
      const d = total();
      if (!d) return;
      const r = ratioAt(e);
      el.seekHover.hidden = false;
      el.seekHover.style.left = `${r * 100}%`;
      el.seekHover.textContent = fmtTime(r * d);
      if (dragging) {
        el.seekFill.style.width = `${r * 100}%`;
        if (mode === "direct") video.currentTime = r * d;
      }
    });
    on(el.seek, "pointerleave", () => { el.seekHover.hidden = true; });
    on(el.seek, "pointerup", (e) => {
      if (!dragging) return;
      dragging = false;
      seek(ratioAt(e) * total());
    });

    el.seekBuffer.style.left = "0";
    el.seekBuffer.style.width = "0";
    el.seekFill.style.width = "0";
    updateTime(0);
    load(0);

    return {
      toggle,
      seekBy: (d) => seek(now() + d),
      playing: () => !video.paused,
      toggleMute: () => el.mute.click(),
      toggleSubs: () => tracks.length && selectSub(subIndex >= 0 ? -1 : 0),
      destroy() {
        ac.abort();
        video.pause();
        video.removeAttribute("src");
        video.load();       // closes the HTTP stream → stops ffmpeg server-side
        el.subtitle.replaceChildren();
        el.subtitle.classList.remove("with-controls");
        el.viewer.classList.remove("playing", "muted-on");
      },
    };
  }

  // ------------------------------------------------------------------ keyboard

  document.addEventListener("keydown", (e) => {
    if (el.viewer.hidden || e.ctrlKey || e.metaKey || e.altKey) return;
    if (e.target.tagName === "INPUT" && e.key !== "Escape") return;
    wake();
    switch (e.key) {
      case "Escape":
        if (!el.adjust.hidden) { el.adjust.hidden = true; applyAdjust(); }
        else if (!el.subsMenu.hidden) el.subsMenu.hidden = true;
        else if (!document.fullscreenElement) leaveViewer();
        break;
      case "ArrowLeft": player ? player.seekBy(e.shiftKey ? -60 : -10) : step(-1); break;
      case "ArrowRight": player ? player.seekBy(e.shiftKey ? 60 : 10) : step(1); break;
      case "PageUp": case "p": step(-1); break;
      case "PageDown": case "n": step(1); break;
      case "Home": if (!player && state.items.length) go(`/m/${state.items[0].id}`, true); break;
      case "End": if (!player && state.items.length) go(`/m/${state.items[state.items.length - 1].id}`, true); break;
      case " ": case "k": if (player) { e.preventDefault(); player.toggle(); } else step(1); break;
      case "f": toggleFullscreen(); break;
      case "m": player && player.toggleMute(); break;
      case "s": player && player.toggleSubs(); break;
      case "l": toggleAdjust(); break;
      default: return;
    }
    e.preventDefault();
  });

  // ------------------------------------------------------------------ confidential mode

  if (document.body.dataset.confidential === "1") {
    const veil = $("#veil");
    let realTitle = null;

    const cover = () => {
      if (!veil.hidden) return;
      veil.hidden = false;
      veil.setAttribute("aria-hidden", "false");
      realTitle = document.title;
      document.title = TITLE;            // the tab bar must not show names either
      const video = el.stage.querySelector("video");
      if (video) video.pause();
      // The viewer in fullscreen would stay on top of the veil.
      if (document.fullscreenElement) document.exitFullscreen().catch(() => {});
      if (document.activeElement && document.activeElement.blur) document.activeElement.blur();
    };
    const uncover = () => {
      veil.hidden = true;
      veil.setAttribute("aria-hidden", "true");
      if (realTitle !== null) document.title = realTitle;
      realTitle = null;
    };

    window.addEventListener("blur", cover);
    document.addEventListener("visibilitychange", () => { if (document.hidden) cover(); });
    window.addEventListener("pagehide", cover);

    // Keep the neutral title even if a page load finishes while veiled.
    new MutationObserver(() => {
      if (!veil.hidden && document.title !== TITLE) {
        realTitle = document.title;
        document.title = TITLE;
      }
    }).observe(document.querySelector("title"), { childList: true });

    // Capture phase on window: runs before every other handler. While the
    // veil is up, Q removes it and every other key is swallowed.
    window.addEventListener("keydown", (e) => {
      if (veil.hidden) return;
      e.preventDefault();
      e.stopImmediatePropagation();
      if ((e.key === "q" || e.key === "Q") && !e.ctrlKey && !e.metaKey && !e.altKey) uncover();
    }, true);
  }

  render();
})();
