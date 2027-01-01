// Who the window is signed in as, asked of the page that the site shows somebody who is: its own answer first, then the links it has
// to the account's own profile. Nothing when it doesn't say.
({
  reddit: async () => {
    const ok = (n) => (/^[A-Za-z0-9_-]{3,20}$/.test(String(n || "")) ? String(n) : "");
    try {
      const d = (await (await fetch("https://www.reddit.com/api/me.json", { credentials: "include" })).json())?.data;
      if (ok(d?.name)) return d.name;
    } catch { /* the page's own, below */ }
    const app = document.querySelector("shreddit-app");
    for (const a of ["user-name", "username", "user"]) if (ok(app?.getAttribute(a))) return app.getAttribute(a);
    const drawer = document.querySelector("#expand-user-drawer-button, [aria-label*='ccount'], #USER_DROPDOWN_ID");
    for (const a of drawer?.querySelectorAll('a[href*="/user/"]') || []) {
      const m = (a.getAttribute("href") || "").match(/\/user\/([A-Za-z0-9_-]{3,20})/);
      if (m && m[1].toLowerCase() !== "me") return m[1];
    }
    return null;
  },
  x: () => {
    const taken = new Set(["home", "explore", "notifications", "messages", "i", "settings", "search", "compose", "bookmarks", "jobs", "login", "logout", "intent"]);
    const name = (a) => { const m = (a?.getAttribute("href") || "").match(/^\/([A-Za-z0-9_]{1,15})\/?$/); return m && !taken.has(m[1].toLowerCase()) ? m[1] : null; };
    return name(document.querySelector('[data-testid="AppTabBar_Profile_Link"]'))
      || (document.querySelector('[data-testid="SideNav_AccountSwitcher_Button"]')?.innerText || "").match(/@([A-Za-z0-9_]{1,15})/)?.[1]
      || null;
  },
  instagram: async () => {
    const ok = (n) => (/^[A-Za-z0-9._]{1,30}$/.test(String(n || "")) ? String(n) : "");
    try {
      const r = await fetch("/api/v1/accounts/edit/web_form_data/", { credentials: "include", headers: { "x-ig-app-id": "936619743392459" } });
      const name = (await r.json())?.form_data?.username;
      if (ok(name)) return name;
    } catch { /* the page's own, below */ }
    const mine = document.querySelector('a[href^="/"][role="link"] img[alt*="profile picture"]')?.closest("a");
    return (mine?.getAttribute("href") || "").match(/^\/([A-Za-z0-9._]{1,30})\/$/)?.[1] || null;
  },
  tiktok: async () => {
    try {
      const d = (await (await fetch("https://www.tiktok.com/passport/web/account/info/?aid=1459", { credentials: "include" })).json())?.data;
      if (d?.username) return String(d.username);
    } catch { /* the page's own, below */ }
    const a = document.querySelector('a[data-e2e="nav-profile"]') || [...document.querySelectorAll('a[href^="/@"]')].find((x) => /profile/i.test(x.getAttribute("data-e2e") || ""));
    return (a?.getAttribute("href") || "").match(/\/@([A-Za-z0-9._]{2,24})/)?.[1] || null;
  },
})
