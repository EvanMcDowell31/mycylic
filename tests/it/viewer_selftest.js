// Drives the viewer as a person would, from inside the page, and writes what held into a pre
// element with the id selftest. tests/it/viewer.rs runs it in Playwright's headless_shell.
(async function () {
  const out = { ok: [], fail: [] };
  const check = (name, cond, info) => (cond ? out.ok : out.fail).push(cond || info === undefined ? name : name + ": " + JSON.stringify(info));
  const wait = (ms) => new Promise((r) => setTimeout(r, ms));
  const key = (k, extra) => document.dispatchEvent(new KeyboardEvent("keydown", { key: k, bubbles: true, cancelable: true, ...(extra || {}) }));
  try {
    const m = window.mycylic;
    await m.ready;
    await wait(50);
    const data = JSON.parse(document.getElementById("data").textContent);
    const zen = (data.version.source || {}).kind === "irie-zen";
    const gen = (data.version.source || {}).kind === "jgf"; // a graph read from a file
    const ties = (n) => n.ins.length + n.outs.length;
    const details = () => document.getElementById("details").textContent;
    const canvas = document.getElementById("map");
    const box = () => canvas.getBoundingClientRect();
    const rect = box();
    const point = (type, x, y) => { const r = box(); canvas.dispatchEvent(new PointerEvent(type, {
      bubbles: true, cancelable: true, pointerId: 7, pointerType: "mouse", isPrimary: true, button: 0,
      buttons: type === "pointerup" ? 0 : 1, clientX: r.left + x, clientY: r.top + y,
    })); };
    const inView = () => m.nodes.filter((n) => { const p = m.screenOf(n.id); return p.x >= 0 && p.y >= 0 && p.x <= rect.width && p.y <= rect.height; }).length;

    check("the canvas has room", rect.width > 300 && rect.height > 200, [rect.width, rect.height]);
    await wait(300);
    check("nothing above the graph moves once it is up", box().top === rect.top, [rect.top, box().top]);
    check("every node of the version is there", m.nodes.length === data.version.nodes.length, [m.nodes.length, data.version.nodes.length]);
    check("the first view fits every node", inView() === m.nodes.length, inView() + " of " + m.nodes.length);
    const px = canvas.getContext("2d").getImageData(0, 0, canvas.width, canvas.height).data;
    const colours = new Set();
    for (let i = 0; i < px.length; i += 4 * 131) colours.add(px[i] + "," + px[i + 1] + "," + px[i + 2]);
    check("the graph is drawn", colours.size > 6, colours.size);
    const badgeText = () => document.getElementById("badge").textContent;
    if (data.public) {
      // A page for the web says nothing about being private and names no ref or command.
      check("a page for the web says nothing private", !badgeText().includes("Private") && !details().includes("Private") && !details().includes("mycylic publish"), [badgeText(), details().slice(0, 200)]);
      const mark = document.querySelector(".mark");
      check("…and its mark links Mycylic's home", !!mark && mark.tagName === "A" && mark.getAttribute("href") === data.home && /^https:\/\//.test(data.home), mark && mark.outerHTML);
    }
    if (zen) {
      // The zen in use now is filled with the accent colour.
      const p = m.screenOf(data.version.source.now), dpr = window.devicePixelRatio || 1;
      const got = Array.from(canvas.getContext("2d").getImageData(Math.round(p.x * dpr), Math.round(p.y * dpr), 1, 1).data).slice(0, 3);
      const el = document.createElement("i");
      el.style.color = getComputedStyle(document.documentElement).getPropertyValue("--token").trim();
      document.body.appendChild(el);
      const want = getComputedStyle(el).color.match(/\d+/g).slice(0, 3).map(Number);
      el.remove();
      check("the zen in use now is in the accent colour", got.every((v, i) => Math.abs(v - want[i]) <= 3), [got, want]);
    }
    if (gen) {
      // The three rarest kinds take the three colours; the rest are neutral, told apart by shape.
      const kinds = m.kinds(), rare = kinds.slice().filter((k) => k.name).sort((a, b) => a.count - b.count || a.name.localeCompare(b.name)).slice(0, 3);
      check("the three rarest kinds are in colour", rare.every((k, i) => k.colour === i + 1) && kinds.filter((k) => k.colour).length === Math.min(3, kinds.length), kinds);
      const legend = document.querySelector(".legend").textContent;
      check("the key names every kind", kinds.filter((k) => !k.other).every((k) => legend.includes(k.name)), legend);
      const mark = m.nodes.filter((n) => n.colour === 1).sort((a, b) => b.r - a.r)[0];
      const p = m.screenOf(mark.id), dpr = window.devicePixelRatio || 1;
      const got = Array.from(canvas.getContext("2d").getImageData(Math.round(p.x * dpr), Math.round(p.y * dpr), 1, 1).data).slice(0, 3);
      const el = document.createElement("i");
      el.style.color = getComputedStyle(document.documentElement).getPropertyValue("--k1").trim();
      document.body.appendChild(el);
      const want = getComputedStyle(el).color.match(/\d+/g).slice(0, 3).map(Number);
      el.remove();
      check("a landmark is drawn in its kind's colour", got.every((v, i) => Math.abs(v - want[i]) <= 3), [mark.id, got, want]);
      check("every landmark is labelled, as its colour needs", m.labels() >= m.nodes.filter((n) => n.colour).length, m.labels());
    }
    check("labels are drawn on the overview", m.labels() >= Math.min(5, m.nodes.length), m.labels());
    check("the trail stays out of sight with one place in it", document.getElementById("trail").hidden);
    const badge = document.getElementById("badge"), anchor = (data.anchors || [])[0], outside = (data.outside || [])[0];
    if (gen && anchor) {
      check("the badge says its hash is on-chain", badge.textContent === "Hash on " + anchor.network && badge.href === anchor.url, badge.textContent);
    } else if (gen && data.public) {
      check("a page for the web's badge says only that it is not on-chain", badge.textContent === "Not on-chain" && !badge.hasAttribute("href") && !badge.title, [badge.textContent, badge.title]);
    } else if (gen) {
      check("the badge says the graph is private", badge.textContent === "Private · not on-chain" && !badge.hasAttribute("href"), badge.textContent);
      check("the overview says only its hash may go on-chain", details().includes("only ever as its hash"));
    } else if (zen && outside) {
      check("the badge says zen's head is on-chain", badge.textContent === "Head on " + outside.network, badge.textContent);
      check("…and links to its transaction", badge.href === outside.url && /\/tx\/0x[0-9a-f]{64}$/.test(outside.url), [badge.href, outside.url]);
      check("the overview lists the head's anchor", details().includes(outside.network + " · its hash"));
    } else if (zen) {
      check("the badge says the zen is private", badge.textContent === "Private · not on-chain" && !badge.hasAttribute("href"), badge.textContent);
      check("the overview gives the command that anchors zen's head", details().includes("mycylic anchor " + data.version.source.head));
    } else if (anchor) {
      check("the badge says where it is on-chain", badge.textContent === "On-chain · " + anchor.network, badge.textContent);
      check("…and links to its transaction", badge.href === anchor.url && /\/tx\/0x[0-9a-f]{64}$/.test(anchor.url), [badge.href, anchor.url]);
      check("the overview lists the anchor", document.getElementById("details").textContent.includes(anchor.network + " · " + anchor.mode));
    } else {
      check("the badge says it is not on-chain yet", badge.textContent === "Not on-chain yet" && !badge.hasAttribute("href"), badge.textContent);
    }

    const hist = data.history || [];
    if (hist.length > 1) {
      check("the overview lists each version with what it changed", hist.filter((v) => v.changes).length === hist.length - 1 && hist.every((v) => !v.changes || details().includes(v.changes)), hist.map((v) => v.changes));
    }

    // A click picks the account under it, by distance.
    const big = zen
      ? m.nodes.slice().sort((a, b) => b.r - a.r)[0]
      : gen
        ? m.nodes.slice().sort((a, b) => ties(b) - ties(a) || a.id.localeCompare(b.id))[0]
        : m.nodes.filter((n) => n.share != null && n.kind !== "token").sort((a, b) => b.share - a.share)[0];
    let at = m.screenOf(big.id);
    point("pointerdown", at.x + 3, at.y + 2);
    point("pointerup", at.x + 3, at.y + 2);
    await wait(30);
    check("a click picks the account under it", m.state.pick && m.state.pick.id === big.id, m.state.pick && m.state.pick.id);
    check("the pick goes in the address", decodeURIComponent(location.hash) === "#n=" + big.id, location.hash);
    check("the panel shows it", details().includes(big.label));
    if (zen) {
      check("…with its settings", details().includes("Settings") && details().includes("text size"), details().slice(0, 160));
      check("…its versions and their whys", big.versions.every((v) => details().includes(v.why)));
      check("…and the changes to and from it", details().includes("Changes to and from it"));
    }
    if (gen) {
      const meta = Object.keys(big.metadata || {}).filter((k) => k !== "kind");
      check("…with its metadata", meta.every((k) => details().includes(k.replace(/_/g, " "))), meta);
      const rels = [...new Set(big.outs.concat(big.ins).map((e) => e.relation).filter(Boolean))];
      check("…and its ties by relation", rels.length > 0 && rels.every((r) => details().includes(r)), rels);
      check("…and its tie count", details().includes(ties(big) + " ties"), ties(big));
      m.drawNow(); // a redraw queued for the next frame may not have run yet under virtual time
      check("the pick's ties are named on the map", m.relations() > 0, m.relations());
    }

    // An arrow key steps along one of its transfers, toward the side it lies on.
    const nb = m.neighbours(big.id);
    let second = null;
    if (nb.length) {
      const to = m.byId.get(nb[0]), dx = to.x - big.x, dy = to.y - big.y;
      const k = Math.abs(dx) > Math.abs(dy) ? (dx > 0 ? "ArrowRight" : "ArrowLeft") : (dy > 0 ? "ArrowDown" : "ArrowUp");
      key(k);
      await wait(30);
      second = m.state.pick;
      check("an arrow key steps to a connected account", second && nb.includes(second.id), second && second.id);
      // Back and forward walk the picks.
      history.back();
      await wait(100);
      check("Back returns to the earlier pick", m.state.pick && m.state.pick.id === big.id, m.state.pick && m.state.pick.id);
      history.forward();
      await wait(100);
      check("Forward goes on again", m.state.pick && second && m.state.pick.id === second.id, m.state.pick && m.state.pick.id);
      check("the trail shows where you have been", !document.getElementById("trail").hidden);
    } else out.fail.push("the largest holder has no transfers to walk");

    // A two-finger scroll pans 1:1; a pinch zooms about the pointer.
    const c0 = m.camera();
    canvas.dispatchEvent(new WheelEvent("wheel", { deltaX: 30, deltaY: 120, clientX: rect.left + 200, clientY: rect.top + 200, bubbles: true, cancelable: true }));
    const c1 = m.camera();
    check("a two-finger scroll pans 1:1", Math.abs(c1.x - (c0.x - 30)) < 1e-6 && Math.abs(c1.y - (c0.y - 120)) < 1e-6 && c1.k === c0.k, [c0, c1]);
    // The event's own coordinates: clientX and clientY can be whole pixels here, the canvas's top not.
    const r = box();
    const pinch = new WheelEvent("wheel", { deltaY: -50, ctrlKey: true, clientX: r.left + 300, clientY: r.top + 250, bubbles: true, cancelable: true });
    const sx = pinch.clientX - r.left, sy = pinch.clientY - r.top, gx = (sx - c1.x) / c1.k, gy = (sy - c1.y) / c1.k;
    canvas.dispatchEvent(pinch);
    const c2 = m.camera();
    check("a pinch zooms by e^(Δ/100)", Math.abs(c2.k / c1.k - Math.exp(0.5)) < 1e-9, c2.k / c1.k);
    check("…about the pointer", Math.abs((sx - c2.x) / c2.k - gx) < 1e-6 && Math.abs((sy - c2.y) / c2.k - gy) < 1e-6,
      { sx, sy, gx, gy, c1, c2, got: [(sx - c2.x) / c2.k, (sy - c2.y) / c2.k], top: [rect.top, r.top] });
    key("0");
    await wait(30);
    check("0 fits the graph again", inView() === m.nodes.length, inView());

    // A dragged dot moves with the hand and stays.
    const dot = m.nodes.filter((n) => n !== big && n.kind !== "token").sort((a, b) => b.r - a.r)[1];
    at = m.screenOf(dot.id);
    const k = m.camera().k, x0 = dot.x;
    point("pointerdown", at.x, at.y);
    point("pointermove", at.x + 20, at.y);
    point("pointermove", at.x + 40, at.y);
    point("pointerup", at.x + 40, at.y);
    await wait(30);
    check("a dragged dot follows the hand", Math.abs(dot.x - (x0 + 40 / k)) < 1e-6, [dot.x, x0, k]);

    // ? opens the keys; Esc closes them, then clears the pick.
    key("?");
    check("? opens the keys card", !document.getElementById("keys").hidden);
    key("Escape");
    check("Esc closes it", document.getElementById("keys").hidden);
    key("Escape");
    await wait(20);
    check("Esc again clears the pick", m.state.pick === null);
    if (zen) check("the overview lists every change", data.version.nodes.every((n) => n.versions.every((v) => details().includes(v.why))));
    else if (gen) {
      check("the overview lists its kinds, most tied nodes and relations", ["Kinds", "Most tied", "Relations"].every((s) => details().includes(s)));
      // Walk from the overview: the most tied node, then along one of its ties to the other end.
      const first = document.querySelector("#details [data-id]");
      first.click();
      await wait(30);
      check("a row in the overview picks its node", m.state.pick && m.state.pick.id === first.dataset.id, m.state.pick && m.state.pick.id);
      const from = m.state.pick, tie = [...document.querySelectorAll("#details [data-id]")].find((b) => b.dataset.id !== from.id);
      tie.click();
      await wait(30);
      const there = m.state.pick;
      check("a tie in the panel walks to the node at its other end", there && there.id === tie.dataset.id && m.neighbours(from.id).includes(there.id), there && there.id);
      history.back();
      await wait(100);
      check("Back walks the tie back", m.state.pick === from, m.state.pick && m.state.pick.id);
      // A label is text, never markup.
      const odd = m.nodes.find((n) => /[<>&]/.test(n.label));
      if (odd) {
        const f = document.getElementById("find");
        f.value = odd.label.slice(0, 4);
        f.dispatchEvent(new Event("input", { bubbles: true }));
        const b = [...document.querySelectorAll("#results [data-i]")].find((x) => x.textContent.includes(odd.label));
        b.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true, cancelable: true }));
        await wait(30);
        const h2 = document.querySelector("#details h2");
        check("a label with < > & shows as text", m.state.pick === odd && h2.textContent === odd.label && h2.children.length === 0, h2 && h2.innerHTML);
      }
      key("Escape");
      await wait(20);
    }
    else check("the overview lists the largest holders", details().includes("Largest holders"));

    // Finding by name.
    const find = document.getElementById("find");
    find.focus();
    find.value = big.label.slice(0, Math.min(6, big.label.length));
    find.dispatchEvent(new Event("input", { bubbles: true }));
    check("typing finds accounts", !document.getElementById("results").hidden && document.getElementById("results").textContent.includes(big.label));
    find.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true, cancelable: true }));
    await wait(30);
    check("Enter picks the first found", m.state.pick && m.state.pick.id === big.id, m.state.pick && m.state.pick.id);

    await wait(400);
    let saved = null;
    try { saved = JSON.parse(sessionStorage.getItem("mycylic:" + data.hash)); } catch (e) { /* none */ }
    check("the view is kept for a reload", !!(saved && saved.tf && saved.moved && saved.moved[dot.id]), saved && Object.keys(saved));
    // Every zoom from the farthest to the nearest draws without an error.
    const mid = box();
    for (const dy of [300, 300, 300, 300, 300, 300, 300, -300, -300, -300, -300, -300, -300, -300, -300, -300, -300, -300]) {
      canvas.dispatchEvent(new WheelEvent("wheel", { deltaY: dy, ctrlKey: true, clientX: mid.left + 200, clientY: mid.top + 200, bubbles: true, cancelable: true }));
      m.drawNow();
    }
    check("the zoom reaches both ends", m.camera().k > 5, m.camera().k);
  } catch (e) {
    out.fail.push("threw: " + ((e && e.stack) || e));
  }
  check("the page raised no errors", (window.__errors || []).length === 0, window.__errors);
  const pre = document.createElement("pre");
  pre.id = "selftest";
  pre.textContent = JSON.stringify(out);
  document.body.appendChild(pre);
})();
