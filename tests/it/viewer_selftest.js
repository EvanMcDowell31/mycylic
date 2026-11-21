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
    check("labels are drawn on the overview", m.labels() >= 5, m.labels());
    check("the trail stays out of sight with one place in it", document.getElementById("trail").hidden);
    const badge = document.getElementById("badge"), anchor = (data.anchors || [])[0];
    if (anchor) {
      check("the badge says where it is on-chain", badge.textContent === "On-chain · " + anchor.network, badge.textContent);
      check("…and links to its transaction", badge.href === anchor.url && /\/tx\/0x[0-9a-f]{64}$/.test(anchor.url), [badge.href, anchor.url]);
      check("the overview lists the anchor", document.getElementById("details").textContent.includes(anchor.network + " · " + anchor.mode));
    } else {
      check("the badge says it is not on-chain yet", badge.textContent === "Not on-chain yet" && !badge.hasAttribute("href"), badge.textContent);
    }

    // A click picks the account under it, by distance.
    const big = m.nodes.filter((n) => n.share != null && n.kind !== "token").sort((a, b) => b.share - a.share)[0];
    let at = m.screenOf(big.id);
    point("pointerdown", at.x + 3, at.y + 2);
    point("pointerup", at.x + 3, at.y + 2);
    await wait(30);
    check("a click picks the account under it", m.state.pick && m.state.pick.id === big.id, m.state.pick && m.state.pick.id);
    check("the pick goes in the address", decodeURIComponent(location.hash) === "#n=" + big.id, location.hash);
    check("the panel shows it", document.getElementById("details").textContent.includes(big.label));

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
    check("the overview lists the largest holders", document.getElementById("details").textContent.includes("Largest holders"));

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
