// What the web's own browser does in a page (browser.rs). It reads; the only thing it presses is what stands in front of the page.
({
  // Its words without menus and footers, and its links.
  read: (most) => {
    const hide = [...document.querySelectorAll("nav,footer,aside,dialog,[role=navigation],[role=contentinfo],[aria-modal=true],[hidden]")];
    const before = hide.map((e) => e.getAttribute("style"));
    hide.forEach((e) => e.style.setProperty("display", "none", "important"));
    const main = document.querySelector("article, main, [role=main]");
    let text = (main && main.innerText && main.innerText.length >= 400 ? main.innerText : document.body?.innerText) || "";
    hide.forEach((e, i) => (before[i] === null ? e.removeAttribute("style") : e.setAttribute("style", before[i])));
    text = text.split("\n").map((l) => l.replace(/\s+/g, " ").trim()).filter((l) => l.length > 1).join("\n");
    const links = [], seen = new Set();
    for (const a of document.querySelectorAll("a[href]")) {
      const url = String(a.href).split("#")[0];
      if (!/^https?:/.test(url) || seen.has(url) || a.offsetParent === null) continue;
      const words = (a.innerText || a.getAttribute("aria-label") || a.title || "").replace(/\s+/g, " ").trim();
      if (!words) continue;
      seen.add(url);
      links.push({ text: words.slice(0, 90), url });
      if (links.length >= 120) break;
    }
    const meta = (name) => document.querySelector(`meta[name="${name}"], meta[property="${name}"]`)?.content || "";
    return { url: location.href, title: document.title || meta("og:title"), description: meta("og:description") || meta("description"), text: text.slice(0, most), links };
  },
  status: () => performance.getEntriesByType("navigation")[0]?.responseStatus || 200,
  // A cookie banner in the way, answered: reading the page is all that is wanted.
  banner: () => {
    const words = /^(reject all|tout refuser|refuse all|decline all|accept all|tout accepter|accept|accepter|i agree|agree|j'accepte|allow all|got it|ok)$/i;
    for (const b of document.querySelectorAll("button, [role=button]")) {
      const t = (b.innerText || "").trim();
      if (t && t.length < 30 && words.test(t) && b.offsetParent !== null) { b.click(); return true; }
    }
    return false;
  },
  // Google's own question about cookies, on a page of its own or over the one that was asked for.
  consent: () => {
    const own = /(^|\.)consent\.google\./.test(location.hostname);
    const words = own ? /reject all|tout refuser|accept all|tout accepter/i : /^(reject all|tout refuser|accept all|tout accepter)$/i;
    const b = [...document.querySelectorAll("button")].find((x) => words.test((x.innerText || "").trim()));
    b?.click();
    return b ? (own ? "page" : "over") : "";
  },
  robot: () => /\/sorry\//.test(location.pathname) || !!document.querySelector("#captcha-form, form[action*='sorry'], iframe[src*='recaptcha']")
    || /unusual traffic|not a robot/i.test(document.body?.innerText || ""),
  results: (most) => {
    const out = [], seen = new Set(), one = (e) => e.innerText.replace(/\s+/g, " ").trim();
    // Its own short answer first, when it gives one.
    const box = document.querySelector("[data-attrid] .hgKElc, .IZ6rdc, .Z0LcW, [data-attrid='wa:/description']");
    if (box && box.innerText.trim()) out.push({ title: "Google's answer", url: location.href, snippet: one(box).slice(0, 300) });
    for (const h3 of document.querySelectorAll("#search a h3, #rso a h3")) {
      const a = h3.closest("a"), href = a && a.href;
      if (!href || !/^https?:/.test(href) || /^https?:\/\/([a-z]+\.)?google\.[a-z.]+\//.test(href) || seen.has(href)) continue;
      seen.add(href);
      const card = a.closest("div.MjjYud, div.g, [data-hveid]") || a.parentElement;
      const line = card && card.querySelector("[data-sncf], .VwiC3b, [style*='-webkit-line-clamp']");
      const snippet = (line ? line.innerText : (card ? card.innerText.replace(h3.innerText, "") : "")).replace(/\s+/g, " ").trim();
      out.push({ title: h3.innerText.trim(), url: href, snippet: snippet.slice(0, 300) });
      if (out.length >= most) break;
    }
    return out;
  },
  googles: () => document.querySelector("textarea[name=q], input[name=q]"),
  // Where a site lets one search it. Never where a login goes.
  searches: () => {
    const all = "input[type=search], input[name=q], input[name=query], input[name=search], input[aria-label*=earch], input[placeholder*=earch], input[placeholder*=echerch]";
    return [...document.querySelectorAll(all)].find((e) => !["password", "email", "hidden"].includes((e.type || "").toLowerCase()) && e.offsetParent !== null) || null;
  },
})
