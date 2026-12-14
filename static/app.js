import { createClient } from "https://esm.sh/@supabase/supabase-js@2";

const USERNAME_RE = /^[a-z0-9_]{1,15}$/;
const MIN_CENTS = 100;
const MAX_CENTS = 10_000_000;

function readJsonEl(id, fallback) {
  const el = document.getElementById(id);
  if (!el) return fallback;
  try {
    return JSON.parse(el.textContent || "");
  } catch {
    return fallback;
  }
}

const config = readJsonEl("app-config", {});
let rankedUsers = readJsonEl("initial-users", []);
let showAll = false;
const seenUpdates = new Set();

function normalizeUsername(raw) {
  return String(raw || "").trim().replace(/^@+/, "").toLowerCase();
}

function isValidUsername(raw) {
  return USERNAME_RE.test(normalizeUsername(raw));
}

function parseUsdToCents(raw) {
  const s = String(raw || "").trim();
  if (!/^\d+(\.\d{1,2})?$/.test(s)) return null;
  const [whole, frac = ""] = s.split(".");
  const cents = Number.parseInt(whole, 10) * 100 + Number.parseInt(frac.padEnd(2, "0"), 10);
  return Number.isSafeInteger(cents) ? cents : null;
}

function formatUsd(cents, forceDecimals = false) {
  const hasCents = cents % 100 !== 0;
  return new Intl.NumberFormat("en-US", {
    style: "currency",
    currency: "USD",
    minimumFractionDigits: forceDecimals || hasCents ? 2 : 0,
    maximumFractionDigits: 2,
  }).format(cents / 100);
}

function compareUsers(a, b) {
  if (b.total_usd_cents !== a.total_usd_cents) {
    return b.total_usd_cents - a.total_usd_cents;
  }
  const tDiff = new Date(a.created_at).getTime() - new Date(b.created_at).getTime();
  if (tDiff !== 0) return tDiff;
  return a.username.localeCompare(b.username);
}

function rankUsers(list) {
  return [...list]
    .filter((u) => Number(u.total_usd_cents) > 0)
    .map((u) => ({
      ...u,
      total_usd_cents: Number(u.total_usd_cents),
      total_formatted: formatUsd(Number(u.total_usd_cents)),
    }))
    .sort(compareUsers)
    .map((u, idx) => ({ ...u, rank: idx + 1 }));
}

function escapeHtml(str) {
  return String(str)
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;");
}

// 1. Handle Lookup Forms
document.querySelectorAll("[data-handle-lookup]").forEach((form) => {
  const input = form.querySelector("input");
  form.addEventListener("submit", (e) => {
    e.preventDefault();
    const clean = normalizeUsername(input?.value || "");
    if (!isValidUsername(clean)) {
      input?.classList.add("has-error");
      return;
    }
    input?.classList.remove("has-error");
    window.location.href = `/u/${encodeURIComponent(clean)}`;
  });
  input?.addEventListener("input", () => input.classList.remove("has-error"));
});

// 2. Toast Notifications
function pushRankToast({ username, overtakenUsername, newRank, amountDeltaCents }) {
  const stack = document.getElementById("toast-stack");
  if (!stack) return;

  const toast = document.createElement("div");
  toast.className = "toast";
  const middle = overtakenUsername
    ? `overtook <a href="/u/${encodeURIComponent(overtakenUsername)}" style="text-decoration:underline">@${escapeHtml(overtakenUsername)}</a> for`
    : "climbed to";

  toast.innerHTML = `
    <div class="toast-left">
      <div class="toast-icon">
        <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M7 7h10v10"/><path d="M7 17 17 7"/></svg>
      </div>
      <div>
        <p class="toast-title">
          <a href="/u/${encodeURIComponent(username)}" style="text-decoration:underline">@${escapeHtml(username)}</a>
          <span style="font-weight:400;color:var(--ink-secondary)"> ${middle} </span>
          <span class="mono text-gold">#${newRank}</span>
        </p>
        <p class="toast-sub">+${escapeHtml(formatUsd(amountDeltaCents))} verified via PayPal</p>
      </div>
    </div>
    <button type="button" class="toast-close" aria-label="Dismiss notification">
      <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M18 6 6 18"/><path d="m6 6 12 12"/></svg>
    </button>
  `;

  toast.querySelector(".toast-close")?.addEventListener("click", () => toast.remove());
  stack.prepend(toast);
  while (stack.children.length > 3) {
    stack.lastElementChild?.remove();
  }
  setTimeout(() => toast.remove(), 6000);
}

// 3. Home Leaderboard Renderer
function renderHomeLeaderboard() {
  if (config.page !== "home") return;

  const topEl = document.getElementById("stat-top-handle");
  const countEl = document.getElementById("stat-ranked-count");
  const volEl = document.getElementById("stat-total-volume");
  const toggleBtn = document.getElementById("toggle-show-all");
  const heading = document.getElementById("leaderboard-heading");
  const root = document.getElementById("leaderboard-root");

  if (topEl) topEl.textContent = rankedUsers[0] ? `@${rankedUsers[0].username}` : "Unclaimed";
  if (countEl) countEl.textContent = String(rankedUsers.length);
  if (volEl) {
    const sum = rankedUsers.reduce((acc, u) => acc + Number(u.total_usd_cents), 0);
    volEl.textContent = formatUsd(sum);
  }
  if (heading) {
    heading.textContent = showAll ? "Full leaderboard" : "Live Top 10";
  }
  if (toggleBtn) {
    toggleBtn.classList.toggle("hidden", rankedUsers.length <= 10);
    toggleBtn.textContent = showAll ? "Show Top 10" : `Show all (${rankedUsers.length})`;
  }

  if (!root) return;

  const visible = showAll ? rankedUsers : rankedUsers.slice(0, 10);
  if (visible.length === 0) {
    root.innerHTML = `
      <div class="empty-board">
        <p class="empty-title">No handles on the board yet</p>
        <p class="empty-sub">Be the first to claim #1 with a verified $1+ PayPal contribution.</p>
        <a href="#claim" class="btn-primary btn-sm">Claim #1 spot</a>
      </div>`;
    return;
  }

  const topThree = visible.filter((u) => u.rank <= 3);
  const rest = visible.filter((u) => u.rank > 3);

  let html = "";
  if (topThree.length > 0) {
    html += `<div class="podium-grid">`;
    for (const u of topThree) {
      const uname = escapeHtml(u.username);
      const initials = escapeHtml(u.username.slice(0, 2).toUpperCase());
      html += `
        <div class="podium-card rank-tier-${u.rank}">
          <div class="podium-top">
            <div class="handle-row">
              <div class="avatar avatar-md ring-tier-${u.rank}">
                <img src="https://unavatar.io/twitter/${encodeURIComponent(u.username)}" alt="@${uname} avatar" loading="lazy" onerror="this.style.display='none';this.nextElementSibling.style.display='flex';" />
                <span class="avatar-fallback" style="display:none">${initials}</span>
              </div>
              <div class="handle-meta">
                <a href="https://x.com/${encodeURIComponent(u.username)}" target="_blank" rel="noopener noreferrer" class="x-link">
                  <span>@${uname}</span>
                  <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M15 3h6v6"/><path d="M10 14 21 3"/><path d="M18 13v6a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2h6"/></svg>
                </a>
                <a href="/u/${encodeURIComponent(u.username)}" class="profile-sublink">View profile</a>
              </div>
            </div>
            <span class="rank-badge badge-tier-${u.rank}">#${u.rank}</span>
          </div>
          <div class="podium-bottom">
            <div>
              <p class="stat-label">Total paid</p>
              <p class="podium-amount tabular amount-tier-${u.rank}">${escapeHtml(formatUsd(u.total_usd_cents))}</p>
            </div>
            <button type="button" class="btn-secondary btn-xs" data-prefill-handle="${uname}">
              Boost
              <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M7 7h10v10"/><path d="M7 17 17 7"/></svg>
            </button>
          </div>
        </div>`;
    }
    html += `</div>`;
  }

  if (rest.length > 0) {
    html += `
      <div class="ledger-table">
        <div class="ledger-head">
          <span>Rank</span>
          <span>Handle</span>
          <span class="text-right">Total paid</span>
          <span class="text-right hide-mobile">Profile</span>
        </div>
        <div class="ledger-body">`;
    for (const u of rest) {
      const uname = escapeHtml(u.username);
      const initials = escapeHtml(u.username.slice(0, 2).toUpperCase());
      html += `
        <div class="ledger-row">
          <div><span class="rank-badge badge-default">#${u.rank}</span></div>
          <div class="handle-row">
            <div class="avatar avatar-sm">
              <img src="https://unavatar.io/twitter/${encodeURIComponent(u.username)}" alt="@${uname} avatar" loading="lazy" onerror="this.style.display='none';this.nextElementSibling.style.display='flex';" />
              <span class="avatar-fallback" style="display:none">${initials}</span>
            </div>
            <div class="handle-meta">
              <a href="https://x.com/${encodeURIComponent(u.username)}" target="_blank" rel="noopener noreferrer" class="x-link">
                <span>@${uname}</span>
                <svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M15 3h6v6"/><path d="M10 14 21 3"/><path d="M18 13v6a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V8a2 2 0 0 1 2-2h6"/></svg>
              </a>
              <a href="/u/${encodeURIComponent(u.username)}" class="profile-sublink mobile-only">Profile</a>
            </div>
          </div>
          <div class="ledger-amount tabular">${escapeHtml(formatUsd(u.total_usd_cents))}</div>
          <div class="text-right hide-mobile">
            <a href="/u/${encodeURIComponent(u.username)}" class="btn-secondary btn-xs">
              Climb
              <svg width="13" height="13" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round"><path d="M7 7h10v10"/><path d="M7 17 17 7"/></svg>
            </a>
          </div>
        </div>`;
    }
    html += `</div></div>`;
  }

  root.innerHTML = html;
  bindPrefillButtons();
}

function renderProfileStanding() {
  if (config.page !== "profile" || !config.profileUsername) return;
  const target = config.profileUsername;
  const idx = rankedUsers.findIndex((u) => u.username === target);
  const user = idx >= 0 ? rankedUsers[idx] : null;
  const above = idx > 0 ? rankedUsers[idx - 1] : null;
  const below = idx >= 0 && idx + 1 < rankedUsers.length ? rankedUsers[idx + 1] : null;

  const badgeEl = document.getElementById("profile-rank-badge");
  const rankValEl = document.getElementById("profile-rank-value");
  const totalValEl = document.getElementById("profile-total-value");
  const neededLblEl = document.getElementById("profile-needed-label");
  const neededValEl = document.getElementById("profile-needed-value");
  const diffNoteEl = document.getElementById("profile-diff-note");
  const quickBtn = document.getElementById("quick-climb-btn");

  if (badgeEl) {
    badgeEl.className = "rank-badge " + (
      user?.rank === 1 ? "badge-gold" :
      user?.rank === 2 ? "badge-silver" :
      user?.rank === 3 ? "badge-bronze" : "badge-default"
    );
    badgeEl.textContent = user ? `#${user.rank}` : "Unranked";
  }

  if (rankValEl) rankValEl.textContent = user ? `#${user.rank}` : "—";
  if (totalValEl) totalValEl.textContent = formatUsd(user?.total_usd_cents || 0);

  if (user && user.rank === 1) {
    if (neededLblEl) neededLblEl.textContent = "Lead over #2";
    if (neededValEl) {
      neededValEl.textContent = below
        ? `+${formatUsd(user.total_usd_cents - below.total_usd_cents)}`
        : "Leading";
    }
    diffNoteEl?.classList.add("hidden");
    quickBtn?.classList.add("hidden");
  } else if (user && above) {
    const diff = above.total_usd_cents - user.total_usd_cents;
    const earlier = new Date(user.created_at).getTime() < new Date(above.created_at).getTime();
    const gap = earlier ? Math.max(1, diff) : diff + 1;
    const rec = Math.max(MIN_CENTS, gap);

    if (neededLblEl) neededLblEl.textContent = `Needed for #${user.rank - 1}`;
    if (neededValEl) neededValEl.textContent = formatUsd(rec, rec % 100 !== 0);
    if (diffNoteEl) {
      diffNoteEl.classList.remove("hidden");
      diffNoteEl.innerHTML = `Exact difference to overtake <a href="/u/${encodeURIComponent(above.username)}" class="mono">@${escapeHtml(above.username)}</a> (#${above.rank}, ${escapeHtml(formatUsd(above.total_usd_cents))}): <span class="mono tabular">${escapeHtml(formatUsd(gap, gap % 100 !== 0))}</span>${gap < 100 ? " ($1.00 minimum single PayPal payment)" : ""}`;
    }
    if (quickBtn) {
      quickBtn.classList.remove("hidden");
      quickBtn.dataset.amount = (rec / 100).toFixed(2).replace(/\.00$/, "");
      quickBtn.textContent = `Overtake #${above.rank}: ${formatUsd(rec, rec % 100 !== 0)}`;
    }
  } else {
    if (neededLblEl) neededLblEl.textContent = "Minimum to rank";
    if (neededValEl) neededValEl.textContent = "$1";
    diffNoteEl?.classList.add("hidden");
    quickBtn?.classList.add("hidden");
  }
}

function applyRecordChange(incoming, triggerToast = true) {
  const clean = {
    ...incoming,
    username: normalizeUsername(incoming.username),
    total_usd_cents: Number(incoming.total_usd_cents),
  };
  const prevRanked = rankedUsers;
  const existing = prevRanked.find((u) => u.username === clean.username);
  const prevTotal = existing?.total_usd_cents || 0;
  const deltaCents = clean.total_usd_cents - prevTotal;

  const map = new Map();
  for (const u of prevRanked) map.set(u.username, u);
  if (clean.total_usd_cents > 0) {
    map.set(clean.username, clean);
  } else {
    map.delete(clean.username);
  }

  const nextRanked = rankUsers(Array.from(map.values()));
  rankedUsers = nextRanked;

  renderHomeLeaderboard();
  renderProfileStanding();
  updateProjection();

  if (!triggerToast || deltaCents <= 0) return;
  const dedupeKey = `${clean.username}:${clean.total_usd_cents}`;
  if (seenUpdates.has(dedupeKey)) return;
  seenUpdates.add(dedupeKey);

  const prevRank = existing?.rank ?? Number.POSITIVE_INFINITY;
  const nextEntry = nextRanked.find((u) => u.username === clean.username);
  if (nextEntry && nextEntry.rank < prevRank) {
    const displaced = prevRanked[nextEntry.rank - 1];
    const overtakenUsername =
      displaced && displaced.username !== nextEntry.username
        ? displaced.username
        : undefined;
    if (overtakenUsername || nextEntry.rank <= 10) {
      pushRankToast({
        username: nextEntry.username,
        overtakenUsername,
        newRank: nextEntry.rank,
        amountDeltaCents: deltaCents,
      });
    }
  }
}

// 4. Pay Form & Projection
const payForm = document.getElementById("pay-form");
const usernameInput = document.getElementById("x-username-input");
const amountInput = document.getElementById("usd-amount-input");
const usernamePreviewHandle = document.getElementById("username-preview-handle");
const usernamePreviewAvatar = document.getElementById("username-preview-avatar");
const usernameError = document.getElementById("username-error");
const amountError = document.getElementById("amount-error");
const projectionBox = document.getElementById("projection-box");
const projectionCurrent = document.getElementById("projection-current");
const projectionNext = document.getElementById("projection-next");
const payError = document.getElementById("pay-error");
const paySuccess = document.getElementById("pay-success");
const paypalMount = document.getElementById("paypal-button-mount");

function getCurrentFormState() {
  const cleanUser = normalizeUsername(usernameInput?.value || "");
  const userValid = isValidUsername(cleanUser);
  const cents = parseUsdToCents(amountInput?.value || "");
  const amountValid = cents !== null && cents >= MIN_CENTS && cents <= MAX_CENTS;
  return { cleanUser, userValid, cents, amountValid, formValid: userValid && amountValid };
}

function updateProjection() {
  if (!payForm) return;
  const { cleanUser, userValid, cents, amountValid, formValid } = getCurrentFormState();

  if (usernamePreviewHandle) {
    usernamePreviewHandle.textContent = userValid ? `@${cleanUser}` : "";
  }

  if (usernamePreviewAvatar) {
    if (userValid) {
      usernamePreviewAvatar.classList.remove("hidden");
      const img = usernamePreviewAvatar.querySelector("img");
      const fb = usernamePreviewAvatar.querySelector(".avatar-fallback");
      const url = `https://unavatar.io/twitter/${encodeURIComponent(cleanUser)}`;
      if (img && img.getAttribute("src") !== url) {
        img.style.display = "block";
        if (fb) {
          fb.style.display = "none";
          fb.textContent = cleanUser.slice(0, 2).toUpperCase();
        }
        img.src = url;
        img.onerror = () => {
          img.style.display = "none";
          if (fb) fb.style.display = "flex";
        };
      }
    } else {
      usernamePreviewAvatar.classList.add("hidden");
    }
  }

  if (usernameError && payForm.dataset.lockUsername !== "true") {
    const rawVal = usernameInput?.value || "";
    if (rawVal.length > 0 && !userValid) {
      usernameError.textContent =
        cleanUser.length > 15
          ? "X usernames are 15 characters max"
          : "Use only letters, numbers, and underscores";
      usernameError.classList.remove("hidden");
    } else {
      usernameError.classList.add("hidden");
    }
  }

  if (amountError) {
    const rawAmt = amountInput?.value || "";
    if (rawAmt.length > 0 && !amountValid) {
      amountError.textContent = "Enter a valid USD amount of at least $1.00";
      amountError.classList.remove("hidden");
    } else {
      amountError.classList.add("hidden");
    }
  }

  document.querySelectorAll(".preset-btn").forEach((btn) => {
    const presetCents = Number(btn.getAttribute("data-preset")) * 100;
    btn.classList.toggle("is-active", cents === presetCents);
  });

  if (paypalMount) {
    paypalMount.classList.toggle("is-disabled", !formValid);
  }

  if (projectionBox && projectionCurrent && projectionNext) {
    if (!formValid) {
      projectionBox.classList.add("hidden");
      return;
    }

    const existing = rankedUsers.find((u) => u.username === cleanUser);
    const curTotal = existing?.total_usd_cents || 0;
    const projTotal = curTotal + cents;
    const simulated = rankedUsers
      .filter((u) => u.username !== cleanUser)
      .concat({
        id: existing?.id || "preview",
        username: cleanUser,
        total_usd_cents: projTotal,
        created_at: existing?.created_at || new Date().toISOString(),
      })
      .sort(compareUsers);
    const projRank = simulated.findIndex((u) => u.username === cleanUser) + 1;

    projectionCurrent.textContent = existing
      ? `Currently #${existing.rank} (${formatUsd(curTotal)})`
      : "New entry";
    projectionNext.innerHTML = `Projected: <span class="text-gold">#${projRank}</span> (${escapeHtml(formatUsd(projTotal))})`;
    projectionBox.classList.remove("hidden");
  }
}

function bindPrefillButtons() {
  document.querySelectorAll("[data-prefill-handle]").forEach((btn) => {
    btn.addEventListener("click", () => {
      const handle = btn.getAttribute("data-prefill-handle") || "";
      if (usernameInput && payForm?.dataset.lockUsername !== "true") {
        usernameInput.value = normalizeUsername(handle);
        updateProjection();
      }
      document.getElementById("claim")?.scrollIntoView({ behavior: "smooth" });
      setTimeout(() => usernameInput?.focus(), 250);
    });
  });
}

bindPrefillButtons();

document.getElementById("toggle-show-all")?.addEventListener("click", () => {
  showAll = !showAll;
  renderHomeLeaderboard();
});

if (payForm) {
  usernameInput?.addEventListener("input", () => {
    usernameInput.value = usernameInput.value
      .replace(/^@+/, "")
      .replace(/[^a-zA-Z0-9_]/g, "");
    payError?.classList.add("hidden");
    paySuccess?.classList.add("hidden");
    updateProjection();
  });

  amountInput?.addEventListener("input", () => {
    amountInput.value = amountInput.value.replace(/[^0-9.]/g, "");
    payError?.classList.add("hidden");
    paySuccess?.classList.add("hidden");
    updateProjection();
  });

  document.querySelectorAll(".preset-btn").forEach((btn) => {
    btn.addEventListener("click", () => {
      if (amountInput) {
        amountInput.value = btn.getAttribute("data-preset") || "5";
        payError?.classList.add("hidden");
        paySuccess?.classList.add("hidden");
        updateProjection();
      }
    });
  });

  document.getElementById("quick-climb-btn")?.addEventListener("click", (e) => {
    const val = e.currentTarget.getAttribute("data-amount");
    if (val && amountInput) {
      amountInput.value = val;
      payError?.classList.add("hidden");
      updateProjection();
    }
  });

  updateProjection();
}

// 5. PayPal Checkout JS SDK
function initPayPal() {
  if (!config.paypalClientId || !paypalMount) return;

  const script = document.createElement("script");
  script.src = `https://www.paypal.com/sdk/js?client-id=${encodeURIComponent(
    config.paypalClientId
  )}&currency=USD&intent=capture`;
  script.async = true;
  script.onload = () => {
    if (!window.paypal) return;
    window.paypal
      .Buttons({
        style: {
          layout: "vertical",
          color: "gold",
          shape: "rect",
          label: "pay",
          height: 44,
        },
        createOrder: async () => {
          payError?.classList.add("hidden");
          paySuccess?.classList.add("hidden");

          const { cleanUser, formValid } = getCurrentFormState();
          if (!formValid) {
            throw new Error("Enter a valid X username and USD amount");
          }

          const res = await fetch("/api/paypal/create-order", {
            method: "POST",
            headers: { "Content-Type": "application/json" },
            body: JSON.stringify({
              username: cleanUser,
              amountUsd: amountInput?.value || "5",
            }),
          });

          const payload = await res.json();
          if (!res.ok || !payload.orderId) {
            const msg = payload.error || "Unable to create PayPal order";
            if (payError) {
              payError.textContent = msg;
              payError.classList.remove("hidden");
            }
            throw new Error(msg);
          }

          return payload.orderId;
        },
        onApprove: async (data) => {
          paypalMount.classList.add("is-disabled");
          if (payError) payError.classList.add("hidden");

          try {
            const res = await fetch("/api/paypal/capture-order", {
              method: "POST",
              headers: { "Content-Type": "application/json" },
              body: JSON.stringify({ orderId: data.orderID }),
            });

            const payload = await res.json();
            if (!res.ok || !payload.ok || !payload.username) {
              throw new Error(payload.error || "Payment verification failed");
            }

            const existing = rankedUsers.find((u) => u.username === payload.username);
            applyRecordChange(
              {
                id: existing?.id || `local-${payload.username}`,
                username: payload.username,
                total_usd_cents: payload.totalUsdCents,
                created_at: existing?.created_at || new Date().toISOString(),
              },
              true
            );

            if (paySuccess) {
              paySuccess.innerHTML = `
                <strong>Verified ${escapeHtml(formatUsd(payload.amountUsdCents))} for @${escapeHtml(payload.username)}</strong>
                <div>Standing: #${payload.rank} (${escapeHtml(formatUsd(payload.totalUsdCents))} total)</div>
                <a href="/u/${encodeURIComponent(payload.username)}">Open profile →</a>
              `;
              paySuccess.classList.remove("hidden");
            }
          } catch (err) {
            if (payError) {
              payError.textContent =
                err instanceof Error ? err.message : "Payment capture failed";
              payError.classList.remove("hidden");
            }
          } finally {
            updateProjection();
          }
        },
        onError: () => {
          if (payError) {
            payError.textContent =
              "PayPal checkout encountered an error. Please try again.";
            payError.classList.remove("hidden");
          }
        },
      })
      .render("#paypal-button-mount");
  };
  document.head.appendChild(script);
}

// 6. Supabase Realtime
function setRealtimePill(status) {
  const pill = document.getElementById("realtime-pill");
  if (!pill) return;
  const dot = pill.querySelector(".status-dot");
  const label = pill.querySelector(".status-label");
  if (dot) {
    dot.classList.remove("is-live", "is-connecting");
    if (status === "live") dot.classList.add("is-live");
    else if (status === "connecting") dot.classList.add("is-connecting");
  }
  if (label) {
    label.textContent =
      status === "live" ? "Live" : status === "connecting" ? "Syncing" : "Snapshot";
  }
}

function initRealtime() {
  if (!config.supabaseUrl || !config.supabaseAnonKey) {
    setRealtimePill("offline");
    return;
  }

  const supabase = createClient(config.supabaseUrl, config.supabaseAnonKey, {
    realtime: { params: { eventsPerSecond: 10 } },
  });

  supabase
    .channel("tophandle-users-realtime")
    .on(
      "postgres_changes",
      { event: "*", schema: "public", table: "users" },
      (payload) => {
        if (payload.eventType === "DELETE") {
          const oldName = normalizeUsername(payload.old?.username || "");
          if (oldName) {
            rankedUsers = rankUsers(rankedUsers.filter((u) => u.username !== oldName));
            renderHomeLeaderboard();
            renderProfileStanding();
          }
          return;
        }
        if (payload.new && payload.new.username) {
          applyRecordChange(payload.new, true);
        }
      }
    )
    .subscribe((status) => {
      if (status === "SUBSCRIBED") setRealtimePill("live");
      else if (status === "CLOSED" || status === "CHANNEL_ERROR" || status === "TIMED_OUT") {
        setRealtimePill("offline");
      }
    });
}

initPayPal();
initRealtime();
