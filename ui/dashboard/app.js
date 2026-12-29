/* NectarPilot M0 dashboard preview — original, dependency-free UI logic.
   This preview never touches the game, OS input, or network. */
(() => {
  "use strict";

  const state = {
    tab: "overview",
    simulating: false,
    tick: 0,
    tokens: 0,
    timer: null,
    weightsDirty: false,
  };

  const $ = (selector) => document.querySelector(selector);
  const $$ = (selector) => Array.from(document.querySelectorAll(selector));

  const tabs = {
    overview: "Overview",
    gather: "Gather",
    planters: "Planters",
    relay: "Relay",
    settings: "Settings",
  };

  function setTab(name) {
    if (!tabs[name]) return;
    state.tab = name;
    $("#pageTitle").textContent = tabs[name];
    $$(".nav-item").forEach((btn) => {
      const active = btn.dataset.tab === name;
      btn.classList.toggle("is-active", active);
      btn.setAttribute("aria-selected", String(active));
    });
    $$(".tab-panel").forEach((panel) => {
      const active = panel.id === `tab-${name}`;
      panel.classList.toggle("is-active", active);
      panel.hidden = !active;
    });
  }

  // --- Deterministic synthetic detections mirroring the Rust demo scene ---
  const DETECTORS = [
    { classId: "precision", label: "Precision target", kind: "special", confidence: 0.92, baseWeight: 3.0, color: "special" },
    { classId: "pollen", label: "Pollen token", kind: "pollen", confidence: 0.86, baseWeight: 1.0, color: "pollen" },
    { classId: "nectar", label: "Nectar token", kind: "nectar", confidence: 0.84, baseWeight: 1.4, color: "nectar" },
    { classId: "honey", label: "Honey token", kind: "honey", confidence: 0.88, baseWeight: 1.3, color: "special" },
  ];

  function syntheticDetections(tick) {
    const t = tick % 80;
    const origin = { x: 160, y: 100 };
    const points = [
      { x: 70 + t, y: 60 + (tick % 20) },
      { x: 240 - t, y: 72 + (tick % 30) },
      { x: 160, y: 120 + ((tick * 2) % 40) },
      { x: 90 + ((tick * 2) % 60), y: 150 - (tick % 25) },
    ];
    return DETECTORS.map((detector, index) => {
      const p = points[index];
      const dist = Math.hypot(p.x - origin.x, p.y - origin.y);
      const urgency = detector.kind === "special" ? 0.75 : 0;
      const score = Math.max(0, detector.baseWeight * 1.25 * detector.confidence - (dist / 100) * 0.35 + urgency);
      return { ...detector, x: p.x, y: p.y, score };
    });
  }

  function renderDetections(tick) {
    const rows = syntheticDetections(tick).sort((a, b) => b.score - a.score);
    const tbody = $("#detectionRows");
    if (!tbody) return 0;
    tbody.innerHTML = rows
      .map((d) => {
        const kindClass = d.kind === "special" ? "chip-special" : d.kind === "pollen" ? "chip-pollen" : "chip-nectar";
        return `<tr>
          <td>${d.label}</td>
          <td><span class="chip ${kindClass}">${d.kind}</span></td>
          <td>${d.confidence.toFixed(2)}</td>
          <td>(${d.x.toFixed(0)}, ${d.y.toFixed(0)})</td>
          <td><strong>${d.score.toFixed(2)}</strong></td>
        </tr>`;
      })
      .join("");
    return rows.length;
  }

  function updateStats(tick) {
    const rows = syntheticDetections(tick);
    state.tokens += rows.length;
    const honey = 182000 + ((tick * 7300) % 52000);
    $("#statHoney").textContent = `${Math.round(honey / 1000)}k`;
    $("#statTokens").textContent = String(state.tokens);
    $("#statBackpack").textContent = `${Math.min(99, 38 + (tick % 45))}%`;
    const fieldNames = ["Meadow", "Clover", "Pine Tree", "Blue Flower", "Bamboo"];
    $("#currentField").textContent = fieldNames[Math.floor(tick / 12) % fieldNames.length];
  }

  function setSimulating(enabled) {
    state.simulating = enabled;
    const simToggle = $("#simToggle");
    if (simToggle) simToggle.checked = enabled;
    const dot = $("#simDot");
    const label = $("#simLabel");
    if (dot) dot.classList.toggle("is-live", enabled);
    if (label) label.textContent = enabled ? "Preview simulation running" : "Simulation paused";
    const btn = $("#toggleSimBtn");
    if (btn) btn.textContent = enabled ? "Pause preview" : "Start preview";

    if (state.timer) {
      window.clearInterval(state.timer);
      state.timer = null;
    }
    if (enabled) {
      state.timer = window.setInterval(() => {
        state.tick += 1;
        updateStats(state.tick);
        renderDetections(state.tick);
      }, 900);
    }
  }

  function resetDemo() {
    setSimulating(false);
    state.tick = 0;
    state.tokens = 0;
    $("#statHoney").textContent = "—";
    $("#statTokens").textContent = "0";
    $("#statBackpack").textContent = "0%";
    $("#currentField").textContent = "Meadow";
    $("#detectionRows").innerHTML = '<tr><td colspan="5" class="empty-cell">Start the preview simulation to see detections.</td></tr>';
  }

  // --- Gather weights preview ---
  function updateWeights() {
    const hive = $("#hiveSelect")?.value || "blue";
    const mode = $("#modeSelect")?.value || "balanced";
    const base = { pollen: 1.0, nectar: 1.4, honey: 1.3, precision: 3.0 };
    const modeMult = {
      balanced: { pollen: 1.0, nectar: 1.0, honey: 1.0, precision: 1.0 },
      eco: { pollen: 1.1, nectar: 1.2, honey: 1.0, precision: 0.6 },
      ultra: { pollen: 1.2, nectar: 1.3, honey: 1.3, precision: 1.2 },
    }[mode] || { pollen: 1, nectar: 1, honey: 1, precision: 1 };
    const hiveMult = hive === "red" ? 1.08 : hive === "mixed" ? 1.04 : 1.0;
    const values = {
      Pollen: base.pollen * modeMult.pollen * hiveMult,
      Nectar: base.nectar * modeMult.nectar * hiveMult,
      Honey: base.honey * modeMult.honey * hiveMult,
      "Precision target": base.precision * modeMult.precision * hiveMult,
    };
    const max = Math.max(...Object.values(values));
    const container = $("#weightBars");
    if (!container) return;
    container.innerHTML = Object.entries(values)
      .map(([name, value]) => {
        const pct = Math.max(8, Math.round((value / max) * 100));
        return `<div class="bar-row"><span>${name}</span><div class="bar"><i style="width:${pct}%"></i></div><b>${value.toFixed(2)}</b></div>`;
      })
      .join("");
  }

  // --- Planter timeline (mirrors the Rust greedy planner preview) ---
  const PLANTERS = [
    { id: "clay_1", field: "meadow", planter: "clay", cycle: 60, color: "block-honey" },
    { id: "candy_1", field: "clover", planter: "candy", cycle: 90, color: "block-mint" },
    { id: "hydro_1", field: "pine", planter: "hydro", cycle: 120, color: "block-blue" },
  ];
  const HORIZON = 240;

  function buildPlanterSchedule() {
    const actions = [];
    const slots = [0, 0];
    let nextTrack = 0;
    let guard = 0;
    while (guard < 200) {
      guard += 1;
      let slot = -1;
      let free = HORIZON + 1;
      for (let i = 0; i < slots.length; i += 1) {
        if (slots[i] < HORIZON && slots[i] < free) {
          free = slots[i];
          slot = i;
        }
      }
      if (slot === -1) break;
      const track = PLANTERS[nextTrack % PLANTERS.length];
      nextTrack += 1;
      const harvestAt = free + track.cycle;
      if (harvestAt > HORIZON) {
        slots[slot] = HORIZON;
        continue;
      }
      actions.push({ at: free, action: "plant", track });
      actions.push({ at: harvestAt, action: "harvest", track });
      slots[slot] = harvestAt;
    }
    actions.sort((a, b) => a.at - b.at || a.track.id.localeCompare(b.track.id) || (a.action === "harvest" ? -1 : 1));
    return actions;
  }

  function renderPlanters() {
    const actions = buildPlanterSchedule();
    const rows = $("#planterRows");
    const timeline = $("#planterTimeline");
    if (!rows || !timeline) return;
    rows.innerHTML = actions
      .slice(0, 24)
      .map(
        (a) =>
          `<tr><td>${a.at}m</td><td><span class="chip ${a.action === "plant" ? "chip-pollen" : "chip-nectar"}">${a.action}</span></td><td>${a.track.id}</td><td>${a.track.field}</td><td>${a.track.planter}</td></tr>`,
      )
      .join("");

    timeline.innerHTML = PLANTERS.map((track) => {
      const blocks = actions
        .filter((a) => a.track.id === track.id && a.action === "plant")
        .map((a) => {
          const left = (a.at / HORIZON) * 100;
          const width = (track.cycle / HORIZON) * 100;
          return `<div class="timeline-block ${track.color}" style="left:${left}%;width:${width}%" title="${track.planter} on ${track.field}: ${a.at}m → ${a.at + track.cycle}m">${track.planter}</div>`;
        })
        .join("");
      return `<div class="timeline-row">
        <div class="timeline-label">${track.id}<small>${track.field} · ${track.cycle}m</small></div>
        <div class="timeline-track">${blocks}</div>
      </div>`;
    }).join("");
  }

  function bindEvents() {
    $$(".nav-item").forEach((btn) => {
      btn.addEventListener("click", () => setTab(btn.dataset.tab));
    });
    $("#simToggle")?.addEventListener("change", (event) => setSimulating(event.target.checked));
    $("#toggleSimBtn")?.addEventListener("click", () => setSimulating(!state.simulating));
    $("#resetBtn")?.addEventListener("click", resetDemo);
    $("#hiveSelect")?.addEventListener("change", updateWeights);
    $("#modeSelect")?.addEventListener("change", updateWeights);
  }

  bindEvents();
  updateWeights();
  renderPlanters();
  setTab("overview");
})();
